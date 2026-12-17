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
//!   sub-format (the GUID's first two bytes are the tag);
//! - compressed, sent as 16 bits (k48-adpcm-1): IMA ADPCM (tag 0x11)
//!   and Microsoft ADPCM (tag 2), 4 bits a sample in blocks
//!   (`adpcm.rs`), and GSM 06.10 full-rate speech (tag 0x31, WAV49:
//!   `gsm.rs`). Their samples come in blocks, each `block` bytes making
//!   `per_block` frames; the file's `fact` chunk says how many frames
//!   there really are, the last block being padded.
//!
//! Why convert here and not in the mixer: the mixer's streams take
//! 16, 24 or 32-bit PCM (K242), which is what every driver and the
//! protocol carry; the other encodings are a file's business. Float
//! goes to 32 bits, not 24, so a float file loses nothing the mixer
//! keeps. The bytes are not trusted: a header this cannot read is an
//! `Err`, never a panic.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod adpcm;
pub mod gsm;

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
    /// IMA ADPCM, 4 bits, in blocks.
    ImaAdpcm,
    /// Microsoft ADPCM, 4 bits, in blocks.
    MsAdpcm,
    /// GSM 06.10 (WAV49), mono, 320 frames in each 65-byte block.
    Gsm,
}

/// Microsoft ADPCM's predictor coefficients, as the "fmt " chunk lists
/// them (`adpcm::MS_COEFFICIENTS` in every file seen).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Coefficients {
    pub count: u8,
    pub pairs: [[i16; 2]; adpcm::MS_COEFFICIENTS_MAX],
}

impl Coefficients {
    pub const NONE: Coefficients = Coefficients { count: 0, pairs: [[0; 2]; adpcm::MS_COEFFICIENTS_MAX] };

    pub fn standard() -> Coefficients {
        let mut c = Coefficients::NONE;
        c.pairs[..7].copy_from_slice(&adpcm::MS_COEFFICIENTS);
        c.count = 7;
        c
    }

    pub fn list(&self) -> &[[i16; 2]] {
        &self.pairs[..usize::from(self.count)]
    }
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
    /// For the encodings in blocks (ADPCM, GSM): a block's bytes and the
    /// frames it makes. 0 for the others, whose unit is one frame.
    pub block: u16,
    pub per_block: u16,
    /// The `fact` chunk's count of frames, for the encodings in blocks
    /// (it is how a padded last block is cut); None without one.
    pub fact: Option<u32>,
    /// MS ADPCM's coefficients (NONE for the others).
    pub coefficients: Coefficients,
}

impl Format {
    /// Whether the samples come in blocks (ADPCM, GSM).
    pub fn in_blocks(&self) -> bool {
        matches!(self.encoding, Encoding::ImaAdpcm | Encoding::MsAdpcm | Encoding::Gsm)
    }

    /// The bytes converted at a time: one frame (one sample of each
    /// channel), or one block for the encodings in blocks.
    pub fn frame(&self) -> usize {
        if self.in_blocks() {
            return usize::from(self.block);
        }
        usize::from(self.bits / 8) * usize::from(self.channels)
    }

    /// Bits per sample of what is sent to the mixer.
    pub fn sent_bits(&self) -> u8 {
        match self.encoding {
            Encoding::Pcm => self.bits,
            Encoding::Unsigned8 | Encoding::ALaw | Encoding::MuLaw => 16,
            Encoding::Float => 32,
            Encoding::ImaAdpcm | Encoding::MsAdpcm | Encoding::Gsm => 16,
        }
    }

    /// The frames in the data chunk: for the encodings in blocks, as
    /// many as its blocks make (a cut-off last one counted whole), or
    /// the `fact` chunk's count if that is fewer.
    pub fn frames(&self) -> u64 {
        if self.in_blocks() {
            let blocks = self.length.div_ceil(u64::from(self.block.max(1)));
            let most = blocks * u64::from(self.per_block);
            return self.fact.map_or(most, |fact| most.min(u64::from(fact)));
        }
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
            Encoding::ImaAdpcm => "IMA ADPCM".into(),
            Encoding::MsAdpcm => "MS ADPCM".into(),
            Encoding::Gsm => "GSM 6.10".into(),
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
    let mut format: Option<(Encoding, u32, u8, u8)> = None;
    let (mut block, mut per_block, mut coefficients) = (0u16, 0u16, Coefficients::NONE);
    let mut fact = None;
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let (id, size) = (&bytes[at..at + 4], long(at + 4) as usize);
        let body = at + 8;
        if id == b"data" {
            let (encoding, rate, channels, bits) = format.ok_or("no \"fmt \" chunk before the samples")?;
            let in_blocks = matches!(encoding, Encoding::ImaAdpcm | Encoding::MsAdpcm | Encoding::Gsm);
            let fact = if in_blocks { fact } else { None };
            return Ok(Some((Format { encoding, rate, channels, bits, length: size as u64, block, per_block, fact, coefficients }, body)));
        }
        if body.saturating_add(size) > bytes.len() {
            return Ok(None); // the chunk is not all here yet
        }
        if id == b"fact" && size >= 4 {
            // How many frames the file holds: what pads the last block
            // is not played. (It may come after "data", and is then
            // not read: the whole blocks are played.)
            fact = Some(long(body));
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
                (0x11, 4) => Encoding::ImaAdpcm,
                (2, 4) => Encoding::MsAdpcm,
                // GSM's bits per sample mean nothing (SoX writes 0,
                // Windows 0 or 65).
                (0x31, _) => Encoding::Gsm,
                (1, _) => return Err("only PCM of 8, 16, 24 or 32 bits can be played"),
                (3, _) => return Err("only floats of 32 or 64 bits can be played"),
                (6 | 7, _) => return Err("A-law and mu-law are 8 bits"),
                (0x11 | 2, _) => return Err("IMA and MS ADPCM are 4 bits"),
                _ => return Err("only PCM, float, A-law, mu-law, IMA and MS ADPCM and GSM 6.10 can be played"),
            };
            let channels = word(body + 2);
            if !(1..=8).contains(&channels) {
                return Err("only one to eight channels can be played");
            }
            // The blocks: their size, and the frames each makes - the
            // file's count if it gives one ("cbSize" then the count), at
            // most what the size can hold.
            let align = word(body + 12);
            let extra = if size >= 18 { usize::from(word(body + 16)).min(size - 18) } else { 0 };
            let given = (extra >= 2).then(|| word(body + 18));
            let ch = usize::from(channels);
            let most = match encoding {
                Encoding::ImaAdpcm if usize::from(align) >= 4 * ch && usize::from(align) % (4 * ch) == 0 => adpcm::ima_frames(usize::from(align), ch),
                Encoding::ImaAdpcm => return Err("an IMA ADPCM block that is not whole groups of 4 bytes a channel"),
                Encoding::MsAdpcm if usize::from(align) >= 7 * ch => adpcm::ms_frames(usize::from(align), ch),
                Encoding::MsAdpcm => return Err("an MS ADPCM block shorter than its header"),
                Encoding::Gsm if channels != 1 => return Err("GSM 6.10 is one channel"),
                Encoding::Gsm if align != 65 => return Err("a GSM 6.10 block is 65 bytes"),
                Encoding::Gsm => 320,
                _ => 0,
            };
            if most > 0 {
                let frames = match given {
                    Some(n) if usize::from(n) > most => return Err("more frames in a block than its bytes hold"),
                    Some(0) => return Err("a block of no frames"),
                    Some(n) => n,
                    None => most as u16,
                };
                block = align;
                per_block = frames;
            }
            if encoding == Encoding::MsAdpcm {
                // The coefficients: their count after the frames, then
                // the pairs. Without them, the 7 every file has.
                coefficients = Coefficients::standard();
                if extra >= 4 {
                    let count = usize::from(word(body + 20));
                    if count == 0 || count > adpcm::MS_COEFFICIENTS_MAX || extra < 4 + 4 * count {
                        return Err("MS ADPCM's coefficients do not fit their \"fmt \" chunk");
                    }
                    coefficients = Coefficients::NONE;
                    for (n, pair) in coefficients.pairs[..count].iter_mut().enumerate() {
                        let at = body + 22 + 4 * n;
                        *pair = [word(at) as i16, word(at + 2) as i16];
                    }
                    coefficients.count = count as u8;
                }
            }
            let rate = long(body + 4);
            if rate == 0 {
                return Err("a rate of 0 Hz");
            }
            format = Some((encoding, rate, channels as u8, bits as u8));
        }
        // Chunks are padded to an even length.
        at = body + size + (size & 1);
    }
    Ok(None)
}

/// A file's samples converted, in order: what `play` sends (k48-adpcm-1:
/// a converter, not a function, since GSM's filters go on from block to
/// block, and the frames the `fact` chunk allows are counted down).
pub struct Converter {
    format: Format,
    /// For the encodings in blocks: the frames still to make.
    left: u64,
    gsm: Option<alloc::boxed::Box<gsm::Decoder>>,
}

impl Converter {
    pub fn new(format: &Format) -> Converter {
        let gsm = (format.encoding == Encoding::Gsm).then(|| alloc::boxed::Box::new(gsm::Decoder::new()));
        Converter { format: *format, left: format.frames(), gsm }
    }

    /// Whole units of `format.frame()` bytes appended to `out` as
    /// `format.sent_bits()` little-endian PCM. A cut-off unit at the end
    /// of `stored` is not converted (`play` keeps it for the next piece).
    pub fn convert(&mut self, stored: &[u8], out: &mut Vec<u8>) {
        if !self.format.in_blocks() {
            convert_frames(&self.format, stored, out);
            return;
        }
        let block = usize::from(self.format.block.max(1));
        for piece in stored.chunks_exact(block) {
            self.block(piece, out);
        }
    }

    /// The data chunk's end: a cut-off last block decoded as far as it
    /// goes, for ADPCM (its header and whole groups of codes; GSM's
    /// frames are not decoded in part). For the other encodings a
    /// cut-off frame is not played, as before.
    pub fn finish(&mut self, rest: &[u8], out: &mut Vec<u8>) {
        if matches!(self.format.encoding, Encoding::ImaAdpcm | Encoding::MsAdpcm) && rest.len() < usize::from(self.format.block) {
            self.block(rest, out);
        }
    }

    fn block(&mut self, block: &[u8], out: &mut Vec<u8>) {
        let f = &self.format;
        let want = (u64::from(f.per_block).min(self.left)) as usize;
        if want == 0 {
            return;
        }
        let ch = usize::from(f.channels);
        let made = match f.encoding {
            Encoding::ImaAdpcm => adpcm::ima_block(block, ch, want, out),
            Encoding::MsAdpcm => adpcm::ms_block(block, ch, f.coefficients.list(), want, out),
            Encoding::Gsm => match (self.gsm.as_mut(), block.len()) {
                (Some(decoder), 65) => {
                    let samples = decoder.block(block);
                    for sample in &samples[..want.min(320)] {
                        out.extend_from_slice(&sample.to_le_bytes());
                    }
                    want.min(320)
                }
                _ => 0,
            },
            _ => 0,
        };
        self.left -= made as u64;
    }
}

/// The file's samples (whole frames of `format`, an encoding not in
/// blocks) appended to `out` as `format.sent_bits()` little-endian PCM.
fn convert_frames(format: &Format, stored: &[u8], out: &mut Vec<u8>) {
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
        // In blocks: the Converter's.
        (Encoding::ImaAdpcm | Encoding::MsAdpcm | Encoding::Gsm, _) => {}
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
