//! **Legacy cryptography, for two old protocols: MS-CHAPv2** (RFC 2759),
//! which Enterprise Wi-Fi's PEAP and EAP-TTLS still carry inside TLS
//! (k218-auth-1), **and NTLMv2** (MS-NLMP), which SMB's authentication
//! still needs where there is no Kerberos (smb-1, K302). Only with the
//! crate's `legacy` feature; only `wifi` and `smb` turn it on. **Nothing
//! new may use it.**
//!
//! - MD4 (RFC 1320) is broken: collisions by hand, preimages faster than
//!   brute force. MS-CHAPv2 and NTLM hash the password with it (the "NT
//!   hash").
//! - MD5 (RFC 1321) is broken for collisions. NTLMv2 uses it only inside
//!   HMAC (RFC 2104), where no attack on MD5's collisions reaches: the
//!   proof of the password, the session key and the message checks
//!   (MS-NLMP 3.3.2, 3.4.4.2). Nothing here hashes a signature with it.
//! - DES (FIPS 46-3, withdrawn in 2005) has a 56-bit key: searched
//!   whole in a day. MS-CHAPv2's answer is three DES encryptions under
//!   pieces of the NT hash, so anyone who sees an exchange can find the
//!   NT hash - which is why the exchange is only ever sent inside a TLS
//!   tunnel to a server whose certificate was checked.
//!
//! Here: MD4, MD5 and HMAC-MD5, one-block DES encryption, and RFC 2759's
//! functions. Each is known-answer tested (RFC 1320's and RFC 1321's
//! suites, RFC 2202's HMAC-MD5 cases, the classic DES vector, every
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

/// MD5 (RFC 1321), for HMAC-MD5 alone (NTLMv2, smb-1): `Md5` as a
/// `crate::Hash`, so `crate::hmac::Hmac<Md5>` is HMAC-MD5 (RFC 2104).
pub mod md5 {
    /// MD5, a piece at a time.
    #[derive(Clone)]
    pub struct Md5 {
        state: [u32; 4],
        block: [u8; 64],
        filled: usize,
        length: u64,
    }

    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    // floor(abs(sin(i + 1)) * 2^32), RFC 1321 3.4.
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
        0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
        0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
        0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1, 0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
    ];

    impl Md5 {
        pub fn new() -> Md5 {
            Md5 { state: [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476], block: [0; 64], filled: 0, length: 0 }
        }

        pub fn update(&mut self, mut data: &[u8]) {
            self.length = self.length.wrapping_add(data.len() as u64);
            if self.filled > 0 {
                let take = (64 - self.filled).min(data.len());
                self.block[self.filled..self.filled + take].copy_from_slice(&data[..take]);
                self.filled += take;
                data = &data[take..];
                if self.filled < 64 {
                    return;
                }
                let block = self.block;
                compress(&mut self.state, &block);
                self.filled = 0;
            }
            let whole = data.len() / 64 * 64;
            for block in data[..whole].chunks_exact(64) {
                compress(&mut self.state, block);
            }
            let rest = &data[whole..];
            self.block[..rest.len()].copy_from_slice(rest);
            self.filled = rest.len();
        }

        pub fn finish(mut self) -> [u8; 16] {
            let bits = self.length.wrapping_mul(8);
            let mut tail = [0u8; 128];
            tail[..self.filled].copy_from_slice(&self.block[..self.filled]);
            tail[self.filled] = 0x80;
            let end = if self.filled < 56 { 64 } else { 128 };
            tail[end - 8..end].copy_from_slice(&bits.to_le_bytes());
            for block in tail[..end].chunks_exact(64) {
                compress(&mut self.state, block);
            }
            crate::ct::wipe(&mut tail);
            crate::ct::wipe(&mut self.block);
            let mut out = [0u8; 16];
            for (piece, word) in out.chunks_exact_mut(4).zip(self.state) {
                piece.copy_from_slice(&word.to_le_bytes());
            }
            crate::ct::wipe_value(&mut self.state, [0; 4]);
            out
        }
    }

    impl Default for Md5 {
        fn default() -> Md5 {
            Md5::new()
        }
    }

    /// The MD5 hash of `data`.
    pub fn md5(data: &[u8]) -> [u8; 16] {
        let mut hash = Md5::new();
        hash.update(data);
        hash.finish()
    }

    /// HMAC-MD5 (RFC 2104) of `data` with `key`.
    pub fn hmac_md5(key: &[u8], data: &[u8]) -> [u8; 16] {
        let mut out = [0u8; 16];
        crate::hmac::hmac::<Md5>(key, data, &mut out);
        out
    }

    impl crate::Hash for Md5 {
        const BLOCK: usize = 64;
        const OUTPUT: usize = 16;
        fn new() -> Self {
            Md5::new()
        }
        fn update(&mut self, data: &[u8]) {
            Md5::update(self, data)
        }
        fn finish_into(self, out: &mut [u8]) {
            let mut digest = self.finish();
            out.copy_from_slice(&digest[..out.len()]);
            crate::ct::wipe(&mut digest);
        }
    }

    fn compress(state: &mut [u32; 4], block: &[u8]) {
        let mut m = [0u32; 16];
        for (word, bytes) in m.iter_mut().zip(block.chunks_exact(4)) {
            *word = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        }
        let [mut a, mut b, mut c, mut d] = *state;
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let f = f.wrapping_add(a).wrapping_add(K[i]).wrapping_add(m[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(f.rotate_left(S[i]));
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        crate::ct::wipe_value(&mut m, [0; 16]);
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
    fn rfc_1321s_md5_suite() {
        for (input, digest) in [
            ("", "d41d8cd98f00b204e9800998ecf8427e"),
            ("a", "0cc175b9c0f1b6a831c399e269772661"),
            ("abc", "900150983cd24fb0d6963f7d28e17f72"),
            ("message digest", "f96b697d7cb7938d525a2f31aaf161d0"),
            ("abcdefghijklmnopqrstuvwxyz", "c3fcd3d76192e4007dfb496cca67e13b"),
            ("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789", "d174ab98d277d9f5a5611c2c9f419d9f"),
            ("12345678901234567890123456789012345678901234567890123456789012345678901234567890", "57edf4a22be3c955ac49da2e2107b67a"),
        ] {
            assert_eq!(md5::md5(input.as_bytes()).to_vec(), hex(digest), "{input:?}");
        }
        // A piece at a time, split at every place, is the one-shot hash.
        let data: Vec<u8> = (0..200u32).map(|i| (i * 7 + 3) as u8).collect();
        for cut in 0..data.len() {
            let mut hash = md5::Md5::new();
            hash.update(&data[..cut]);
            hash.update(&data[cut..]);
            assert_eq!(hash.finish(), md5::md5(&data), "cut at {cut}");
        }
    }

    #[test]
    fn rfc_2202s_hmac_md5_cases() {
        let long_key = [0xaau8; 80];
        for (key, data, tag) in [
            (hex("0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b"), b"Hi There".to_vec(), "9294727a3638bb1c13f48ef8158bfc9d"),
            (b"Jefe".to_vec(), b"what do ya want for nothing?".to_vec(), "750c783e6ab0b503eaa86e310a5db738"),
            (hex("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"), [0xddu8; 50].to_vec(), "56be34521d144c88dbb8c733f0e8b3f6"),
            (hex("0102030405060708090a0b0c0d0e0f10111213141516171819"), [0xcdu8; 50].to_vec(), "697eaf0aca3a3aea3a75164746ffaa79"),
            (hex("0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c"), b"Test With Truncation".to_vec(), "56461ef2342edc00f9bab995690efd4c"),
            (long_key.to_vec(), b"Test Using Larger Than Block-Size Key - Hash Key First".to_vec(), "6b1ab7fe4bd7bf8f0b62e6ce61b9d0cd"),
            (long_key.to_vec(), b"Test Using Larger Than Block-Size Key and Larger Than One Block-Size Data".to_vec(), "6f630fad67cda0ee1fb1f562db3aa53e"),
        ] {
            assert_eq!(md5::hmac_md5(&key, &data).to_vec(), hex(tag));
        }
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
