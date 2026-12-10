//! LZNT1, NTFS's compression: one chunk of up to 4 KiB at a time.
//!
//! A chunk is a run of groups: a flag byte, then eight items, each a
//! literal byte (its flag bit 0) or a two-byte back reference (bit 1):
//! copy `length` bytes from `distance` back in what has been made of
//! this chunk. How the reference's 16 bits split between distance and
//! length depends on how far into the chunk it is: the further, the more
//! bits for the distance (at least 4, at most 12).

use crate::Error;

/// Decompresses one chunk's `input` (its header already taken off) into
/// `out` (its room, at most 4 KiB): how many bytes it made. Every
/// reference is checked to point inside what was made, and nothing is
/// written past `out`.
pub fn decompress_chunk(input: &[u8], out: &mut [u8]) -> Result<usize, Error> {
    let mut at = 0;
    let mut made = 0;
    while at < input.len() && made < out.len() {
        let flags = input[at];
        at += 1;
        for bit in 0..8 {
            if at >= input.len() || made >= out.len() {
                break;
            }
            if flags & (1 << bit) == 0 {
                out[made] = input[at];
                made += 1;
                at += 1;
                continue;
            }
            if at + 2 > input.len() {
                return Err(Error::Corrupt("a compressed chunk ends in the middle of a reference"));
            }
            let token = u16::from_le_bytes([input[at], input[at + 1]]);
            at += 2;
            // The distance's bits: 4, and one more each time what has
            // been made passes a power of two from 16.
            let mut distance_bits = 4u32;
            let mut reach = 16usize;
            while made > reach {
                distance_bits += 1;
                reach <<= 1;
            }
            let length_bits = 16 - distance_bits;
            let distance = usize::from(token >> length_bits) + 1;
            let length = usize::from(token & ((1 << length_bits) - 1)) + 3;
            if distance > made {
                return Err(Error::Corrupt("a compressed chunk refers to before its start"));
            }
            if made + length > out.len() {
                return Err(Error::Corrupt("a compressed chunk makes more than its room"));
            }
            // Byte by byte: a reference may overlap what it makes.
            for _ in 0..length {
                out[made] = out[made - distance];
                made += 1;
            }
        }
    }
    Ok(made)
}
