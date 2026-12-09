//! FLAC (K238): the Free Lossless Audio Codec's files decoded to
//! samples, for `play`. The format is open: RFC 9639 (2024), which
//! this follows section by section - no code from libFLAC or another
//! decoder.
//!
//! A FLAC file is "fLaC", metadata blocks (the first, STREAMINFO,
//! says the rate, channels and sample size), then frames. Each frame
//! holds one block of samples per channel, each channel a subframe:
//! CONSTANT (one value), VERBATIM (as they are), FIXED (a polynomial
//! predictor of order 0 to 4) or LPC (a linear predictor of order 1 to
//! 32, its coefficients in the subframe), with the prediction's error -
//! the residual - Rice-coded. Stereo may be stored as left/side,
//! side/right or mid/side, and is put back here.
//!
//! The bytes are not trusted: every read is checked, a frame's header
//! by its CRC-8 and the whole frame by its CRC-16, every predicted
//! sample checked to fit its size - a file that is not what it says is
//! an `Error`, never a panic or an overflow, which `fuzz/`'s target
//! looks for. Nothing is allocated from a size the file gives but a
//! block (at most 65535 samples a channel, 8 channels).
//!
//! Streaming: `header` reads the start of a file and `frame` one frame
//! at a time, each saying when it needs more bytes - so `play` decodes
//! as the file service sends the file, holding no more than a frame.
//! `decode` does a whole file at once (the tests', the fuzzer's).
//!
//! Not checked: the MD5 of the samples in STREAMINFO (each frame's
//! CRC-16 already catches a damaged file); not read: the other
//! metadata blocks (tags, pictures, seek tables - skipped).

#![cfg_attr(not(test), no_std)]

extern crate alloc;

use alloc::vec::Vec;

/// Why a file could not be decoded.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// Not a FLAC file: no "fLaC" at its start.
    NotFlac,
    /// It ends before what it says is in it.
    Truncated,
    /// Something in it contradicts the format (or its CRC).
    Corrupt(&'static str),
}

impl Error {
    pub fn describe(self) -> &'static str {
        match self {
            Error::NotFlac => "not a FLAC file",
            Error::Truncated => "it ends early",
            Error::Corrupt(why) => why,
        }
    }
}

/// What STREAMINFO says about the stream.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct StreamInfo {
    pub min_block: u16,
    pub max_block: u16,
    /// The largest frame in bytes, if the encoder knew it (else 0).
    pub max_frame: u32,
    pub rate: u32,
    pub channels: u8,
    /// Bits a sample: 4 to 32.
    pub bits: u8,
    /// Samples a channel in the whole file, if the encoder knew it
    /// (else 0).
    pub total: u64,
}

/// Bits, most significant first, off a slice.
struct Bits<'a> {
    bytes: &'a [u8],
    at: usize, // in bits
}

impl<'a> Bits<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Bits { bytes, at: 0 }
    }

    /// `n` bits (0 to 57) as an unsigned number.
    fn read(&mut self, n: u32) -> Result<u64, Error> {
        debug_assert!(n <= 57);
        if n == 0 {
            return Ok(0);
        }
        let end = self.at + n as usize;
        if end > 8 * self.bytes.len() {
            return Err(Error::Truncated);
        }
        // The bytes the bits are in, at most 8, into one word.
        let first = self.at / 8;
        let last = (end - 1) / 8;
        let mut word = 0u64;
        for &b in &self.bytes[first..=last] {
            word = (word << 8) | u64::from(b);
        }
        let spare = 8 * (last + 1) - end; // bits after ours in the last byte
        let value = (word >> spare) & ((1u64 << n) - 1);
        self.at = end;
        Ok(value)
    }

    /// `n` bits (1 to 57) as a two's-complement number.
    fn signed(&mut self, n: u32) -> Result<i64, Error> {
        if n == 0 {
            return Ok(0);
        }
        let value = self.read(n)?;
        Ok(((value << (64 - n)) as i64) >> (64 - n))
    }

    fn bit(&mut self) -> Result<bool, Error> {
        Ok(self.read(1)? == 1)
    }

    /// Zero bits before the next one (that one taken too): a unary
    /// number. At most `most`: more is corrupt.
    fn unary(&mut self, most: u64) -> Result<u64, Error> {
        let mut count = 0u64;
        loop {
            let byte_at = self.at / 8;
            let Some(&byte) = self.bytes.get(byte_at) else { return Err(Error::Truncated) };
            let offset = (self.at % 8) as u32;
            // The rest of this byte, its bits at the top.
            let rest = byte << offset;
            if rest != 0 {
                let zeros = rest.leading_zeros();
                count += u64::from(zeros);
                self.at += zeros as usize + 1;
                break;
            }
            count += u64::from(8 - offset);
            self.at += (8 - offset) as usize;
            if count > most {
                return Err(Error::Corrupt("a Rice-coded number too large"));
            }
        }
        if count > most {
            return Err(Error::Corrupt("a Rice-coded number too large"));
        }
        Ok(count)
    }

    fn align(&mut self) {
        self.at = self.at.div_ceil(8) * 8;
    }

    fn byte_offset(&self) -> usize {
        self.at / 8
    }
}

/// CRC-8, polynomial x^8 + x^2 + x + 1 (0x07), of a frame's header.
fn crc8(bytes: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &b in bytes {
        crc ^= b;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 { (crc << 1) ^ 0x07 } else { crc << 1 };
        }
    }
    crc
}

/// CRC-16, polynomial x^16 + x^15 + x^2 + 1 (0x8005), of a whole frame:
/// by a table, made when compiled - it is run over every byte played.
const CRC16_TABLE: [u16; 256] = {
    let mut table = [0u16; 256];
    let mut n = 0;
    while n < 256 {
        let mut crc = (n as u16) << 8;
        let mut k = 0;
        while k < 8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x8005 } else { crc << 1 };
            k += 1;
        }
        table[n] = crc;
        n += 1;
    }
    table
};

fn crc16(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0u16, |crc, &b| (crc << 8) ^ CRC16_TABLE[usize::from((crc >> 8) as u8 ^ b)])
}

/// The start of a file: its STREAMINFO, and where its first frame
/// begins - or None if `bytes` does not yet hold all its metadata. An
/// ID3v2 tag before "fLaC" (some programs write one) is stepped over.
pub fn header(bytes: &[u8]) -> Result<Option<(StreamInfo, usize)>, Error> {
    let mut at = 0usize;
    if bytes.len() >= 3 && &bytes[..3] == b"ID3" {
        if bytes.len() < 10 {
            return Ok(None);
        }
        // Its size: four 7-bit bytes; ten more for a footer.
        let size = bytes[6..10].iter().fold(0usize, |n, &b| (n << 7) | usize::from(b & 0x7f));
        at = 10 + size + if bytes[5] & 0x10 != 0 { 10 } else { 0 };
    }
    if bytes.len() < at + 4 {
        // Not yet known - unless what is here already is not "fLaC".
        let have = &bytes[at.min(bytes.len())..];
        return if b"fLaC".starts_with(have) { Ok(None) } else { Err(Error::NotFlac) };
    }
    if &bytes[at..at + 4] != b"fLaC" {
        return Err(Error::NotFlac);
    }
    at += 4;
    let mut info = None;
    loop {
        let Some(head) = bytes.get(at..at + 4) else { return Ok(None) };
        let (last, kind) = (head[0] & 0x80 != 0, head[0] & 0x7f);
        let length = (usize::from(head[1]) << 16) | (usize::from(head[2]) << 8) | usize::from(head[3]);
        let body = at + 4;
        let Some(block) = bytes.get(body..body + length) else { return Ok(None) };
        match (kind, info.is_some()) {
            (0, false) => info = Some(stream_info(block)?),
            (0, true) => return Err(Error::Corrupt("two STREAMINFO blocks")),
            (127, _) => return Err(Error::Corrupt("a metadata block of type 127")),
            (_, false) => return Err(Error::Corrupt("the first metadata block is not STREAMINFO")),
            _ => {} // tags, pictures, seek tables, padding: not needed to play
        }
        at = body + length;
        if last {
            return Ok(info.map(|info| (info, at)));
        }
    }
}

fn stream_info(block: &[u8]) -> Result<StreamInfo, Error> {
    if block.len() != 34 {
        return Err(Error::Corrupt("STREAMINFO is not 34 bytes"));
    }
    let mut b = Bits::new(block);
    let min_block = b.read(16)? as u16;
    let max_block = b.read(16)? as u16;
    let _min_frame = b.read(24)?;
    let max_frame = b.read(24)? as u32;
    let rate = b.read(20)? as u32;
    let channels = b.read(3)? as u8 + 1;
    let bits = b.read(5)? as u8 + 1;
    let total = b.read(36)?;
    if bits < 4 {
        return Err(Error::Corrupt("fewer than 4 bits a sample"));
    }
    if min_block < 16 || max_block < min_block {
        return Err(Error::Corrupt("STREAMINFO's block sizes"));
    }
    if rate == 0 {
        return Err(Error::Corrupt("a sample rate of 0"));
    }
    Ok(StreamInfo { min_block, max_block, max_frame, rate, channels, bits, total })
}

/// How a frame's channels are stored.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stereo {
    Independent,
    LeftSide,
    SideRight,
    MidSide,
}

/// One frame, from the start of `bytes`: its samples appended to `out`,
/// interleaved (each `info.channels` long, at `info.bits`, in an i32).
/// Returns how many bytes it took and how many samples a channel it
/// held - or None if `bytes` does not yet hold all of it.
pub fn frame(bytes: &[u8], info: &StreamInfo, out: &mut Vec<i32>) -> Result<Option<(usize, usize)>, Error> {
    match decode_frame(bytes, info, out) {
        Err(Error::Truncated) => Ok(None),
        other => other.map(Some),
    }
}

fn decode_frame(bytes: &[u8], info: &StreamInfo, out: &mut Vec<i32>) -> Result<(usize, usize), Error> {
    let mut b = Bits::new(bytes);
    // The sync code, 0b11111111111110, a reserved 0, and whether block
    // sizes vary (which only changes what the coded number counts).
    if b.read(15)? != 0b111111111111100 {
        return Err(Error::Corrupt("no frame where one should begin"));
    }
    let _variable = b.bit()?;
    let size_code = b.read(4)? as u8;
    let rate_code = b.read(4)? as u8;
    let channel_code = b.read(4)? as u8;
    let bits_code = b.read(3)? as u8;
    if b.bit()? {
        return Err(Error::Corrupt("a frame header's reserved bit set"));
    }
    // The frame's (or first sample's) number, coded as UTF-8 is, up to
    // 7 bytes: not needed, but checked.
    let first = b.read(8)? as u8;
    let extra = match first.leading_ones() {
        0 => 0,
        n @ 2..=7 => n - 1,
        _ => return Err(Error::Corrupt("a frame's coded number")),
    };
    for _ in 0..extra {
        if b.read(2)? != 0b10 {
            return Err(Error::Corrupt("a frame's coded number"));
        }
        b.read(6)?;
    }
    let block = match size_code {
        0 => return Err(Error::Corrupt("a reserved block size")),
        1 => 192,
        2..=5 => 576 << (size_code - 2),
        6 => b.read(8)? as usize + 1,
        7 => b.read(16)? as usize + 1,
        _ => 256 << (size_code - 8),
    };
    if block > 65535 {
        return Err(Error::Corrupt("a block of more than 65535 samples"));
    }
    let _rate = match rate_code {
        0 => info.rate,
        1 => 88_200,
        2 => 176_400,
        3 => 192_000,
        4 => 8_000,
        5 => 16_000,
        6 => 22_050,
        7 => 24_000,
        8 => 32_000,
        9 => 44_100,
        10 => 48_000,
        11 => 96_000,
        12 => b.read(8)? as u32 * 1000,
        13 => b.read(16)? as u32,
        14 => b.read(16)? as u32 * 10,
        _ => return Err(Error::Corrupt("a frame's sample rate")),
    };
    let bits: u32 = match bits_code {
        0 => u32::from(info.bits),
        1 => 8,
        2 => 12,
        4 => 16,
        5 => 20,
        6 => 24,
        7 => 32,
        _ => return Err(Error::Corrupt("a reserved sample size")),
    };
    // A frame's own rate and size may differ from STREAMINFO's; this
    // plays the stream as STREAMINFO says, so they must not.
    if bits != u32::from(info.bits) {
        return Err(Error::Corrupt("a frame's sample size is not the stream's"));
    }
    let (channels, stereo) = match channel_code {
        0..=7 => (channel_code + 1, Stereo::Independent),
        8 => (2, Stereo::LeftSide),
        9 => (2, Stereo::SideRight),
        10 => (2, Stereo::MidSide),
        _ => return Err(Error::Corrupt("a reserved channel assignment")),
    };
    if channels != info.channels {
        return Err(Error::Corrupt("a frame's channels are not the stream's"));
    }
    let header_end = b.byte_offset();
    let crc = b.read(8)? as u8;
    if crc8(&bytes[..header_end]) != crc {
        return Err(Error::Corrupt("a frame header's CRC-8 does not match"));
    }
    // The subframes, one a channel; the side channel has a bit more.
    let mut samples: Vec<Vec<i64>> = Vec::with_capacity(usize::from(channels));
    for channel in 0..channels {
        let side = matches!((stereo, channel), (Stereo::LeftSide, 1) | (Stereo::SideRight, 0) | (Stereo::MidSide, 1));
        samples.push(subframe(&mut b, block, bits + u32::from(side))?);
    }
    b.align();
    let end = b.byte_offset();
    let crc = b.read(16)? as u16;
    if crc16(&bytes[..end]) != crc {
        return Err(Error::Corrupt("a frame's CRC-16 does not match"));
    }
    // The channels put back (RFC 9639 4.2): each fits `bits` after it,
    // for a valid file; checked all the same.
    if stereo != Stereo::Independent {
        let (a, rest) = samples.split_at_mut(1);
        let (a, c) = (&mut a[0], &mut rest[0]);
        for (x, y) in a.iter_mut().zip(c.iter_mut()) {
            (*x, *y) = match stereo {
                Stereo::LeftSide => (*x, *x - *y),
                Stereo::SideRight => (*x + *y, *y),
                _ => {
                    let mid = (*x << 1) | (*y & 1);
                    ((mid + *y) >> 1, (mid - *y) >> 1)
                }
            };
        }
    }
    let (low, high) = (-(1i64 << (bits - 1)), (1i64 << (bits - 1)) - 1);
    out.reserve(block * usize::from(channels));
    for n in 0..block {
        for channel in &samples {
            let s = channel[n];
            if !(low..=high).contains(&s) {
                return Err(Error::Corrupt("a sample larger than its size"));
            }
            out.push(s as i32);
        }
    }
    Ok((end + 2, block))
}

/// One channel's subframe: `block` samples of `bits` bits (33 at most:
/// a 32-bit stream's side channel).
fn subframe(b: &mut Bits, block: usize, bits: u32) -> Result<Vec<i64>, Error> {
    if b.bit()? {
        return Err(Error::Corrupt("a subframe's first bit set"));
    }
    let kind = b.read(6)? as u8;
    // Wasted bits: zeros at the bottom of every sample, not stored.
    let wasted = if b.bit()? { b.unary(u64::from(bits))? as u32 + 1 } else { 0 };
    if wasted >= bits {
        return Err(Error::Corrupt("a subframe wasting all its bits"));
    }
    let bits = bits - wasted;
    let mut samples = Vec::with_capacity(block);
    match kind {
        0 => {
            let value = b.signed(bits)?;
            samples.resize(block, value);
        }
        1 => {
            for _ in 0..block {
                samples.push(b.signed(bits)?);
            }
        }
        8..=12 => {
            let order = usize::from(kind - 8);
            warm_up(b, &mut samples, order, block, bits)?;
            let residual = residual(b, block, order)?;
            let (low, high) = (-(1i64 << (bits - 1)), (1i64 << (bits - 1)) - 1);
            for r in residual {
                let n = samples.len();
                let s = |k: usize| samples[n - k];
                let predicted = match order {
                    0 => 0,
                    1 => s(1),
                    2 => 2 * s(1) - s(2),
                    3 => 3 * s(1) - 3 * s(2) + s(3),
                    _ => 4 * s(1) - 6 * s(2) + 4 * s(3) - s(4),
                };
                let value = predicted + r;
                if !(low..=high).contains(&value) {
                    return Err(Error::Corrupt("a predicted sample larger than its size"));
                }
                samples.push(value);
            }
        }
        32..=63 => {
            let order = usize::from(kind - 31);
            warm_up(b, &mut samples, order, block, bits)?;
            let precision = b.read(4)? as u32 + 1;
            if precision == 16 {
                return Err(Error::Corrupt("an LPC precision of 16 (reserved)"));
            }
            let shift = b.signed(5)?;
            if shift < 0 {
                return Err(Error::Corrupt("a negative LPC shift"));
            }
            let mut coefficients = [0i64; 32];
            for c in coefficients.iter_mut().take(order) {
                *c = b.signed(precision)?;
            }
            let residual = residual(b, block, order)?;
            let (low, high) = (-(1i64 << (bits - 1)), (1i64 << (bits - 1)) - 1);
            for r in residual {
                let n = samples.len();
                // 32 terms of a 15-bit coefficient and a 33-bit sample:
                // under 2^53, no overflow.
                let sum: i64 = coefficients[..order].iter().enumerate().map(|(k, &c)| c * samples[n - 1 - k]).sum();
                let value = (sum >> shift) + r;
                if !(low..=high).contains(&value) {
                    return Err(Error::Corrupt("a predicted sample larger than its size"));
                }
                samples.push(value);
            }
        }
        _ => return Err(Error::Corrupt("a reserved subframe type")),
    }
    if wasted > 0 {
        for s in samples.iter_mut() {
            *s <<= wasted;
        }
    }
    Ok(samples)
}

/// A predictor's first `order` samples, as they are.
fn warm_up(b: &mut Bits, samples: &mut Vec<i64>, order: usize, block: usize, bits: u32) -> Result<(), Error> {
    if order > block {
        return Err(Error::Corrupt("a predictor of higher order than its block"));
    }
    for _ in 0..order {
        samples.push(b.signed(bits)?);
    }
    Ok(())
}

/// The residual: `block - order` numbers, in 2^p partitions each with
/// its Rice parameter (or, escaped, as plain numbers of a given size).
fn residual(b: &mut Bits, block: usize, order: usize) -> Result<Vec<i64>, Error> {
    let parameter_bits = match b.read(2)? {
        0 => 4,
        1 => 5,
        _ => return Err(Error::Corrupt("a reserved residual coding")),
    };
    let escape = (1u64 << parameter_bits) - 1;
    let partition_order = b.read(4)? as u32;
    let partitions = 1usize << partition_order;
    if block % partitions != 0 || block / partitions < order {
        return Err(Error::Corrupt("residual partitions that do not fit the block"));
    }
    let mut residual = Vec::with_capacity(block - order);
    for p in 0..partitions {
        let count = block / partitions - if p == 0 { order } else { 0 };
        let parameter = b.read(parameter_bits)?;
        if parameter == escape {
            let size = b.read(5)? as u32;
            for _ in 0..count {
                residual.push(b.signed(size)?);
            }
        } else {
            let k = parameter as u32;
            for _ in 0..count {
                // A residual fits 32 bits (RFC 9639 9.2.7.3); with its
                // sign folded in, 33 - the quotient is bounded so.
                let q = b.unary((1u64 << 33) >> k)?;
                let folded = (q << k) | b.read(k)?;
                residual.push(((folded >> 1) as i64) ^ -((folded & 1) as i64));
            }
        }
    }
    Ok(residual)
}

/// A whole file: its STREAMINFO and every sample, interleaved. At most
/// `most` samples (all channels counted): more is refused - the file
/// says how long it is, and may lie.
pub fn decode(bytes: &[u8], most: usize) -> Result<(StreamInfo, Vec<i32>), Error> {
    let (info, mut at) = header(bytes)?.ok_or(Error::Truncated)?;
    let mut out = Vec::new();
    while at < bytes.len() {
        let (used, _) = decode_frame(&bytes[at..], &info, &mut out)?;
        if out.len() > most {
            return Err(Error::Corrupt("more samples than allowed"));
        }
        at += used;
    }
    Ok((info, out))
}

/// A sample of `bits` bits as 16 bits: the top 16 of a larger one
/// (truncated: dither would be better heard, but is not lossless
/// either), a smaller one moved up.
pub fn to_i16(sample: i32, bits: u8) -> i16 {
    if bits >= 16 {
        (sample >> (bits - 16)) as i16
    } else {
        (sample << (16 - bits)) as i16
    }
}

#[cfg(test)]
mod tests;
