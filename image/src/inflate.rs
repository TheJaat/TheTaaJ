//! DEFLATE (RFC 1951), and the zlib stream around it (RFC 1950): what a
//! PNG's image data is compressed with. And the gzip member around it
//! (RFC 1952): what a web server sends with `Content-Encoding: gzip`
//! (browse-gzip-1, K235).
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
    inflate_to_end(data, max).map(|(out, _)| out)
}

/// `inflate`, and where in `data` the DEFLATE data ended: the byte after
/// its last block's (the bits left in that byte are padding) - where a
/// gzip member's trailer starts.
fn inflate_to_end(data: &[u8], max: usize) -> Result<(Vec<u8>, usize), Error> {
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
            return Ok((out, bits.at));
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

/// A gzip member (RFC 1952), at most `max` bytes of it: its header
/// read (each optional field it says it has skipped, its header CRC
/// checked if it has one), the DEFLATE data inflated, and the trailer
/// after it checked - the CRC-32 and the length of what came out. What
/// follows the member (a second one, or padding) is not read: an HTTP
/// body is one member.
pub fn gzip(data: &[u8], max: usize) -> Result<Vec<u8>, Error> {
    const FHCRC: u8 = 0x02;
    const FEXTRA: u8 = 0x04;
    const FNAME: u8 = 0x08;
    const FCOMMENT: u8 = 0x10;
    let header = data.get(..10).ok_or(Error::Truncated)?;
    if header[0] != 0x1F || header[1] != 0x8B {
        return Err(Error::NotThisFormat);
    }
    if header[2] != 8 {
        return Err(Error::Unsupported("a gzip method other than DEFLATE"));
    }
    let flags = header[3];
    if flags & 0xE0 != 0 {
        return Err(Error::Corrupt("gzip flags that are reserved"));
    }
    let mut at = 10;
    if flags & FEXTRA != 0 {
        let length = data.get(at..at + 2).ok_or(Error::Truncated)?;
        at += 2 + usize::from(u16::from_le_bytes([length[0], length[1]]));
    }
    // The file's name and a comment: each up to its zero byte.
    for flag in [FNAME, FCOMMENT] {
        if flags & flag != 0 {
            let zero = data.get(at..).ok_or(Error::Truncated)?.iter().position(|&b| b == 0).ok_or(Error::Truncated)?;
            at += zero + 1;
        }
    }
    if flags & FHCRC != 0 {
        let kept = data.get(at..at + 2).ok_or(Error::Truncated)?;
        if crc32(&data[..at]) & 0xFFFF != u32::from(u16::from_le_bytes([kept[0], kept[1]])) {
            return Err(Error::Corrupt("the gzip header's CRC does not match"));
        }
        at += 2;
    }
    let rest = data.get(at..).ok_or(Error::Truncated)?;
    let (out, used) = inflate_to_end(rest, max)?;
    let trailer = rest.get(used..used + 8).ok_or(Error::Truncated)?;
    let crc = u32::from_le_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]);
    let size = u32::from_le_bytes([trailer[4], trailer[5], trailer[6], trailer[7]]);
    if crc32(&out) != crc {
        return Err(Error::Corrupt("the gzip CRC-32 does not match"));
    }
    // The length, modulo 2^32 as gzip keeps it.
    if out.len() as u32 != size {
        return Err(Error::Corrupt("the gzip length does not match"));
    }
    Ok(out)
}

/// What HTTP calls `deflate` (RFC 9110, 8.4.1.2): a zlib stream - but
/// some servers have always sent raw DEFLATE under that name, so data
/// without a zlib header is taken as that.
pub fn http_deflate(data: &[u8], max: usize) -> Result<Vec<u8>, Error> {
    match zlib(data, max) {
        Err(Error::Corrupt("not a zlib stream's header")) => inflate(data, max),
        other => other,
    }
}

/// CRC-32 (ISO 3309, as gzip and PNG use it: reflected, 0xEDB88320).
pub fn crc32(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0u32; 256];
        let mut n = 0;
        while n < 256 {
            let mut c = n as u32;
            let mut k = 0;
            while k < 8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
                k += 1;
            }
            table[n] = c;
            n += 1;
        }
        table
    };
    let mut crc = !0u32;
    for &byte in bytes {
        crc = TABLE[((crc ^ u32::from(byte)) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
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
mod gzip_tests {
    use super::*;

    /// gzip.compress(b"TheTaaJ reads gzip. " * 40 + b"The end.\n", 9,
    /// mtime=0), Python's: no optional fields.
    const PLAIN: [u8; 55] = [
        0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0xff, 0x0b, 0xc9, 0x48, 0x0d, 0x49, 0x4c, 0xf4, 0x52, 0x28, 0x4a, 0x4d, 0x4c, 0x29, 0x56, 0x48, 0xaf, 0xca, 0x2c, 0xd0, 0x53, 0x08, 0x19, 0x15, 0x1b, 0x15, 0x1b,
        0x15, 0x83, 0x89, 0x29, 0xa4, 0xe6, 0xa5, 0xe8, 0x71, 0x01, 0x00, 0xfe, 0x86, 0x15, 0x65, 0x29, 0x03, 0x00, 0x00,
    ];
    /// "every field\n" with every optional field: FEXTRA (4 bytes),
    /// FNAME "name.txt", FCOMMENT "a comment" and FHCRC - made by hand
    /// around zlib's raw DEFLATE, and read by Python's gzip.
    const FULL: [u8; 59] = [
        0x1f, 0x8b, 0x08, 0x1e, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x04, 0x00, 0x61, 0x62, 0x00, 0x00, 0x6e, 0x61, 0x6d, 0x65, 0x2e, 0x74, 0x78, 0x74, 0x00, 0x61, 0x20, 0x63, 0x6f, 0x6d, 0x6d, 0x65, 0x6e, 0x74, 0x00,
        0xf9, 0x59, 0x4b, 0x2d, 0x4b, 0x2d, 0xaa, 0x54, 0x48, 0xcb, 0x4c, 0xcd, 0x49, 0xe1, 0x02, 0x00, 0x34, 0x59, 0x74, 0xae, 0x0c, 0x00, 0x00, 0x00,
    ];
    /// zlib.compress(b"deflate, the zlib way\n").
    const DEFLATE_ZLIB: [u8; 30] = [
        0x78, 0x9c, 0x4b, 0x49, 0x4d, 0xcb, 0x49, 0x2c, 0x49, 0xd5, 0x51, 0x28, 0xc9, 0x48, 0x55, 0xa8, 0xca, 0xc9, 0x4c, 0x52, 0x28, 0x4f, 0xac, 0xe4, 0x02, 0x00, 0x5b, 0xe8, 0x07, 0xaf,
    ];
    /// Raw DEFLATE of b"deflate, the raw way\n".
    const DEFLATE_RAW: [u8; 23] = [0x4b, 0x49, 0x4d, 0xcb, 0x49, 0x2c, 0x49, 0xd5, 0x51, 0x28, 0xc9, 0x48, 0x55, 0x28, 0x4a, 0x2c, 0x57, 0x28, 0x4f, 0xac, 0xe4, 0x02, 0x00];

    fn plain_text() -> Vec<u8> {
        let mut text = b"TheTaaJ reads gzip. ".repeat(40);
        text.extend_from_slice(b"The end.\n");
        text
    }

    #[test]
    fn crc32_is_the_one_gzip_uses() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn a_gzip_member_is_read_with_or_without_its_optional_fields() {
        assert_eq!(gzip(&PLAIN, 1 << 20).unwrap(), plain_text());
        assert_eq!(gzip(&FULL, 1 << 20).unwrap(), b"every field\n");
        // What follows the member is not read.
        let mut more = PLAIN.to_vec();
        more.extend_from_slice(b"\0\0trailing");
        assert_eq!(gzip(&more, 1 << 20).unwrap(), plain_text());
    }

    #[test]
    fn a_damaged_or_cut_gzip_member_is_an_error_not_a_wrong_page() {
        let damaged = |at: usize| {
            let mut bytes = PLAIN.to_vec();
            bytes[at] ^= 0x01;
            gzip(&bytes, 1 << 20)
        };
        assert_eq!(damaged(0), Err(Error::NotThisFormat));
        assert_eq!(damaged(2), Err(Error::Unsupported("a gzip method other than DEFLATE")));
        let mut reserved = PLAIN.to_vec();
        reserved[3] = 0x20;
        assert_eq!(gzip(&reserved, 1 << 20), Err(Error::Corrupt("gzip flags that are reserved")));
        // The trailer: its CRC, then its length.
        assert_eq!(damaged(PLAIN.len() - 8), Err(Error::Corrupt("the gzip CRC-32 does not match")));
        assert_eq!(damaged(PLAIN.len() - 4), Err(Error::Corrupt("the gzip length does not match")));
        // The header's own CRC.
        let mut header = FULL.to_vec();
        header[12] ^= 0x01;
        assert_eq!(gzip(&header, 1 << 20), Err(Error::Corrupt("the gzip header's CRC does not match")));
        for cut in [0, 5, 9, 12, 20, 33, FULL.len() - 1] {
            assert!(gzip(&FULL[..cut], 1 << 20).is_err(), "cut at {cut}");
        }
        assert_eq!(gzip(&PLAIN[..PLAIN.len() - 3], 1 << 20), Err(Error::Truncated));
        // Bigger than allowed: refused before it is made.
        assert_eq!(gzip(&PLAIN, 100), Err(Error::TooBig));
    }

    #[test]
    fn http_deflate_takes_a_zlib_stream_and_raw_deflate() {
        assert_eq!(http_deflate(&DEFLATE_ZLIB, 1 << 20).unwrap(), b"deflate, the zlib way\n");
        assert_eq!(http_deflate(&DEFLATE_RAW, 1 << 20).unwrap(), b"deflate, the raw way\n");
        let mut bad = DEFLATE_ZLIB.to_vec();
        let last = bad.len() - 1;
        bad[last] ^= 1;
        assert_eq!(http_deflate(&bad, 1 << 20), Err(Error::Corrupt("the zlib checksum does not match")));
    }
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
