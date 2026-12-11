//! SHA-1 (FIPS 180-4). **Broken for signatures and certificates**:
//! collisions have been made (SHAttered, 2017). It is here because
//! WPA2 is built on it - its PSK (PBKDF2-HMAC-SHA1), its PRF and its
//! MIC are HMAC-SHA1, which collisions do not break - and for nothing
//! else. New code uses SHA-256.

use crate::sha2::Pending;
use crate::Hash;

const H: [u32; 5] = [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0];

/// SHA-1, a piece at a time.
#[derive(Clone)]
pub struct Sha1 {
    state: [u32; 5],
    pending: Pending<64>,
    length: u64,
}

impl Default for Sha1 {
    fn default() -> Self {
        Sha1 { state: H, pending: Pending::new(), length: 0 }
    }
}

impl Sha1 {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn update(&mut self, data: &[u8]) {
        self.length = self.length.wrapping_add(data.len() as u64);
        let state = &mut self.state;
        self.pending.feed(data, |block| compress(state, block));
    }

    pub fn finish(mut self) -> [u8; 20] {
        let bits = self.length.wrapping_mul(8);
        self.update(&[0x80]);
        while self.pending.filled != 56 {
            self.update(&[0]);
        }
        self.update(&bits.to_be_bytes());
        let mut out = [0u8; 20];
        for (bytes, word) in out.chunks_exact_mut(4).zip(self.state) {
            bytes.copy_from_slice(&word.to_be_bytes());
        }
        out
    }
}

/// SHA-1 of `data`, at once.
pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut hash = Sha1::new();
    hash.update(data);
    hash.finish()
}

fn compress(state: &mut [u32; 5], block: &[u8; 64]) {
    let mut w = [0u32; 80];
    for (word, bytes) in w.iter_mut().zip(block.chunks_exact(4)) {
        *word = u32::from_be_bytes(bytes.try_into().expect("four bytes"));
    }
    for i in 16..80 {
        w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
    }
    let [mut a, mut b, mut c, mut d, mut e] = *state;
    for (i, w) in w.iter().enumerate() {
        let (f, k) = match i / 20 {
            0 => ((b & c) | (!b & d), 0x5a827999),
            1 => (b ^ c ^ d, 0x6ed9eba1),
            2 => ((b & c) | (b & d) | (c & d), 0x8f1bbcdc),
            _ => (b ^ c ^ d, 0xca62c1d6),
        };
        let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*w);
        (e, d, c, b, a) = (d, c, b.rotate_left(30), a, t);
    }
    for (s, v) in state.iter_mut().zip([a, b, c, d, e]) {
        *s = s.wrapping_add(v);
    }
    crate::ct::wipe_value(&mut w, [0; 80]);
}

impl Hash for Sha1 {
    const BLOCK: usize = 64;
    const OUTPUT: usize = 20;
    fn new() -> Self {
        Self::default()
    }
    fn update(&mut self, data: &[u8]) {
        Sha1::update(self, data);
    }
    fn finish_into(self, out: &mut [u8]) {
        let mut digest = self.finish();
        out.copy_from_slice(&digest[..out.len()]);
        crate::ct::wipe(&mut digest);
    }
}

/// What was hashed, folded - of an HMAC key, the key's secret: wiped.
impl Drop for Sha1 {
    fn drop(&mut self) {
        crate::ct::wipe_value(&mut self.state, [0; 5]);
        crate::ct::wipe(&mut self.pending.block);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn fips_180s_examples() {
        assert_eq!(hex(&sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(hex(&sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(hex(&sha1(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq")), "84983e441c3bd26ebaae4aa1f95129e5e54670f1");
        // A million a's, fed in uneven pieces.
        let mut hash = Sha1::new();
        let piece = [b'a'; 997];
        let mut left = 1_000_000;
        while left > 0 {
            let n = left.min(piece.len());
            hash.update(&piece[..n]);
            left -= n;
        }
        assert_eq!(hex(&hash.finish()), "34aa973cd4c4daa4f61eeb2bdbad27316534016f");
    }

    #[test]
    fn hmac_sha1_as_rfc_2202_has_it() {
        let mut out = [0u8; 20];
        crate::hmac::hmac::<Sha1>(&[0x0b; 20], b"Hi There", &mut out);
        assert_eq!(hex(&out), "b617318655057264e28bc0b6fb378c8ef146be00");
        crate::hmac::hmac::<Sha1>(b"Jefe", b"what do ya want for nothing?", &mut out);
        assert_eq!(hex(&out), "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79");
        // A key longer than the block is hashed first.
        crate::hmac::hmac::<Sha1>(&[0xaa; 80], b"Test Using Larger Than Block-Size Key - Hash Key First", &mut out);
        assert_eq!(hex(&out), "aa4ae5e15272d00e95705637ce8a3b55ed402112");
    }
}
