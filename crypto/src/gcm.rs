//! AES-GCM (NIST SP 800-38D): authenticated encryption with AES in
//! counter mode, and GHASH - a polynomial over GF(2^128) at the point
//! H = AES(key, 0) - for the tag. TLS's most used cipher.
//!
//! GHASH multiplies bit by bit with masks, never a table indexed by H
//! (the usual 4-bit tables leak H through the cache, as AES's S-box
//! does). Where the CPU has the instructions (crate::hw, crypto-fast-1),
//! whole blocks go through two routines: counter mode eight blocks at a
//! time, and GHASH eight blocks at a time with H's first eight powers -
//! a table of H^k read whole for every block, never indexed by a secret
//! (VAES and VPCLMULQDQ on 256-bit registers where the CPU has them).
//! The nonce may be any length but empty; 12 bytes is the usual and the
//! fast one - others are hashed to make the first counter.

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
struct Ghash<'a> {
    h: u128,
    y: u128,
    /// H's powers for the CPU's routine (`hw::ghash_table`), if made.
    #[cfg_attr(not(any(target_arch = "x86_64", target_arch = "aarch64")), allow(dead_code))]
    table: Option<&'a [u128; 16]>,
}

impl Ghash<'_> {
    #[cfg_attr(not(any(target_arch = "x86_64", target_arch = "aarch64")), allow(unused_mut))]
    fn update_padded(&mut self, mut data: &[u8]) {
        #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
        if let Some(table) = self.table {
            let whole = data.len() & !15;
            if whole > 0 && crate::hw::ghash() {
                crate::hw::ghash_blocks(table, &mut self.y, &data[..whole]);
                data = &data[whole..];
            }
        }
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
impl Drop for Ghash<'_> {
    fn drop(&mut self) {
        crate::ct::wipe_u128(&mut self.h);
        crate::ct::wipe_u128(&mut self.y);
    }
}

impl Drop for AesGcm {
    fn drop(&mut self) {
        crate::ct::wipe_u128(&mut self.h);
        crate::ct::wipe_value(&mut self.table, [0; 16]);
    }
}

/// AES-GCM with one key.
pub struct AesGcm {
    aes: Aes,
    h: u128,
    /// H's powers (`hw::ghash_table`), made where the CPU has the
    /// instructions when the key was set; `has_table` says so.
    table: [u128; 16],
    has_table: bool,
}

impl AesGcm {
    /// A 16-, 24- or 32-byte key.
    pub fn new(key: &[u8]) -> Result<Self, Error> {
        let aes = Aes::new(key)?;
        let mut zero = [0u8; 16];
        aes.encrypt(&mut zero);
        let h = u128::from_be_bytes(zero);
        crate::ct::wipe(&mut zero);
        #[cfg_attr(not(any(target_arch = "x86_64", target_arch = "aarch64")), allow(unused_mut))]
        let mut gcm = AesGcm { aes, h, table: [0; 16], has_table: false };
        #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
        if crate::hw::ghash() {
            crate::hw::ghash_table(h, &mut gcm.table);
            gcm.has_table = true;
        }
        Ok(gcm)
    }

    fn ghash(&self) -> Ghash<'_> {
        Ghash { h: self.h, y: 0, table: if self.has_table { Some(&self.table) } else { None } }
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
                let mut ghash = self.ghash();
                ghash.update_padded(nonce);
                ghash.lengths(0, nonce.len());
                Ok(ghash.y)
            }
        }
    }

    /// Counter mode from `counter` + 1: the low 32 bits count, and wrap.
    /// Eight counter blocks at a time, so that AES-NI can overlap them.
    fn ctr(&self, counter: u128, mut data: &mut [u8]) {
        let mut low = counter as u32;
        // Whole blocks on the CPU's instructions, where it has them.
        let whole = data.len() & !15;
        if whole > 0 {
            let first = ((counter & !0xffff_ffff) | u128::from(low.wrapping_add(1))).to_be_bytes();
            if self.aes.ctr32_hw(&first, &mut data[..whole]) {
                low = low.wrapping_add((whole / 16) as u32);
                data = &mut data[whole..];
            }
        }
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
        let mut ghash = self.ghash();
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Counter mode where the 32-bit counter wraps inside a run of blocks
    /// (crypto-fast-1: the CPU's routine counts in a register), against
    /// the key stream made a block at a time: the top 96 bits stay.
    #[test]
    fn counter_wraps_at_32_bits() {
        // Both x86_64 routines where the CPU has the wide one (the knob
        // changes the process; either routine gives the same answers, so
        // the tests running beside this one are not upset).
        for (narrow, key) in [(false, [7u8; 16].as_slice()), (false, [9u8; 32].as_slice()), (true, [7u8; 16].as_slice()), (true, [9u8; 32].as_slice())] {
            crate::hw::set_narrow(narrow);
            let gcm = AesGcm::new(key).unwrap();
            for start in [0xffff_fff0u32, 0xffff_fffe, 0xffff_ffff, 0, 5] {
                for length in [0usize, 15, 16, 17, 127, 128, 129, 300, 1000] {
                    let counter = (0x0102_0304_0506_0708_090a_0b0c_u128 << 32) | u128::from(start);
                    let mut data: Vec<u8> = (0..length).map(|i| i as u8).collect();
                    let mut expected = data.clone();
                    gcm.ctr(counter, &mut data);
                    for (n, chunk) in expected.chunks_mut(16).enumerate() {
                        let low = start.wrapping_add(n as u32 + 1);
                        let mut block = ((counter & !0xffff_ffff) | u128::from(low)).to_be_bytes();
                        gcm.aes.encrypt(&mut block);
                        for (byte, k) in chunk.iter_mut().zip(block) {
                            *byte ^= k;
                        }
                    }
                    assert_eq!(data, expected, "start {start:x} length {length} narrow {narrow}");
                }
            }
        }
        crate::hw::set_narrow(false);
    }
}
