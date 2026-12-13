//! SHA-3 and SHAKE (FIPS 202), for ML-KEM (mlkem-1): Keccak-f[1600] in a
//! sponge. SHA3-256 and SHA3-512 are hashes; SHAKE128 and SHAKE256 give
//! as many bytes as asked (extendable output).
//!
//! Constant time by its shape: the permutation is XORs, ANDs, NOTs and
//! fixed rotations of 64-bit words, with no table indexed by the data.
//! The state is wiped when the sponge is dropped.

use crate::ct;

const ROUNDS: [u64; 24] = [
    0x0000_0000_0000_0001,
    0x0000_0000_0000_8082,
    0x8000_0000_0000_808A,
    0x8000_0000_8000_8000,
    0x0000_0000_0000_808B,
    0x0000_0000_8000_0001,
    0x8000_0000_8000_8081,
    0x8000_0000_0000_8009,
    0x0000_0000_0000_008A,
    0x0000_0000_0000_0088,
    0x0000_0000_8000_8009,
    0x0000_0000_8000_000A,
    0x0000_0000_8000_808B,
    0x8000_0000_0000_008B,
    0x8000_0000_0000_8089,
    0x8000_0000_0000_8003,
    0x8000_0000_0000_8002,
    0x8000_0000_0000_0080,
    0x0000_0000_0000_800A,
    0x8000_0000_8000_000A,
    0x8000_0000_8000_8081,
    0x8000_0000_0000_8080,
    0x0000_0000_8000_0001,
    0x8000_0000_8000_8008,
];

/// ρ's rotations and π's order, as the lanes are visited (the usual
/// single-pass form of the two steps).
const ROTATIONS: [u32; 24] = [1, 3, 6, 10, 15, 21, 28, 36, 45, 55, 2, 14, 27, 41, 56, 8, 25, 43, 62, 18, 39, 61, 20, 44];
const LANES: [usize; 24] = [10, 7, 11, 17, 18, 3, 5, 16, 8, 21, 24, 4, 15, 23, 19, 13, 12, 2, 20, 14, 22, 9, 6, 1];

/// Keccak-f[1600]: 24 rounds of θ, ρ, π, χ and ι over 25 lanes.
#[inline(never)]
pub fn keccak_f(state: &mut [u64; 25]) {
    for round in ROUNDS {
        // θ
        let mut columns = [0u64; 5];
        for x in 0..5 {
            columns[x] = state[x] ^ state[x + 5] ^ state[x + 10] ^ state[x + 15] ^ state[x + 20];
        }
        for x in 0..5 {
            let d = columns[(x + 4) % 5] ^ columns[(x + 1) % 5].rotate_left(1);
            for y in 0..5 {
                state[x + 5 * y] ^= d;
            }
        }
        // ρ and π
        let mut carried = state[1];
        for (rotation, lane) in ROTATIONS.iter().zip(LANES) {
            let next = state[lane];
            state[lane] = carried.rotate_left(*rotation);
            carried = next;
        }
        // χ
        for y in 0..5 {
            let row = [state[5 * y], state[5 * y + 1], state[5 * y + 2], state[5 * y + 3], state[5 * y + 4]];
            for x in 0..5 {
                state[5 * y + x] = row[x] ^ (!row[(x + 1) % 5] & row[(x + 2) % 5]);
            }
        }
        // ι
        state[0] ^= round;
    }
}

/// A Keccak sponge: `rate` bytes a block, `pad` the domain's first
/// padding byte (0x06 for SHA-3, 0x1F for SHAKE).
pub struct Sponge {
    state: [u64; 25],
    rate: usize,
    pad: u8,
    /// Bytes absorbed into the current block, or squeezed out of it.
    at: usize,
    squeezing: bool,
}

impl Sponge {
    const fn new(rate: usize, pad: u8) -> Sponge {
        Sponge { state: [0; 25], rate, pad, at: 0, squeezing: false }
    }

    pub const fn sha3_256() -> Sponge {
        Sponge::new(136, 0x06)
    }

    pub const fn sha3_512() -> Sponge {
        Sponge::new(72, 0x06)
    }

    pub const fn shake128() -> Sponge {
        Sponge::new(168, 0x1F)
    }

    pub const fn shake256() -> Sponge {
        Sponge::new(136, 0x1F)
    }

    fn xor_byte(&mut self, at: usize, byte: u8) {
        self.state[at / 8] ^= u64::from(byte) << (8 * (at % 8));
    }

    /// More input. Panics once output has been taken.
    pub fn update(&mut self, data: &[u8]) {
        assert!(!self.squeezing, "absorbing after squeezing");
        for &byte in data {
            self.xor_byte(self.at, byte);
            self.at += 1;
            if self.at == self.rate {
                keccak_f(&mut self.state);
                self.at = 0;
            }
        }
    }

    /// The next `out.len()` bytes of output; the input is padded first
    /// if this is the first.
    pub fn squeeze(&mut self, out: &mut [u8]) {
        if !self.squeezing {
            self.xor_byte(self.at, self.pad);
            self.xor_byte(self.rate - 1, 0x80);
            keccak_f(&mut self.state);
            self.at = 0;
            self.squeezing = true;
        }
        for byte in out.iter_mut() {
            if self.at == self.rate {
                keccak_f(&mut self.state);
                self.at = 0;
            }
            *byte = (self.state[self.at / 8] >> (8 * (self.at % 8))) as u8;
            self.at += 1;
        }
    }
}

impl Drop for Sponge {
    fn drop(&mut self) {
        ct::wipe_words(&mut self.state);
    }
}

/// SHA3-256 of the pieces, one after another.
pub fn sha3_256(pieces: &[&[u8]]) -> [u8; 32] {
    let mut sponge = Sponge::sha3_256();
    let mut out = [0u8; 32];
    for piece in pieces {
        sponge.update(piece);
    }
    sponge.squeeze(&mut out);
    out
}

/// SHA3-512 of the pieces, one after another.
pub fn sha3_512(pieces: &[&[u8]]) -> [u8; 64] {
    let mut sponge = Sponge::sha3_512();
    let mut out = [0u8; 64];
    for piece in pieces {
        sponge.update(piece);
    }
    sponge.squeeze(&mut out);
    out
}

/// SHAKE256 of the pieces, `out.len()` bytes of it.
pub fn shake256(pieces: &[&[u8]], out: &mut [u8]) {
    let mut sponge = Sponge::shake256();
    for piece in pieces {
        sponge.update(piece);
    }
    sponge.squeeze(out);
}

/// SHAKE128 of the pieces, `out.len()` bytes of it.
pub fn shake128(pieces: &[&[u8]], out: &mut [u8]) {
    let mut sponge = Sponge::shake128();
    for piece in pieces {
        sponge.update(piece);
    }
    sponge.squeeze(out);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> alloc::vec::Vec<u8> {
        (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
    }

    /// FIPS 202's examples (NIST's "SHA3-256 / SHAKE128 Msg_0" files):
    /// the empty message, and "abc".
    #[test]
    fn the_standards_examples() {
        assert_eq!(sha3_256(&[]).to_vec(), hex("a7ffc6f8bf1ed76651c14756a061d662f580ff4de43b49fa82d80a4b80f8434a"));
        assert_eq!(sha3_256(&[b"abc"]).to_vec(), hex("3a985da74fe225b2045c172d6bd390bd855f086e3e9d525b46bfe24511431532"));
        assert_eq!(
            sha3_512(&[b"abc"]).to_vec(),
            hex("b751850b1a57168a5693cd924b6b096e08f621827444f70d884f5d0240d2712e10e116e9192af3c91a7ec57647e3934057340b4cf408d5a56592f8274eec53f0")
        );
        let mut out = [0u8; 32];
        shake128(&[], &mut out);
        assert_eq!(out.to_vec(), hex("7f9c2ba4e88f827d616045507605853ed73b8093f6efbc88eb1a6eacfa66ef26"));
        shake256(&[], &mut out);
        assert_eq!(out.to_vec(), hex("46b9dd2b0ba88d13233b3feb743eeb243fcd52ea62b81b82b50c27646ed5762f"));
    }

    /// Output in pieces is the output at once; input in pieces, the input
    /// at once - across block boundaries.
    #[test]
    fn pieces() {
        let data: alloc::vec::Vec<u8> = (0..500u32).map(|i| (i * 7) as u8).collect();
        let mut whole = [0u8; 400];
        shake128(&[&data], &mut whole);
        let mut sponge = Sponge::shake128();
        sponge.update(&data[..1]);
        sponge.update(&data[1..168]);
        sponge.update(&data[168..]);
        let mut pieces = [0u8; 400];
        sponge.squeeze(&mut pieces[..5]);
        sponge.squeeze(&mut pieces[5..200]);
        sponge.squeeze(&mut pieces[200..]);
        assert_eq!(whole, pieces);
        assert_eq!(sha3_256(&[&data]), sha3_256(&[&data[..135], &data[135..136], &data[136..]]));
    }
}
