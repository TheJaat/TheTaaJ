//! AES-GCM (NIST SP 800-38D): authenticated encryption with AES in
//! counter mode, and GHASH - a polynomial over GF(2^128) at the point
//! H = AES(key, 0) - for the tag. TLS's most used cipher.
//!
//! GHASH multiplies bit by bit with masks, never a table indexed by H
//! (the usual 4-bit tables leak H through the cache, as AES's S-box
//! does). The nonce may be any length but empty; 12 bytes is the usual
//! and the fast one - others are hashed to make the first counter.

use crate::aes::Aes;
use crate::Error;

/// x * y in GCM's GF(2^128): bit 0 is the top of the first byte, and
/// the field's polynomial is x^128 + x^7 + x^2 + x + 1 (0xe1 at the
/// top, bits reflected).
fn multiply(x: u128, y: u128) -> u128 {
    // PCLMULQDQ or PMULL where the CPU has it (K181, crate::hw).
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    if crate::hw::ghash() {
        return crate::hw::gf128_multiply(x, y);
    }
    let mut product = 0u128;
    let mut v = y;
    for i in 0..128 {
        let bit = (x >> (127 - i)) & 1;
        product ^= v & 0u128.wrapping_sub(bit);
        let low = v & 1;
        v = (v >> 1) ^ ((0xe1u128 << 120) & 0u128.wrapping_sub(low));
    }
    product
}

/// GHASH, a piece at a time: zero-padded blocks.
struct Ghash {
    h: u128,
    y: u128,
}

impl Ghash {
    fn update_padded(&mut self, data: &[u8]) {
        for chunk in data.chunks(16) {
            let mut block = [0u8; 16];
            block[..chunk.len()].copy_from_slice(chunk);
            self.y = multiply(self.y ^ u128::from_be_bytes(block), self.h);
        }
    }

    fn lengths(&mut self, aad: usize, text: usize) {
        let block = (((aad as u128) * 8) << 64) | ((text as u128) * 8);
        self.y = multiply(self.y ^ block, self.h);
    }
}

/// H is the key's own, and Y (GHASH's running value) depends on it:
/// both wiped when they go (K179 found H left behind).
impl Drop for Ghash {
    fn drop(&mut self) {
        crate::ct::wipe_u128(&mut self.h);
        crate::ct::wipe_u128(&mut self.y);
    }
}

impl Drop for AesGcm {
    fn drop(&mut self) {
        crate::ct::wipe_u128(&mut self.h);
    }
}

/// AES-GCM with one key.
pub struct AesGcm {
    aes: Aes,
    h: u128,
}

impl AesGcm {
    /// A 16-, 24- or 32-byte key.
    pub fn new(key: &[u8]) -> Result<Self, Error> {
        let aes = Aes::new(key)?;
        let mut zero = [0u8; 16];
        aes.encrypt(&mut zero);
        let h = u128::from_be_bytes(zero);
        crate::ct::wipe(&mut zero);
        Ok(AesGcm { aes, h })
    }

    /// The first counter block, J0.
    fn first_counter(&self, nonce: &[u8]) -> Result<u128, Error> {
        match nonce.len() {
            0 => Err(Error::Length),
            12 => {
                let mut j0 = [0u8; 16];
                j0[..12].copy_from_slice(nonce);
                j0[15] = 1;
                Ok(u128::from_be_bytes(j0))
            }
            _ => {
                let mut ghash = Ghash { h: self.h, y: 0 };
                ghash.update_padded(nonce);
                ghash.lengths(0, nonce.len());
                Ok(ghash.y)
            }
        }
    }

    /// Counter mode from `counter` + 1: the low 32 bits count, and wrap.
    /// Eight counter blocks at a time, so that AES-NI can overlap them.
    fn ctr(&self, counter: u128, data: &mut [u8]) {
        let mut low = counter as u32;
        let mut stream = [[0u8; 16]; 8];
        for piece in data.chunks_mut(128) {
            let blocks = piece.len().div_ceil(16);
            for block in stream.iter_mut().take(blocks) {
                low = low.wrapping_add(1);
                *block = ((counter & !0xffff_ffff) | u128::from(low)).to_be_bytes();
            }
            self.aes.encrypt_blocks(&mut stream[..blocks]);
            for (byte, k) in piece.iter_mut().zip(stream.iter().flatten()) {
                *byte ^= k;
            }
        }
        for block in stream.iter_mut() {
            crate::ct::wipe(block);
        }
    }

    fn tag(&self, j0: u128, aad: &[u8], ciphertext: &[u8]) -> [u8; 16] {
        let mut ghash = Ghash { h: self.h, y: 0 };
        ghash.update_padded(aad);
        ghash.update_padded(ciphertext);
        ghash.lengths(aad.len(), ciphertext.len());
        let mut mask = j0.to_be_bytes();
        self.aes.encrypt(&mut mask);
        (ghash.y ^ u128::from_be_bytes(mask)).to_be_bytes()
    }

    /// Encrypts `data` in place; returns the tag.
    pub fn seal(&self, nonce: &[u8], aad: &[u8], data: &mut [u8]) -> Result<[u8; 16], Error> {
        let j0 = self.first_counter(nonce)?;
        self.ctr(j0, data);
        Ok(self.tag(j0, aad, data))
    }

    /// Checks `expected`, then decrypts `data` in place; Forged, and
    /// `data` untouched, if the tag is wrong.
    pub fn open(&self, nonce: &[u8], aad: &[u8], data: &mut [u8], expected: &[u8; 16]) -> Result<(), Error> {
        let j0 = self.first_counter(nonce)?;
        if !crate::ct::equal(&self.tag(j0, aad, data), expected) {
            return Err(Error::Forged);
        }
        self.ctr(j0, data);
        Ok(())
    }
}
