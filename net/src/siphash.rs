//! SipHash-2-4 (Aumasson and Bernstein, 2012): a keyed hash of short
//! messages, made for hash tables a stranger fills - which shard a
//! connection is on (K203, `stack::shard_of`), for every segment.
//!
//! BLAKE2s did that job first. It is the stronger hash, but it was made
//! for long messages, and the shard's hash is of 8 to 20 bytes, two or
//! three times a segment: net is built small ("s"), and there BLAKE2s
//! took about as long as the rest of a segment's work through loopback
//! (big-net-pool-1: one shard thread of four carried 1050 MB/s with it
//! and 2262 with a plain hash in its place). SipHash keeps what the
//! shard's hash needs - nobody without the key can choose ports that
//! land on one shard - at a few rounds of additions and rotations.

/// One SipRound on the state.
#[inline(always)]
fn round(v: &mut [u64; 4]) {
    v[0] = v[0].wrapping_add(v[1]);
    v[1] = v[1].rotate_left(13);
    v[1] ^= v[0];
    v[0] = v[0].rotate_left(32);
    v[2] = v[2].wrapping_add(v[3]);
    v[3] = v[3].rotate_left(16);
    v[3] ^= v[2];
    v[0] = v[0].wrapping_add(v[3]);
    v[3] = v[3].rotate_left(21);
    v[3] ^= v[0];
    v[2] = v[2].wrapping_add(v[1]);
    v[1] = v[1].rotate_left(17);
    v[1] ^= v[2];
    v[2] = v[2].rotate_left(32);
}

/// SipHash-2-4 of `message` under `key` (its two halves, each read as
/// little-endian, as the paper's 16 key bytes are): 64 bits.
pub fn siphash24(key: &[u64; 2], message: &[u8]) -> u64 {
    let mut v = [key[0] ^ 0x736f_6d65_7073_6575, key[1] ^ 0x646f_7261_6e64_6f6d, key[0] ^ 0x6c79_6765_6e65_7261, key[1] ^ 0x7465_6462_7974_6573];
    let (words, rest) = message.as_chunks::<8>();
    for word in words {
        let m = u64::from_le_bytes(*word);
        v[3] ^= m;
        round(&mut v);
        round(&mut v);
        v[0] ^= m;
    }
    // The last word: what is left of the message, and its length's low
    // byte at the top.
    let mut bytes = [0u8; 8];
    bytes[..rest.len()].copy_from_slice(rest);
    let m = u64::from_le_bytes(bytes) | ((message.len() as u64 & 0xff) << 56);
    v[3] ^= m;
    round(&mut v);
    round(&mut v);
    v[0] ^= m;
    v[2] ^= 0xff;
    for _ in 0..4 {
        round(&mut v);
    }
    v[0] ^ v[1] ^ v[2] ^ v[3]
}

/// A key from 16 bytes, as the paper reads them.
pub fn key(bytes: &[u8; 16]) -> [u64; 2] {
    let mut low = [0u8; 8];
    let mut high = [0u8; 8];
    low.copy_from_slice(&bytes[..8]);
    high.copy_from_slice(&bytes[8..]);
    [u64::from_le_bytes(low), u64::from_le_bytes(high)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The paper's key: the bytes 0 to 15.
    fn paper_key() -> [u64; 2] {
        let mut bytes = [0u8; 16];
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = i as u8;
        }
        key(&bytes)
    }

    #[test]
    fn the_papers_example_and_its_reference_vectors() {
        let key = paper_key();
        let message: alloc::vec::Vec<u8> = (0..64u8).collect();
        // The paper's Appendix A: 15 bytes, 0 to 14.
        assert_eq!(siphash24(&key, &message[..15]), 0xa129_ca61_49be_45e5);
        // The reference implementation's vectors.c (vectors_sip64), read
        // as little-endian: no bytes, one, seven, eight (a whole word and
        // an empty last one), and 63.
        assert_eq!(siphash24(&key, &message[..0]), 0x726f_db47_dd0e_0e31);
        assert_eq!(siphash24(&key, &message[..1]), 0x74f8_39c5_93dc_67fd);
        assert_eq!(siphash24(&key, &message[..7]), 0xab02_00f5_8b01_d137);
        assert_eq!(siphash24(&key, &message[..8]), 0x93f5_f579_9a93_2462);
        assert_eq!(siphash24(&key, &message[..63]), 0x958a_324c_eb06_4572);
    }

    /// The standard library's SipHasher is SipHash-2-4 too (deprecated
    /// for its own hash tables, kept): every length up to 64, two keys.
    #[test]
    #[allow(deprecated)]
    fn as_the_standard_librarys_siphasher_says() {
        use std::hash::Hasher;
        let message: alloc::vec::Vec<u8> = (0..64u8).map(|b| b.wrapping_mul(37)).collect();
        for key in [paper_key(), [0x0123_4567_89ab_cdef, 0xfedc_ba98_7654_3210]] {
            for length in 0..=message.len() {
                let mut theirs = std::hash::SipHasher::new_with_keys(key[0], key[1]);
                theirs.write(&message[..length]);
                assert_eq!(siphash24(&key, &message[..length]), theirs.finish(), "length {length}");
            }
        }
    }

    #[test]
    fn every_byte_and_the_key_matter() {
        let key = paper_key();
        let message = [9u8; 20];
        let hash = siphash24(&key, &message);
        for at in 0..message.len() {
            let mut changed = message;
            changed[at] ^= 1;
            assert_ne!(siphash24(&key, &changed), hash, "byte {at}");
        }
        assert_ne!(siphash24(&[key[0] ^ 1, key[1]], &message), hash);
        assert_ne!(siphash24(&[key[0], key[1] ^ (1 << 63)], &message), hash);
        // The length counts: a zero more is another message.
        assert_ne!(siphash24(&key, &[9u8; 21]), siphash24(&key, &[9u8; 20]));
    }
}
