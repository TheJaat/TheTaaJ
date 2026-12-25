//! The audited libraries beside ours (K177): Monocypher 4.0.3 and the
//! parts of BearSSL 0.6 the crate uses (ports/monocypher, ports/bearssl;
//! their UPSTREAM files say what was copied and from where), compiled by
//! tools/crypto-c.sh and reached through c/audited.c's flat interface.
//!
//! | Algorithm | From |
//! |---|---|
//! | SHA-256, HMAC-SHA-256, HKDF-SHA-256, AES-GCM | BearSSL (`aes_ct64`, `ghash_ctmul64`) |
//! | SHA-512, HMAC-SHA-512, HKDF-SHA-512, BLAKE2b, ChaCha20-Poly1305, X25519, Ed25519, Argon2id | Monocypher |
//! | P-256 (multiplying a point by a scalar; ECDH) | BearSSL (`ec_p256_m31`) |
//! | RSA PKCS #1 v1.5, ECDSA P-256 and P-384 checked | BearSSL (`rsa_i31`, `ecdsa_i31` over `ec_p256_m31` and `ec_prime_i31`); the DER of ECDSA's signature read by ours |
//! | ECDSA P-256 signed (RFC 6979) | BearSSL (`ecdsa_i31_sign_raw`, `hmac_drbg`) |
//! | RSA-PSS checked | BearSSL's RSA (`rsa_i31_public`), the PSS block read by ours (BearSSL 0.6 has none) |
//! | BLAKE2s | HACL\* (k180-2, ports/hacl-blake2s): formally verified, from CPython 3.14.4's Modules/_hacl - neither Monocypher nor BearSSL has BLAKE2s |
//! | ML-KEM-768 | mlkem-native (mlkem-2, ports/mlkem-native): the native AArch64 backends there; on x86_64 its AVX2 backends where the CPU has AVX2 and the kernel saves YMM, else the portable C (pq-avx2-1; `mlkem_backend`) |
//! | ML-DSA-65 | mldsa-native (mldsa-2, ports/mldsa-native): the same choice of backends (`mldsa_backend`) |
//!
//! **Two builds on x86_64** (pq-avx2-1). crypto-c.sh compiles mlkem-native
//! and mldsa-native twice there: portable, and with -mavx2 under the
//! prefixes `taaj_mlkem_avx2_` and `taaj_mldsa_avx2_`. The second's C is
//! vectorised by the compiler as well as its assembly, so it must not
//! run on a CPU without AVX2. The choice is made once, at the first call
//! (`backend`): AVX2 if CPUID says the CPU has it and the kernel turned
//! on XSAVE (OSXSAVE), and XGETBV says the kernel saves the YMM registers
//! (XCR0's SSE and AVX bits). `set_backend` changes it, to test; nothing
//! is kept between calls, so either build may follow the other.
//! `AuditedOn<BASELINE>` and `AuditedOn<AVX2>` are the suite with one
//! build named, for the tests.
//!
//! The lengths each refuses are checked here, before C is called, so
//! that both suites refuse the same things - the libraries assume their
//! callers are right.

use alloc::vec::Vec;

use crate::argon2::Params;
use crate::suite::Suite;
use crate::Error;
#[link(name = "taaj_audited", kind = "static")] // tools/crypto-c.sh's, build/crypto-c/KIND (crypto/Cargo.toml)
extern "C" {
    fn __taaj_audited_sha256(out: *mut u8, data: *const u8, length: usize);
    fn __taaj_audited_sha512(out: *mut u8, data: *const u8, length: usize);
    fn __taaj_audited_blake2b(out: *mut u8, out_length: usize, key: *const u8, key_length: usize, data: *const u8, length: usize) -> i32;
    fn __taaj_audited_blake2s(out: *mut u8, out_length: usize, key: *const u8, key_length: usize, data: *const u8, length: usize) -> i32;
    fn __taaj_audited_hmac_sha256(out: *mut u8, key: *const u8, key_length: usize, data: *const u8, length: usize);
    fn __taaj_audited_hmac_sha512(out: *mut u8, key: *const u8, key_length: usize, data: *const u8, length: usize);
    fn __taaj_audited_hkdf_sha256(out: *mut u8, out_length: usize, salt: *const u8, salt_length: usize, ikm: *const u8, ikm_length: usize, info: *const u8, info_length: usize) -> i32;
    fn __taaj_audited_hkdf_sha512(out: *mut u8, out_length: usize, salt: *const u8, salt_length: usize, ikm: *const u8, ikm_length: usize, info: *const u8, info_length: usize) -> i32;
    fn __taaj_audited_chacha20poly1305_seal(key: *const u8, nonce: *const u8, aad: *const u8, aad_length: usize, data: *mut u8, length: usize, tag: *mut u8);
    fn __taaj_audited_chacha20poly1305_open(key: *const u8, nonce: *const u8, aad: *const u8, aad_length: usize, data: *mut u8, length: usize, tag: *const u8) -> i32;
    fn __taaj_audited_chacha20_djb(key: *const u8, nonce: *const u8, counter: u64, data: *mut u8, length: usize);
    fn __taaj_audited_poly1305(tag: *mut u8, key: *const u8, data: *const u8, length: usize);
    fn __taaj_audited_aes_gcm_seal(key: *const u8, key_length: usize, nonce: *const u8, nonce_length: usize, aad: *const u8, aad_length: usize, data: *mut u8, length: usize, tag: *mut u8) -> i32;
    fn __taaj_audited_aes_gcm_open(key: *const u8, key_length: usize, nonce: *const u8, nonce_length: usize, aad: *const u8, aad_length: usize, data: *mut u8, length: usize, tag: *const u8) -> i32;
    fn __taaj_audited_x25519_raw(out: *mut u8, scalar: *const u8, point: *const u8);
    fn __taaj_audited_x25519_public(out: *mut u8, secret: *const u8);
    fn __taaj_audited_p256_mul(point: *mut u8, scalar: *const u8) -> i32;
    fn __taaj_audited_rsa_pkcs1_vrfy(n: *const u8, n_length: usize, e: *const u8, e_length: usize, signature: *const u8, length: usize, hash: i32, hash_out: *mut u8, hash_length: usize) -> i32;
    fn __taaj_audited_rsa_public(x: *mut u8, length: usize, n: *const u8, n_length: usize, e: *const u8, e_length: usize) -> i32;
    fn __taaj_audited_ecdsa_p256_vrfy(hash: *const u8, hash_length: usize, point: *const u8, signature: *const u8) -> i32;
    fn __taaj_audited_ecdsa_p384_vrfy(hash: *const u8, hash_length: usize, point: *const u8, signature: *const u8) -> i32;
    fn __taaj_audited_ecdsa_p256_sign(signature: *mut u8, key: *const u8, hash: *const u8, which: i32) -> usize;
    fn __taaj_audited_ed25519_public(out: *mut u8, seed: *const u8);
    fn __taaj_audited_ed25519_sign(signature: *mut u8, seed: *const u8, message: *const u8, length: usize);
    fn __taaj_audited_ed25519_verify(signature: *const u8, public: *const u8, message: *const u8, length: usize) -> i32;
    // mlkem-native's deterministic API (mlkem-2), named by
    // crypto/c/mlkem_config.h; 0 for success.
    fn taaj_mlkem_keypair_derand(pk: *mut u8, sk: *mut u8, coins: *const u8) -> i32;
    fn taaj_mlkem_enc_derand(ct: *mut u8, ss: *mut u8, pk: *const u8, coins: *const u8) -> i32;
    fn taaj_mlkem_dec(ss: *mut u8, ct: *const u8, sk: *const u8) -> i32;
    // mldsa-native's deterministic API (mldsa-2), named by
    // crypto/c/mldsa_config.h; 0 for success.
    fn taaj_mldsa_keypair_internal(pk: *mut u8, sk: *mut u8, seed: *const u8) -> i32;
    fn taaj_mldsa_signature_internal(sig: *mut u8, m: *const u8, mlen: usize, pre: *const u8, prelen: usize, rnd: *const u8, sk: *const u8, externalmu: i32) -> i32;
    // No length for the signature: it is MLDSA_BYTES, from its type.
    fn taaj_mldsa_verify(sig: *const u8, m: *const u8, mlen: usize, ctx: *const u8, ctxlen: usize, pk: *const u8) -> i32;
    fn taaj_mldsa_prepare_domain_separation_prefix(prefix: *mut u8, ph: *const u8, phlen: usize, ctx: *const u8, ctxlen: usize, hashalg: i32) -> usize;
    #[allow(clippy::too_many_arguments)]
    fn __taaj_audited_argon2id(
        out: *mut u8,
        out_length: u32,
        work: *mut u64,
        passes: u32,
        memory_kib: u32,
        lanes: u32,
        password: *const u8,
        password_length: u32,
        salt: *const u8,
        salt_length: u32,
        secret: *const u8,
        secret_length: u32,
        ad: *const u8,
        ad_length: u32,
    );
}

/// Big-endian bytes without their leading zeros.
fn strip(bytes: &[u8]) -> &[u8] {
    &bytes[bytes.iter().take_while(|&&b| b == 0).count()..]
}

fn status(code: i32, error: Error) -> Result<(), Error> {
    if code == 0 {
        Ok(())
    } else {
        Err(error)
    }
}

#[cfg(target_arch = "x86_64")]
extern "C" {
    // The AVX2 build of each (pq-avx2-1): the same functions, prefixed
    // by crypto/c/mlkem_config.h and mldsa_config.h with TAAJ_PQ_AVX2.
    fn taaj_mlkem_avx2_keypair_derand(pk: *mut u8, sk: *mut u8, coins: *const u8) -> i32;
    fn taaj_mlkem_avx2_enc_derand(ct: *mut u8, ss: *mut u8, pk: *const u8, coins: *const u8) -> i32;
    fn taaj_mlkem_avx2_dec(ss: *mut u8, ct: *const u8, sk: *const u8) -> i32;
    fn taaj_mldsa_avx2_keypair_internal(pk: *mut u8, sk: *mut u8, seed: *const u8) -> i32;
    fn taaj_mldsa_avx2_signature_internal(sig: *mut u8, m: *const u8, mlen: usize, pre: *const u8, prelen: usize, rnd: *const u8, sk: *const u8, externalmu: i32) -> i32;
    fn taaj_mldsa_avx2_verify(sig: *const u8, m: *const u8, mlen: usize, ctx: *const u8, ctxlen: usize, pk: *const u8) -> i32;
    fn taaj_mldsa_avx2_prepare_domain_separation_prefix(prefix: *mut u8, ph: *const u8, phlen: usize, ctx: *const u8, ctxlen: usize, hashalg: i32) -> usize;
}

/// Monocypher, BearSSL, mlkem-native and mldsa-native, with the build of
/// the last two named by `B`: AUTO (the one `backend` chose), BASELINE
/// or AVX2.
pub struct AuditedOn<const B: u8>;

/// The suite: Monocypher, BearSSL, mlkem-native and mldsa-native, the
/// build of the last two chosen for this CPU.
pub type Audited = AuditedOn<AUTO>;

/// `AuditedOn`'s builds: the one chosen (`backend`); the baseline - the
/// portable C on x86_64, the Neon backends on AArch64; the AVX2 one,
/// x86_64 only (a panic where it is not usable, rather than a fault).
pub const AUTO: u8 = 0;
pub const BASELINE: u8 = 1;
pub const AVX2: u8 = 2;

/// mlkem-native's and mldsa-native's builds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Baseline,
    Avx2,
}

/// One build's functions.
struct Pq {
    mlkem: &'static str,
    mldsa: &'static str,
    kem_keypair: unsafe extern "C" fn(*mut u8, *mut u8, *const u8) -> i32,
    kem_enc: unsafe extern "C" fn(*mut u8, *mut u8, *const u8, *const u8) -> i32,
    kem_dec: unsafe extern "C" fn(*mut u8, *const u8, *const u8) -> i32,
    dsa_keypair: unsafe extern "C" fn(*mut u8, *mut u8, *const u8) -> i32,
    dsa_sign: unsafe extern "C" fn(*mut u8, *const u8, usize, *const u8, usize, *const u8, *const u8, i32) -> i32,
    dsa_verify: unsafe extern "C" fn(*const u8, *const u8, usize, *const u8, usize, *const u8) -> i32,
    dsa_prefix: unsafe extern "C" fn(*mut u8, *const u8, usize, *const u8, usize, i32) -> usize,
}

static BASELINE_PQ: Pq = Pq {
    mlkem: if cfg!(target_arch = "aarch64") { "mlkem-native, native AArch64 (Neon)" } else { "mlkem-native, portable C" },
    mldsa: if cfg!(target_arch = "aarch64") { "mldsa-native, native AArch64 (Neon)" } else { "mldsa-native, portable C" },
    kem_keypair: taaj_mlkem_keypair_derand,
    kem_enc: taaj_mlkem_enc_derand,
    kem_dec: taaj_mlkem_dec,
    dsa_keypair: taaj_mldsa_keypair_internal,
    dsa_sign: taaj_mldsa_signature_internal,
    dsa_verify: taaj_mldsa_verify,
    dsa_prefix: taaj_mldsa_prepare_domain_separation_prefix,
};

#[cfg(target_arch = "x86_64")]
static AVX2_PQ: Pq = Pq {
    mlkem: "mlkem-native, AVX2",
    mldsa: "mldsa-native, AVX2",
    kem_keypair: taaj_mlkem_avx2_keypair_derand,
    kem_enc: taaj_mlkem_avx2_enc_derand,
    kem_dec: taaj_mlkem_avx2_dec,
    dsa_keypair: taaj_mldsa_avx2_keypair_internal,
    dsa_sign: taaj_mldsa_avx2_signature_internal,
    dsa_verify: taaj_mldsa_avx2_verify,
    dsa_prefix: taaj_mldsa_avx2_prepare_domain_separation_prefix,
};

/// Whether the AVX2 build may run here: the CPU has AVX and AVX2
/// (CPUID 1 ECX bit 28, CPUID 7 EBX bit 5); the kernel turned XSAVE on
/// (OSXSAVE, CPUID 1 ECX bit 27, so XGETBV may be asked); and it saves
/// the SSE and AVX registers across switches (XCR0 bits 1 and 2) - else
/// a switch would lose the upper halves of YMM in the middle of an NTT.
#[cfg(target_arch = "x86_64")]
pub fn avx2_usable() -> bool {
    use core::arch::x86_64::{__cpuid, __cpuid_count};
    const OSXSAVE: u32 = 1 << 27;
    const AVX: u32 = 1 << 28;
    const AVX2: u32 = 1 << 5;
    const XCR0_SSE_AVX: u32 = 0b110;
    // (CPUID is unsafe in older Rusts, safe in newer: hence the allow.)
    #[allow(unused_unsafe)]
    // SAFETY: every x86_64 CPU has CPUID, and leaves 0 and 1.
    let (highest, leaf1) = unsafe { (__cpuid(0).eax, __cpuid(1)) };
    if highest < 7 || leaf1.ecx & (OSXSAVE | AVX) != OSXSAVE | AVX {
        return false;
    }
    #[allow(unused_unsafe)]
    // SAFETY: leaf 7 is there: leaf 0 said so (above).
    let leaf7 = unsafe { __cpuid_count(7, 0) };
    if leaf7.ebx & AVX2 == 0 {
        return false;
    }
    let (xcr0, _high): (u32, u32);
    // SAFETY: OSXSAVE is set (above), so XGETBV with ECX = 0 is allowed
    // at any privilege; it reads, and changes nothing.
    unsafe { core::arch::asm!("xgetbv", in("ecx") 0u32, out("eax") xcr0, out("edx") _high, options(nomem, nostack, preserves_flags)) };
    xcr0 & XCR0_SSE_AVX == XCR0_SSE_AVX
}

/// There is no AVX2 build here.
#[cfg(not(target_arch = "x86_64"))]
pub fn avx2_usable() -> bool {
    false
}

/// The build chosen: 0 until the first call, then 1 (BASELINE) or 2 (AVX2).
static CHOSEN: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(AUTO);

/// The build `Audited` uses: chosen at the first call - AVX2 where it
/// is usable, else the baseline - and the same after, unless
/// `set_backend` changes it.
pub fn backend() -> Backend {
    use core::sync::atomic::Ordering;
    match CHOSEN.load(Ordering::Relaxed) {
        BASELINE => Backend::Baseline,
        AVX2 => Backend::Avx2,
        _ => {
            let chosen = if avx2_usable() { AVX2 } else { BASELINE };
            // Two first calls at once choose the same.
            CHOSEN.store(chosen, Ordering::Relaxed);
            if chosen == AVX2 {
                Backend::Avx2
            } else {
                Backend::Baseline
            }
        }
    }
}

/// The knob, to test: `Audited`'s build from now on. Unsupported for
/// AVX2 where it is not usable (`avx2_usable`).
pub fn set_backend(backend: Backend) -> Result<(), Error> {
    let code = match backend {
        Backend::Baseline => BASELINE,
        Backend::Avx2 if avx2_usable() => AVX2,
        Backend::Avx2 => return Err(Error::Unsupported),
    };
    CHOSEN.store(code, core::sync::atomic::Ordering::Relaxed);
    Ok(())
}

/// The functions of build `B` (AUTO: the one chosen).
fn pq(b: u8) -> &'static Pq {
    let b = if b == AUTO {
        match backend() {
            Backend::Baseline => BASELINE,
            Backend::Avx2 => AVX2,
        }
    } else {
        b
    };
    match b {
        #[cfg(target_arch = "x86_64")]
        AVX2 => {
            assert!(avx2_usable(), "the AVX2 build named on a CPU that cannot run it");
            &AVX2_PQ
        }
        #[cfg(not(target_arch = "x86_64"))]
        AVX2 => panic!("no AVX2 build on this CPU"),
        _ => &BASELINE_PQ,
    }
}

/// Which of mlkem-native's builds `Audited`'s ML-KEM-768 is now.
pub fn mlkem_backend() -> &'static str {
    pq(AUTO).mlkem
}

/// Which of mldsa-native's builds `Audited`'s ML-DSA-65 is now.
pub fn mldsa_backend() -> &'static str {
    pq(AUTO).mldsa
}

/// FIPS 204's longest context string.
const MLDSA_CONTEXT: usize = 255;

// SAFETY (for every call below): each pointer comes from a slice or an
// array of the length passed with it, or of the length the C function
// takes for it (32, 64 or 16 bytes, from the Rust array types), valid for
// the call; outputs are exclusive borrows. The C functions keep no
// pointer after they return.
impl<const B: u8> Suite for AuditedOn<B> {
    const NAME: &'static str = match B {
        AUTO => "audited",
        BASELINE => "audited (baseline)",
        _ => "audited (AVX2)",
    };

    fn sha256(data: &[u8]) -> [u8; 32] {
        let mut out = [0u8; 32];
        // SAFETY: see above.
        unsafe { __taaj_audited_sha256(out.as_mut_ptr(), data.as_ptr(), data.len()) };
        out
    }
    fn sha512(data: &[u8]) -> [u8; 64] {
        let mut out = [0u8; 64];
        // SAFETY: see above.
        unsafe { __taaj_audited_sha512(out.as_mut_ptr(), data.as_ptr(), data.len()) };
        out
    }
    fn blake2b(out: &mut [u8], key: &[u8], data: &[u8]) -> Result<(), Error> {
        if out.is_empty() || out.len() > 64 || key.len() > 64 {
            return Err(Error::Length);
        }
        // SAFETY: see above.
        status(unsafe { __taaj_audited_blake2b(out.as_mut_ptr(), out.len(), key.as_ptr(), key.len(), data.as_ptr(), data.len()) }, Error::Length)
    }
    fn blake2s(out: &mut [u8], key: &[u8], data: &[u8]) -> Result<(), Error> {
        // HACL*'s lengths are 32-bit: more data than that is refused by
        // audited.c (ours takes it).
        if out.is_empty() || out.len() > 32 || key.len() > 32 {
            return Err(Error::Length);
        }
        // SAFETY: see above.
        status(unsafe { __taaj_audited_blake2s(out.as_mut_ptr(), out.len(), key.as_ptr(), key.len(), data.as_ptr(), data.len()) }, Error::Length)
    }
    fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
        let mut out = [0u8; 32];
        // SAFETY: see above.
        unsafe { __taaj_audited_hmac_sha256(out.as_mut_ptr(), key.as_ptr(), key.len(), data.as_ptr(), data.len()) };
        out
    }
    fn hmac_sha512(key: &[u8], data: &[u8]) -> [u8; 64] {
        let mut out = [0u8; 64];
        // SAFETY: see above.
        unsafe { __taaj_audited_hmac_sha512(out.as_mut_ptr(), key.as_ptr(), key.len(), data.as_ptr(), data.len()) };
        out
    }
    fn hkdf_sha256(salt: &[u8], ikm: &[u8], info: &[u8], okm: &mut [u8]) -> Result<(), Error> {
        // SAFETY: see above.
        status(
            unsafe { __taaj_audited_hkdf_sha256(okm.as_mut_ptr(), okm.len(), salt.as_ptr(), salt.len(), ikm.as_ptr(), ikm.len(), info.as_ptr(), info.len()) },
            Error::Length,
        )
    }
    fn hkdf_sha512(salt: &[u8], ikm: &[u8], info: &[u8], okm: &mut [u8]) -> Result<(), Error> {
        // SAFETY: see above.
        status(
            unsafe { __taaj_audited_hkdf_sha512(okm.as_mut_ptr(), okm.len(), salt.as_ptr(), salt.len(), ikm.as_ptr(), ikm.len(), info.as_ptr(), info.len()) },
            Error::Length,
        )
    }
    fn chacha20poly1305_seal(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], data: &mut [u8]) -> [u8; 16] {
        let mut tag = [0u8; 16];
        // SAFETY: see above.
        unsafe { __taaj_audited_chacha20poly1305_seal(key.as_ptr(), nonce.as_ptr(), aad.as_ptr(), aad.len(), data.as_mut_ptr(), data.len(), tag.as_mut_ptr()) };
        tag
    }
    fn chacha20poly1305_open(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], data: &mut [u8], tag: &[u8; 16]) -> Result<(), Error> {
        // SAFETY: see above.
        status(
            unsafe { __taaj_audited_chacha20poly1305_open(key.as_ptr(), nonce.as_ptr(), aad.as_ptr(), aad.len(), data.as_mut_ptr(), data.len(), tag.as_ptr()) },
            Error::Forged,
        )
    }
    fn chacha20_djb_xor(key: &[u8; 32], nonce: &[u8; 8], counter: u64, data: &mut [u8]) {
        // SAFETY: see above.
        unsafe { __taaj_audited_chacha20_djb(key.as_ptr(), nonce.as_ptr(), counter, data.as_mut_ptr(), data.len()) };
    }
    fn poly1305(key: &[u8; 32], data: &[u8]) -> [u8; 16] {
        let mut tag = [0u8; 16];
        // SAFETY: see above.
        unsafe { __taaj_audited_poly1305(tag.as_mut_ptr(), key.as_ptr(), data.as_ptr(), data.len()) };
        tag
    }
    fn aes_gcm_seal(key: &[u8], nonce: &[u8], aad: &[u8], data: &mut [u8]) -> Result<[u8; 16], Error> {
        if !matches!(key.len(), 16 | 24 | 32) || nonce.is_empty() {
            return Err(Error::Length);
        }
        let mut tag = [0u8; 16];
        // SAFETY: see above.
        let code = unsafe {
            __taaj_audited_aes_gcm_seal(key.as_ptr(), key.len(), nonce.as_ptr(), nonce.len(), aad.as_ptr(), aad.len(), data.as_mut_ptr(), data.len(), tag.as_mut_ptr())
        };
        status(code, Error::Length).map(|()| tag)
    }
    fn aes_gcm_open(key: &[u8], nonce: &[u8], aad: &[u8], data: &mut [u8], tag: &[u8; 16]) -> Result<(), Error> {
        if !matches!(key.len(), 16 | 24 | 32) || nonce.is_empty() {
            return Err(Error::Length);
        }
        // SAFETY: see above.
        let code = unsafe {
            __taaj_audited_aes_gcm_open(key.as_ptr(), key.len(), nonce.as_ptr(), nonce.len(), aad.as_ptr(), aad.len(), data.as_mut_ptr(), data.len(), tag.as_ptr())
        };
        status(code, Error::Forged)
    }
    fn x25519(scalar: &[u8; 32], point: &[u8; 32]) -> [u8; 32] {
        let mut out = [0u8; 32];
        // SAFETY: see above.
        unsafe { __taaj_audited_x25519_raw(out.as_mut_ptr(), scalar.as_ptr(), point.as_ptr()) };
        out
    }
    fn x25519_public(secret: &[u8; 32]) -> [u8; 32] {
        let mut out = [0u8; 32];
        // SAFETY: see above.
        unsafe { __taaj_audited_x25519_public(out.as_mut_ptr(), secret.as_ptr()) };
        out
    }
    fn p256_mul(point: &[u8; 64], scalar: &[u8; 32]) -> Result<[u8; 64], Error> {
        // BearSSL takes any 32 bytes as the scalar; ours refuses the
        // order and above, so this does too, before C is called.
        crate::p256::Scalar::from_bytes(scalar).ok_or(Error::BadKey)?;
        let mut encoded = [0u8; 65];
        encoded[0] = 4;
        encoded[1..].copy_from_slice(point);
        // SAFETY: see above.
        let good = unsafe { __taaj_audited_p256_mul(encoded.as_mut_ptr(), scalar.as_ptr()) };
        // BearSSL gives the identity (a zero scalar) as all zeros, with
        // success; (0, 0) is not on the curve, so it can be nothing else.
        if good != 1 || encoded[1..].iter().all(|&b| b == 0) {
            return Err(Error::BadKey);
        }
        let mut out = [0u8; 64];
        out.copy_from_slice(&encoded[1..]);
        Ok(out)
    }
    fn rsa_pkcs1_verify(modulus: &[u8], exponent: &[u8], digest: crate::rsa::Digest, hashed: &[u8], signature: &[u8]) -> Result<(), Error> {
        // Ours decides which keys are allowed, so both suites refuse the
        // same ones; BearSSL checks the signature, padding and all.
        let key = crate::rsa::PublicKey::new(modulus, exponent)?;
        if hashed.len() != digest.length() {
            return Err(Error::Parameters);
        }
        let (n, e) = (strip(modulus), strip(exponent));
        if signature.len() != key.bytes() {
            return Err(Error::Forged);
        }
        let which = match digest {
            crate::rsa::Digest::Sha256 => 0,
            crate::rsa::Digest::Sha384 => 1,
            crate::rsa::Digest::Sha512 => 2,
        };
        let mut found = [0u8; 64];
        // SAFETY: see above; `found` holds the longest hash.
        let good = unsafe { __taaj_audited_rsa_pkcs1_vrfy(n.as_ptr(), n.len(), e.as_ptr(), e.len(), signature.as_ptr(), signature.len(), which, found.as_mut_ptr(), hashed.len()) };
        if good == 1 && crate::ct::equal(&found[..hashed.len()], hashed) {
            Ok(())
        } else {
            Err(Error::Forged)
        }
    }
    fn rsa_pss_verify(modulus: &[u8], exponent: &[u8], digest: crate::rsa::Digest, hashed: &[u8], signature: &[u8]) -> Result<(), Error> {
        // BearSSL 0.6 has no PSS: its RSA opens the signature, ours reads
        // the PSS block (the same code as ours, `rsa::pss_opened`).
        let key = crate::rsa::PublicKey::new(modulus, exponent)?;
        if hashed.len() != digest.length() {
            return Err(Error::Parameters);
        }
        let (n, e) = (strip(modulus), strip(exponent));
        if signature.len() != key.bytes() {
            return Err(Error::Forged);
        }
        let mut opened = signature.to_vec();
        // SAFETY: see above.
        let good = unsafe { __taaj_audited_rsa_public(opened.as_mut_ptr(), opened.len(), n.as_ptr(), n.len(), e.as_ptr(), e.len()) };
        if good != 1 {
            return Err(Error::Forged);
        }
        crate::rsa::pss_opened(&opened, key.bits(), digest, hashed)
    }
    fn ecdsa_p256_verify(public: &[u8; 64], hashed: &[u8], signature: &[u8]) -> Result<(), Error> {
        // Ours reads the DER (strictly) and the key; BearSSL checks.
        crate::p256::EcPoint::from_bytes(public).ok_or(Error::BadKey)?;
        if hashed.is_empty() {
            return Err(Error::Parameters);
        }
        let (r, s) = crate::ecdsa::der_signature(signature, 32)?;
        let mut raw = [0u8; 64];
        raw[32 - r.len()..32].copy_from_slice(r);
        raw[64 - s.len()..].copy_from_slice(s);
        let mut point = [0u8; 65];
        point[0] = 4;
        point[1..].copy_from_slice(public);
        // SAFETY: see above.
        let good = unsafe { __taaj_audited_ecdsa_p256_vrfy(hashed.as_ptr(), hashed.len(), point.as_ptr(), raw.as_ptr()) };
        if good == 1 {
            Ok(())
        } else {
            Err(Error::Forged)
        }
    }
    fn ecdsa_p384_verify(public: &[u8; 96], hashed: &[u8], signature: &[u8]) -> Result<(), Error> {
        crate::p384::EcPoint384::from_bytes(public).ok_or(Error::BadKey)?;
        if hashed.is_empty() {
            return Err(Error::Parameters);
        }
        let (r, s) = crate::ecdsa::der_signature(signature, 48)?;
        let mut raw = [0u8; 96];
        raw[48 - r.len()..48].copy_from_slice(r);
        raw[96 - s.len()..].copy_from_slice(s);
        let mut point = [0u8; 97];
        point[0] = 4;
        point[1..].copy_from_slice(public);
        // SAFETY: see above.
        let good = unsafe { __taaj_audited_ecdsa_p384_vrfy(hashed.as_ptr(), hashed.len(), point.as_ptr(), raw.as_ptr()) };
        if good == 1 {
            Ok(())
        } else {
            Err(Error::Forged)
        }
    }
    fn ecdsa_p256_sign(private: &[u8; 32], hashed: &[u8], digest: crate::rsa::Digest) -> Result<[u8; 64], Error> {
        // Ours decides which keys and hashes are allowed, so both suites
        // refuse the same; BearSSL signs.
        if hashed.len() != digest.length() {
            return Err(Error::Parameters);
        }
        crate::p256::Scalar::from_bytes(private).filter(|d| !d.is_zero()).ok_or(Error::BadKey)?;
        let which = match digest {
            crate::rsa::Digest::Sha256 => 0,
            crate::rsa::Digest::Sha384 => 1,
            crate::rsa::Digest::Sha512 => 2,
        };
        let mut signature = [0u8; 64];
        // SAFETY: see above; the hash is `digest`'s length, as BearSSL reads it.
        let length = unsafe { __taaj_audited_ecdsa_p256_sign(signature.as_mut_ptr(), private.as_ptr(), hashed.as_ptr(), which) };
        if length == 64 {
            Ok(signature)
        } else {
            Err(Error::BadKey)
        }
    }
    fn p256_ecdh(secret: &[u8; 32], peer: &[u8; 64]) -> Result<[u8; 32], Error> {
        // BearSSL takes any 32 bytes as the scalar: ours decides which
        // secrets are keys (1 to n - 1), so both suites refuse the same;
        // BearSSL decides whether the point is one, and multiplies.
        let (_, valid) = crate::p256::Scalar::from_bytes_checked(secret);
        if valid == 0 {
            return Err(Error::BadKey);
        }
        let mut point = [0u8; 65];
        point[0] = 4;
        point[1..].copy_from_slice(peer);
        // SAFETY: see above.
        let good = unsafe { __taaj_audited_p256_mul(point.as_mut_ptr(), secret.as_ptr()) };
        let mut shared = [0u8; 32];
        shared.copy_from_slice(&point[1..33]);
        let identity = point[1..].iter().all(|&b| b == 0);
        crate::ct::wipe(&mut point);
        if good != 1 || identity {
            crate::ct::wipe(&mut shared);
            return Err(Error::BadKey);
        }
        Ok(shared)
    }
    fn ed25519_public(seed: &[u8; 32]) -> [u8; 32] {
        let mut out = [0u8; 32];
        // SAFETY: see above.
        unsafe { __taaj_audited_ed25519_public(out.as_mut_ptr(), seed.as_ptr()) };
        out
    }
    fn ed25519_sign(seed: &[u8; 32], message: &[u8]) -> [u8; 64] {
        let mut signature = [0u8; 64];
        // SAFETY: see above.
        unsafe { __taaj_audited_ed25519_sign(signature.as_mut_ptr(), seed.as_ptr(), message.as_ptr(), message.len()) };
        signature
    }
    fn ed25519_verify(public: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> Result<(), Error> {
        // SAFETY: see above.
        status(unsafe { __taaj_audited_ed25519_verify(signature.as_ptr(), public.as_ptr(), message.as_ptr(), message.len()) }, Error::Forged)
    }
    fn argon2id(params: Params, password: &[u8], salt: &[u8], secret: &[u8], ad: &[u8], out: &mut [u8]) -> Result<(), Error> {
        let Params { passes, memory, lanes } = params;
        // The same refusals as ours (argon2.rs), and lengths C's u32 holds.
        let fits = |n: usize| u32::try_from(n).is_ok();
        if passes == 0 || lanes == 0 || lanes >= 1 << 24 || memory < 8 * lanes || out.len() < 4 || salt.len() < 8 {
            return Err(Error::Parameters);
        }
        if ![out.len(), password.len(), salt.len(), secret.len(), ad.len()].into_iter().all(fits) {
            return Err(Error::Length);
        }
        // Monocypher's work area: `memory` blocks of 1 KiB, 8-byte aligned.
        // Taken, not assumed, as ours (argon2.rs): Memory if not to be had.
        let mut work: Vec<u64> = Vec::new();
        work.try_reserve_exact(memory as usize * 128).map_err(|_| Error::Memory)?;
        work.resize(memory as usize * 128, 0);
        // SAFETY: see above; `work` is `memory` KiB of u64s.
        unsafe {
            __taaj_audited_argon2id(
                out.as_mut_ptr(),
                out.len() as u32,
                work.as_mut_ptr(),
                passes,
                memory,
                lanes,
                password.as_ptr(),
                password.len() as u32,
                salt.as_ptr(),
                salt.len() as u32,
                secret.as_ptr(),
                secret.len() as u32,
                ad.as_ptr(),
                ad.len() as u32,
            )
        };
        // Volatile, as in ours: a plain fill before the free may be dropped.
        crate::ct::wipe_words(&mut work);
        Ok(())
    }
    /// mlkem-native (mlkem-2). Its secret key is FIPS 203's decapsulation
    /// key, the layout ours has: so the same `DecapsulationKey` carries
    /// either suite's.
    fn mlkem768_keypair(seed: &[u8; 64]) -> (crate::mlkem::DecapsulationKey, [u8; crate::mlkem::EK]) {
        let mut ek = [0u8; crate::mlkem::EK];
        let mut dk = [0u8; crate::mlkem::DK];
        // SAFETY: see above; ek, dk and seed are the sizes it takes.
        let done = unsafe { (pq(B).kem_keypair)(ek.as_mut_ptr(), dk.as_mut_ptr(), seed.as_ptr()) };
        // Only a pairwise test or an allocator could fail it, and the
        // configuration has neither.
        debug_assert_eq!(done, 0);
        let key = crate::mlkem::DecapsulationKey::checked(&dk);
        crate::ct::wipe(&mut dk);
        (key, ek)
    }
    fn mlkem768_encapsulate(ek: &[u8; crate::mlkem::EK], random: &[u8; 32]) -> Result<([u8; 32], [u8; crate::mlkem::CT]), Error> {
        let (mut shared, mut ciphertext) = ([0u8; 32], [0u8; crate::mlkem::CT]);
        // SAFETY: see above.
        let done = unsafe { (pq(B).kem_enc)(ciphertext.as_mut_ptr(), shared.as_mut_ptr(), ek.as_ptr(), random.as_ptr()) };
        // Its one refusal: FIPS 203's check of the key (a coefficient >= q).
        if done != 0 {
            return Err(Error::BadKey);
        }
        Ok((shared, ciphertext))
    }
    fn mlkem768_decapsulate(dk: &crate::mlkem::DecapsulationKey, ciphertext: &[u8; crate::mlkem::CT]) -> [u8; 32] {
        let mut shared = [0u8; 32];
        // SAFETY: see above.
        let done = unsafe { (pq(B).kem_dec)(shared.as_mut_ptr(), ciphertext.as_ptr(), dk.as_bytes().as_ptr()) };
        // Its one refusal is a key whose hash of ek is wrong - and a
        // DecapsulationKey has passed that check (`from_bytes`) or was
        // made whole.
        debug_assert_eq!(done, 0);
        shared
    }
    /// mldsa-native (mldsa-2): FIPS 204's ML-DSA.KeyGen_internal on the
    /// seed ξ. Its secret key has the layout ours has, so the same
    /// `SigningKey` carries either suite's.
    fn mldsa65_keypair(seed: &[u8; 32]) -> (crate::mldsa::SigningKey, [u8; crate::mldsa::PK]) {
        let mut pk = [0u8; crate::mldsa::PK];
        let mut sk = [0u8; crate::mldsa::SK];
        // SAFETY: see above; pk, sk and seed are the sizes it takes.
        let done = unsafe { (pq(B).dsa_keypair)(pk.as_mut_ptr(), sk.as_mut_ptr(), seed.as_ptr()) };
        // Only a pairwise test or an allocator could fail it, and the
        // configuration has neither.
        debug_assert_eq!(done, 0);
        let key = crate::mldsa::SigningKey::checked(&sk);
        crate::ct::wipe(&mut sk);
        (key, pk)
    }
    /// FIPS 204's ML-DSA.Sign with its rnd given: mldsa-native's
    /// signature_internal on M' = 0 || |ctx| || ctx || M, its prefix made
    /// by mldsa-native too.
    fn mldsa65_sign(key: &crate::mldsa::SigningKey, message: &[u8], context: &[u8], random: &[u8; 32]) -> Result<[u8; crate::mldsa::SIG], Error> {
        if context.len() > MLDSA_CONTEXT {
            return Err(Error::Length);
        }
        let mut prefix = [0u8; 2 + 255 + 11 + 64];
        // SAFETY: see above; prefix is MLD_DOMAIN_SEPARATION_MAX_BYTES
        // long, and no digest is read for pure ML-DSA (hashalg 0).
        let length = unsafe { (pq(B).dsa_prefix)(prefix.as_mut_ptr(), core::ptr::null(), 0, context.as_ptr(), context.len(), 0) };
        debug_assert_eq!(length, 2 + context.len());
        let mut signature = [0u8; crate::mldsa::SIG];
        // SAFETY: see above; the key's bytes are a SigningKey's, which
        // ours checked when it was read (`SigningKey::from_bytes`) or a
        // key generation made whole - mldsa-native assumes a valid key.
        let done = unsafe {
            (pq(B).dsa_sign)(signature.as_mut_ptr(), message.as_ptr(), message.len(), prefix.as_ptr(), length, random.as_ptr(), key.as_bytes().as_ptr(), 0)
        };
        // Its one refusal left: more attempts than its counter holds,
        // with a chance far below 2^-256. It zeroes the signature then.
        if done != 0 {
            return Err(Error::Length);
        }
        Ok(signature)
    }
    fn mldsa65_verify(public: &[u8; crate::mldsa::PK], message: &[u8], context: &[u8], signature: &[u8; crate::mldsa::SIG]) -> Result<(), Error> {
        if context.len() > MLDSA_CONTEXT {
            return Err(Error::Forged);
        }
        // SAFETY: see above.
        let done = unsafe { (pq(B).dsa_verify)(signature.as_ptr(), message.as_ptr(), message.len(), context.as_ptr(), context.len(), public.as_ptr()) };
        status(done, Error::Forged)
    }
}
