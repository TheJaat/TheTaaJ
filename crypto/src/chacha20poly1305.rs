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

/// XChaCha20-Poly1305 (draft-irtf-cfrg-xchacha-03, 2.3; wireguard-1):
/// the same AEAD with a 24-byte nonce - HChaCha20 of the key and the
/// nonce's first 16 bytes is the key, and four zero bytes then the
/// nonce's last 8 the 12-byte nonce. Random nonces are safe with it
/// (WireGuard's cookie reply draws one each time). Encrypts `data` in
/// place and returns the tag.
pub fn xseal(key: &[u8; 32], nonce: &[u8; 24], aad: &[u8], data: &mut [u8]) -> [u8; 16] {
    let (mut subkey, short) = extended(key, nonce);
    let tag = seal(&subkey, &short, aad, data);
    crate::ct::wipe(&mut subkey);
    tag
}

/// XChaCha20-Poly1305's open: `tag` checked, then `data` decrypted in
/// place; Forged, and `data` as it came, if the tag is wrong.
pub fn xopen(key: &[u8; 32], nonce: &[u8; 24], aad: &[u8], data: &mut [u8], tag: &[u8; 16]) -> Result<(), Error> {
    let (mut subkey, short) = extended(key, nonce);
    let opened = open(&subkey, &short, aad, data, tag);
    crate::ct::wipe(&mut subkey);
    opened
}

fn extended(key: &[u8; 32], nonce: &[u8; 24]) -> ([u8; 32], [u8; 12]) {
    let mut first = [0u8; 16];
    first.copy_from_slice(&nonce[..16]);
    let mut short = [0u8; 12];
    short[4..].copy_from_slice(&nonce[16..]);
    (chacha20::hchacha20(key, &first), short)
}

#[cfg(test)]
mod xchacha_tests {
    fn hex(text: &str) -> alloc::vec::Vec<u8> {
        let text: alloc::string::String = text.chars().filter(|c| c.is_ascii_hexdigit()).collect();
        (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
    }

    /// draft-irtf-cfrg-xchacha-03, 2.2.1: HChaCha20's test vector.
    #[test]
    fn hchacha20_draft_vector() {
        let key: [u8; 32] = core::array::from_fn(|i| i as u8);
        let nonce: [u8; 16] = hex("000000090000004a0000000031415927").try_into().unwrap();
        assert_eq!(crate::chacha20::hchacha20(&key, &nonce).to_vec(), hex("82413b4227b27bfed30e42508a877d73a0f9e4d58a74a853c12ec41326d3ecdc"));
    }

    /// draft-irtf-cfrg-xchacha-03, A.3.1: AEAD_XCHACHA20_POLY1305's
    /// developer-friendly vector, sealed and opened; then one bit of the
    /// tag, the data and the nonce changed in turn, each refused with the
    /// data left as it came.
    #[test]
    fn xchacha20_poly1305_draft_vector() {
        let plain = hex("4c616469657320616e642047656e746c656d656e206f662074686520636c617373206f66202739393a204966204920636f756c64206f6666657220796f75206f6e6c79206f6e652074697020666f7220746865206675747572652c2073756e73637265656e20776f756c642062652069742e");
        let aad = hex("50515253c0c1c2c3c4c5c6c7");
        let key: [u8; 32] = hex("808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f").try_into().unwrap();
        let nonce: [u8; 24] = hex("404142434445464748494a4b4c4d4e4f5051525354555657").try_into().unwrap();
        let sealed = hex("bd6d179d3e83d43b9576579493c0e939572a1700252bfaccbed2902c21396cbb731c7f1b0b4aa6440bf3a82f4eda7e39ae64c6708c54c216cb96b72e1213b4522f8c9ba40db5d945b11b69b982c1bb9e3f3fac2bc369488f76b2383565d3fff921f9664c97637da9768812f615c68b13b52e");
        let tag: [u8; 16] = hex("c0875924c1c7987947deafd8780acf49").try_into().unwrap();
        let mut data = plain.clone();
        assert_eq!(super::xseal(&key, &nonce, &aad, &mut data), tag);
        assert_eq!(data, sealed);
        super::xopen(&key, &nonce, &aad, &mut data, &tag).unwrap();
        assert_eq!(data, plain);
        let mut bad_tag = tag;
        bad_tag[15] ^= 1;
        let mut data = sealed.clone();
        assert_eq!(super::xopen(&key, &nonce, &aad, &mut data, &bad_tag), Err(crate::Error::Forged));
        assert_eq!(data, sealed);
        data[0] ^= 1;
        assert_eq!(super::xopen(&key, &nonce, &aad, &mut data, &tag), Err(crate::Error::Forged));
        data[0] ^= 1;
        let mut bad_nonce = nonce;
        bad_nonce[23] ^= 1;
        assert_eq!(super::xopen(&key, &bad_nonce, &aad, &mut data, &tag), Err(crate::Error::Forged));
        assert_eq!(data, sealed);
    }
}
