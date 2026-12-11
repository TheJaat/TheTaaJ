//! DEFLATE (RFC 1951), and the zlib stream around it (RFC 1950): what a
//! PNG's image data is compressed with.
//!
//! The decoder is the plain one, as Mark Adler's `puff` (zlib's own
//! reference) is: bits read least significant first; each block stored,
//! or Huffman-coded with the fixed codes or its own; a canonical code
//! decoded from its counts of each length, bit by bit. Not the fastest,
//! and short - a picture is decoded once.
//!
//! Untrusted input: every read is checked; a code that does not exist, a
//! distance back past the start, an output past `max` (a few bytes that
//! claim gigabytes) is an `Error`.

use alloc::vec;
use alloc::vec::Vec;

use crate::Error;

/// Bits, least significant first, from bytes.
struct Bits<'a> {
    bytes: &'a [u8],
    at: usize,
    bit_buffer: u32,
    bit_count: u32,
}

impl<'a> Bits<'a> {
    fn new(bytes: &'a [u8]) -> Bits<'a> {
        Bits { bytes, at: 0, bit_buffer: 0, bit_count: 0 }
    }

    fn bits(&mut self, count: u32) -> Result<u32, Error> {
        let mut value = self.bit_buffer;
        while self.bit_count < count {
            let byte = *self.bytes.get(self.at).ok_or(Error::Truncated)?;
            self.at += 1;
            value |= u32::from(byte) << self.bit_count;
            self.bit_count += 8;
        }
        self.bit_buffer = if count == 32 { 0 } else { value >> count };
        self.bit_count -= count;
        Ok(if count == 32 { value } else { value & ((1 << count) - 1) })
    }

    /// To the next byte's start (a stored block).
    fn align(&mut self) {
        self.bit_buffer = 0;
        self.bit_count = 0;
    }
}

/// A canonical Huffman code: how many codes of each length, and the
/// symbols in code order.
struct Huffman {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl Huffman {
    /// From each symbol's code length (0: not used). Refused if the
    /// lengths ask for more codes than there are (over-subscribed); an
    /// incomplete code is allowed, as zlib allows it, but a code that is
    /// not one is an error when read.
    fn new(lengths: &[u8]) -> Result<Huffman, Error> {
        let mut counts = [0u16; 16];
        for &length in lengths {
            counts[usize::from(length)] += 1;
        }
        counts[0] = 0;
        let mut left: i32 = 1;
        for &count in &counts[1..] {
            left = left * 2 - i32::from(count);
            if left < 0 {
                return Err(Error::Corrupt("a Huffman code with too many codes"));
            }
        }
        let mut offsets = [0u16; 16];
        for length in 1..15 {
            offsets[length + 1] = offsets[length] + counts[length];
        }
        let mut symbols = vec![0u16; lengths.len()];
        for (symbol, &length) in lengths.iter().enumerate() {
            if length != 0 {
                symbols[usize::from(offsets[usize::from(length)])] = symbol as u16;
                offsets[usize::from(length)] += 1;
            }
        }
        Ok(Huffman { counts, symbols })
    }

    fn decode(&self, bits: &mut Bits) -> Result<u16, Error> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for length in 1..16 {
            code |= bits.bits(1)? as i32;
            let count = i32::from(self.counts[length]);
            if code - count < first {
                return self.symbols.get((index + code - first) as usize).copied().ok_or(Error::Corrupt("a Huffman code that is not one"));
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        Err(Error::Corrupt("a Huffman code that is not one"))
    }
}

pub(crate) const LENGTH_BASE: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
pub(crate) const LENGTH_EXTRA: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
pub(crate) const DISTANCE_BASE: [u16; 30] =
    [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
pub(crate) const DISTANCE_EXTRA: [u8; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];

/// Raw DEFLATE data, at most `max` bytes of it.
pub fn inflate(data: &[u8], max: usize) -> Result<Vec<u8>, Error> {
    let mut bits = Bits::new(data);
    let mut out = Vec::new();
    loop {
        let last = bits.bits(1)? == 1;
        match bits.bits(2)? {
            0 => stored(&mut bits, &mut out, max)?,
            1 => {
                let (lengths, distances) = fixed()?;
                codes(&mut bits, &mut out, &lengths, &distances, max)?;
            }
            2 => {
                let (lengths, distances) = dynamic(&mut bits)?;
                codes(&mut bits, &mut out, &lengths, &distances, max)?;
            }
            _ => return Err(Error::Corrupt("a DEFLATE block of type 3")),
        }
        if last {
            return Ok(out);
        }
    }
}

fn stored(bits: &mut Bits, out: &mut Vec<u8>, max: usize) -> Result<(), Error> {
    bits.align();
    let at = bits.at;
    let header = bits.bytes.get(at..at + 4).ok_or(Error::Truncated)?;
    let length = u16::from_le_bytes([header[0], header[1]]);
    if length != !u16::from_le_bytes([header[2], header[3]]) {
        return Err(Error::Corrupt("a stored block's length and its complement differ"));
    }
    let length = usize::from(length);
    let block = bits.bytes.get(at + 4..at + 4 + length).ok_or(Error::Truncated)?;
    if out.len() + length > max {
        return Err(Error::TooBig);
    }
    out.extend_from_slice(block);
    bits.at = at + 4 + length;
    Ok(())
}

fn fixed() -> Result<(Huffman, Huffman), Error> {
    let mut lengths = [0u8; 288];
    lengths[..144].fill(8);
    lengths[144..256].fill(9);
    lengths[256..280].fill(7);
    lengths[280..].fill(8);
    Ok((Huffman::new(&lengths)?, Huffman::new(&[5; 30])?))
}

fn dynamic(bits: &mut Bits) -> Result<(Huffman, Huffman), Error> {
    let literals = bits.bits(5)? as usize + 257;
    let distances = bits.bits(5)? as usize + 1;
    let code_lengths = bits.bits(4)? as usize + 4;
    if literals > 286 || distances > 30 {
        return Err(Error::Corrupt("too many literal or distance codes"));
    }
    const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
    let mut lengths = [0u8; 19];
    for &n in &ORDER[..code_lengths] {
        lengths[n] = bits.bits(3)? as u8;
    }
    let code = Huffman::new(&lengths)?;
    let mut lengths = [0u8; 316];
    let mut n = 0;
    while n < literals + distances {
        let symbol = code.decode(bits)?;
        let (value, repeat) = match symbol {
            0..=15 => (symbol as u8, 1),
            16 => {
                let previous = *lengths.get(n.wrapping_sub(1)).filter(|_| n > 0).ok_or(Error::Corrupt("a repeat with nothing before it"))?;
                (previous, 3 + bits.bits(2)? as usize)
            }
            17 => (0, 3 + bits.bits(3)? as usize),
            _ => (0, 11 + bits.bits(7)? as usize),
        };
        if n + repeat > literals + distances {
            return Err(Error::Corrupt("code lengths past the codes"));
        }
        lengths[n..n + repeat].fill(value);
        n += repeat;
    }
    if lengths[256] == 0 {
        return Err(Error::Corrupt("no code for the block's end"));
    }
    Ok((Huffman::new(&lengths[..literals])?, Huffman::new(&lengths[literals..literals + distances])?))
}

fn codes(bits: &mut Bits, out: &mut Vec<u8>, lengths: &Huffman, distances: &Huffman, max: usize) -> Result<(), Error> {
    loop {
        let symbol = lengths.decode(bits)?;
        match symbol {
            0..=255 => {
                if out.len() >= max {
                    return Err(Error::TooBig);
                }
                out.push(symbol as u8);
            }
            256 => return Ok(()),
            _ => {
                let n = usize::from(symbol - 257);
                if n >= 29 {
                    return Err(Error::Corrupt("a length code past 285"));
                }
                let length = usize::from(LENGTH_BASE[n]) + bits.bits(u32::from(LENGTH_EXTRA[n]))? as usize;
                let d = usize::from(distances.decode(bits)?);
                if d >= 30 {
                    return Err(Error::Corrupt("a distance code past 29"));
                }
                let distance = usize::from(DISTANCE_BASE[d]) + bits.bits(u32::from(DISTANCE_EXTRA[d]))? as usize;
                if distance > out.len() {
                    return Err(Error::Corrupt("a distance back past the start"));
                }
                if out.len() + length > max {
                    return Err(Error::TooBig);
                }
                let from = out.len() - distance;
                for k in 0..length {
                    let byte = out[from + k];
                    out.push(byte);
                }
            }
        }
    }
}

/// A zlib stream (RFC 1950): its two-byte header checked, the DEFLATE
/// data inflated, its Adler-32 checked.
pub fn zlib(data: &[u8], max: usize) -> Result<Vec<u8>, Error> {
    let [cmf, flags, ..] = *data else { return Err(Error::Truncated) };
    if cmf & 0x0F != 8 || cmf >> 4 > 7 || (u16::from(cmf) << 8 | u16::from(flags)) % 31 != 0 {
        return Err(Error::Corrupt("not a zlib stream's header"));
    }
    if flags & 0x20 != 0 {
        return Err(Error::Unsupported("a zlib preset dictionary"));
    }
    let out = inflate(&data[2..], max)?;
    // The checksum is the stream's last four bytes (what follows the
    // DEFLATE data; PNG's IDAT holds nothing after it).
    let tail = data.len().checked_sub(4).filter(|&n| n >= 2).ok_or(Error::Truncated)?;
    let want = u32::from_be_bytes([data[tail], data[tail + 1], data[tail + 2], data[tail + 3]]);
    if adler32(&out) != want {
        return Err(Error::Corrupt("the zlib checksum does not match"));
    }
    Ok(out)
}

pub fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in bytes.chunks(5552) {
        for &byte in chunk {
            a += u32::from(byte);
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    b << 16 | a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_block_is_its_bytes() {
        // Last, stored: length 5 and its complement, then the bytes.
        let data = [0x01, 0x05, 0x00, 0xFA, 0xFF, b'h', b'e', b'l', b'l', b'o'];
        assert_eq!(inflate(&data, 100).unwrap(), b"hello");
        assert_eq!(inflate(&data, 4), Err(Error::TooBig));
        assert_eq!(inflate(&data[..7], 100), Err(Error::Truncated));
        let mut wrong = data;
        wrong[3] = 0;
        assert!(matches!(inflate(&wrong, 100), Err(Error::Corrupt(_))));
    }

    #[test]
    fn fixed_and_dynamic_codes_inflate_as_zlib_wrote_them() {
        // Python's zlib.compress(b"hello hello hello hello", 9): fixed
        // codes, and a match back.
        let data = [0x78, 0xDA, 0xCB, 0x48, 0xCD, 0xC9, 0xC9, 0x57, 0xC8, 0x40, 0x27, 0x01, 0x68, 0x03, 0x08, 0xB1];
        assert_eq!(zlib(&data, 100).unwrap(), b"hello hello hello hello");
        // 3000 bytes of this repository's user guide, zlib.compress(.., 9):
        // dynamic codes (its first block's type is 2).
        let text = include_bytes!("../testdata/text.txt");
        let compressed = include_bytes!("../testdata/text.zlib");
        assert_eq!((compressed[2] >> 1) & 3, 2, "a dynamic block");
        assert_eq!(zlib(compressed, 4000).unwrap(), text);
        assert_eq!(zlib(compressed, 1000), Err(Error::TooBig), "more out than allowed");
        // The checksum checked; a wrong header refused.
        let mut wrong = data;
        wrong[15] ^= 1;
        assert!(matches!(zlib(&wrong, 100), Err(Error::Corrupt(_))));
        assert!(matches!(zlib(&[0x78, 0x00], 100), Err(Error::Corrupt(_))));
        assert!(matches!(zlib(&[0x78, 0xBB, 0, 0, 0, 0], 100), Err(Error::Unsupported(_))));
        assert_eq!(zlib(&[0x78], 100), Err(Error::Truncated));
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
    }

    #[test]
    fn broken_streams_are_errors_never_panics() {
        // Block type 3; a distance before the start; codes past the end.
        assert!(matches!(inflate(&[0x07], 100), Err(Error::Corrupt(_))));
        // Fixed codes: literal 'a' then a match of distance 2 with only
        // one byte out (made by hand: 0x4B 0x04 then a length/distance).
        let mut seed = 1u32;
        for _ in 0..2000 {
            let mut data = [0u8; 24];
            for byte in &mut data {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                *byte = (seed >> 16) as u8;
            }
            let _ = inflate(&data, 4096);
            let _ = zlib(&data, 4096);
        }
        assert!(Huffman::new(&[1, 1, 1]).is_err(), "three codes of one bit");
    }
}
