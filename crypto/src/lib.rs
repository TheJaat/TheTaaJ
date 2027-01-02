//! TheTaaJ's own cryptography (K176, Era 29): every algorithm written
//! here, to learn it, and checked three ways in the host tests - the
//! standards' own examples (FIPS 180-4 and 197, RFCs 4231, 5869, 7693,
//! 7748, 8032, 8439, 9106), Google's Wycheproof cases (the edge cases
//! that have broken real implementations), and a few hundred more cases
//! made by OpenSSL for the same inputs (`tools/vectors.py`).
//!
//! | Module | What |
//! |---|---|
//! | `sha2` | SHA-256, SHA-512 |
//! | `sha3` | SHA3-256, SHA3-512, SHAKE128, SHAKE256 (FIPS 202), for ML-KEM and ML-DSA |
//! | `sha1` | SHA-1: WPA2's, and for nothing new (broken for signatures) |
//! | `blake2` | BLAKE2b, BLAKE2s, keyed or not, any output length |
//! | `hmac`, `hkdf`, `pbkdf2` | HMAC, HKDF and PBKDF2 over any `Hash` |
//! | `cmac`, `ccm`, `keywrap` | AES-CMAC, AES-CCM, AES key wrap (802.11's, K218) |
//! | `chacha20`, `poly1305`, `chacha20poly1305` | RFC 8439's AEAD |
//! | `chacha20::hchacha20`, `chacha20poly1305::xseal`, `xopen` | XChaCha20-Poly1305 (draft-irtf-cfrg-xchacha-03), for WireGuard's cookie reply (wireguard-1) |
//! | `aes`, `gcm` | AES-128, -192, -256, and GCM over it |
//! | `x25519` | key agreement (RFC 7748) |
//! | `mlkem` | ML-KEM-768 (FIPS 203): post-quantum key encapsulation |
//! | `mldsa` | ML-DSA-65 (FIPS 204): post-quantum signatures, hedged or deterministic, and HashML-DSA |
//! | `p256` | NIST P-256 points and scalars, and the hash-to-curve map, for WPA3's SAE |
//! | `p384` | NIST P-384 points, for checking ECDSA signatures |
//! | `ecdsa`, `rsa` | signatures checked (FIPS 186-5, RFC 8017): P-256 ECDSA, RSA PKCS #1 v1.5 and PSS - public keys only |
//! | `ed25519` | signatures (RFC 8032) |
//! | `argon2` | Argon2id, for passwords (RFC 9106) |
//! | `suite` | one interface over both libraries: `Ours` and `Audited` |
//! | `audited` | Monocypher and BearSSL, with the `audited` feature (K177) |
//! | `c` | the C names, with the `c` feature: `include/taaj/crypto.h` |
//!
//! **Not yet for real secrets.** The Era's rule (the user's decision,
//! 2026-11-26): real secrets are protected by an audited library (K177)
//! until this one has also passed the differential tests (K178) and the
//! checks of constant time and wiping (K179); then it takes over, an
//! algorithm at a time (K180).
//!
//! Written for constant time all the same: no branch and no table
//! lookup on a secret. AES computes its S-box rather than look it up,
//! GHASH multiplies with masks, the curves swap with masks. Whether the
//! compiler kept it that way is K179's to check.
//!
//! `no_std`; `alloc` only for Argon2id's memory. No `unsafe` but the C
//! names' pointers, the calls into the audited libraries, `ct::wipe`, and
//! the CPU's own instructions (`hw`, K181).

#![cfg_attr(not(test), no_std)]
#![deny(unsafe_code)]

extern crate alloc;

pub mod aes;
pub mod argon2;
pub mod bench;
#[cfg(feature = "audited")]
#[allow(unsafe_code)]
pub mod audited;
pub mod blake2;
#[cfg(feature = "c")]
#[allow(unsafe_code)]
pub mod c;
pub mod chacha20;
#[cfg(feature = "audited")]
pub mod chosen;
pub mod ccm;
pub mod chacha20poly1305;
pub mod cmac;
pub mod ct;
pub mod ecdsa;
pub mod ed25519;
mod ed25519_table;
mod field25519;
pub mod gcm;
pub mod hkdf;
pub mod hmac;
// The CPU's instructions (K181): CPUID, and assembly called through
// pointers - the crate's third module with unsafe, each block with its
// reason.
#[allow(unsafe_code)]
pub mod hw;
pub mod keywrap;
// MD4, DES and MS-CHAPv2 (k218-auth-1): legacy, for PEAP and TTLS alone.
#[cfg(feature = "legacy")]
pub mod legacy;
pub mod mlkem;
pub mod mldsa;
mod montgomery;
pub mod p256;
pub mod p384;
pub mod pbkdf2;
pub mod poly1305;
pub mod rsa;
mod scalar25519;
pub mod sha1;
pub mod sha2;
pub mod sha3;
pub mod suite;
pub mod x25519;

#[cfg(feature = "audited")]
pub use audited::Audited;
#[cfg(feature = "audited")]
pub use chosen::Chosen;
pub use suite::{Ours, Suite};

/// What can go wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// A length the algorithm does not allow: a key, a nonce, an output.
    Length,
    /// The tag or the signature does not match: the data was changed, or
    /// was never made with this key. Nothing was decrypted.
    Forged,
    /// A public key or a point that is not one, or one that makes the
    /// result worthless (X25519's all-zero secret).
    BadKey,
    /// Argon2's parameters out of range.
    Parameters,
    /// Not here: a build the CPU cannot run (`audited::set_backend`).
    Unsupported,
    /// The memory the work takes could not be had (Argon2's): nothing
    /// was computed. Not the caller's input - asked again once there is
    /// room, it may succeed.
    Memory,
}

/// A hash function, for HMAC and HKDF to be built on.
pub trait Hash: Clone {
    /// Its block, in bytes: HMAC pads the key to it.
    const BLOCK: usize;
    /// Its output, in bytes.
    const OUTPUT: usize;
    fn new() -> Self;
    fn update(&mut self, data: &[u8]);
    /// The digest's first `out.len()` bytes (at most `OUTPUT`).
    fn finish_into(self, out: &mut [u8]);
}
