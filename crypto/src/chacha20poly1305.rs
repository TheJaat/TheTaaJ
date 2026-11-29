//! ChaCha20-Poly1305 (RFC 8439, section 2.8): authenticated encryption
//! with associated data. ChaCha20's block 0 gives the one-time Poly1305
//! key; blocks 1 on encrypt; the tag covers the associated data and the
//! ciphertext, each padded to 16 bytes, then both lengths. TLS 1.3 and
//! WireGuard use it.
//!
//! A nonce must never be used twice with the same key: two messages
//! with one nonce give away their xor, and the Poly1305 key.

use crate::poly1305::Poly1305;
use crate::{chacha20, Error};

fn tag(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], ciphertext: &[u8]) -> [u8; 16] {
    // The one-time key: the first half of ChaCha20's block 0. The whole
    // block is wiped, not only the copy (K179 found it left behind).
    let mut block = [0u8; 64];
    chacha20::block_into(key, nonce, 0, &mut block);
    let mut one_time = [0u8; 32];
    one_time.copy_from_slice(&block[..32]);
    crate::ct::wipe(&mut block);
    let mut mac = Poly1305::new(&one_time);
    crate::ct::wipe(&mut one_time);
    let zeros = [0u8; 16];
    mac.update(aad);
    mac.update(&zeros[..(16 - aad.len() % 16) % 16]);
    mac.update(ciphertext);
    mac.update(&zeros[..(16 - ciphertext.len() % 16) % 16]);
    mac.update(&(aad.len() as u64).to_le_bytes());
    mac.update(&(ciphertext.len() as u64).to_le_bytes());
    mac.finish()
}

/// Encrypts `data` in place; returns the tag, to send with it.
pub fn seal(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], data: &mut [u8]) -> [u8; 16] {
    chacha20::xor(key, nonce, 1, data);
    tag(key, nonce, aad, data)
}

/// Checks `tag`, then decrypts `data` in place. Forged if the tag is
/// wrong - and then `data` is left as it came: nothing unchecked is
/// ever decrypted.
pub fn open(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], data: &mut [u8], expected: &[u8; 16]) -> Result<(), Error> {
    if !crate::ct::equal(&tag(key, nonce, aad, data), expected) {
        return Err(Error::Forged);
    }
    chacha20::xor(key, nonce, 1, data);
    Ok(())
}
