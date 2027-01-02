//! The whitepaper's primitives (section 5.4), each a line over
//! `crypto` - no cipher or hash of its own here:
//!
//! - DH, DH-GENERATE: X25519 (`crypto::Chosen`); a shared secret of all
//!   zeros (a public key of small order) is refused, as Linux refuses it;
//! - AEAD: ChaCha20-Poly1305 with the nonce 32 zero bits then the
//!   64-bit counter, little-endian;
//! - XAEAD: XChaCha20-Poly1305 (`crypto::chacha20poly1305::xseal`);
//! - HASH: BLAKE2s-256; MAC: keyed BLAKE2s-128;
//! - HMAC: HMAC over BLAKE2s-256 (RFC 2104, 64-byte blocks);
//! - KDF1..3: HKDF's extract and expand written out as the paper does,
//!   with an empty `info` - t0 = HMAC(key, input), t1 = HMAC(t0, 0x1),
//!   t(i) = HMAC(t0, t(i-1) || i).

use crypto::blake2::Blake2s;
use crypto::hmac::Hmac;
use crypto::suite::Suite;

/// The suite: `crypto::Chosen`, the one for real secrets (K180), in the
/// programs (the `audited` feature, which Chosen lives behind); on the
/// host, without the C libraries, `crypto::Ours` - which is what Chosen
/// takes for every algorithm here (X25519, BLAKE2s, ChaCha20-Poly1305:
/// chosen.rs's table), so the host tests run the same code.
#[cfg(feature = "audited")]
type Chosen = crypto::Chosen;
#[cfg(not(feature = "audited"))]
type Chosen = crypto::Ours;

use crate::KEY;

/// A 32-byte secret, wiped when it goes.
pub struct Secret(pub [u8; KEY]);

impl Secret {
    pub fn zero() -> Secret {
        Secret([0; KEY])
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        crypto::ct::wipe(&mut self.0);
    }
}

impl Clone for Secret {
    fn clone(&self) -> Secret {
        Secret(self.0)
    }
}

pub fn hash(parts: &[&[u8]]) -> [u8; 32] {
    let mut hash = Blake2s::new(32, &[]).expect("32 bytes, no key");
    for part in parts {
        hash.update(part);
    }
    let mut out = [0u8; 32];
    hash.finish_into(&mut out);
    out
}

/// MAC(key, input): BLAKE2s keyed with `key`, 16 bytes out.
pub fn mac(key: &[u8; 32], parts: &[&[u8]]) -> [u8; 16] {
    let mut hash = Blake2s::new(16, key).expect("16 bytes, a 32-byte key");
    for part in parts {
        hash.update(part);
    }
    let mut out = [0u8; 16];
    hash.finish_into(&mut out);
    out
}

pub fn hmac(key: &[u8; 32], parts: &[&[u8]]) -> [u8; 32] {
    let mut hmac = Hmac::<Blake2s>::new(key);
    for part in parts {
        hmac.update(part);
    }
    let mut out = [0u8; 32];
    hmac.finish_into(&mut out);
    out
}

/// KDF_n(key, input): n 32-byte outputs (1 to 3).
pub fn kdf<const N: usize>(key: &[u8; 32], input: &[u8]) -> [Secret; N] {
    let mut t0 = hmac(key, &[input]);
    let mut out: [Secret; N] = core::array::from_fn(|_| Secret::zero());
    let mut previous: &[u8] = &[];
    let mut last = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        let counter = [i as u8 + 1];
        slot.0 = hmac(&t0, &[previous, &counter]);
        last = slot.0;
        previous = &last;
    }
    crypto::ct::wipe(&mut t0);
    crypto::ct::wipe(&mut last);
    out
}

fn nonce(counter: u64) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[4..].copy_from_slice(&counter.to_le_bytes());
    nonce
}

/// AEAD(key, counter, plain, aad): `data` encrypted in place, the tag
/// returned.
pub fn seal(key: &[u8; 32], counter: u64, aad: &[u8], data: &mut [u8]) -> [u8; 16] {
    Chosen::chacha20poly1305_seal(key, &nonce(counter), aad, data)
}

/// The tag checked (in constant time, by `crypto`), then `data`
/// decrypted in place; false, and `data` untouched, if it is wrong.
pub fn open(key: &[u8; 32], counter: u64, aad: &[u8], data: &mut [u8], tag: &[u8; 16]) -> bool {
    Chosen::chacha20poly1305_open(key, &nonce(counter), aad, data, tag).is_ok()
}

pub fn xseal(key: &[u8; 32], nonce: &[u8; 24], aad: &[u8], data: &mut [u8]) -> [u8; 16] {
    crypto::chacha20poly1305::xseal(key, nonce, aad, data)
}

pub fn xopen(key: &[u8; 32], nonce: &[u8; 24], aad: &[u8], data: &mut [u8], tag: &[u8; 16]) -> bool {
    crypto::chacha20poly1305::xopen(key, nonce, aad, data, tag).is_ok()
}

/// DH(private, public); None for an all-zero result.
pub fn dh(private: &[u8; 32], public: &[u8; 32]) -> Option<Secret> {
    Chosen::x25519_shared(private, public).ok().map(Secret)
}

/// The public key of `private`.
pub fn public(private: &[u8; 32]) -> [u8; 32] {
    Chosen::x25519_public(private)
}

/// A private key as X25519 uses it: clamped (RFC 7748 5), as `wg genkey`
/// writes them. X25519 clamps anyway; stored keys are kept clamped so
/// that two spellings of one key compare equal.
pub fn clamp(mut key: [u8; 32]) -> [u8; 32] {
    key[0] &= 248;
    key[31] &= 127;
    key[31] |= 64;
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> alloc::vec::Vec<u8> {
        (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
    }

    /// RFC 7693's appendix A vector for BLAKE2s-256 of "abc", through
    /// `hash`; and HMAC-BLAKE2s as RFC 2104 defines it, worked out here
    /// by the definition over `hash` alone - so `hmac` is the Hmac type
    /// over BLAKE2s and not something else.
    #[test]
    fn hash_and_hmac_by_their_definitions() {
        assert_eq!(hash(&[b"abc"]).to_vec(), hex("508c5e8c327c14e2e1a72ba34eeb452f37458b209ed63a294d999b4c86675982"));
        let key = [7u8; 32];
        let mut ipad = [0x36u8; 64];
        let mut opad = [0x5cu8; 64];
        for i in 0..32 {
            ipad[i] ^= key[i];
            opad[i] ^= key[i];
        }
        let inner = hash(&[&ipad, b"message"]);
        assert_eq!(hmac(&key, &[b"mess", b"age"]), hash(&[&opad, &inner]));
    }

    #[test]
    fn kdf_by_the_whitepaper() {
        let key = [1u8; 32];
        let t0 = hmac(&key, &[b"input"]);
        let t1 = hmac(&t0, &[&[1]]);
        let t2 = hmac(&t0, &[&t1, &[2]]);
        let t3 = hmac(&t0, &[&t2, &[3]]);
        let [a, b, c] = kdf::<3>(&key, b"input");
        assert_eq!((a.0, b.0, c.0), (t1, t2, t3));
        let [one] = kdf::<1>(&key, b"input");
        assert_eq!(one.0, t1);
    }

    #[test]
    fn dh_refuses_a_small_order_point() {
        let private = clamp([9u8; 32]);
        assert!(dh(&private, &[0; 32]).is_none());
        // 1 is of small order too (RFC 7748's zero check catches it).
        let mut one = [0u8; 32];
        one[0] = 1;
        assert!(dh(&private, &one).is_none());
        let other = clamp([3u8; 32]);
        assert_eq!(dh(&private, &public(&other)).unwrap().0, dh(&other, &public(&private)).unwrap().0);
    }
}
