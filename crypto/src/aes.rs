//! AES (FIPS 197): the block cipher, with 128-, 192- and 256-bit keys.
//! GCM, CTR, CCM and CMAC need only encryption; decryption is for the
//! key unwrap of RFC 3394 (`keywrap`), which WPA2 hands its group key in.
//!
//! **No tables.** Most AES code looks the S-box up in a 256-byte table,
//! and which entry it reads depends on the key: the cache remembers,
//! and the time of a later access tells an attacker on the same machine
//! (Bernstein's attack, 2005; Osvik, Shamir and Tromer's). Here the
//! S-box is computed, as the standard defines it: the inverse in
//! GF(2^8), then an affine map, with every multiplication done the same
//! way whatever the bits. It is slow - hundreds of operations where a table takes one.
//!
//! **AES-NI** (K181, aes-ni-1): where the CPU has it, `encrypt` and
//! `decrypt` use its instructions (crate::hw) with the round keys made
//! here, and `encrypt_blocks` four blocks at a time. The same answers;
//! no tables either.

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

/// The inverse S-box: the affine map undone, then the inverse in
/// GF(2^8) - computed, as `s_box` is, never looked up.
fn inverse_s_box(y: u8) -> u8 {
    let x = y.rotate_left(1) ^ y.rotate_left(3) ^ y.rotate_left(6) ^ 0x05;
    let mut square = multiply(x, x);
    let mut inverse = square;
    for _ in 0..6 {
        square = multiply(square, square);
        inverse = multiply(inverse, square);
    }
    inverse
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
        // SubWord: on the CPU's AES instruction where it has one
        // (crypto-fast-1) - the computed S-box made a key take 2 us, more
        // than sealing 16 KiB with it.
        let sub_word = |t: [u8; 4]| -> [u8; 4] {
            #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
            if crate::hw::aes() {
                return crate::hw::aes_sub_word(t);
            }
            t.map(s_box)
        };
        let mut round_constant = 1u8;
        for i in words..total {
            let mut t = w[i - 1];
            if i % words == 0 {
                t = sub_word([t[1], t[2], t[3], t[0]]);
                t[0] ^= round_constant;
                round_constant = double(round_constant);
            } else if words > 6 && i % words == 4 {
                t = sub_word(t);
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

    /// Encrypts blocks in place - with AES-NI four at a time, where
    /// the CPU has it.
    pub fn encrypt_blocks(&self, blocks: &mut [[u8; 16]]) {
        #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
        if crate::hw::aes() {
            return crate::hw::aes_encrypt(&self.keys, self.rounds, blocks);
        }
        for block in blocks {
            self.encrypt_portable(block);
        }
    }

    /// Counter mode over whole blocks with the CPU's instructions
    /// (crypto-fast-1): `data` xored with the encryptions of `first` and
    /// the blocks after it, whose last four bytes count up, wrapping.
    /// False, and nothing done, where the CPU has no AES instructions.
    #[allow(unused_variables)]
    pub(crate) fn ctr32_hw(&self, first: &[u8; 16], data: &mut [u8]) -> bool {
        #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
        if crate::hw::aes() {
            crate::hw::aes_ctr32(&self.keys, self.rounds, first, data);
            return true;
        }
        false
    }

    /// Encrypts one block in place.
    pub fn encrypt(&self, block: &mut [u8; 16]) {
        #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
        if crate::hw::aes() {
            return crate::hw::aes_encrypt(&self.keys, self.rounds, core::slice::from_mut(block));
        }
        self.encrypt_portable(block);
    }

    fn encrypt_portable(&self, block: &mut [u8; 16]) {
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

impl Aes {
    /// Decrypts one block in place: the rounds of `encrypt` undone, in
    /// the opposite order.
    pub fn decrypt(&self, block: &mut [u8; 16]) {
        #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
        if crate::hw::aes() {
            return crate::hw::aes_decrypt(&self.keys, self.rounds, block);
        }
        let add = |block: &mut [u8; 16], key: &[u8; 16]| {
            for (b, k) in block.iter_mut().zip(key) {
                *b ^= k;
            }
        };
        add(block, &self.keys[self.rounds]);
        for round in (0..self.rounds).rev() {
            // InvShiftRows and InvSubBytes: the byte of row r, column c
            // goes back to column c + r.
            let old = *block;
            for c in 0..4 {
                for r in 0..4 {
                    block[4 * ((c + r) % 4) + r] = inverse_s_box(old[4 * c + r]);
                }
            }
            add(block, &self.keys[round]);
            if round > 0 {
                // InvMixColumns: {0e,0b,0d,09} is {02,03,01,01} times
                // {05,00,04,00}; the second first, then MixColumns.
                for column in block.chunks_exact_mut(4) {
                    let u = double(double(column[0] ^ column[2]));
                    let v = double(double(column[1] ^ column[3]));
                    column[0] ^= u;
                    column[1] ^= v;
                    column[2] ^= u;
                    column[3] ^= v;
                    let [a0, a1, a2, a3] = [column[0], column[1], column[2], column[3]];
                    let all = a0 ^ a1 ^ a2 ^ a3;
                    column[0] = a0 ^ all ^ double(a0 ^ a1);
                    column[1] = a1 ^ all ^ double(a1 ^ a2);
                    column[2] = a2 ^ all ^ double(a2 ^ a3);
                    column[3] = a3 ^ all ^ double(a3 ^ a0);
                }
            }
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
        // The inverse undoes it, for every byte.
        assert!((0..=255u8).all(|x| inverse_s_box(s_box(x)) == x));
    }

    fn block(hex: &str) -> [u8; 16] {
        core::array::from_fn(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
    }

    #[test]
    fn fips_197s_examples_decrypt_as_they_encrypt() {
        // Appendix C: one plaintext under 128-, 192- and 256-bit keys.
        let key: [u8; 32] = core::array::from_fn(|i| i as u8);
        let plain = block("00112233445566778899aabbccddeeff");
        for (length, cipher) in [(16, "69c4e0d86a7b0430d8cdb78070b4c55a"), (24, "dda97ca4864cdfe06eaf70a0ec0d7191"), (32, "8ea2b7ca516745bfeafc49904b496089")] {
            let aes = Aes::new(&key[..length]).unwrap();
            let mut text = plain;
            aes.encrypt(&mut text);
            assert_eq!(text, block(cipher), "AES-{}", length * 8);
            aes.decrypt(&mut text);
            assert_eq!(text, plain, "AES-{}", length * 8);
        }
        // And any block comes back.
        let aes = Aes::new(&[0x5a; 16]).unwrap();
        let mut state = [7u8; 16];
        for round in 0..64u8 {
            state[(round % 16) as usize] ^= round.wrapping_mul(37);
            let mut text = state;
            aes.decrypt(&mut text);
            aes.encrypt(&mut text);
            assert_eq!(text, state);
        }
    }
}
