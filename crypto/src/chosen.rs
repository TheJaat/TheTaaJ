//! The suite for real secrets (K180): each algorithm from the library
//! that has earned it. Era 29's rule (the user's, 2026-11-26): real
//! secrets used `Audited` until ours passed the standards' vectors,
//! Wycheproof, the differential tests (K178) and the constant-time and
//! wiping checks (K179); then ours takes over, one algorithm at a time,
//! each with its journal entry saying so. A program names `Chosen`, and
//! which library does what changes here, not in the program.
//!
//! The table (k180-1's journal entry has each one's evidence):
//!
//! | Algorithm                                   | From    |
//! |---------------------------------------------|---------|
//! | SHA-256, SHA-512, HMAC, HKDF                 | ours    |
//! | BLAKE2b                                      | ours    |
//! | BLAKE2s                                      | audited: neither audited library has it, so there is nothing to test ours against; Unsupported, as `Audited` |
//! | ChaCha20-Poly1305, ChaCha20 (Bernstein's), Poly1305 | ours |
//! | AES-GCM                                      | ours    |
//! | X25519                                       | ours    |
//! | Ed25519                                      | ours    |
//! | Argon2id                                     | ours    |
//! | P-256 (ECDH, ECDSA signing and verifying)    | ours    |
//! | P-384 ECDSA verifying, RSA verifying         | ours    |
//! | ML-KEM-768, ML-DSA-65                        | audited: mlkem-native and mldsa-native carry proofs - CBMC of their C's memory and type safety, HOL Light of their assembly's correctness and secret-independent timing (entries 790, 792). Ours passes every test, and a test is not a proof |
//!
//! Two differences a program can see, both ours being stricter or
//! saying more: Ed25519's verify answers BadKey, not Forged, for a
//! public key that is no point; and refuses a signature whose R is the
//! negative zero, which Monocypher takes (K177's recorded difference).

use crate::argon2::Params;
use crate::suite::{Ours, Suite};
use crate::{Audited, Error};

/// The suite for real secrets: see the table above.
pub struct Chosen;

impl Suite for Chosen {
    const NAME: &'static str = "chosen";

    fn sha256(data: &[u8]) -> [u8; 32] {
        Ours::sha256(data)
    }
    fn sha512(data: &[u8]) -> [u8; 64] {
        Ours::sha512(data)
    }
    fn blake2b(out: &mut [u8], key: &[u8], data: &[u8]) -> Result<(), Error> {
        Ours::blake2b(out, key, data)
    }
    fn blake2s(out: &mut [u8], key: &[u8], data: &[u8]) -> Result<(), Error> {
        Audited::blake2s(out, key, data)
    }
    fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
        Ours::hmac_sha256(key, data)
    }
    fn hmac_sha512(key: &[u8], data: &[u8]) -> [u8; 64] {
        Ours::hmac_sha512(key, data)
    }
    fn hkdf_sha256(salt: &[u8], ikm: &[u8], info: &[u8], okm: &mut [u8]) -> Result<(), Error> {
        Ours::hkdf_sha256(salt, ikm, info, okm)
    }
    fn hkdf_sha512(salt: &[u8], ikm: &[u8], info: &[u8], okm: &mut [u8]) -> Result<(), Error> {
        Ours::hkdf_sha512(salt, ikm, info, okm)
    }
    fn chacha20poly1305_seal(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], data: &mut [u8]) -> [u8; 16] {
        Ours::chacha20poly1305_seal(key, nonce, aad, data)
    }
    fn chacha20poly1305_open(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], data: &mut [u8], tag: &[u8; 16]) -> Result<(), Error> {
        Ours::chacha20poly1305_open(key, nonce, aad, data, tag)
    }
    fn chacha20_djb_xor(key: &[u8; 32], nonce: &[u8; 8], counter: u64, data: &mut [u8]) {
        Ours::chacha20_djb_xor(key, nonce, counter, data)
    }
    fn poly1305(key: &[u8; 32], data: &[u8]) -> [u8; 16] {
        Ours::poly1305(key, data)
    }
    fn aes_gcm_seal(key: &[u8], nonce: &[u8], aad: &[u8], data: &mut [u8]) -> Result<[u8; 16], Error> {
        Ours::aes_gcm_seal(key, nonce, aad, data)
    }
    fn aes_gcm_open(key: &[u8], nonce: &[u8], aad: &[u8], data: &mut [u8], tag: &[u8; 16]) -> Result<(), Error> {
        Ours::aes_gcm_open(key, nonce, aad, data, tag)
    }
    fn x25519(scalar: &[u8; 32], point: &[u8; 32]) -> [u8; 32] {
        Ours::x25519(scalar, point)
    }
    fn x25519_public(secret: &[u8; 32]) -> [u8; 32] {
        Ours::x25519_public(secret)
    }
    fn x25519_shared(secret: &[u8; 32], their_public: &[u8; 32]) -> Result<[u8; 32], Error> {
        Ours::x25519_shared(secret, their_public)
    }
    fn p256_mul(point: &[u8; 64], scalar: &[u8; 32]) -> Result<[u8; 64], Error> {
        Ours::p256_mul(point, scalar)
    }
    fn rsa_pkcs1_verify(modulus: &[u8], exponent: &[u8], digest: crate::rsa::Digest, hashed: &[u8], signature: &[u8]) -> Result<(), Error> {
        Ours::rsa_pkcs1_verify(modulus, exponent, digest, hashed, signature)
    }
    fn rsa_pss_verify(modulus: &[u8], exponent: &[u8], digest: crate::rsa::Digest, hashed: &[u8], signature: &[u8]) -> Result<(), Error> {
        Ours::rsa_pss_verify(modulus, exponent, digest, hashed, signature)
    }
    fn ecdsa_p256_verify(public: &[u8; 64], hashed: &[u8], signature: &[u8]) -> Result<(), Error> {
        Ours::ecdsa_p256_verify(public, hashed, signature)
    }
    fn ecdsa_p384_verify(public: &[u8; 96], hashed: &[u8], signature: &[u8]) -> Result<(), Error> {
        Ours::ecdsa_p384_verify(public, hashed, signature)
    }
    fn ecdsa_p256_sign(private: &[u8; 32], hashed: &[u8], digest: crate::rsa::Digest) -> Result<[u8; 64], Error> {
        Ours::ecdsa_p256_sign(private, hashed, digest)
    }
    fn p256_ecdh(secret: &[u8; 32], peer: &[u8; 64]) -> Result<[u8; 32], Error> {
        Ours::p256_ecdh(secret, peer)
    }
    fn p256_ecdh_uncompressed(secret: &[u8; 32], peer: &[u8; 65]) -> Result<[u8; 32], Error> {
        Ours::p256_ecdh_uncompressed(secret, peer)
    }
    fn ed25519_public(seed: &[u8; 32]) -> [u8; 32] {
        Ours::ed25519_public(seed)
    }
    fn ed25519_sign(seed: &[u8; 32], message: &[u8]) -> [u8; 64] {
        Ours::ed25519_sign(seed, message)
    }
    fn ed25519_verify(public: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> Result<(), Error> {
        Ours::ed25519_verify(public, message, signature)
    }
    fn argon2id(params: Params, password: &[u8], salt: &[u8], secret: &[u8], ad: &[u8], out: &mut [u8]) -> Result<(), Error> {
        Ours::argon2id(params, password, salt, secret, ad, out)
    }
    fn mlkem768_keypair(seed: &[u8; 64]) -> (crate::mlkem::DecapsulationKey, [u8; crate::mlkem::EK]) {
        Audited::mlkem768_keypair(seed)
    }
    fn mlkem768_encapsulate(ek: &[u8; crate::mlkem::EK], random: &[u8; 32]) -> Result<([u8; 32], [u8; crate::mlkem::CT]), Error> {
        Audited::mlkem768_encapsulate(ek, random)
    }
    fn mlkem768_decapsulate(dk: &crate::mlkem::DecapsulationKey, ciphertext: &[u8; crate::mlkem::CT]) -> [u8; 32] {
        Audited::mlkem768_decapsulate(dk, ciphertext)
    }
    fn mldsa65_keypair(seed: &[u8; 32]) -> (crate::mldsa::SigningKey, [u8; crate::mldsa::PK]) {
        Audited::mldsa65_keypair(seed)
    }
    fn mldsa65_sign(key: &crate::mldsa::SigningKey, message: &[u8], context: &[u8], random: &[u8; 32]) -> Result<[u8; crate::mldsa::SIG], Error> {
        Audited::mldsa65_sign(key, message, context, random)
    }
    fn mldsa65_verify(public: &[u8; crate::mldsa::PK], message: &[u8], context: &[u8], signature: &[u8; crate::mldsa::SIG]) -> Result<(), Error> {
        Audited::mldsa65_verify(public, message, context, signature)
    }
}
