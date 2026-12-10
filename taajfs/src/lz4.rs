//! LZ4's block format (J117), written here: what a compressed extent of
//! a file holds.
//!
//! A block is a run of **sequences**. Each is a token byte - the count of
//! literal bytes in its high four bits, the length of the match less 4 in
//! its low four - then the count's extra bytes (15 in the token: add each
//! byte, until one is not 255), the literals themselves, the match's
//! offset back into what is already out (two bytes, little-endian, 1 to
//! 65535) and the match length's extra bytes. The last sequence is only
//! literals: the block ends after them. As the format asks, the last 5
//! bytes are always literals and no match starts in the last 12.
//!
//! `decompress` is given what a file's extent says, which may be damaged:
//! it refuses - None - anything that is not a block of exactly the size
//! asked for, and never reads or writes past an end.

use alloc::vec::Vec;

const MIN_MATCH: usize = 4;
/// The last bytes of a block, always literals.
const LAST_LITERALS: usize = 5;
/// No match starts closer than this to the end.
const MF_LIMIT: usize = 12;
const HASH_LOG: u32 = 12;
const MAX_OFFSET: usize = 65535;

fn read_u32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn hash(sequence: u32) -> usize {
    (sequence.wrapping_mul(2_654_435_761) >> (32 - HASH_LOG)) as usize
}

/// A length's extra bytes, past the 15 its nibble holds.
fn push_length(out: &mut Vec<u8>, mut length: usize) {
    while length >= 255 {
        out.push(255);
        length -= 255;
    }
    out.push(length as u8);
}

/// One sequence: `literals`, then a match of `length` at `offset` back -
/// or none (the last sequence).
fn emit(out: &mut Vec<u8>, literals: &[u8], matched: Option<(usize, usize)>) {
    let count = literals.len();
    let extra = matched.map_or(0, |(_, length)| length - MIN_MATCH);
    out.push(((count.min(15) as u8) << 4) | extra.min(15) as u8);
    if count >= 15 {
        push_length(out, count - 15);
    }
    out.extend_from_slice(literals);
    if let Some((offset, _)) = matched {
        out.extend_from_slice(&(offset as u16).to_le_bytes());
        if extra >= 15 {
            push_length(out, extra - 15);
        }
    }
}

/// `input` as an LZ4 block: greedy, each four bytes looked up in a table
/// of where they were last seen.
pub fn compress(input: &[u8]) -> Vec<u8> {
    let n = input.len();
    let mut out = Vec::with_capacity(n + n / 255 + 16);
    let mut anchor = 0;
    if n > MF_LIMIT {
        // Where each hash's four bytes last were, plus one (0: nowhere).
        let mut table = alloc::vec![0u32; 1 << HASH_LOG];
        let limit = n - MF_LIMIT;
        let end = n - LAST_LITERALS;
        let mut i = 0;
        while i < limit {
            let sequence = read_u32(input, i);
            let slot = hash(sequence);
            let seen = table[slot] as usize;
            table[slot] = (i + 1) as u32;
            if seen != 0 && i - (seen - 1) <= MAX_OFFSET && read_u32(input, seen - 1) == sequence {
                let mut from = seen - 1;
                let mut start = i;
                let mut length = MIN_MATCH;
                while start + length < end && input[from + length] == input[start + length] {
                    length += 1;
                }
                // Backwards too, into literals not yet sent.
                while start > anchor && from > 0 && input[start - 1] == input[from - 1] {
                    start -= 1;
                    from -= 1;
                    length += 1;
                }
                emit(&mut out, &input[anchor..start], Some((start - from, length)));
                i = start + length;
                anchor = i;
                continue;
            }
            i += 1;
        }
    }
    emit(&mut out, &input[anchor..], None);
    out
}

/// A length's extra bytes, read at `at`.
fn read_length(input: &[u8], at: &mut usize) -> Option<usize> {
    let mut length = 0usize;
    loop {
        let byte = *input.get(*at)?;
        *at += 1;
        length = length.checked_add(byte as usize)?;
        if byte != 255 {
            return Some(length);
        }
    }
}

/// The `size` bytes the LZ4 block `input` holds; None if it is not one,
/// or holds another number of bytes.
pub fn decompress(input: &[u8], size: usize) -> Option<Vec<u8>> {
    // (No more room asked for than the input could make: a size that is
    // a lie costs nothing.)
    let mut out = Vec::with_capacity(size.min(input.len().saturating_mul(255)));
    let mut at = 0;
    loop {
        let token = *input.get(at)?;
        at += 1;
        let mut count = (token >> 4) as usize;
        if count == 15 {
            count += read_length(input, &mut at)?;
        }
        let literals = input.get(at..at.checked_add(count)?)?;
        if out.len() + count > size {
            return None;
        }
        out.extend_from_slice(literals);
        at += count;
        if at == input.len() {
            break;
        }
        let offset = u16::from_le_bytes([*input.get(at)?, *input.get(at + 1)?]) as usize;
        at += 2;
        if offset == 0 || offset > out.len() {
            return None;
        }
        let mut length = (token & 15) as usize;
        if length == 15 {
            length += read_length(input, &mut at)?;
        }
        length += MIN_MATCH;
        if out.len() + length > size {
            return None;
        }
        // Byte by byte: a match may overlap what it makes (an offset of
        // 1 repeats the last byte).
        let from = out.len() - offset;
        for k in 0..length {
            let byte = out[from + k];
            out.push(byte);
        }
    }
    (out.len() == size).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    /// A small, fixed random source: the same tests every run.
    struct Random(u64);

    impl Random {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
    }

    /// Data of every kind a file holds: random, runs, text-like repeats.
    fn sample(random: &mut Random, len: usize) -> Vec<u8> {
        let mut data = Vec::with_capacity(len);
        while data.len() < len {
            match random.below(4) {
                0 => {
                    let n = random.below(40);
                    data.extend((0..n).map(|_| random.next() as u8));
                }
                1 => {
                    let byte = random.next() as u8;
                    data.extend(core::iter::repeat_n(byte, random.below(300)));
                }
                2 if !data.is_empty() => {
                    let from = random.below(data.len());
                    let n = random.below(200).min(data.len() - from);
                    let copy = data[from..from + n].to_vec();
                    data.extend(copy);
                }
                _ => data.extend_from_slice(b"the quick brown fox "),
            }
        }
        data.truncate(len);
        data
    }

    #[test]
    fn every_kind_of_data_comes_back_as_it_went() {
        let mut random = Random(0x9e37_79b9_7f4a_7c15);
        for len in (0..80).chain([255, 256, 4095, 4096, 4097, 32768, 65536, 70000, 200_000]) {
            for _ in 0..8 {
                let data = sample(&mut random, len);
                let packed = compress(&data);
                assert_eq!(decompress(&packed, len).as_deref(), Some(&data[..]), "{len} bytes");
            }
        }
    }

    #[test]
    fn repeats_shrink_and_noise_grows_only_a_little() {
        let zeros = vec![0u8; 32768];
        assert!(compress(&zeros).len() < 200, "{}", compress(&zeros).len());
        let text: Vec<u8> = b"a line of a log file, much like the last one\n".iter().copied().cycle().take(32768).collect();
        assert!(compress(&text).len() < 500);
        let mut random = Random(7);
        let noise: Vec<u8> = (0..32768).map(|_| random.next() as u8).collect();
        let packed = compress(&noise);
        assert!(packed.len() <= noise.len() + noise.len() / 255 + 16);
        assert_eq!(decompress(&packed, noise.len()).unwrap(), noise);
    }

    #[test]
    fn the_formats_own_rules_hold() {
        // The last five bytes literals, and no match starts in the last
        // twelve: a decoder of the reference keeps to them.
        let data = vec![b'x'; 100];
        let packed = compress(&data);
        // One match then the end: x, a match at offset 1 of 90 bytes, the
        // last five as literals... in two sequences.
        assert_eq!(packed[0] >> 4, 1, "one literal first");
        assert_eq!(&packed[packed.len() - 6..], &[0x50, b'x', b'x', b'x', b'x', b'x'][..], "five literals last");
        // A block written by hand: "abc", then a match of 6 at offset 3
        // (overlapping), then "!" - "abcabcabc!".
        let hand = [0x32, b'a', b'b', b'c', 3, 0, 0x10, b'!'];
        assert_eq!(decompress(&hand, 10).unwrap(), b"abcabcabc!");
        // Lengths of 15 and more take extra bytes.
        let long = [0xF0, 3, b'0', b'1', b'2', b'3', b'4', b'5', b'6', b'7', b'8', b'9', b'a', b'b', b'c', b'd', b'e', b'f', b'g', b'h'];
        assert_eq!(decompress(&long, 18).unwrap(), b"0123456789abcdefgh");
        assert_eq!(compress(&[]), vec![0]);
        assert_eq!(decompress(&[0], 0).unwrap(), b"");
    }

    #[test]
    fn what_is_not_a_block_is_refused_never_a_panic() {
        // Each of these is wrong in one way.
        let wrong: [&[u8]; 8] = [
            &[],
            &[0x10],
            &[0x10, b'a', 0, 0],
            &[0x10, b'a', 2, 0, 0x10, b'b'],
            &[0x1F, b'a', 1, 0],
            &[0xF0, 255, 255],
            &[0x10, b'a', 1],
            &[0x32, b'a', b'b', b'c', 3, 0, 0x10, b'!'],
        ];
        for (i, block) in wrong.iter().enumerate() {
            let size = if i == 7 { 11 } else { 1 };
            assert_eq!(decompress(block, size), None, "case {i}");
        }
        // Compressed data damaged anywhere: refused, or the right number
        // of bytes - never a panic, never more.
        let mut random = Random(42);
        for round in 0..300 {
            let len = 1 + random.below(9000);
            let data = sample(&mut random, len);
            let mut packed = compress(&data);
            for _ in 0..1 + round % 4 {
                let at = random.below(packed.len());
                packed[at] ^= 1 << random.below(8);
            }
            if random.below(4) == 0 {
                let cut = random.below(packed.len());
                packed.truncate(cut);
            }
            if let Some(out) = decompress(&packed, data.len()) {
                assert_eq!(out.len(), data.len());
            }
        }
        // Blocks made to break a decoder: lengths that overflow, run past
        // the input, or claim far more than the size; an offset before
        // the start; a size of gigabytes.
        let mut overflow = vec![0xF0];
        overflow.extend(core::iter::repeat_n(255u8, 100_000));
        overflow.push(0);
        assert_eq!(decompress(&overflow, 1000), None);
        let mut long_match = vec![0x1F, b'a', 1, 0];
        long_match.extend(core::iter::repeat_n(255u8, 50));
        long_match.extend_from_slice(&[7, 0x00]);
        assert_eq!(decompress(&long_match, 64), None, "a match past the size");
        assert_eq!(decompress(&[0x10, b'a', 0xFF, 0xFF, 0x00], 100), None, "an offset before the start");
        assert_eq!(decompress(&[0x10, b'a'], usize::MAX), None, "a size no block makes");
        assert_eq!(decompress(&[0x10, b'a'], 1 << 40), None);
        // Bytes that are not compressed data at all.
        for _ in 0..2000 {
            let len = random.below(64);
            let junk: Vec<u8> = (0..len).map(|_| random.next() as u8).collect();
            let size = random.below(300);
            if let Some(out) = decompress(&junk, size) {
                assert_eq!(out.len(), size);
            }
        }
    }
}
