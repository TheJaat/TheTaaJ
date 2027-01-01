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

/// TAAJ_CRYPTO_HW=portable: the portable code, not the CPU's
/// instructions (K181, crate::hw) - so that `make` runs these tests both
/// ways. Called first by every test.
fn knob() {
    if std::env::var("TAAJ_CRYPTO_HW").as_deref() == Ok("portable") {
        crypto::hw::set_portable(true);
        assert_eq!(crypto::hw::features(), crypto::hw::Features::default());
    }
}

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
    knob();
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
        same(&format!("BLAKE2b, {out} bytes out, a key of {key_length}"), (ra, a), (rb, b))?;
        // BLAKE2s against HACL*'s (k180-2): the same, to 34.
        let (out, key_length) = (r.between(0, 34), r.between(0, 34));
        let key = r.bytes(key_length);
        let (mut a, mut b) = (vec![0u8; out], vec![0u8; out]);
        let (ra, rb) = (Ours::blake2s(&mut a, &key, &data), Audited::blake2s(&mut b, &key, &data));
        same(&format!("BLAKE2s, {out} bytes out, a key of {key_length}"), (ra, a), (rb, b))
    });
}

#[test]
fn hkdf() {
    knob();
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
    knob();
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

/// Bernstein's ChaCha20 and bare Poly1305 (ssh-1), the pieces of
/// SSH's chacha20-poly1305@openssh.com: counters near 2^32 too, where
/// ours has to carry into the counter's high word as Monocypher does.
#[test]
fn chacha20_djb_and_poly1305() {
    knob();
    differential("ChaCha20 (DJB) and Poly1305", rounds(), |r| {
        let (key, nonce) = (r.array::<32>(), r.array::<8>());
        let counter = match r.between(0, 3) {
            0 => r.between(0, 2) as u64,
            1 => 0xFFFF_FFFF - r.between(0, 3) as u64,
            2 => u64::MAX - r.between(0, 3) as u64,
            _ => r.next(),
        };
        let message = r.some();
        let (mut a, mut b) = (message.clone(), message.clone());
        Ours::chacha20_djb_xor(&key, &nonce, counter, &mut a);
        Audited::chacha20_djb_xor(&key, &nonce, counter, &mut b);
        same(&format!("xor from block {counter:#x}"), &a, &b)?;
        same("poly1305", Ours::poly1305(&key, &message), Audited::poly1305(&key, &message))
    });
}

#[test]
fn aes_gcm() {
    knob();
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
    knob();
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
    knob();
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
    knob();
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
    knob();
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
    knob();
    // The same seed gives the same cases: what CRYPTO_SEED relies on.
    let (mut a, mut b) = (Random(42), Random(42));
    assert_eq!(a.bytes(100), b.bytes(100));
    assert_ne!(Random(1).next(), Random(2).next());
    let _ = Error::Length;
}

/// OpenSSL's RSA and ECDSA signatures (tests/vectors/host-*.txt), each
/// changed at random - a bit of the signature, of the hash or of the key,
/// or nothing - and checked by both suites: the same answer each time.
#[test]
fn signatures() {
    knob();
    // ("-" is an empty field.)
    let hex = |text: &str| -> Vec<u8> { (0..text.len()).step_by(2).filter(|_| text != "-").map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect() };
    let mut cases = Vec::new();
    let mut key: Vec<Vec<u8>> = Vec::new();
    for file in [include_str!("vectors/host-rsa.txt"), include_str!("vectors/host-ecdsa-p256.txt"), include_str!("vectors/host-ecdsa-p384.txt")] {
        for line in file.lines().filter(|line| !line.is_empty()) {
            let fields: Vec<&str> = line.split(' ').collect();
            if fields[0] == "key" {
                key = fields[1..].iter().map(|field| hex(field)).collect();
            } else {
                let digest = match fields[1] {
                    "sha256" => crypto::rsa::Digest::Sha256,
                    "sha384" => crypto::rsa::Digest::Sha384,
                    _ => crypto::rsa::Digest::Sha512,
                };
                let hashed = digest.hash(&hex(fields[2]))[..digest.length()].to_vec();
                cases.push((fields[0].to_string(), key.clone(), digest, hashed, hex(fields[3])));
            }
        }
    }
    differential("RSA and ECDSA signatures", rounds(), |r| {
        let (kind, mut key, digest, mut hashed, mut signature) = cases[r.between(0, cases.len() - 1)].clone();
        let flip = |r: &mut Random, bytes: &mut Vec<u8>| {
            let at = r.between(0, bytes.len() - 1);
            bytes[at] ^= 1 << r.between(0, 7);
        };
        match r.between(0, 3) {
            0 => flip(r, &mut signature),
            1 => flip(r, &mut hashed),
            2 => {
                let which = r.between(0, key.len() - 1);
                flip(r, &mut key[which]);
            }
            _ => {}
        }
        let ours;
        let audited;
        if kind == "ecdsa" && key[0].len() == 32 {
            let public: [u8; 64] = [key[0].as_slice(), &key[1]].concat().try_into().unwrap();
            ours = Ours::ecdsa_p256_verify(&public, &hashed, &signature);
            audited = Audited::ecdsa_p256_verify(&public, &hashed, &signature);
        } else if kind == "ecdsa" {
            let public: [u8; 96] = [key[0].as_slice(), &key[1]].concat().try_into().unwrap();
            ours = Ours::ecdsa_p384_verify(&public, &hashed, &signature);
            audited = Audited::ecdsa_p384_verify(&public, &hashed, &signature);
        } else if kind == "pkcs1" {
            ours = Ours::rsa_pkcs1_verify(&key[0], &key[1], digest, &hashed, &signature);
            audited = Audited::rsa_pkcs1_verify(&key[0], &key[1], digest, &hashed, &signature);
        } else {
            ours = Ours::rsa_pss_verify(&key[0], &key[1], digest, &hashed, &signature);
            audited = Audited::rsa_pss_verify(&key[0], &key[1], digest, &hashed, &signature);
        }
        same(&kind, ours, audited)
    });
}

/// ECDSA signing on P-256: a random key and message, signed by both suites
/// - the same bytes, both nonces being RFC 6979's - and keys out of range
/// refused by both.
#[test]
fn ecdsa_p256_signing() {
    knob();
    differential("ECDSA P-256 signing", rounds(), |r| {
        let key = r.array::<32>();
        let digest = match r.between(0, 2) {
            0 => crypto::rsa::Digest::Sha256,
            1 => crypto::rsa::Digest::Sha384,
            _ => crypto::rsa::Digest::Sha512,
        };
        let message = r.some();
        let hashed = digest.hash(&message)[..digest.length()].to_vec();
        same("signature", Ours::ecdsa_p256_sign(&key, &hashed, digest), Audited::ecdsa_p256_sign(&key, &hashed, digest))
    });
    for key in [[0u8; 32], [0xff; 32]] {
        assert_eq!(Ours::ecdsa_p256_sign(&key, &[1; 32], crypto::rsa::Digest::Sha256), Audited::ecdsa_p256_sign(&key, &[1; 32], crypto::rsa::Digest::Sha256));
    }
}

/// ECDH on P-256: a random secret and a peer's point (a random multiple
/// of the generator), now and then changed - a bit of the point, a secret
/// of 0, n or more - by both suites: the same shared secret, or both
/// refuse.
#[test]
fn p256_ecdh() {
    knob();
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

/// ML-KEM-768 (mlkem-2), ours against mlkem-native: a random seed gives
/// both suites the same key pair; then each suite's encapsulation to the
/// key is decapsulated by the other (ours encapsulates, mlkem-native
/// decapsulates, and back), each giving the encapsulator's secret; and
/// now and then the ciphertext changed (a bit, a byte, all random: both
/// give the same implicit rejection key), or the key given a coefficient
/// of q or more (both refuse it).
#[test]
fn mlkem768() {
    knob();
    mlkem768_against::<crypto::audited::AuditedOn<{ crypto::audited::BASELINE }>>();
    if crypto::audited::avx2_usable() {
        mlkem768_against::<crypto::audited::AuditedOn<{ crypto::audited::AVX2 }>>();
    } else {
        eprintln!("mlkem768: no AVX2 here, its build not run");
    }
}

/// The above, against build `A` of the audited library (pq-avx2-1: the
/// baseline, and the AVX2 build where this CPU can run it).
fn mlkem768_against<A: Suite>() {
    use crypto::mlkem::CT;
    differential(&format!("ML-KEM-768 against {}", A::NAME), rounds(), |r| {
        let seed = r.array::<64>();
        let (dk_ours, mut ek) = Ours::mlkem768_keypair(&seed);
        let (dk_audited, ek_audited) = A::mlkem768_keypair(&seed);
        same("ek", &ek[..], &ek_audited[..])?;
        same("dk", &dk_ours.as_bytes()[..], &dk_audited.as_bytes()[..])?;
        let m = r.array::<32>();
        if r.between(0, 7) == 0 {
            // One of t's 3 x 256 12-bit coefficients (two in three
            // bytes; ρ follows them) set to q to 4095.
            let at = r.between(0, 3 * 256 - 1);
            let value = r.between(3329, 4095) as u16;
            let i = at / 2 * 3;
            if at % 2 == 0 {
                ek[i] = value as u8;
                ek[i + 1] = (ek[i + 1] & 0xf0) | (value >> 8) as u8;
            } else {
                ek[i + 1] = (ek[i + 1] & 0x0f) | ((value << 4) as u8);
                ek[i + 2] = (value >> 4) as u8;
            }
            let (ours, audited) = (Ours::mlkem768_encapsulate(&ek, &m), A::mlkem768_encapsulate(&ek, &m));
            if ours.is_ok() || audited.is_ok() {
                return Err(format!("a key with a coefficient of {value}: ours {:?}, audited {:?}", ours.is_ok(), audited.is_ok()));
            }
            return Ok(());
        }
        let (k_ours, mut c_ours) = Ours::mlkem768_encapsulate(&ek, &m).map_err(|e| format!("ours refused its key: {e:?}"))?;
        let (k_audited, mut c_audited) = A::mlkem768_encapsulate(&ek, &m).map_err(|e| format!("audited refused the key: {e:?}"))?;
        same("encapsulation", (&k_ours, &c_ours[..]), (&k_audited, &c_audited[..]))?;
        // Ours encapsulates, mlkem-native decapsulates; and back.
        same("ours to audited", k_ours, A::mlkem768_decapsulate(&dk_audited, &c_ours))?;
        same("audited to ours", Ours::mlkem768_decapsulate(&dk_ours, &c_audited), k_audited)?;
        let original = c_ours;
        let changed = match r.between(0, 3) {
            0 => {
                c_ours[r.between(0, CT - 1)] ^= 1 << r.between(0, 7);
                true
            }
            1 => {
                c_ours[r.between(0, CT - 1)] = r.next() as u8;
                true
            }
            2 => {
                c_ours = r.array::<CT>();
                true
            }
            _ => false,
        };
        if changed {
            c_audited = c_ours;
            let (ours, audited) = (Ours::mlkem768_decapsulate(&dk_ours, &c_ours), A::mlkem768_decapsulate(&dk_audited, &c_audited));
            same("a changed ciphertext", ours, audited)?;
            if ours == k_ours && c_ours != original {
                return Err("a changed ciphertext gave the real key".into());
            }
        }
        Ok(())
    });
}

/// ML-DSA-65 (mldsa-2), ours against mldsa-native: a random seed gives
/// both suites the same key pair; the same message, context and rnd (all
/// zeros half the time: the deterministic variant) give the same
/// signature; and each suite's signature is verified by the other (ours
/// signs, mldsa-native verifies, and back). Then a change - a bit of the
/// signature, the public key, the message or the context, or a signature
/// of random bytes - must be refused by both; and a context longer than
/// 255 bytes is refused by both, signing and verifying.
#[test]
fn mldsa65() {
    knob();
    mldsa65_against::<crypto::audited::AuditedOn<{ crypto::audited::BASELINE }>>();
    if crypto::audited::avx2_usable() {
        mldsa65_against::<crypto::audited::AuditedOn<{ crypto::audited::AVX2 }>>();
    } else {
        eprintln!("mldsa65: no AVX2 here, its build not run");
    }
}

/// The above, against build `A` of the audited library (pq-avx2-1: the
/// baseline, and the AVX2 build where this CPU can run it).
fn mldsa65_against<A: Suite>() {
    use crypto::mldsa::{PK, SIG};
    differential(&format!("ML-DSA-65 against {}", A::NAME), rounds(), |r| {
        let seed = r.array::<32>();
        let (key_ours, mut public) = Ours::mldsa65_keypair(&seed);
        let (key_audited, public_audited) = A::mldsa65_keypair(&seed);
        same("public key", &public[..], &public_audited[..])?;
        same("secret key", &key_ours.as_bytes()[..], &key_audited.as_bytes()[..])?;
        let size = r.between(0, 300);
        let mut message = r.bytes(size);
        let length = if r.between(0, 15) == 0 { r.between(256, 300) } else { r.between(0, 255) };
        let mut context = r.bytes(length);
        let random = if r.between(0, 1) == 0 { [0u8; 32] } else { r.array::<32>() };
        let ours = Ours::mldsa65_sign(&key_ours, &message, &context, &random);
        let audited = A::mldsa65_sign(&key_audited, &message, &context, &random);
        if length > 255 {
            same("signing in a long context", ours, audited)?;
            let signature = r.array::<SIG>();
            return same(
                "verifying in a long context",
                Ours::mldsa65_verify(&public, &message, &context, &signature),
                A::mldsa65_verify(&public, &message, &context, &signature),
            );
        }
        let ours = ours.map_err(|e| format!("ours refused to sign: {e:?}"))?;
        let audited = audited.map_err(|e| format!("audited refused to sign: {e:?}"))?;
        same("signature", &ours[..], &audited[..])?;
        // Ours signs, mldsa-native verifies; and back.
        same("ours to audited", A::mldsa65_verify(&public, &message, &context, &ours), Ok(()))?;
        same("audited to ours", Ours::mldsa65_verify(&public, &message, &context, &audited), Ok(()))?;
        let mut signature = ours;
        match r.between(0, 4) {
            0 => signature[r.between(0, SIG - 1)] ^= 1 << r.between(0, 7),
            1 => public[r.between(0, PK - 1)] ^= 1 << r.between(0, 7),
            2 => {
                if message.is_empty() {
                    message.push(0);
                } else {
                    let at = r.between(0, message.len() - 1);
                    message[at] ^= 1 << r.between(0, 7);
                }
            }
            3 => {
                if context.is_empty() || context.len() < 255 && r.between(0, 1) == 0 {
                    context.push(r.next() as u8);
                } else {
                    let at = r.between(0, context.len() - 1);
                    context[at] ^= 1 << r.between(0, 7);
                }
            }
            _ => signature = r.array::<SIG>(),
        }
        let (ours, audited) = (Ours::mldsa65_verify(&public, &message, &context, &signature), A::mldsa65_verify(&public, &message, &context, &signature));
        same("a change", ours, audited)?;
        same("a change refused", ours, Err(Error::Forged))
    });
}

/// K180: `Chosen` takes each algorithm from the library its table names.
/// Where the two give the same answers that cannot be seen from outside
/// (and needs no test: the answers are the same); where they differ, it
/// is ours or the audited one's, as the table says.
#[test]
fn chosen_takes_each_algorithm_from_its_table() {
    use crypto::Chosen;
    knob();
    // BLAKE2s: ours (k180-2). The two differ only past 4 GiB of data,
    // which HACL*'s 32-bit lengths refuse: not tried here (too big), so
    // what is checked is that Chosen gives what ours gives.
    let (mut a, mut b) = ([0u8; 32], [0u8; 32]);
    assert_eq!(Ours::blake2s(&mut a, b"k", b"abc"), Ok(()));
    assert_eq!(Chosen::blake2s(&mut b, b"k", b"abc"), Ok(()));
    assert_eq!(a, b);
    // Ed25519: ours. A public key that is no point: ours says BadKey,
    // the audited Forged.
    let signature = Ours::ed25519_sign(&[1; 32], b"m");
    let no_point = (2u8..=255)
        .map(|y| {
            let mut key = [0u8; 32];
            key[0] = y;
            key
        })
        .find(|key| Ours::ed25519_verify(key, b"m", &signature) == Err(Error::BadKey))
        .expect("a y with no x");
    assert_eq!(Audited::ed25519_verify(&no_point, b"m", &signature), Err(Error::Forged));
    assert_eq!(Chosen::ed25519_verify(&no_point, b"m", &signature), Err(Error::BadKey));
    // The rest give the same answers as both: a few, through Chosen.
    let mut r = Random(seed());
    for _ in 0..50 {
        let key: [u8; 32] = core::array::from_fn(|_| r.next() as u8);
        let mut data = vec![0u8; (r.next() % 300) as usize];
        data.iter_mut().for_each(|b| *b = r.next() as u8);
        assert_eq!(Chosen::sha256(&data), Audited::sha256(&data));
        assert_eq!(Chosen::hmac_sha512(&key, &data), Audited::hmac_sha512(&key, &data));
        let (mut a, mut b) = (data.clone(), data.clone());
        assert_eq!(Chosen::aes_gcm_seal(&key, &[7; 12], b"ad", &mut a), Audited::aes_gcm_seal(&key, &[7; 12], b"ad", &mut b));
        assert_eq!(a, b);
        assert_eq!(Chosen::x25519_public(&key), Audited::x25519_public(&key));
        assert_eq!(Chosen::ed25519_sign(&key, &data), Audited::ed25519_sign(&key, &data));
    }
}

/// K180's hibernate.rs part: hibernate seals its image through `Chosen`
/// now, where it used `Audited`. An image made by either must open with
/// the other - one made before the change opens after, and one made
/// after opens on a system that has not moved - so the key from the
/// passphrase and each record's seal must be the same bytes. Exactly
/// hibernate's calls: Argon2id at its cost (8 MiB, one pass, one lane),
/// a 16-byte salt, no secret, its label; ChaCha20-Poly1305 over a page.
#[test]
fn hibernate_images_open_with_either_suite() {
    use crypto::Chosen;
    knob();
    let seed = seed();
    let mut r = Random(seed);
    let params = Params { passes: 1, memory: 8 * 1024, lanes: 1 };
    for round in 0..3 {
        let passphrase: Vec<u8> = (0..(r.next() % 40)).map(|_| r.next() as u8).collect();
        let salt: [u8; 16] = core::array::from_fn(|_| r.next() as u8);
        let (mut chosen, mut audited) = ([0u8; 32], [0u8; 32]);
        assert_eq!(Chosen::argon2id(params, &passphrase, &salt, &[], b"TheTaaJ hibernate", &mut chosen), Ok(()));
        assert_eq!(Audited::argon2id(params, &passphrase, &salt, &[], b"TheTaaJ hibernate", &mut audited), Ok(()));
        assert_eq!(chosen, audited, "seed {seed} round {round}: the image's key differs");
        let key = chosen;
        let nonce: [u8; 12] = core::array::from_fn(|_| r.next() as u8);
        let aad: [u8; 24] = core::array::from_fn(|_| r.next() as u8);
        let page: Vec<u8> = (0..4096).map(|_| r.next() as u8).collect();
        // Sealed by one, opened by the other, both ways.
        let (mut by_chosen, mut by_audited) = (page.clone(), page.clone());
        let tag_chosen = Chosen::chacha20poly1305_seal(&key, &nonce, &aad, &mut by_chosen);
        let tag_audited = Audited::chacha20poly1305_seal(&key, &nonce, &aad, &mut by_audited);
        assert_eq!(tag_chosen, tag_audited, "seed {seed} round {round}: the tags differ");
        assert_eq!(by_chosen, by_audited, "seed {seed} round {round}: the sealed pages differ");
        let mut opened = by_audited.clone();
        assert_eq!(Chosen::chacha20poly1305_open(&key, &nonce, &aad, &mut opened, &tag_audited), Ok(()));
        assert_eq!(opened, page);
        let mut opened = by_chosen.clone();
        assert_eq!(Audited::chacha20poly1305_open(&key, &nonce, &aad, &mut opened, &tag_chosen), Ok(()));
        assert_eq!(opened, page);
        // A changed bit is refused by both: of the page, the tag, the aad.
        let at = (r.next() % 4096) as usize;
        let mut changed = by_chosen.clone();
        changed[at] ^= 1 << (r.next() % 8);
        assert!(Chosen::chacha20poly1305_open(&key, &nonce, &aad, &mut changed.clone(), &tag_chosen).is_err());
        assert!(Audited::chacha20poly1305_open(&key, &nonce, &aad, &mut changed, &tag_chosen).is_err());
        let mut tag = tag_chosen;
        tag[(r.next() % 16) as usize] ^= 1;
        assert!(Chosen::chacha20poly1305_open(&key, &nonce, &aad, &mut by_chosen.clone(), &tag).is_err());
        let mut other_aad = aad;
        other_aad[(r.next() % 24) as usize] ^= 1;
        assert!(Chosen::chacha20poly1305_open(&key, &nonce, &other_aad, &mut by_chosen.clone(), &tag_chosen).is_err());
    }
}
