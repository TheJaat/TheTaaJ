//! Differential tests (K178): random inputs to ours and to the audited
//! libraries (Monocypher, BearSSL) on every run; any difference in an
//! output, or in what one refuses and the other does not, fails.
//!
//! The vectors (vectors.rs) are fixed cases someone chose; these are
//! cases nobody chose, new each run - lengths, keys, nonces, and changed
//! tags and signatures that must be refused alike.
//!
//! Each run takes a new seed from the clock, and every failure says it:
//!
//!   CRYPTO_SEED=1234 cargo test --features c,audited --test differential
//!
//! runs that one again. CRYPTO_ROUNDS (default 200) is how many cases
//! each algorithm gets; Argon2id, which fills memory, a tenth of that.
#![cfg(feature = "audited")]

use crypto::argon2::Params;
use crypto::{Audited, Error, Ours, Suite};

/// SplitMix64: small, fast, and the same everywhere for a seed.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    /// A number in `low..=high`.
    fn between(&mut self, low: usize, high: usize) -> usize {
        low + (self.next() % (high - low + 1) as u64) as usize
    }
    fn bytes(&mut self, length: usize) -> Vec<u8> {
        (0..length).map(|_| self.next() as u8).collect()
    }
    fn array<const N: usize>(&mut self) -> [u8; N] {
        core::array::from_fn(|_| self.next() as u8)
    }
    /// Bytes, `low..=high` of them.
    fn bytes_between(&mut self, low: usize, high: usize) -> Vec<u8> {
        let length = self.between(low, high);
        self.bytes(length)
    }
    /// Bytes, as many as `length` picks.
    fn some(&mut self) -> Vec<u8> {
        let length = self.length();
        self.bytes(length)
    }
    /// Mostly short lengths, now and then a long one: the edges of
    /// blocks are where code goes wrong, and they are short.
    fn length(&mut self) -> usize {
        match self.next() % 8 {
            0 => self.between(0, 3000),
            _ => self.between(0, 300),
        }
    }
}

fn seed() -> u64 {
    match std::env::var("CRYPTO_SEED") {
        Ok(text) => text.parse().expect("CRYPTO_SEED is a number"),
        Err(_) => std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64),
    }
}

fn rounds() -> usize {
    std::env::var("CRYPTO_ROUNDS").ok().and_then(|text| text.parse().ok()).unwrap_or(200)
}

/// Runs `case` for `rounds` cases from a new seed; a difference names
/// the seed and the case, to run again.
fn differential(what: &str, rounds: usize, mut case: impl FnMut(&mut Random) -> Result<(), String>) {
    let seed = seed();
    let mut random = Random(seed);
    for n in 0..rounds {
        if let Err(difference) = case(&mut random) {
            panic!("{what}: ours and the audited libraries differ, case {n} of seed {seed} (CRYPTO_SEED={seed} to run it again): {difference}");
        }
    }
}

fn same<T: PartialEq + std::fmt::Debug>(what: &str, ours: T, audited: T) -> Result<(), String> {
    if ours == audited {
        Ok(())
    } else {
        Err(format!("{what}: ours {ours:?}, audited {audited:?}"))
    }
}

#[test]
fn hashes_and_macs() {
    differential("hashes and MACs", rounds(), |r| {
        let data = r.some();
        let key = r.bytes_between(0, 200);
        same("SHA-256", Ours::sha256(&data), Audited::sha256(&data))?;
        same("SHA-512", Ours::sha512(&data).to_vec(), Audited::sha512(&data).to_vec())?;
        same("HMAC-SHA-256", Ours::hmac_sha256(&key, &data), Audited::hmac_sha256(&key, &data))?;
        same("HMAC-SHA-512", Ours::hmac_sha512(&key, &data).to_vec(), Audited::hmac_sha512(&key, &data).to_vec())?;
        // BLAKE2b: any output length and key, the out-of-range ones too.
        let (out, key_length) = (r.between(0, 66), r.between(0, 66));
        let key = r.bytes(key_length);
        let (mut a, mut b) = (vec![0u8; out], vec![0u8; out]);
        let (ra, rb) = (Ours::blake2b(&mut a, &key, &data), Audited::blake2b(&mut b, &key, &data));
        same(&format!("BLAKE2b, {out} bytes out, a key of {key_length}"), (ra, a), (rb, b))
    });
}

#[test]
fn hkdf() {
    differential("HKDF", rounds(), |r| {
        let (salt, ikm, info) = (r.bytes_between(0, 100), r.bytes_between(0, 100), r.bytes_between(0, 100));
        // Up to a little past the most each may give (255 outputs).
        let size = if r.next() % 10 == 0 { r.between(255 * 32 - 2, 255 * 64 + 2) } else { r.between(0, 300) };
        let (mut a, mut b) = (vec![0u8; size], vec![0u8; size]);
        let (ra, rb) = (Ours::hkdf_sha256(&salt, &ikm, &info, &mut a), Audited::hkdf_sha256(&salt, &ikm, &info, &mut b));
        same(&format!("HKDF-SHA-256, {size} bytes"), (ra, &a), (rb, &b))?;
        let (ra, rb) = (Ours::hkdf_sha512(&salt, &ikm, &info, &mut a), Audited::hkdf_sha512(&salt, &ikm, &info, &mut b));
        same(&format!("HKDF-SHA-512, {size} bytes"), (ra, &a), (rb, &b))
    });
}

/// A copy of `tag` or `data` with one bit changed - or none, a third of
/// the time: then both must open it.
fn maybe_change(r: &mut Random, tag: &mut [u8; 16], data: &mut [u8]) -> bool {
    match r.next() % 3 {
        0 => {
            let bit = r.between(0, 127);
            tag[bit / 8] ^= 1 << (bit % 8);
            true
        }
        1 if !data.is_empty() => {
            let bit = r.between(0, data.len() * 8 - 1);
            data[bit / 8] ^= 1 << (bit % 8);
            true
        }
        _ => false,
    }
}

#[test]
fn chacha20_poly1305() {
    differential("ChaCha20-Poly1305", rounds(), |r| {
        let (key, nonce) = (r.array::<32>(), r.array::<12>());
        let (aad, message) = (r.bytes_between(0, 80), r.some());
        let (mut a, mut b) = (message.clone(), message.clone());
        let (ta, tb) = (Ours::chacha20poly1305_seal(&key, &nonce, &aad, &mut a), Audited::chacha20poly1305_seal(&key, &nonce, &aad, &mut b));
        same("seal", (&a, ta), (&b, tb))?;
        let mut tag = ta;
        let changed = maybe_change(r, &mut tag, &mut a);
        let mut b = a.clone();
        let (ra, rb) = (Ours::chacha20poly1305_open(&key, &nonce, &aad, &mut a, &tag), Audited::chacha20poly1305_open(&key, &nonce, &aad, &mut b, &tag));
        same(&format!("open, {}", if changed { "changed" } else { "as sealed" }), (ra, &a), (rb, &b))
    });
}

#[test]
fn aes_gcm() {
    differential("AES-GCM", rounds(), |r| {
        // Mostly good keys and nonces, sometimes bad ones.
        let key_length = [16, 24, 32, 16, 24, 32, 0, 20][r.between(0, 7)];
        let key = r.bytes(key_length);
        let nonce_length = if r.next() % 4 == 0 { r.between(0, 40) } else { 12 };
        let nonce = r.bytes(nonce_length);
        let (aad, message) = (r.bytes_between(0, 80), r.some());
        let (mut a, mut b) = (message.clone(), message.clone());
        let (ta, tb) = (Ours::aes_gcm_seal(&key, &nonce, &aad, &mut a), Audited::aes_gcm_seal(&key, &nonce, &aad, &mut b));
        same(&format!("seal, a key of {} and a nonce of {}", key.len(), nonce.len()), (&a, ta), (&b, tb))?;
        let Ok(mut tag) = ta else { return Ok(()) };
        let changed = maybe_change(r, &mut tag, &mut a);
        let mut b = a.clone();
        let (ra, rb) = (Ours::aes_gcm_open(&key, &nonce, &aad, &mut a, &tag), Audited::aes_gcm_open(&key, &nonce, &aad, &mut b, &tag));
        same(&format!("open, {}, a nonce of {}", if changed { "changed" } else { "as sealed" }, nonce.len()), (ra, &a), (rb, &b))
    });
}

#[test]
fn x25519() {
    differential("X25519", rounds(), |r| {
        let (scalar, point) = (r.array::<32>(), r.array::<32>());
        same("public", Ours::x25519_public(&scalar), Audited::x25519_public(&scalar))?;
        // Any 32 bytes as a point: off the curve, above p, the top bit.
        same("the RFC's function", Ours::x25519(&scalar, &point), Audited::x25519(&scalar, &point))
    });
}

/// L, the group's order, little-endian: S + L is the malleable twin.
const L: [u8; 32] = [
    0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10,
];

/// P-256's generator, x || y.
const P256_G: [u8; 64] = [
    0x6b, 0x17, 0xd1, 0xf2, 0xe1, 0x2c, 0x42, 0x47, 0xf8, 0xbc, 0xe6, 0xe5, 0x63, 0xa4, 0x40, 0xf2, 0x77, 0x03, 0x7d, 0x81, 0x2d, 0xeb, 0x33, 0xa0, 0xf4, 0xa1, 0x39, 0x45, 0xd8, 0x98, 0xc2, 0x96,
    0x4f, 0xe3, 0x42, 0xe2, 0xfe, 0x1a, 0x7f, 0x9b, 0x8e, 0xe7, 0xeb, 0x4a, 0x7c, 0x0f, 0x9e, 0x16, 0x2b, 0xce, 0x33, 0x57, 0x6b, 0x31, 0x5e, 0xce, 0xcb, 0xb6, 0x40, 0x68, 0x37, 0xbf, 0x51, 0xf5,
];

#[test]
fn p256() {
    // The generator times a random scalar, then that point times another,
    // and the point changed by a bit (off the curve, both must refuse).
    differential("P-256", rounds(), |r| {
        let (k, s) = (r.array::<32>(), r.array::<32>());
        let base = Audited::p256_mul(&P256_G, &k);
        same("k G", Ours::p256_mul(&P256_G, &k), base)?;
        if let Ok(point) = base {
            same("s (k G)", Ours::p256_mul(&point, &s), Audited::p256_mul(&point, &s))?;
            let mut off = point;
            off[r.between(0, 63)] ^= 1 << r.between(0, 7);
            same("a changed point", Ours::p256_mul(&off, &s), Audited::p256_mul(&off, &s))?;
        }
        Ok(())
    });
    // The edges: 0 (the identity), 1, n - 1, n and above.
    let n_minus_1: [u8; 32] = [
        0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xbc, 0xe6, 0xfa, 0xad, 0xa7, 0x17, 0x9e, 0x84, 0xf3, 0xb9, 0xca, 0xc2, 0xfc, 0x63, 0x25, 0x50,
    ];
    let mut n = n_minus_1;
    n[31] += 1;
    let mut one = [0u8; 32];
    one[31] = 1;
    for scalar in [[0u8; 32], one, n_minus_1, n, [0xff; 32]] {
        assert_eq!(Ours::p256_mul(&P256_G, &scalar), Audited::p256_mul(&P256_G, &scalar), "{scalar:02x?}");
    }
    assert_eq!(Ours::p256_mul(&P256_G, &one), Ok(P256_G));
    assert_eq!(Ours::p256_mul(&P256_G, &[0; 32]), Err(Error::BadKey));
}

#[test]
fn ed25519() {
    differential("Ed25519", rounds(), |r| {
        let (seed, message) = (r.array::<32>(), r.bytes_between(0, 300));
        let public = Ours::ed25519_public(&seed);
        same("public", public, Audited::ed25519_public(&seed))?;
        let signature = Ours::ed25519_sign(&seed, &message);
        same("sign", signature.to_vec(), Audited::ed25519_sign(&seed, &message).to_vec())?;
        // Verify it as signed, or changed in one of five ways.
        let (mut signature, mut message, mut public) = (signature, message, public);
        let how = match r.next() % 6 {
            0 => "as signed",
            1 => {
                let bit = r.between(0, 511);
                signature[bit / 8] ^= 1 << (bit % 8);
                "a bit of the signature changed"
            }
            2 => {
                // S + L: the same S mod L, which a strict verifier refuses.
                let mut carry = 0u16;
                for (s, l) in signature[32..].iter_mut().zip(L) {
                    let sum = u16::from(*s) + u16::from(l) + carry;
                    *s = sum as u8;
                    carry = sum >> 8;
                }
                "S + L"
            }
            3 => {
                message.push(r.next() as u8);
                "another message"
            }
            4 => {
                public = r.array::<32>();
                "any 32 bytes as the key"
            }
            _ => {
                signature = core::array::from_fn(|_| r.next() as u8);
                "any 64 bytes as the signature"
            }
        };
        // Accepted or refused, the same; why may differ - ours says
        // BadKey for a key that is no point, Monocypher only "no".
        same(how, Ours::ed25519_verify(&public, &message, &signature).is_ok(), Audited::ed25519_verify(&public, &message, &signature).is_ok())
    });
}

#[test]
fn argon2id() {
    differential("Argon2id", (rounds() / 10).max(1), |r| {
        let lanes = r.between(1, 4) as u32;
        // Now and then too little memory, a salt too short or a tag too
        // short: both must refuse those alike.
        let memory = if r.next() % 8 == 0 { 8 * lanes - 1 } else { 8 * lanes + r.between(0, 64) as u32 };
        let params = Params { passes: r.between(1, 3) as u32, memory, lanes };
        let password = r.bytes_between(0, 40);
        let salt_length = if r.next() % 8 == 0 { 7 } else { r.between(8, 32) };
        let salt = r.bytes(salt_length);
        let (secret, ad) = (r.bytes_between(0, 16), r.bytes_between(0, 16));
        let out = if r.next() % 8 == 0 { 3 } else { r.between(4, 100) };
        let (mut a, mut b) = (vec![0u8; out], vec![0u8; out]);
        let ra = Ours::argon2id(params, &password, &salt, &secret, &ad, &mut a);
        let rb = Audited::argon2id(params, &password, &salt, &secret, &ad, &mut b);
        same(&format!("{params:?}, a salt of {}, {out} bytes out", salt.len()), (ra, &a), (rb, &b))
    });
}

#[test]
fn the_seed_replays() {
    // The same seed gives the same cases: what CRYPTO_SEED relies on.
    let (mut a, mut b) = (Random(42), Random(42));
    assert_eq!(a.bytes(100), b.bytes(100));
    assert_ne!(Random(1).next(), Random(2).next());
    let _ = Error::Length;
}

/// ECDH on P-256: a random secret and a peer's point (a random multiple
/// of the generator), now and then changed - a bit of the point, a secret
/// of 0, n or more - by both suites: the same shared secret, or both
/// refuse.
#[test]
fn p256_ecdh() {
    let n: [u8; 32] = [
        0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xbc, 0xe6, 0xfa, 0xad, 0xa7, 0x17, 0x9e, 0x84, 0xf3, 0xb9, 0xca, 0xc2, 0xfc, 0x63, 0x25, 0x51,
    ];
    differential("P-256 ECDH", rounds(), |r| {
        let Ok(mut peer) = Ours::p256_mul(&P256_G, &r.array::<32>()) else { return Ok(()) };
        let mut secret = r.array::<32>();
        match r.between(0, 5) {
            0 => peer[r.between(0, 63)] ^= 1 << r.between(0, 7),
            1 => secret = [0; 32],
            2 => secret = n,
            3 => secret = [0xff; 32],
            _ => {}
        }
        same("shared secret", Ours::p256_ecdh(&secret, &peer), Audited::p256_ecdh(&secret, &peer))
    });
}
