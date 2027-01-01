//! One interface, two libraries (K177): a program or service written
//! against `Suite` uses ours (`Ours`, K176) or the audited ones beside
//! it (`Audited`: Monocypher and BearSSL, with the `audited` feature)
//! by naming one type - `fn seal_note<S: Suite>(..)`, then
//! `seal_note::<Audited>(..)`.
//!
//! The Era's rule (the user's decision, 2026-11-26): real secrets use
//! `Audited` until ours has passed the differential tests (K178) and the
//! constant-time checks (K179), and takes over one algorithm at a time
//! (K180). Real secrets now use the third, `Chosen` (k180-1): each
//! algorithm from the library its table names. The C names: `taaj_*`
//! are ours, `taaj_audited_*` the audited ones (c.rs).
//!
//! Every function means what the same-named one in its module means,
//! with the same refusals: see `sha2`, `blake2`, `hmac`, `hkdf`,
//! `chacha20poly1305`, `gcm`, `x25519`, `ed25519`, `argon2`.

use crate::argon2::Params;
use crate::Error;

pub trait Suite {
    /// Which, for a test's message.
    const NAME: &'static str;

    fn sha256(data: &[u8]) -> [u8; 32];
    fn sha512(data: &[u8]) -> [u8; 64];
    /// Output 1 to 64 bytes, key at most 64.
    fn blake2b(out: &mut [u8], key: &[u8], data: &[u8]) -> Result<(), Error>;
    /// Output 1 to 32 bytes, key at most 32. Audited: HACL*'s (k180-2),
    /// which refuses more than 4 GiB of data (its lengths are 32-bit).
    fn blake2s(out: &mut [u8], key: &[u8], data: &[u8]) -> Result<(), Error>;
    fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32];
    fn hmac_sha512(key: &[u8], data: &[u8]) -> [u8; 64];
    /// SHA-384 (FIPS 180-4), and HMAC over it: TLS 1.2's PRF and
    /// transcript hash for its *_SHA384 suites (tls12-1). This crate's
    /// own in every suite - `Chosen`'s table takes SHA-2 and HMAC from
    /// ours already; the audited suite's BearSSL SHA-384 is not wired.
    fn sha384(data: &[u8]) -> [u8; 48] {
        crate::sha2::sha384(data)
    }
    fn hmac_sha384(key: &[u8], data: &[u8]) -> [u8; 48] {
        let mut out = [0u8; 48];
        crate::hmac::hmac::<crate::sha2::Sha384>(key, data, &mut out);
        out
    }
    /// At most 255 outputs of the hash, else Length.
    fn hkdf_sha256(salt: &[u8], ikm: &[u8], info: &[u8], okm: &mut [u8]) -> Result<(), Error>;
    fn hkdf_sha512(salt: &[u8], ikm: &[u8], info: &[u8], okm: &mut [u8]) -> Result<(), Error>;
    fn chacha20poly1305_seal(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], data: &mut [u8]) -> [u8; 16];
    /// Forged, and `data` as it came, if the tag is wrong.
    fn chacha20poly1305_open(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], data: &mut [u8], tag: &[u8; 16]) -> Result<(), Error>;
    /// Bernstein's ChaCha20 (8-byte nonce, 64-bit block counter), the
    /// stream xored into `data` from block `counter` on; SSH's
    /// chacha20-poly1305@openssh.com is built from it and `poly1305`.
    fn chacha20_djb_xor(key: &[u8; 32], nonce: &[u8; 8], counter: u64, data: &mut [u8]);
    /// Poly1305 (RFC 8439 2.5) of `data` under a one-time key.
    fn poly1305(key: &[u8; 32], data: &[u8]) -> [u8; 16];
    /// A 16-, 24- or 32-byte key and a nonce of any length but 0.
    fn aes_gcm_seal(key: &[u8], nonce: &[u8], aad: &[u8], data: &mut [u8]) -> Result<[u8; 16], Error>;
    fn aes_gcm_open(key: &[u8], nonce: &[u8], aad: &[u8], data: &mut [u8], tag: &[u8; 16]) -> Result<(), Error>;
    /// RFC 7748's function: the result may be zero.
    fn x25519(scalar: &[u8; 32], point: &[u8; 32]) -> [u8; 32];
    fn x25519_public(secret: &[u8; 32]) -> [u8; 32];
    /// P-256: `scalar` (big-endian, below the group's order) times the
    /// point x || y. BadKey if the point is not on the curve, the scalar
    /// not below the order, or the result the identity.
    fn p256_mul(point: &[u8; 64], scalar: &[u8; 32]) -> Result<[u8; 64], Error>;
    /// RSA PKCS #1 v1.5 (RFC 8017 8.2.2): `signature` by the key (modulus,
    /// exponent: big-endian) over a message whose `digest` hash is
    /// `hashed`. BadKey for a key outside 2048 to 4096 bits (or an even
    /// one, or an exponent of more than 32 bits); Forged for a signature
    /// that does not check.
    fn rsa_pkcs1_verify(modulus: &[u8], exponent: &[u8], digest: crate::rsa::Digest, hashed: &[u8], signature: &[u8]) -> Result<(), Error>;
    /// RSA-PSS (RFC 8017 8.1.2), MGF1 with the same hash, a salt of the
    /// hash's length (TLS 1.3's `rsa_pss_rsae_*`).
    fn rsa_pss_verify(modulus: &[u8], exponent: &[u8], digest: crate::rsa::Digest, hashed: &[u8], signature: &[u8]) -> Result<(), Error>;
    /// ECDSA on P-256: the DER `signature` by the key x || y over a
    /// message whose hash is `hashed`. BadKey for a key not on the curve.
    fn ecdsa_p256_verify(public: &[u8; 64], hashed: &[u8], signature: &[u8]) -> Result<(), Error>;
    /// ECDSA on P-256, signed with the private key (32 bytes, 1 to n - 1):
    /// r || s over a message whose `digest` hash is `hashed`, the nonce
    /// RFC 6979's under the same hash - so both suites give the same bytes.
    fn ecdsa_p256_sign(private: &[u8; 32], hashed: &[u8], digest: crate::rsa::Digest) -> Result<[u8; 64], Error>;
    /// ECDSA on P-384, as `ecdsa_p256_verify`; the key x || y, 96 bytes.
    fn ecdsa_p384_verify(public: &[u8; 96], hashed: &[u8], signature: &[u8]) -> Result<(), Error>;
    /// ECDH on P-256: the shared secret, x of `secret` times the peer's
    /// point x || y. BadKey for a point not on the curve, a secret not in 1
    /// to n - 1, or an identity product.
    fn p256_ecdh(secret: &[u8; 32], peer: &[u8; 64]) -> Result<[u8; 32], Error>;
    /// `p256_ecdh` with the peer's point in SEC 1's uncompressed form,
    /// `04 || x || y` - TLS 1.3's P-256 key share (RFC 8446, 4.2.8.2),
    /// which allows no other. BadKey for any other prefix (tls-4).
    fn p256_ecdh_uncompressed(secret: &[u8; 32], peer: &[u8; 65]) -> Result<[u8; 32], Error> {
        let (prefix, point) = peer.split_first().ok_or(Error::BadKey)?;
        if *prefix != 4 {
            return Err(Error::BadKey);
        }
        Self::p256_ecdh(secret, point.try_into().map_err(|_| Error::BadKey)?)
    }
    /// BadKey for an all-zero result.
    fn x25519_shared(secret: &[u8; 32], their_public: &[u8; 32]) -> Result<[u8; 32], Error> {
        let shared = Self::x25519(secret, their_public);
        if crate::ct::equal(&shared, &[0; 32]) {
            return Err(Error::BadKey);
        }
        Ok(shared)
    }
    fn ed25519_public(seed: &[u8; 32]) -> [u8; 32];
    fn ed25519_sign(seed: &[u8; 32], message: &[u8]) -> [u8; 64];
    /// Forged, or BadKey for a key that is no point - ours; the audited
    /// libraries say Forged for both (Monocypher's check says only no).
    fn ed25519_verify(public: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> Result<(), Error>;
    fn argon2id(params: Params, password: &[u8], salt: &[u8], secret: &[u8], ad: &[u8], out: &mut [u8]) -> Result<(), Error>;
    /// ML-KEM-768 (FIPS 203, mlkem-1): a key pair from 64 random bytes.
    /// Ours in both suites: neither audited library has ML-KEM. TLS
    /// uses it only beside X25519 (X25519MLKEM768), whose secret the
    /// audited suite still makes - the hybrid is as strong as the
    /// stronger of the two.
    fn mlkem768_keypair(seed: &[u8; 64]) -> (crate::mlkem::DecapsulationKey, [u8; crate::mlkem::EK]) {
        crate::mlkem::keypair(seed)
    }
    /// The shared secret and the ciphertext for `ek`, from 32 random
    /// bytes; BadKey if `ek` fails FIPS 203's check.
    fn mlkem768_encapsulate(ek: &[u8; crate::mlkem::EK], random: &[u8; 32]) -> Result<([u8; 32], [u8; crate::mlkem::CT]), Error> {
        crate::mlkem::encapsulate(ek, random).ok_or(Error::BadKey)
    }
    /// The shared secret in `ciphertext`; for one that was not made for
    /// this key, the implicit rejection's (never an error).
    fn mlkem768_decapsulate(dk: &crate::mlkem::DecapsulationKey, ciphertext: &[u8; crate::mlkem::CT]) -> [u8; 32] {
        crate::mlkem::decapsulate(dk, ciphertext)
    }
    /// ML-DSA-65 (FIPS 204, mldsa-1): a signing key and its public key
    /// from 32 random bytes (ξ).
    fn mldsa65_keypair(seed: &[u8; 32]) -> (crate::mldsa::SigningKey, [u8; crate::mldsa::PK]) {
        crate::mldsa::keypair(seed)
    }
    /// `message` signed in `context` (at most 255 bytes, else Length).
    /// `random` is FIPS 204's rnd: 32 random bytes for the hedged
    /// signature, zeros for the deterministic one.
    fn mldsa65_sign(key: &crate::mldsa::SigningKey, message: &[u8], context: &[u8], random: &[u8; 32]) -> Result<[u8; crate::mldsa::SIG], Error> {
        crate::mldsa::sign(key, message, context, random).ok_or(Error::Length)
    }
    /// Forged unless `signature` is `public`'s, on `message` in `context`.
    fn mldsa65_verify(public: &[u8; crate::mldsa::PK], message: &[u8], context: &[u8], signature: &[u8; crate::mldsa::SIG]) -> Result<(), Error> {
        if crate::mldsa::verify(public, message, context, signature) {
            Ok(())
        } else {
            Err(Error::Forged)
        }
    }
}

/// This crate's own (K176).
pub struct Ours;

impl Suite for Ours {
    const NAME: &'static str = "ours";

    fn sha256(data: &[u8]) -> [u8; 32] {
        crate::sha2::sha256(data)
    }
    fn sha512(data: &[u8]) -> [u8; 64] {
        crate::sha2::sha512(data)
    }
    fn blake2b(out: &mut [u8], key: &[u8], data: &[u8]) -> Result<(), Error> {
        crate::blake2::blake2b(out, key, data)
    }
    fn blake2s(out: &mut [u8], key: &[u8], data: &[u8]) -> Result<(), Error> {
        crate::blake2::blake2s(out, key, data)
    }
    fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
        crate::hmac::hmac_sha256(key, data)
    }
    fn hmac_sha512(key: &[u8], data: &[u8]) -> [u8; 64] {
        crate::hmac::hmac_sha512(key, data)
    }
    fn hkdf_sha256(salt: &[u8], ikm: &[u8], info: &[u8], okm: &mut [u8]) -> Result<(), Error> {
        crate::hkdf::hkdf::<crate::sha2::Sha256>(salt, ikm, info, okm)
    }
    fn hkdf_sha512(salt: &[u8], ikm: &[u8], info: &[u8], okm: &mut [u8]) -> Result<(), Error> {
        crate::hkdf::hkdf::<crate::sha2::Sha512>(salt, ikm, info, okm)
    }
    fn chacha20poly1305_seal(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], data: &mut [u8]) -> [u8; 16] {
        crate::chacha20poly1305::seal(key, nonce, aad, data)
    }
    fn chacha20poly1305_open(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], data: &mut [u8], tag: &[u8; 16]) -> Result<(), Error> {
        crate::chacha20poly1305::open(key, nonce, aad, data, tag)
    }
    fn chacha20_djb_xor(key: &[u8; 32], nonce: &[u8; 8], counter: u64, data: &mut [u8]) {
        crate::chacha20::xor_djb(key, nonce, counter, data)
    }
    fn poly1305(key: &[u8; 32], data: &[u8]) -> [u8; 16] {
        crate::poly1305::poly1305(key, data)
    }
    fn aes_gcm_seal(key: &[u8], nonce: &[u8], aad: &[u8], data: &mut [u8]) -> Result<[u8; 16], Error> {
        crate::gcm::AesGcm::new(key)?.seal(nonce, aad, data)
    }
    fn aes_gcm_open(key: &[u8], nonce: &[u8], aad: &[u8], data: &mut [u8], tag: &[u8; 16]) -> Result<(), Error> {
        crate::gcm::AesGcm::new(key)?.open(nonce, aad, data, tag)
    }
    fn x25519(scalar: &[u8; 32], point: &[u8; 32]) -> [u8; 32] {
        crate::x25519::x25519(scalar, point)
    }
    fn x25519_public(secret: &[u8; 32]) -> [u8; 32] {
        crate::x25519::public(secret)
    }
    fn p256_mul(point: &[u8; 64], scalar: &[u8; 32]) -> Result<[u8; 64], Error> {
        let point = crate::p256::EcPoint::from_bytes(point).ok_or(Error::BadKey)?;
        let scalar = crate::p256::Scalar::from_bytes(scalar).ok_or(Error::BadKey)?;
        point.multiply(&scalar).to_bytes().ok_or(Error::BadKey)
    }
    fn rsa_pkcs1_verify(modulus: &[u8], exponent: &[u8], digest: crate::rsa::Digest, hashed: &[u8], signature: &[u8]) -> Result<(), Error> {
        crate::rsa::PublicKey::new(modulus, exponent)?.verify_pkcs1(digest, hashed, signature)
    }
    fn rsa_pss_verify(modulus: &[u8], exponent: &[u8], digest: crate::rsa::Digest, hashed: &[u8], signature: &[u8]) -> Result<(), Error> {
        crate::rsa::PublicKey::new(modulus, exponent)?.verify_pss(digest, hashed, signature)
    }
    fn ecdsa_p256_verify(public: &[u8; 64], hashed: &[u8], signature: &[u8]) -> Result<(), Error> {
        crate::ecdsa::verify_p256(public, hashed, signature)
    }
    fn ecdsa_p384_verify(public: &[u8; 96], hashed: &[u8], signature: &[u8]) -> Result<(), Error> {
        crate::ecdsa::verify_p384(public, hashed, signature)
    }
    fn ecdsa_p256_sign(private: &[u8; 32], hashed: &[u8], digest: crate::rsa::Digest) -> Result<[u8; 64], Error> {
        crate::ecdsa::sign_p256(private, hashed, digest)
    }
    fn p256_ecdh(secret: &[u8; 32], peer: &[u8; 64]) -> Result<[u8; 32], Error> {
        crate::p256::ecdh(secret, peer).ok_or(Error::BadKey)
    }
    fn p256_ecdh_uncompressed(secret: &[u8; 32], peer: &[u8; 65]) -> Result<[u8; 32], Error> {
        crate::p256::ecdh_uncompressed(secret, peer).ok_or(Error::BadKey)
    }
    fn ed25519_public(seed: &[u8; 32]) -> [u8; 32] {
        crate::ed25519::public(seed)
    }
    fn ed25519_sign(seed: &[u8; 32], message: &[u8]) -> [u8; 64] {
        crate::ed25519::sign(seed, message)
    }
    fn ed25519_verify(public: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> Result<(), Error> {
        crate::ed25519::verify(public, message, signature)
    }
    fn argon2id(params: Params, password: &[u8], salt: &[u8], secret: &[u8], ad: &[u8], out: &mut [u8]) -> Result<(), Error> {
        crate::argon2::argon2id(params, password, salt, secret, ad, out)
    }
}
