//! The C names (the `c` feature): libc links this crate in, so a C
//! program has them with `#include <taaj/crypto.h>` (libc/include/taaj/
//! crypto.h says what each does). Pointers and lengths, as C has them;
//! 0 for done, -1 for refused (a length out of range, a tag or a
//! signature that does not match, a bad public key). A null pointer
//! with a length of 0 is an empty piece.

use core::slice;

use crate::argon2::{argon2id, Params};
use crate::gcm::AesGcm;
use crate::hkdf::hkdf;
use crate::sha2::{Sha256, Sha512};
use crate::{blake2, chacha20poly1305, ed25519, hmac, x25519};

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

/// # Safety
/// `data` must be `length` readable bytes; `out` 32 writable ones.
#[no_mangle]
pub unsafe extern "C" fn taaj_sha256(data: *const u8, length: usize, out: *mut u8) {
    // SAFETY: the caller's promise.
    unsafe { *fixed_mut::<32>(out) = crate::sha2::sha256(input(data, length)) };
}

/// # Safety
/// `data` must be `length` readable bytes; `out` 64 writable ones.
#[no_mangle]
pub unsafe extern "C" fn taaj_sha512(data: *const u8, length: usize, out: *mut u8) {
    // SAFETY: the caller's promise.
    unsafe { *fixed_mut::<64>(out) = crate::sha2::sha512(input(data, length)) };
}

/// # Safety
/// Each pointer must be its length's readable (`out`: writable) bytes.
#[no_mangle]
pub unsafe extern "C" fn taaj_blake2b(out: *mut u8, out_length: usize, key: *const u8, key_length: usize, data: *const u8, length: usize) -> i32 {
    // SAFETY: the caller's promise.
    status(unsafe { blake2::blake2b(output(out, out_length), input(key, key_length), input(data, length)) })
}

/// # Safety
/// Each pointer must be its length's readable (`out`: writable) bytes.
#[no_mangle]
pub unsafe extern "C" fn taaj_blake2s(out: *mut u8, out_length: usize, key: *const u8, key_length: usize, data: *const u8, length: usize) -> i32 {
    // SAFETY: the caller's promise.
    status(unsafe { blake2::blake2s(output(out, out_length), input(key, key_length), input(data, length)) })
}

/// # Safety
/// `key` and `data` must be their lengths' readable bytes; `out` 32
/// writable ones.
#[no_mangle]
pub unsafe extern "C" fn taaj_hmac_sha256(key: *const u8, key_length: usize, data: *const u8, length: usize, out: *mut u8) {
    // SAFETY: the caller's promise.
    unsafe { *fixed_mut::<32>(out) = hmac::hmac_sha256(input(key, key_length), input(data, length)) };
}

/// # Safety
/// `key` and `data` must be their lengths' readable bytes; `out` 64
/// writable ones.
#[no_mangle]
pub unsafe extern "C" fn taaj_hmac_sha512(key: *const u8, key_length: usize, data: *const u8, length: usize, out: *mut u8) {
    // SAFETY: the caller's promise.
    unsafe { *fixed_mut::<64>(out) = hmac::hmac_sha512(input(key, key_length), input(data, length)) };
}

/// # Safety
/// Each pointer must be its length's readable (`out`: writable) bytes.
#[no_mangle]
pub unsafe extern "C" fn taaj_hkdf_sha256(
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
    status(unsafe { hkdf::<Sha256>(input(salt, salt_length), input(ikm, ikm_length), input(info, info_length), output(out, out_length)) })
}

/// # Safety
/// Each pointer must be its length's readable (`out`: writable) bytes.
#[no_mangle]
pub unsafe extern "C" fn taaj_hkdf_sha512(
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
    status(unsafe { hkdf::<Sha512>(input(salt, salt_length), input(ikm, ikm_length), input(info, info_length), output(out, out_length)) })
}

/// # Safety
/// `key` 32 bytes, `nonce` 12, `tag` 16 writable; `aad` and `data` their
/// lengths' (`data` writable).
#[no_mangle]
pub unsafe extern "C" fn taaj_chacha20poly1305_seal(key: *const u8, nonce: *const u8, aad: *const u8, aad_length: usize, data: *mut u8, length: usize, tag: *mut u8) {
    // SAFETY: the caller's promise.
    unsafe { *fixed_mut::<16>(tag) = chacha20poly1305::seal(fixed(key), fixed(nonce), input(aad, aad_length), output(data, length)) };
}

/// # Safety
/// As `taaj_chacha20poly1305_seal`, `tag` readable.
#[no_mangle]
pub unsafe extern "C" fn taaj_chacha20poly1305_open(key: *const u8, nonce: *const u8, aad: *const u8, aad_length: usize, data: *mut u8, length: usize, tag: *const u8) -> i32 {
    // SAFETY: the caller's promise.
    status(unsafe { chacha20poly1305::open(fixed(key), fixed(nonce), input(aad, aad_length), output(data, length), fixed(tag)) })
}

/// # Safety
/// Each pointer its length's bytes (`data` writable); `tag` 16 writable.
#[no_mangle]
pub unsafe extern "C" fn taaj_aes_gcm_seal(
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
    let result = unsafe { AesGcm::new(input(key, key_length)).and_then(|gcm| gcm.seal(input(nonce, nonce_length), input(aad, aad_length), output(data, length))) };
    match result {
        Ok(made) => {
            // SAFETY: the caller's promise.
            unsafe { *fixed_mut::<16>(tag) = made };
            0
        }
        Err(_) => -1,
    }
}

/// # Safety
/// As `taaj_aes_gcm_seal`, `tag` readable.
#[no_mangle]
pub unsafe extern "C" fn taaj_aes_gcm_open(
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
    status(unsafe { AesGcm::new(input(key, key_length)).and_then(|gcm| gcm.open(input(nonce, nonce_length), input(aad, aad_length), output(data, length), fixed(tag))) })
}

/// # Safety
/// `public` 32 writable bytes, `secret` 32 readable.
#[no_mangle]
pub unsafe extern "C" fn taaj_x25519_public(public: *mut u8, secret: *const u8) {
    // SAFETY: the caller's promise.
    unsafe { *fixed_mut::<32>(public) = x25519::public(fixed(secret)) };
}

/// # Safety
/// `shared` 32 writable bytes, `secret` and `their_public` 32 readable.
#[no_mangle]
pub unsafe extern "C" fn taaj_x25519(shared: *mut u8, secret: *const u8, their_public: *const u8) -> i32 {
    // SAFETY: the caller's promise.
    match unsafe { x25519::shared(fixed(secret), fixed(their_public)) } {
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
#[no_mangle]
pub unsafe extern "C" fn taaj_ed25519_public(public: *mut u8, seed: *const u8) {
    // SAFETY: the caller's promise.
    unsafe { *fixed_mut::<32>(public) = ed25519::public(fixed(seed)) };
}

/// # Safety
/// `signature` 64 writable bytes, `seed` 32 readable, `message` its
/// length's.
#[no_mangle]
pub unsafe extern "C" fn taaj_ed25519_sign(signature: *mut u8, seed: *const u8, message: *const u8, length: usize) {
    // SAFETY: the caller's promise.
    unsafe { *fixed_mut::<64>(signature) = ed25519::sign(fixed(seed), input(message, length)) };
}

/// # Safety
/// `signature` 64 readable bytes, `public` 32, `message` its length's.
#[no_mangle]
pub unsafe extern "C" fn taaj_ed25519_verify(signature: *const u8, public: *const u8, message: *const u8, length: usize) -> i32 {
    // SAFETY: the caller's promise.
    status(unsafe { ed25519::verify(fixed(public), input(message, length), fixed(signature)) })
}

/// # Safety
/// Each pointer its length's bytes (`out` writable).
#[no_mangle]
pub unsafe extern "C" fn taaj_argon2id(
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
    status(unsafe { argon2id(params, input(password, password_length), input(salt, salt_length), &[], &[], output(out, out_length)) })
}

/// # Safety
/// `a` and `b` `length` readable bytes each.
#[no_mangle]
pub unsafe extern "C" fn taaj_equal(a: *const u8, b: *const u8, length: usize) -> i32 {
    // SAFETY: the caller's promise.
    i32::from(unsafe { crate::ct::equal(input(a, length), input(b, length)) })
}

/// # Safety
/// `secret` `length` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn taaj_wipe(secret: *mut u8, length: usize) {
    // SAFETY: the caller's promise.
    crate::ct::wipe(unsafe { output(secret, length) });
}
