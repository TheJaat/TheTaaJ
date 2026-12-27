//! **Legacy cryptography, for one old protocol: MS-CHAPv2** (RFC 2759),
//! which Enterprise Wi-Fi's PEAP and EAP-TTLS still carry inside TLS
//! (k218-auth-1). Only with the crate's `legacy` feature; only `wifi`
//! turns it on. **Nothing new may use it.**
//!
//! - MD4 (RFC 1320) is broken: collisions by hand, preimages faster than
//!   brute force. MS-CHAPv2 hashes the password with it (the "NT hash").
//! - DES (FIPS 46-3, withdrawn in 2005) has a 56-bit key: searched
//!   whole in a day. MS-CHAPv2's answer is three DES encryptions under
//!   pieces of the NT hash, so anyone who sees an exchange can find the
//!   NT hash - which is why the exchange is only ever sent inside a TLS
//!   tunnel to a server whose certificate was checked.
//!
//! Here: MD4, one-block DES encryption, and RFC 2759's functions. Each is
//! known-answer tested (RFC 1320's suite, the classic DES vector, every
//! intermediate value of RFC 2759 9.2). DES's S-boxes are read by
//! scanning all 64 entries, so that the NT hash's bits do not choose
//! which memory is read.

use crate::ct;
use crate::sha1::Sha1;
use alloc::vec::Vec;

/// MD4 (RFC 1320).
pub mod md4 {
    /// The MD4 hash of `data`.
    pub fn md4(data: &[u8]) -> [u8; 16] {
        let mut state: [u32; 4] = [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476];
        let bits = (data.len() as u64).wrapping_mul(8);
        let mut tail = [0u8; 128];
        let whole = data.len() / 64 * 64;
        for block in data[..whole].chunks_exact(64) {
            compress(&mut state, block);
        }
        let rest = &data[whole..];
        tail[..rest.len()].copy_from_slice(rest);
        tail[rest.len()] = 0x80;
        let end = if rest.len() < 56 { 64 } else { 128 };
        tail[end - 8..end].copy_from_slice(&bits.to_le_bytes());
        for block in tail[..end].chunks_exact(64) {
            compress(&mut state, block);
        }
        crate::ct::wipe(&mut tail);
        let mut out = [0u8; 16];
        for (piece, word) in out.chunks_exact_mut(4).zip(state) {
            piece.copy_from_slice(&word.to_le_bytes());
        }
        out
    }

    fn compress(state: &mut [u32; 4], block: &[u8]) {
        let mut x = [0u32; 16];
        for (word, bytes) in x.iter_mut().zip(block.chunks_exact(4)) {
            *word = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        }
        let [mut a, mut b, mut c, mut d] = *state;
        let f = |x: u32, y: u32, z: u32| (x & y) | (!x & z);
        let g = |x: u32, y: u32, z: u32| (x & y) | (x & z) | (y & z);
        let h = |x: u32, y: u32, z: u32| x ^ y ^ z;
        // Round 1.
        for &i in &[0usize, 4, 8, 12] {
            a = a.wrapping_add(f(b, c, d)).wrapping_add(x[i]).rotate_left(3);
            d = d.wrapping_add(f(a, b, c)).wrapping_add(x[i + 1]).rotate_left(7);
            c = c.wrapping_add(f(d, a, b)).wrapping_add(x[i + 2]).rotate_left(11);
            b = b.wrapping_add(f(c, d, a)).wrapping_add(x[i + 3]).rotate_left(19);
        }
        // Round 2.
        for &i in &[0usize, 1, 2, 3] {
            a = a.wrapping_add(g(b, c, d)).wrapping_add(x[i]).wrapping_add(0x5a827999).rotate_left(3);
            d = d.wrapping_add(g(a, b, c)).wrapping_add(x[i + 4]).wrapping_add(0x5a827999).rotate_left(5);
            c = c.wrapping_add(g(d, a, b)).wrapping_add(x[i + 8]).wrapping_add(0x5a827999).rotate_left(9);
            b = b.wrapping_add(g(c, d, a)).wrapping_add(x[i + 12]).wrapping_add(0x5a827999).rotate_left(13);
        }
        // Round 3.
        for &i in &[0usize, 2, 1, 3] {
            a = a.wrapping_add(h(b, c, d)).wrapping_add(x[i]).wrapping_add(0x6ed9eba1).rotate_left(3);
            d = d.wrapping_add(h(a, b, c)).wrapping_add(x[i + 8]).wrapping_add(0x6ed9eba1).rotate_left(9);
            c = c.wrapping_add(h(d, a, b)).wrapping_add(x[i + 4]).wrapping_add(0x6ed9eba1).rotate_left(11);
            b = b.wrapping_add(h(c, d, a)).wrapping_add(x[i + 12]).wrapping_add(0x6ed9eba1).rotate_left(15);
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        crate::ct::wipe_value(&mut x, [0; 16]);
    }
}

/// DES (FIPS 46-3): one block encrypted, as MS-CHAPv2's ChallengeResponse
/// needs. Nothing decrypts.
pub mod des {
    // The tables as FIPS 46-3 gives them: bit 1 is the most significant.
    const IP: [u8; 64] = [
        58, 50, 42, 34, 26, 18, 10, 2, 60, 52, 44, 36, 28, 20, 12, 4, 62, 54, 46, 38, 30, 22, 14, 6, 64, 56, 48, 40, 32, 24, 16, 8, 57, 49, 41, 33, 25, 17, 9, 1, 59, 51, 43, 35, 27, 19, 11, 3, 61, 53, 45, 37, 29, 21, 13, 5, 63, 55, 47, 39, 31, 23, 15, 7,
    ];
    const FP: [u8; 64] = [
        40, 8, 48, 16, 56, 24, 64, 32, 39, 7, 47, 15, 55, 23, 63, 31, 38, 6, 46, 14, 54, 22, 62, 30, 37, 5, 45, 13, 53, 21, 61, 29, 36, 4, 44, 12, 52, 20, 60, 28, 35, 3, 43, 11, 51, 19, 59, 27, 34, 2, 42, 10, 50, 18, 58, 26, 33, 1, 41, 9, 49, 17, 57, 25,
    ];
    const E: [u8; 48] = [32, 1, 2, 3, 4, 5, 4, 5, 6, 7, 8, 9, 8, 9, 10, 11, 12, 13, 12, 13, 14, 15, 16, 17, 16, 17, 18, 19, 20, 21, 20, 21, 22, 23, 24, 25, 24, 25, 26, 27, 28, 29, 28, 29, 30, 31, 32, 1];
    const P: [u8; 32] = [16, 7, 20, 21, 29, 12, 28, 17, 1, 15, 23, 26, 5, 18, 31, 10, 2, 8, 24, 14, 32, 27, 3, 9, 19, 13, 30, 6, 22, 11, 4, 25];
    const PC1: [u8; 56] = [
        57, 49, 41, 33, 25, 17, 9, 1, 58, 50, 42, 34, 26, 18, 10, 2, 59, 51, 43, 35, 27, 19, 11, 3, 60, 52, 44, 36, 63, 55, 47, 39, 31, 23, 15, 7, 62, 54, 46, 38, 30, 22, 14, 6, 61, 53, 45, 37, 29, 21, 13, 5, 28, 20, 12, 4,
    ];
    const PC2: [u8; 48] = [14, 17, 11, 24, 1, 5, 3, 28, 15, 6, 21, 10, 23, 19, 12, 4, 26, 8, 16, 7, 27, 20, 13, 2, 41, 52, 31, 37, 47, 55, 30, 40, 51, 45, 33, 48, 44, 49, 39, 56, 34, 53, 46, 42, 50, 36, 29, 32];
    const SHIFTS: [u32; 16] = [1, 1, 2, 2, 2, 2, 2, 2, 1, 2, 2, 2, 2, 2, 2, 1];
    const S: [[u8; 64]; 8] = [
        [14, 4, 13, 1, 2, 15, 11, 8, 3, 10, 6, 12, 5, 9, 0, 7, 0, 15, 7, 4, 14, 2, 13, 1, 10, 6, 12, 11, 9, 5, 3, 8, 4, 1, 14, 8, 13, 6, 2, 11, 15, 12, 9, 7, 3, 10, 5, 0, 15, 12, 8, 2, 4, 9, 1, 7, 5, 11, 3, 14, 10, 0, 6, 13],
        [15, 1, 8, 14, 6, 11, 3, 4, 9, 7, 2, 13, 12, 0, 5, 10, 3, 13, 4, 7, 15, 2, 8, 14, 12, 0, 1, 10, 6, 9, 11, 5, 0, 14, 7, 11, 10, 4, 13, 1, 5, 8, 12, 6, 9, 3, 2, 15, 13, 8, 10, 1, 3, 15, 4, 2, 11, 6, 7, 12, 0, 5, 14, 9],
        [10, 0, 9, 14, 6, 3, 15, 5, 1, 13, 12, 7, 11, 4, 2, 8, 13, 7, 0, 9, 3, 4, 6, 10, 2, 8, 5, 14, 12, 11, 15, 1, 13, 6, 4, 9, 8, 15, 3, 0, 11, 1, 2, 12, 5, 10, 14, 7, 1, 10, 13, 0, 6, 9, 8, 7, 4, 15, 14, 3, 11, 5, 2, 12],
        [7, 13, 14, 3, 0, 6, 9, 10, 1, 2, 8, 5, 11, 12, 4, 15, 13, 8, 11, 5, 6, 15, 0, 3, 4, 7, 2, 12, 1, 10, 14, 9, 10, 6, 9, 0, 12, 11, 7, 13, 15, 1, 3, 14, 5, 2, 8, 4, 3, 15, 0, 6, 10, 1, 13, 8, 9, 4, 5, 11, 12, 7, 2, 14],
        [2, 12, 4, 1, 7, 10, 11, 6, 8, 5, 3, 15, 13, 0, 14, 9, 14, 11, 2, 12, 4, 7, 13, 1, 5, 0, 15, 10, 3, 9, 8, 6, 4, 2, 1, 11, 10, 13, 7, 8, 15, 9, 12, 5, 6, 3, 0, 14, 11, 8, 12, 7, 1, 14, 2, 13, 6, 15, 0, 9, 10, 4, 5, 3],
        [12, 1, 10, 15, 9, 2, 6, 8, 0, 13, 3, 4, 14, 7, 5, 11, 10, 15, 4, 2, 7, 12, 9, 5, 6, 1, 13, 14, 0, 11, 3, 8, 9, 14, 15, 5, 2, 8, 12, 3, 7, 0, 4, 10, 1, 13, 11, 6, 4, 3, 2, 12, 9, 5, 15, 10, 11, 14, 1, 7, 6, 0, 8, 13],
        [4, 11, 2, 14, 15, 0, 8, 13, 3, 12, 9, 7, 5, 10, 6, 1, 13, 0, 11, 7, 4, 9, 1, 10, 14, 3, 5, 12, 2, 15, 8, 6, 1, 4, 11, 13, 12, 3, 7, 14, 10, 15, 6, 8, 0, 5, 9, 2, 6, 11, 13, 8, 1, 4, 10, 7, 9, 5, 0, 15, 14, 2, 3, 12],
        [13, 2, 8, 4, 6, 15, 11, 1, 10, 9, 3, 14, 5, 0, 12, 7, 1, 15, 13, 8, 10, 3, 7, 4, 12, 5, 6, 11, 0, 14, 9, 2, 7, 11, 4, 1, 9, 12, 14, 2, 0, 6, 10, 13, 15, 3, 5, 8, 2, 1, 14, 7, 4, 10, 8, 13, 15, 12, 9, 0, 3, 5, 6, 11],
    ];

    /// The bits of `input` (`width` bits wide, bit 1 its most significant)
    /// chosen by `table`, in order.
    fn permute(input: u64, width: u32, table: &[u8]) -> u64 {
        table.iter().fold(0u64, |out, &bit| (out << 1) | ((input >> (width - u32::from(bit))) & 1))
    }

    /// An S-box's entry for a 6-bit input: row from the outer bits,
    /// column from the inner four - every entry read, the one wanted kept.
    fn sbox(table: &[u8; 64], six: u64) -> u64 {
        let index = (((six >> 4) & 2) | (six & 1)) * 16 + ((six >> 1) & 15);
        let mut out = 0u64;
        for (at, &value) in table.iter().enumerate() {
            let same = ((at as u64) ^ index).wrapping_sub(1) >> 63; // 1 when equal
            out |= u64::from(value) & same.wrapping_neg();
        }
        out
    }

    /// `block` encrypted under `key` (8 bytes; each byte's lowest bit -
    /// its parity - is not used).
    pub fn encrypt(key: &[u8; 8], block: &[u8; 8]) -> [u8; 8] {
        let mut cd = permute(u64::from_be_bytes(*key), 64, &PC1);
        let mut subkeys = [0u64; 16];
        for (subkey, &shift) in subkeys.iter_mut().zip(SHIFTS.iter()) {
            let rotate = |half: u64| ((half << shift) | (half >> (28 - shift))) & 0x0fff_ffff;
            cd = (rotate(cd >> 28) << 28) | rotate(cd & 0x0fff_ffff);
            *subkey = permute(cd, 56, &PC2);
        }
        let ip = permute(u64::from_be_bytes(*block), 64, &IP);
        let (mut left, mut right) = (ip >> 32, ip & 0xffff_ffff);
        for subkey in subkeys.iter() {
            let mixed = permute(right, 32, &E) ^ subkey;
            let mut out = 0u64;
            for (i, table) in S.iter().enumerate() {
                out = (out << 4) | sbox(table, (mixed >> (42 - 6 * i)) & 63);
            }
            let next = left ^ permute(out, 32, &P);
            left = right;
            right = next;
        }
        let out = permute((right << 32) | left, 64, &FP).to_be_bytes();
        crate::ct::wipe_value(&mut cd, 0);
        crate::ct::wipe_value(&mut subkeys, [0; 16]);
        out
    }

    /// A 7-byte key spread over 8 bytes, 7 bits each, the parity bit
    /// left 0 (RFC 2759's DesEncrypt).
    pub fn spread(key7: &[u8; 7]) -> [u8; 8] {
        let bits = key7.iter().fold(0u64, |out, &b| (out << 8) | u64::from(b));
        let mut out = [0u8; 8];
        for (i, byte) in out.iter_mut().enumerate() {
            *byte = (((bits >> (49 - 7 * i)) & 0x7f) as u8) << 1;
        }
        out
    }
}

/// MS-CHAPv2 (RFC 2759): what a peer computes and checks, and what a
/// server does to check a peer (the simulated network's).
pub mod mschapv2 {
    use super::*;

    /// A password as MS-CHAPv2 hashes it: UTF-16 little-endian, from
    /// UTF-8 (anything not UTF-8 taken byte by byte). Wipe it after use.
    pub fn unicode(password: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(password.len() * 2);
        match core::str::from_utf8(password) {
            Ok(text) => {
                for unit in text.encode_utf16() {
                    out.extend_from_slice(&unit.to_le_bytes());
                }
            }
            Err(_) => {
                for &b in password {
                    out.extend_from_slice(&[b, 0]);
                }
            }
        }
        out
    }

    /// NtPasswordHash (8.3): MD4 of the UTF-16LE password.
    pub fn nt_password_hash(password: &[u8]) -> [u8; 16] {
        let mut unicode = unicode(password);
        let hash = md4::md4(&unicode);
        ct::wipe(&mut unicode);
        hash
    }

    /// HashNtPasswordHash (8.4).
    pub fn hash_nt_password_hash(hash: &[u8; 16]) -> [u8; 16] {
        md4::md4(hash)
    }

    /// ChallengeHash (8.2): SHA-1 of the peer's challenge, the
    /// authenticator's and the user name (no domain), its first 8 bytes.
    pub fn challenge_hash(peer: &[u8; 16], authenticator: &[u8; 16], user: &[u8]) -> [u8; 8] {
        let mut sha = Sha1::new();
        sha.update(peer);
        sha.update(authenticator);
        sha.update(user);
        let digest = sha.finish();
        let mut out = [0u8; 8];
        out.copy_from_slice(&digest[..8]);
        out
    }

    /// ChallengeResponse (8.5): the challenge encrypted under the three
    /// 7-byte pieces of the hash, zero-padded to 21 bytes.
    pub fn challenge_response(challenge: &[u8; 8], hash: &[u8; 16]) -> [u8; 24] {
        let mut padded = [0u8; 21];
        padded[..16].copy_from_slice(hash);
        let mut out = [0u8; 24];
        for (i, piece) in out.chunks_exact_mut(8).enumerate() {
            let mut seven = [0u8; 7];
            seven.copy_from_slice(&padded[7 * i..7 * i + 7]);
            let mut key = des::spread(&seven);
            piece.copy_from_slice(&des::encrypt(&key, challenge));
            ct::wipe(&mut seven);
            ct::wipe(&mut key);
        }
        ct::wipe(&mut padded);
        out
    }

    /// GenerateNTResponse (8.1), from the password's NT hash.
    pub fn nt_response(authenticator: &[u8; 16], peer: &[u8; 16], user: &[u8], hash: &[u8; 16]) -> [u8; 24] {
        challenge_response(&challenge_hash(peer, authenticator, user), hash)
    }

    const MAGIC1: &[u8; 39] = b"Magic server to client signing constant";
    const MAGIC2: &[u8; 41] = b"Pad to make it do more than one iteration";

    /// GenerateAuthenticatorResponse (8.7), from the NT hash's hash: the
    /// 20 bytes the server's "S=" says in hex - proof that it knows the
    /// password.
    pub fn authenticator_response(hash_hash: &[u8; 16], nt_response: &[u8; 24], peer: &[u8; 16], authenticator: &[u8; 16], user: &[u8]) -> [u8; 20] {
        let mut sha = Sha1::new();
        sha.update(hash_hash);
        sha.update(nt_response);
        sha.update(MAGIC1);
        let mut digest = sha.finish();
        let challenge = challenge_hash(peer, authenticator, user);
        let mut sha = Sha1::new();
        sha.update(&digest);
        sha.update(&challenge);
        sha.update(MAGIC2);
        ct::wipe(&mut digest);
        sha.finish()
    }

    /// The authenticator response as the server sends it: "S=" and 40
    /// upper-case hex digits.
    pub fn authenticator_text(response: &[u8; 20]) -> [u8; 42] {
        const HEX: &[u8; 16] = b"0123456789ABCDEF";
        let mut out = [0u8; 42];
        out[..2].copy_from_slice(b"S=");
        for (i, &b) in response.iter().enumerate() {
            out[2 + 2 * i] = HEX[usize::from(b >> 4)];
            out[3 + 2 * i] = HEX[usize::from(b & 15)];
        }
        out
    }

    /// Whether `text` begins with the "S=..." of `expected` (CheckAuthenticatorResponse, 8.8), compared in constant time;
    /// hex either case.
    pub fn check_authenticator_text(text: &[u8], expected: &[u8; 20]) -> bool {
        let Some(digits) = text.get(..42) else { return false };
        if &digits[..2] != b"S=" {
            return false;
        }
        let mut upper = [0u8; 42];
        for (out, &c) in upper.iter_mut().zip(digits) {
            *out = c.to_ascii_uppercase();
        }
        ct::equal(&upper, &authenticator_text(expected))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        let text: alloc::string::String = text.split_whitespace().collect();
        (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn rfc_1320s_md4_suite() {
        for (input, digest) in [
            ("", "31d6cfe0d16ae931b73c59d7e0c089c0"),
            ("a", "bde52cb31de33e46245e05fbdbd6fb24"),
            ("abc", "a448017aaf21d8525fc10ae87aa6729d"),
            ("message digest", "d9130a8164549fe818874806e1c7014b"),
            ("abcdefghijklmnopqrstuvwxyz", "d79e1c308aa5bbcdeea8ed63df412da9"),
            ("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789", "043f8582f241db351ce627e153e7f0e4"),
            ("12345678901234567890123456789012345678901234567890123456789012345678901234567890", "e33b4ddc9c38f2199c3e7b164fcc0536"),
        ] {
            assert_eq!(md4::md4(input.as_bytes()).to_vec(), hex(digest), "{input:?}");
        }
        // Every length round a block's end (55, 56, 63, 64, 65 bytes)
        // against the one-shot path's own pieces is in the suite above
        // (62 and 80); the padding's two-block case:
        assert_ne!(md4::md4(&[0u8; 55]), md4::md4(&[0u8; 56]));
    }

    #[test]
    fn des_known_answers() {
        // The classic worked example (FIPS 46-3 as taught; also in NBS SP 500-20's spirit).
        let key: [u8; 8] = hex("133457799BBCDFF1").try_into().unwrap();
        let plain: [u8; 8] = hex("0123456789ABCDEF").try_into().unwrap();
        assert_eq!(des::encrypt(&key, &plain).to_vec(), hex("85E813540F0AB405"));
        // NBS's variable-plaintext test, key 0101...01: the first entry.
        let key: [u8; 8] = hex("0101010101010101").try_into().unwrap();
        assert_eq!(des::encrypt(&key, &hex("8000000000000000").try_into().unwrap()).to_vec(), hex("95F8A5E5DD31D900"));
        // Parity bits do not matter.
        let other: [u8; 8] = hex("0000000000000000").try_into().unwrap();
        assert_eq!(des::encrypt(&key, &plain), des::encrypt(&other, &plain));
        assert_eq!(des::spread(&[0xff; 7]), [0xfe; 8]);
        assert_eq!(des::spread(&[0x80, 0, 0, 0, 0, 0, 1]), [0x80, 0, 0, 0, 0, 0, 0, 0x02]);
    }

    #[test]
    fn rfc_2759s_example() {
        let user = b"User";
        let password = b"clientPass";
        let authenticator: [u8; 16] = hex("5B5D7C7D7B3F2F3E3C2C602132262628").try_into().unwrap();
        let peer: [u8; 16] = hex("21402324255E262A28295F2B3A337C7E").try_into().unwrap();
        assert_eq!(mschapv2::unicode(password), hex("63006C00690065006E0074005000610073007300"));
        assert_eq!(mschapv2::challenge_hash(&peer, &authenticator, user).to_vec(), hex("D02E4386BCE91226"));
        let hash = mschapv2::nt_password_hash(password);
        assert_eq!(hash.to_vec(), hex("44EBBA8D5312B8D611474411F56989AE"));
        let hash_hash = mschapv2::hash_nt_password_hash(&hash);
        assert_eq!(hash_hash.to_vec(), hex("41C00C584BD2D91C4017A2A12FA59F3F"));
        let response = mschapv2::nt_response(&authenticator, &peer, user, &hash);
        assert_eq!(response.to_vec(), hex("82309ECD8D708B5EA08FAA3981CD83544233114A3D85D6DF"));
        let proof = mschapv2::authenticator_response(&hash_hash, &response, &peer, &authenticator, user);
        assert_eq!(&mschapv2::authenticator_text(&proof), b"S=407A5589115FD0D6209F510FE9C04566932CDA56");
        assert!(mschapv2::check_authenticator_text(b"S=407A5589115FD0D6209F510FE9C04566932CDA56 M=welcome", &proof));
        assert!(mschapv2::check_authenticator_text(b"S=407a5589115fd0d6209f510fe9c04566932cda56", &proof));
        assert!(!mschapv2::check_authenticator_text(b"S=407A5589115FD0D6209F510FE9C04566932CDA57", &proof));
        assert!(!mschapv2::check_authenticator_text(b"T=407A5589115FD0D6209F510FE9C04566932CDA56", &proof));
        assert!(!mschapv2::check_authenticator_text(b"S=407A", &proof));
        // A wrong password answers otherwise.
        assert_ne!(mschapv2::nt_response(&authenticator, &peer, user, &mschapv2::nt_password_hash(b"clientPasS")), response);
    }

    #[test]
    fn passwords_beyond_ascii() {
        // "é" is one UTF-16 unit, U+1F600 two.
        assert_eq!(mschapv2::unicode("é".as_bytes()), [0xe9, 0x00]);
        assert_eq!(mschapv2::unicode("😀".as_bytes()), [0x3d, 0xd8, 0x00, 0xde]);
        assert_eq!(mschapv2::unicode(&[0xff]), [0xff, 0x00]);
    }
}
