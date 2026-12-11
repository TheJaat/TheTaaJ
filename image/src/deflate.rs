//! DEFLATE (RFC 1951) compression, and the zlib stream around it (RFC
//! 1950): what a PNG's image data is written with (paint-1, K236).
//!
//! One block with the fixed Huffman codes, and greedy LZ77: at each byte
//! the last place its next three bytes were seen (a hash table of
//! `HASH_SIZE` places, no chains) is tried, within the 32 KiB window, and
//! a match of three or more is written as a length and a distance. Not
//! zlib's ratio, but short and quick: a painted picture is mostly runs of
//! one colour, which this makes a few bytes a row.
//!
//! The input is the program's own pixels, so nothing here is untrusted;
//! what it writes is checked by reading it back with `inflate` (tests,
//! and the `png_encode` fuzz target).

use alloc::vec::Vec;

use crate::inflate::{DISTANCE_BASE, DISTANCE_EXTRA, LENGTH_BASE, LENGTH_EXTRA};

/// The window DEFLATE allows a distance back into.
const WINDOW: usize = 32 * 1024;
const MATCH_MIN: usize = 3;
const MATCH_MAX: usize = 258;
const HASH_BITS: u32 = 15;
const HASH_SIZE: usize = 1 << HASH_BITS;

/// Bits, least significant first, into bytes.
struct BitWriter {
    out: Vec<u8>,
    bits: u64,
    count: u32,
}

impl BitWriter {
    fn put(&mut self, value: u32, count: u32) {
        self.bits |= u64::from(value) << self.count;
        self.count += count;
        while self.count >= 8 {
            self.out.push(self.bits as u8);
            self.bits >>= 8;
            self.count -= 8;
        }
    }

    /// A Huffman code: written most significant bit first (RFC 1951,
    /// 3.1.1), so reversed into the least-significant-first stream.
    fn code(&mut self, code: u32, length: u32) {
        self.put(code.reverse_bits() >> (32 - length), length);
    }

    fn finish(mut self) -> Vec<u8> {
        if self.count > 0 {
            self.out.push(self.bits as u8);
        }
        self.out
    }
}

/// A literal or length symbol (0-287) in the fixed code (RFC 1951, 3.2.6).
fn symbol(bits: &mut BitWriter, value: usize) {
    let v = value as u32;
    match value {
        0..=143 => bits.code(0x30 + v, 8),
        144..=255 => bits.code(0x190 + v - 144, 9),
        256..=279 => bits.code(v - 256, 7),
        _ => bits.code(0xC0 + v - 280, 8),
    }
}

/// The index of the last entry of `bases` not above `value`.
fn slot(bases: &[u16], value: usize) -> usize {
    bases.iter().rposition(|&base| usize::from(base) <= value).unwrap_or(0)
}

fn hash(bytes: &[u8]) -> usize {
    let key = u32::from(bytes[0]) << 16 | u32::from(bytes[1]) << 8 | u32::from(bytes[2]);
    (key.wrapping_mul(2_654_435_761) >> (32 - HASH_BITS)) as usize
}

/// Raw DEFLATE data for `data`: one final block, fixed codes.
pub fn deflate(data: &[u8]) -> Vec<u8> {
    let mut bits = BitWriter { out: Vec::with_capacity(data.len() / 4 + 16), bits: 0, count: 0 };
    bits.put(1, 1); // the last block
    bits.put(1, 2); // fixed Huffman codes
    // Where each hash was last seen, plus one (0: never).
    let mut seen = alloc::vec![0usize; HASH_SIZE];
    let mut at = 0;
    while at < data.len() {
        let mut length = 0;
        let mut distance = 0;
        if at + MATCH_MIN <= data.len() {
            let h = hash(&data[at..]);
            if let Some(before) = seen[h].checked_sub(1) {
                if at - before <= WINDOW {
                    let most = (data.len() - at).min(MATCH_MAX);
                    let same = data[before..].iter().zip(&data[at..at + most]).take_while(|(a, b)| a == b).count();
                    if same >= MATCH_MIN {
                        (length, distance) = (same, at - before);
                    }
                }
            }
            seen[h] = at + 1;
        }
        if length == 0 {
            symbol(&mut bits, usize::from(data[at]));
            at += 1;
            continue;
        }
        let l = slot(&LENGTH_BASE, length);
        symbol(&mut bits, 257 + l);
        bits.put((length - usize::from(LENGTH_BASE[l])) as u32, u32::from(LENGTH_EXTRA[l]));
        let d = slot(&DISTANCE_BASE, distance);
        bits.code(d as u32, 5);
        bits.put((distance - usize::from(DISTANCE_BASE[d])) as u32, u32::from(DISTANCE_EXTRA[d]));
        // The places inside the match are remembered too, so a run is
        // found again from its middle.
        let end = at + length;
        for p in at + 1..end {
            if p + MATCH_MIN <= data.len() {
                seen[hash(&data[p..])] = p + 1;
            }
        }
        at = end;
    }
    symbol(&mut bits, 256); // the block's end
    bits.finish()
}

/// A zlib stream: a header (deflate, 32 KiB window, no dictionary), the
/// DEFLATE data, and the Adler-32 of `data`.
pub fn zlib(data: &[u8]) -> Vec<u8> {
    // 0x78 0x01: CM 8, CINFO 7; FCHECK makes the pair a multiple of 31.
    let mut out = alloc::vec![0x78, 0x01];
    out.extend_from_slice(&deflate(data));
    out.extend_from_slice(&crate::inflate::adler32(data).to_be_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inflate;

    fn round_trip(data: &[u8]) {
        let packed = zlib(data);
        assert_eq!(inflate::zlib(&packed, data.len()).unwrap(), data, "{} bytes", data.len());
    }

    #[test]
    fn what_is_written_inflates_to_what_was_given() {
        round_trip(b"");
        round_trip(b"a");
        round_trip(b"abcabcabcabcabcabc");
        round_trip(&[7u8; 1000]); // one run: distance 1, lengths of 258
        let mut noise = Vec::new();
        let mut x = 0x1234_5678u32;
        for _ in 0..100_000 {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            noise.push((x >> 24) as u8 & 0x0F); // few symbols: many matches
        }
        round_trip(&noise);
        // Every length and every distance the format has.
        let mut every = Vec::new();
        for length in 3..=258usize {
            every.extend((0..length).map(|i| (i * 7 + length) as u8));
            every.extend(core::iter::repeat_n(0xEEu8, 40_000 / length));
            every.extend((0..length).map(|i| (i * 7 + length) as u8));
        }
        round_trip(&every);
    }

    #[test]
    fn runs_are_made_small() {
        let flat = alloc::vec![200u8; 1024 * 768 * 3];
        let packed = zlib(&flat);
        assert!(packed.len() < flat.len() / 100, "{} bytes", packed.len());
    }
}
