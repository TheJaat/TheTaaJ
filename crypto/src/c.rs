//! The C names (the `c` feature): libc links this crate in, so a C
//! program has them with `#include <taaj/crypto.h>` (libc/include/taaj/
//! crypto.h says what each does). Pointers and lengths, as C has them;
//! 0 for done, -1 for refused (a length out of range, a tag or a
//! signature that does not match, a bad public key, BLAKE2s from the
//! audited libraries, which have none). A null pointer with a length of
//! 0 is an empty piece.
//!
//! Two sets, one per suite (K177), the same functions: `taaj_*` are
//! ours (`Ours`), `taaj_audited_*` Monocypher's and BearSSL's (`Audited`,
//! with the `audited` feature).

use core::slice;

use crate::argon2::Params;
use crate::suite::Suite;

/// `length` bytes at `data`, or none if `length` is 0.
///
/// # Safety
/// Unless `length` is 0, `data` must point to `length` readable bytes
/// that nothing changes while the slice is used.
unsafe fn input<'a>(data: *const u8, length: usize) -> &'a [u8] {
    if length == 0 || data.is_null() {
        &[]
    } else {
        // SAFETY: the caller's promise.
        unsafe { slice::from_raw_parts(data, length) }
    }
}

/// `length` bytes at `data` to write, or none if `length` is 0.
///
/// # Safety
/// Unless `length` is 0, `data` must point to `length` writable bytes
/// that nothing else uses while the slice is used.
unsafe fn output<'a>(data: *mut u8, length: usize) -> &'a mut [u8] {
    if length == 0 || data.is_null() {
        &mut []
    } else {
        // SAFETY: the caller's promise.
        unsafe { slice::from_raw_parts_mut(data, length) }
    }
}

/// N bytes at `data`.
///
/// # Safety
/// `data` must point to N readable bytes.
unsafe fn fixed<'a, const N: usize>(data: *const u8) -> &'a [u8; N] {
    // SAFETY: the caller's promise; [u8; N] has alignment 1.
    unsafe { &*(data as *const [u8; N]) }
}

/// N bytes at `data`, to write.
///
/// # Safety
/// `data` must point to N writable bytes nothing else uses meanwhile.
unsafe fn fixed_mut<'a, const N: usize>(data: *mut u8) -> &'a mut [u8; N] {
    // SAFETY: the caller's promise; [u8; N] has alignment 1.
    unsafe { &mut *(data as *mut [u8; N]) }
}

fn status<T, E>(result: Result<T, E>) -> i32 {
    if result.is_ok() {
        0
    } else {
        -1
    }
}

/// The C names of suite `$suite`, each `$prefix` and its name, in a
/// module of their own.
macro_rules! c_names {
    ($module:ident, $prefix:literal, $suite:ty) => {
        pub mod $module {
            use super::*;
            type S = $suite;

            /// # Safety
            /// `data` must be `length` readable bytes; `out` 32 writable ones.
            #[export_name = concat!($prefix, "sha256")]
            pub unsafe extern "C" fn sha256(data: *const u8, length: usize, out: *mut u8) {
                // SAFETY: the caller's promise.
                unsafe { *fixed_mut::<32>(out) = S::sha256(input(data, length)) };
            }

            /// # Safety
            /// `data` must be `length` readable bytes; `out` 64 writable ones.
            #[export_name = concat!($prefix, "sha512")]
            pub unsafe extern "C" fn sha512(data: *const u8, length: usize, out: *mut u8) {
                // SAFETY: the caller's promise.
                unsafe { *fixed_mut::<64>(out) = S::sha512(input(data, length)) };
            }

            /// # Safety
            /// Each pointer must be its length's readable (`out`: writable) bytes.
            #[export_name = concat!($prefix, "blake2b")]
            pub unsafe extern "C" fn blake2b(out: *mut u8, out_length: usize, key: *const u8, key_length: usize, data: *const u8, length: usize) -> i32 {
                // SAFETY: the caller's promise.
                status(unsafe { S::blake2b(output(out, out_length), input(key, key_length), input(data, length)) })
            }

            /// # Safety
            /// Each pointer must be its length's readable (`out`: writable) bytes.
            #[export_name = concat!($prefix, "blake2s")]
            pub unsafe extern "C" fn blake2s(out: *mut u8, out_length: usize, key: *const u8, key_length: usize, data: *const u8, length: usize) -> i32 {
                // SAFETY: the caller's promise.
                status(unsafe { S::blake2s(output(out, out_length), input(key, key_length), input(data, length)) })
            }

            /// # Safety
            /// `key` and `data` must be their lengths' readable bytes; `out` 32
            /// writable ones.
            #[export_name = concat!($prefix, "hmac_sha256")]
            pub unsafe extern "C" fn hmac_sha256(key: *const u8, key_length: usize, data: *const u8, length: usize, out: *mut u8) {
                // SAFETY: the caller's promise.
                unsafe { *fixed_mut::<32>(out) = S::hmac_sha256(input(key, key_length), input(data, length)) };
            }

            /// # Safety
            /// `key` and `data` must be their lengths' readable bytes; `out` 64
            /// writable ones.
            #[export_name = concat!($prefix, "hmac_sha512")]
            pub unsafe extern "C" fn hmac_sha512(key: *const u8, key_length: usize, data: *const u8, length: usize, out: *mut u8) {
                // SAFETY: the caller's promise.
                unsafe { *fixed_mut::<64>(out) = S::hmac_sha512(input(key, key_length), input(data, length)) };
            }

            /// # Safety
            /// Each pointer must be its length's readable (`out`: writable) bytes.
            #[export_name = concat!($prefix, "hkdf_sha256")]
            pub unsafe extern "C" fn hkdf_sha256(
                out: *mut u8,
                out_length: usize,
                salt: *const u8,
                salt_length: usize,
                ikm: *const u8,
                ikm_length: usize,
                info: *const u8,
                info_length: usize,
            ) -> i32 {
                // SAFETY: the caller's promise.
                status(unsafe { S::hkdf_sha256(input(salt, salt_length), input(ikm, ikm_length), input(info, info_length), output(out, out_length)) })
            }

            /// # Safety
            /// Each pointer must be its length's readable (`out`: writable) bytes.
            #[export_name = concat!($prefix, "hkdf_sha512")]
            pub unsafe extern "C" fn hkdf_sha512(
                out: *mut u8,
                out_length: usize,
                salt: *const u8,
                salt_length: usize,
                ikm: *const u8,
                ikm_length: usize,
                info: *const u8,
                info_length: usize,
            ) -> i32 {
                // SAFETY: the caller's promise.
                status(unsafe { S::hkdf_sha512(input(salt, salt_length), input(ikm, ikm_length), input(info, info_length), output(out, out_length)) })
            }

            /// # Safety
            /// `key` 32 bytes, `nonce` 12, `tag` 16 writable; `aad` and `data` their
            /// lengths' (`data` writable).
            #[export_name = concat!($prefix, "chacha20poly1305_seal")]
            pub unsafe extern "C" fn chacha20poly1305_seal(key: *const u8, nonce: *const u8, aad: *const u8, aad_length: usize, data: *mut u8, length: usize, tag: *mut u8) {
                // SAFETY: the caller's promise.
                unsafe { *fixed_mut::<16>(tag) = S::chacha20poly1305_seal(fixed(key), fixed(nonce), input(aad, aad_length), output(data, length)) };
            }

            /// # Safety
            /// As `chacha20poly1305_seal`, `tag` readable.
            #[export_name = concat!($prefix, "chacha20poly1305_open")]
            pub unsafe extern "C" fn chacha20poly1305_open(key: *const u8, nonce: *const u8, aad: *const u8, aad_length: usize, data: *mut u8, length: usize, tag: *const u8) -> i32 {
                // SAFETY: the caller's promise.
                status(unsafe { S::chacha20poly1305_open(fixed(key), fixed(nonce), input(aad, aad_length), output(data, length), fixed(tag)) })
            }

            /// # Safety
            /// Each pointer its length's bytes (`data` writable); `tag` 16 writable.
            #[export_name = concat!($prefix, "aes_gcm_seal")]
            pub unsafe extern "C" fn aes_gcm_seal(
                key: *const u8,
                key_length: usize,
                nonce: *const u8,
                nonce_length: usize,
                aad: *const u8,
                aad_length: usize,
                data: *mut u8,
                length: usize,
                tag: *mut u8,
            ) -> i32 {
                // SAFETY: the caller's promise.
                match unsafe { S::aes_gcm_seal(input(key, key_length), input(nonce, nonce_length), input(aad, aad_length), output(data, length)) } {
                    Ok(made) => {
                        // SAFETY: the caller's promise.
                        unsafe { *fixed_mut::<16>(tag) = made };
                        0
                    }
                    Err(_) => -1,
                }
            }

            /// # Safety
            /// As `aes_gcm_seal`, `tag` readable.
            #[export_name = concat!($prefix, "aes_gcm_open")]
            pub unsafe extern "C" fn aes_gcm_open(
                key: *const u8,
                key_length: usize,
                nonce: *const u8,
                nonce_length: usize,
                aad: *const u8,
                aad_length: usize,
                data: *mut u8,
                length: usize,
                tag: *const u8,
            ) -> i32 {
                // SAFETY: the caller's promise.
                status(unsafe { S::aes_gcm_open(input(key, key_length), input(nonce, nonce_length), input(aad, aad_length), output(data, length), fixed(tag)) })
            }

            /// # Safety
            /// `public` 32 writable bytes, `secret` 32 readable.
            #[export_name = concat!($prefix, "x25519_public")]
            pub unsafe extern "C" fn x25519_public(public: *mut u8, secret: *const u8) {
                // SAFETY: the caller's promise.
                unsafe { *fixed_mut::<32>(public) = S::x25519_public(fixed(secret)) };
            }

            /// # Safety
            /// `shared` 32 writable bytes, `secret` and `their_public` 32 readable.
            #[export_name = concat!($prefix, "x25519")]
            pub unsafe extern "C" fn x25519(shared: *mut u8, secret: *const u8, their_public: *const u8) -> i32 {
                // SAFETY: the caller's promise.
                match unsafe { S::x25519_shared(fixed(secret), fixed(their_public)) } {
                    Ok(made) => {
                        // SAFETY: the caller's promise.
                        unsafe { *fixed_mut::<32>(shared) = made };
                        0
                    }
                    Err(_) => -1,
                }
            }

            /// # Safety
            /// `public` 32 writable bytes, `seed` 32 readable.
            #[export_name = concat!($prefix, "ed25519_public")]
            pub unsafe extern "C" fn ed25519_public(public: *mut u8, seed: *const u8) {
                // SAFETY: the caller's promise.
                unsafe { *fixed_mut::<32>(public) = S::ed25519_public(fixed(seed)) };
            }

            /// # Safety
            /// `signature` 64 writable bytes, `seed` 32 readable, `message` its
            /// length's.
            #[export_name = concat!($prefix, "ed25519_sign")]
            pub unsafe extern "C" fn ed25519_sign(signature: *mut u8, seed: *const u8, message: *const u8, length: usize) {
                // SAFETY: the caller's promise.
                unsafe { *fixed_mut::<64>(signature) = S::ed25519_sign(fixed(seed), input(message, length)) };
            }

            /// # Safety
            /// `signature` 64 readable bytes, `public` 32, `message` its length's.
            #[export_name = concat!($prefix, "ed25519_verify")]
            pub unsafe extern "C" fn ed25519_verify(signature: *const u8, public: *const u8, message: *const u8, length: usize) -> i32 {
                // SAFETY: the caller's promise.
                status(unsafe { S::ed25519_verify(fixed(public), input(message, length), fixed(signature)) })
            }

            /// # Safety
            /// Each pointer its length's bytes (`out` writable).
            #[export_name = concat!($prefix, "argon2id")]
            pub unsafe extern "C" fn argon2id(
                out: *mut u8,
                out_length: usize,
                password: *const u8,
                password_length: usize,
                salt: *const u8,
                salt_length: usize,
                passes: u32,
                memory_kib: u32,
                lanes: u32,
            ) -> i32 {
                let params = Params { passes, memory: memory_kib, lanes };
                // SAFETY: the caller's promise.
                status(unsafe { S::argon2id(params, input(password, password_length), input(salt, salt_length), &[], &[], output(out, out_length)) })
            }

            /// ML-DSA-65 (mldsa-1): the keys from 32 random bytes.
            ///
            /// # Safety
            /// `public` 1952 writable bytes, `secret` 4032, `seed` 32 readable.
            #[export_name = concat!($prefix, "mldsa65_keypair")]
            pub unsafe extern "C" fn mldsa65_keypair(public: *mut u8, secret: *mut u8, seed: *const u8) {
                // SAFETY: the caller's promise.
                let (key, made) = S::mldsa65_keypair(unsafe { fixed(seed) });
                // SAFETY: the caller's promise.
                unsafe {
                    *fixed_mut::<{ crate::mldsa::PK }>(public) = made;
                    *fixed_mut::<{ crate::mldsa::SK }>(secret) = *key.as_bytes();
                }
            }

            /// -1 for a key that is not one, or a context over 255 bytes.
            ///
            /// # Safety
            /// `signature` 3309 writable bytes, `secret` 4032 readable,
            /// `random` 32, the others their lengths'.
            #[export_name = concat!($prefix, "mldsa65_sign")]
            pub unsafe extern "C" fn mldsa65_sign(
                signature: *mut u8,
                secret: *const u8,
                message: *const u8,
                length: usize,
                context: *const u8,
                context_length: usize,
                random: *const u8,
            ) -> i32 {
                // SAFETY: the caller's promise.
                let Some(key) = crate::mldsa::SigningKey::from_bytes(unsafe { fixed(secret) }) else {
                    return -1;
                };
                // SAFETY: the caller's promise.
                match unsafe { S::mldsa65_sign(&key, input(message, length), input(context, context_length), fixed(random)) } {
                    Ok(made) => {
                        // SAFETY: the caller's promise.
                        unsafe { *fixed_mut::<{ crate::mldsa::SIG }>(signature) = made };
                        0
                    }
                    Err(_) => -1,
                }
            }

            /// # Safety
            /// `signature` 3309 readable bytes, `public` 1952, the others
            /// their lengths'.
            #[export_name = concat!($prefix, "mldsa65_verify")]
            pub unsafe extern "C" fn mldsa65_verify(
                signature: *const u8,
                public: *const u8,
                message: *const u8,
                length: usize,
                context: *const u8,
                context_length: usize,
            ) -> i32 {
                // SAFETY: the caller's promise.
                status(unsafe { S::mldsa65_verify(fixed(public), input(message, length), input(context, context_length), fixed(signature)) })
            }
        }
    };
}

c_names!(ours, "taaj_", crate::suite::Ours);
#[cfg(feature = "audited")]
c_names!(audited, "taaj_audited_", crate::audited::Audited);

/// # Safety
/// `a` and `b` `length` readable bytes each.
#[no_mangle]
pub unsafe extern "C" fn taaj_equal(a: *const u8, b: *const u8, length: usize) -> i32 {
    // SAFETY: the caller's promise.
    i32::from(unsafe { crate::ct::equal(input(a, length), input(b, length)) })
}

/// What ours runs on (K181): "portable", or the CPU's instructions it
/// uses ("AES-NI and PCLMULQDQ, SHA-NI, SHA512"), as a C string.
#[no_mangle]
pub extern "C" fn taaj_crypto_engine() -> *const core::ffi::c_char {
    let text: &'static core::ffi::CStr = match crate::hw::features().describe() {
        "AES-NI and PCLMULQDQ, SHA-NI, SHA512" => c"AES-NI and PCLMULQDQ, SHA-NI, SHA512",
        "AES-NI and PCLMULQDQ, SHA-NI, SHA-512 portable" => c"AES-NI and PCLMULQDQ, SHA-NI, SHA-512 portable",
        "AES-NI and PCLMULQDQ, SHA-256 and SHA-512 portable" => c"AES-NI and PCLMULQDQ, SHA-256 and SHA-512 portable",
        "portable" => c"portable",
        _ => c"some of the CPU's instructions",
    };
    text.as_ptr()
}

/// The knob from C: nonzero - the portable code from now on; 0 - the
/// CPU's instructions again, where it has them.
#[no_mangle]
pub extern "C" fn taaj_crypto_portable(portable: i32) {
    crate::hw::set_portable(portable != 0);
}

/// # Safety
/// `secret` `length` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn taaj_wipe(secret: *mut u8, length: usize) {
    // SAFETY: the caller's promise.
    crate::ct::wipe(unsafe { output(secret, length) });
}
