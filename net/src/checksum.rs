//! The Internet checksum (RFC 1071): the one sum IPv4, ICMP and UDP all
//! use.
//!
//! The bytes are taken two at a time as 16-bit numbers and added up;
//! whatever overflows 16 bits is added back in at the bottom ("end-
//! around carry"); the result is inverted. The sender puts that in the
//! header. A receiver adds up the same bytes *with* the checksum in
//! place, and must get 0xFFFF - which `finish` turns into 0.
//!
//! It is a weak check (two swapped words go unnoticed), and cheap,
//! which in 1981 was the point.

/// Adds `data` to a running sum. An odd last byte counts as the high
/// half of a word whose low half is zero - so only the last piece of
/// several may have an odd length.
///
/// The sum returned is the ones' complement sum of what went in - equal
/// to the plain sum of the 16-bit words modulo 0xFFFF, and 0 only if
/// every word was - which is all `finish` reads (net-fast-1). It is not
/// the plain sum itself: the bytes are added four at a time, as
/// little-endian 32-bit numbers into 64-bit sums (no carry is lost: a
/// sum takes 2^32 of them), and the result folded to 16 bits and its two
/// bytes swapped - the sum is the same whichever order the bytes of
/// every word are read in, swapped (RFC 1071 2(B)), and 2^16 is 1 modulo
/// 0xFFFF, so a 32-bit word counts as its two halves (RFC 1071 2(C),
/// 4.1). The words two at a time cost about a cycle each, which made
/// the sums a large part of the network service's time (net-fast-1).
pub fn add(sum: u32, data: &[u8]) -> u32 {
    let even = data.len() & !1;
    let mut sum = sum + u32::from(sum_even(&data[..even]));
    if let Some(&last) = data.get(even) {
        sum += u32::from(last) << 8;
    }
    sum
}

/// The ones' complement sum of `data` (of even length) as big-endian
/// 16-bit words, folded to 16 bits: 0 only if every word is 0.
fn sum_even(data: &[u8]) -> u16 {
    let (blocks, rest) = data.as_chunks::<32>();
    let (mut a, mut b) = (0u64, 0u64);
    for block in blocks {
        let (words, _) = block.as_chunks::<4>();
        a += u64::from(u32::from_le_bytes(words[0])) + u64::from(u32::from_le_bytes(words[1]));
        b += u64::from(u32::from_le_bytes(words[2])) + u64::from(u32::from_le_bytes(words[3]));
        a += u64::from(u32::from_le_bytes(words[4])) + u64::from(u32::from_le_bytes(words[5]));
        b += u64::from(u32::from_le_bytes(words[6])) + u64::from(u32::from_le_bytes(words[7]));
    }
    let (words, rest) = rest.as_chunks::<4>();
    for word in words {
        a += u64::from(u32::from_le_bytes(*word));
    }
    let (pairs, _) = rest.as_chunks::<2>();
    for pair in pairs {
        b += u64::from(u16::from_le_bytes(*pair));
    }
    // Each word is below 2^32 and `a` and `b` take a quarter of the
    // bytes' count of words at most, so neither overflows for any slice
    // under 16 GiB. Folded with the carries added back in, as `finish`
    // does: a sum that was not 0 never becomes 0.
    let mut s = (a & 0xFFFF_FFFF) + (a >> 32) + (b & 0xFFFF_FFFF) + (b >> 32);
    while s >> 16 != 0 {
        s = (s & 0xFFFF) + (s >> 16);
    }
    (s as u16).swap_bytes()
}

/// Folds the carries back in and inverts: the checksum to put in a
/// header - or, over data that includes its checksum, 0 if it is whole.
pub fn finish(mut sum: u32) -> u16 {
    while sum >> 16 != 0 {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}

/// The checksum of one piece of data.
pub fn of(data: &[u8]) -> u16 {
    finish(add(0, data))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_example_in_the_rfc() {
        // RFC 1071, section 3: these eight bytes sum to 0xddf2.
        let data = [0x00, 0x01, 0xf2, 0x03, 0xf4, 0xf5, 0xf6, 0xf7];
        assert_eq!(of(&data), !0xddf2);
    }

    #[test]
    fn a_real_header() {
        // An IPv4 header often used as the worked example: its checksum
        // field (bytes 10 and 11) is 0xb861.
        let mut header = [0x45, 0x00, 0x00, 0x73, 0x00, 0x00, 0x40, 0x00, 0x40, 0x11, 0xb8, 0x61, 0xc0, 0xa8, 0x00, 0x01, 0xc0, 0xa8, 0x00, 0xc7];
        assert_eq!(of(&header), 0, "whole, with its checksum in place");
        header[10] = 0;
        header[11] = 0;
        assert_eq!(of(&header), 0xb861);
        header[3] ^= 1;
        assert_ne!(of(&header), 0xb861, "one bit changed");
    }

    #[test]
    fn an_odd_byte_and_pieces() {
        assert_eq!(of(&[0x12]), !0x1200);
        assert_eq!(of(&[0x12, 0x34, 0x56]), !(0x1234 + 0x5600));
        // In pieces (the first of even length) as in one.
        let data: Vec<u8> = (0..=254u8).collect();
        assert_eq!(finish(add(add(0, &data[..100]), &data[100..])), of(&data));
        // Carries are folded, however many - also the carry that
        // folding a carry makes: 0xFFFF + 0xFFFF + 1 is 0x1FFFF, which
        // folds to 0x10000, which folds to 1.
        assert_eq!(of(&[0xFF; 4000]), 0);
        assert_eq!(of(&[0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x01]), !1);
        assert_eq!(of(&[]), 0xFFFF);
    }

    /// RFC 1071's sum as written: two bytes at a time (the code before
    /// net-fast-1), to check the fast one against.
    fn plain(sum: u32, data: &[u8]) -> u32 {
        let (words, rest) = data.as_chunks::<2>();
        let mut sum = u64::from(sum);
        for word in words {
            sum += u64::from(u16::from_be_bytes(*word));
        }
        if let [last] = rest {
            sum += u64::from(*last) << 8;
        }
        while sum >> 32 != 0 {
            sum = (sum & 0xFFFF_FFFF) + (sum >> 32);
        }
        sum as u32
    }

    /// A small generator, so that the cases are the same every run.
    fn bytes(seed: &mut u64, n: usize) -> Vec<u8> {
        (0..n)
            .map(|_| {
                *seed ^= *seed << 13;
                *seed ^= *seed >> 7;
                *seed ^= *seed << 17;
                (*seed >> 24) as u8
            })
            .collect()
    }

    #[test]
    fn the_same_sum_as_two_bytes_at_a_time() {
        let mut seed = 0x9E37_79B9_7F4A_7C15;
        let data = bytes(&mut seed, 70_000);
        // Every length to past two blocks, from every start in a
        // block (unaligned loads), and long ones: a 64 KiB segment.
        for start in 0..33 {
            for length in 0..100 {
                let piece = &data[start..start + length];
                assert_eq!(of(piece), finish(plain(0, piece)), "start {start}, length {length}");
            }
        }
        for length in [1459, 1460, 1480, 2048, 9000, 65_535, 65_536, 69_000] {
            let piece = &data[1..1 + length];
            assert_eq!(of(piece), finish(plain(0, piece)), "length {length}");
            // A running sum carried in, as the pseudo-header's is.
            assert_eq!(finish(add(0x2_1234, piece)), finish(plain(0x2_1234, piece)), "length {length}, carried");
        }
        // Words that sum past 32 bits in one 64-bit sum: all ones.
        let ones = [0xFFu8; 65_536];
        assert_eq!(of(&ones), finish(plain(0, &ones)));
        assert_eq!(of(&ones[..65_535]), finish(plain(0, &ones[..65_535])));
    }

    #[test]
    fn zero_only_from_zeroes() {
        // The one thing besides the sum's value modulo 0xFFFF that
        // `finish` can tell: all zero words (0xFFFF), or a sum that is
        // 0xFFFF's multiple (0). The fast sum must keep them apart.
        for n in [0usize, 2, 8, 32, 64, 1460] {
            assert_eq!(of(&vec![0; n]), 0xFFFF, "{n} zeroes");
        }
        let mut words = vec![0u8; 64];
        words[63] = 0xFF;
        words[62] = 0xFF;
        assert_eq!(of(&words), 0, "one word of 0xFFFF");
        words[0] = 0x00;
        words[1] = 0x01;
        words[2] = 0xFF;
        words[3] = 0xFE;
        assert_eq!(of(&words), 0, "0x0001 + 0xFFFE + 0xFFFF");
    }
}
