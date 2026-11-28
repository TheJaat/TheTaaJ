//! AES (FIPS 197): the block cipher, with 128-, 192- and 256-bit keys -
//! encryption only, which is all GCM (and CTR) needs.
//!
//! **No tables.** Most AES code looks the S-box up in a 256-byte table,
//! and which entry it reads depends on the key: the cache remembers,
//! and the time of a later access tells an attacker on the same machine
//! (Bernstein's attack, 2005; Osvik, Shamir and Tromer's). Here the
//! S-box is computed, as the standard defines it: the inverse in
//! GF(2^8), then an affine map, with every multiplication done the same
//! way whatever the bits. It is slow - hundreds of operations where a table takes one -
//! and the CPU's own AES instructions are K181's, once the kernel saves
//! the vector registers.

use crate::Error;

/// a * b in GF(2^8) modulo x^8 + x^4 + x^3 + x + 1, without branches.
fn multiply(mut a: u8, mut b: u8) -> u8 {
    let mut product = 0u8;
    for _ in 0..8 {
        product ^= a & 0u8.wrapping_sub(b & 1);
        let carry = 0u8.wrapping_sub(a >> 7);
        a = (a << 1) ^ (0x1b & carry);
        b >>= 1;
    }
    product
}

/// The S-box: x^254 (x's inverse, and 0 for 0), then the affine map.
fn s_box(x: u8) -> u8 {
    // x^254 = x^2 * x^4 * ... * x^128.
    let mut square = multiply(x, x);
    let mut inverse = square;
    for _ in 0..6 {
        square = multiply(square, square);
        inverse = multiply(inverse, square);
    }
    inverse ^ inverse.rotate_left(1) ^ inverse.rotate_left(2) ^ inverse.rotate_left(3) ^ inverse.rotate_left(4) ^ 0x63
}

/// x * 2 in GF(2^8).
fn double(x: u8) -> u8 {
    (x << 1) ^ (0x1b & 0u8.wrapping_sub(x >> 7))
}

/// An AES key, expanded to its round keys.
#[derive(Clone)]
pub struct Aes {
    keys: [[u8; 16]; 15],
    rounds: usize,
}

impl Aes {
    /// A 16-, 24- or 32-byte key.
    pub fn new(key: &[u8]) -> Result<Self, Error> {
        let (words, rounds) = match key.len() {
            16 => (4, 10),
            24 => (6, 12),
            32 => (8, 14),
            _ => return Err(Error::Length),
        };
        let total = 4 * (rounds + 1);
        let mut w = [[0u8; 4]; 60];
        for (word, bytes) in w.iter_mut().zip(key.chunks_exact(4)) {
            word.copy_from_slice(bytes);
        }
        let mut round_constant = 1u8;
        for i in words..total {
            let mut t = w[i - 1];
            if i % words == 0 {
                t = [s_box(t[1]) ^ round_constant, s_box(t[2]), s_box(t[3]), s_box(t[0])];
                round_constant = double(round_constant);
            } else if words > 6 && i % words == 4 {
                t = t.map(s_box);
            }
            let back = w[i - words];
            for (b, (p, q)) in w[i].iter_mut().zip(back.iter().zip(t)) {
                *b = p ^ q;
            }
        }
        let mut keys = [[0u8; 16]; 15];
        for (round, key) in keys.iter_mut().take(rounds + 1).enumerate() {
            for (c, bytes) in key.chunks_exact_mut(4).enumerate() {
                bytes.copy_from_slice(&w[4 * round + c]);
            }
        }
        for word in w.iter_mut() {
            crate::ct::wipe(word);
        }
        Ok(Aes { keys, rounds })
    }

    /// Encrypts one block in place.
    pub fn encrypt(&self, block: &mut [u8; 16]) {
        let add = |block: &mut [u8; 16], key: &[u8; 16]| {
            for (b, k) in block.iter_mut().zip(key) {
                *b ^= k;
            }
        };
        add(block, &self.keys[0]);
        for round in 1..=self.rounds {
            // SubBytes and ShiftRows: the byte of row r, column c comes
            // from column c + r. The state is column after column.
            let old = *block;
            for c in 0..4 {
                for r in 0..4 {
                    block[4 * c + r] = s_box(old[4 * ((c + r) % 4) + r]);
                }
            }
            if round < self.rounds {
                // MixColumns: each column times the fixed polynomial.
                for column in block.chunks_exact_mut(4) {
                    let [a0, a1, a2, a3] = [column[0], column[1], column[2], column[3]];
                    let all = a0 ^ a1 ^ a2 ^ a3;
                    column[0] = a0 ^ all ^ double(a0 ^ a1);
                    column[1] = a1 ^ all ^ double(a1 ^ a2);
                    column[2] = a2 ^ all ^ double(a2 ^ a3);
                    column[3] = a3 ^ all ^ double(a3 ^ a0);
                }
            }
            add(block, &self.keys[round]);
        }
    }
}

impl Drop for Aes {
    fn drop(&mut self) {
        for key in self.keys.iter_mut() {
            crate::ct::wipe(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_s_box_is_the_standard_one() {
        // FIPS 197's table, a few entries of it: 0 -> 63, 1 -> 7c,
        // 53 -> ed (its worked example), ff -> 16.
        assert_eq!([s_box(0x00), s_box(0x01), s_box(0x53), s_box(0xff)], [0x63, 0x7c, 0xed, 0x16]);
        // And it is a permutation.
        let mut seen = [false; 256];
        for x in 0..=255u8 {
            seen[s_box(x) as usize] = true;
        }
        assert!(seen.iter().all(|&s| s));
    }
}
