//! HMAC (RFC 2104, FIPS 198-1): a message authentication code from any
//! hash - H(key ^ opad || H(key ^ ipad || message)). The two hashes
//! around the message are what makes it safe where H(key || message)
//! is not: with SHA-2, that one can be extended by anyone (a length
//! extension), without the key.

use crate::Hash;

/// The longest block of any `Hash` here (SHA-512's, BLAKE2b's).
const MAX_BLOCK: usize = 128;
/// The longest output.
const MAX_OUTPUT: usize = 64;

/// HMAC over `H`, a piece at a time.
#[derive(Clone)]
pub struct Hmac<H: Hash> {
    inner: H,
    outer: H,
}

impl<H: Hash> Hmac<H> {
    pub fn new(key: &[u8]) -> Self {
        // A key longer than a block is hashed first; a shorter one is
        // padded with zeros.
        let mut block = [0u8; MAX_BLOCK];
        if key.len() > H::BLOCK {
            let mut hash = H::new();
            hash.update(key);
            hash.finish_into(&mut block[..H::OUTPUT]);
        } else {
            block[..key.len()].copy_from_slice(key);
        }
        let mut pad = [0u8; MAX_BLOCK];
        let mut inner = H::new();
        for (p, k) in pad.iter_mut().zip(&block[..H::BLOCK]) {
            *p = k ^ 0x36;
        }
        inner.update(&pad[..H::BLOCK]);
        let mut outer = H::new();
        for (p, k) in pad.iter_mut().zip(&block[..H::BLOCK]) {
            *p = k ^ 0x5c;
        }
        outer.update(&pad[..H::BLOCK]);
        crate::ct::wipe(&mut block);
        crate::ct::wipe(&mut pad);
        Hmac { inner, outer }
    }

    pub fn update(&mut self, data: &[u8]) {
        self.inner.update(data);
    }

    /// The tag's first `out.len()` bytes (at most H's output).
    pub fn finish_into(self, out: &mut [u8]) {
        let mut digest = [0u8; MAX_OUTPUT];
        self.inner.finish_into(&mut digest[..H::OUTPUT]);
        let mut outer = self.outer;
        outer.update(&digest[..H::OUTPUT]);
        outer.finish_into(out);
    }

    /// Whether `tag` (whole or the first part of one) is this message's,
    /// compared in constant time.
    pub fn verify(self, tag: &[u8]) -> bool {
        if tag.is_empty() || tag.len() > H::OUTPUT {
            return false;
        }
        let mut mine = [0u8; MAX_OUTPUT];
        self.finish_into(&mut mine[..tag.len()]);
        crate::ct::equal(&mine[..tag.len()], tag)
    }
}

/// HMAC of `data` with `key`, into `out` (at most H's output).
pub fn hmac<H: Hash>(key: &[u8], data: &[u8], out: &mut [u8]) {
    let mut mac = Hmac::<H>::new(key);
    mac.update(data);
    mac.finish_into(out);
}

/// HMAC-SHA-256.
pub fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    hmac::<crate::sha2::Sha256>(key, data, &mut out);
    out
}

/// HMAC-SHA-512.
pub fn hmac_sha512(key: &[u8], data: &[u8]) -> [u8; 64] {
    let mut out = [0u8; 64];
    hmac::<crate::sha2::Sha512>(key, data, &mut out);
    out
}
