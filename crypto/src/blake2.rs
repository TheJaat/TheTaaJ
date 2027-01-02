//! BLAKE2b and BLAKE2s (RFC 7693): fast hashes, keyed if wanted (then a
//! MAC with no HMAC around it), with any output length up to 64 or 32
//! bytes.
//!
//! The two are one design at two word sizes: BLAKE2b has 64-bit words,
//! 12 rounds and 128-byte blocks; BLAKE2s 32-bit words, 10 rounds and
//! 64-byte blocks. Each round mixes the 16-word working state with
//! ChaCha's quarter round (here called G), the message words taken in
//! an order the round's row of SIGMA gives. Unlike SHA-2 there is no
//! padding with the length: the count of bytes so far, and a flag on
//! the last block, go into the state instead - so the last block must
//! wait until `finish` knows it is the last.

use crate::Error;

/// The order each round takes the message words in.
const SIGMA: [[usize; 16]; 10] = [
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
    [11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4],
    [7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
    [9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13],
    [2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
    [12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11],
    [13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
    [6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5],
    [10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0],
];

macro_rules! blake2 {
    ($name:ident, $function:ident, $word:ty, $block:expr, $max:expr, $rounds:expr, $iv:expr, ($r1:expr, $r2:expr, $r3:expr, $r4:expr), $doc:expr) => {
        #[doc = $doc]
        #[derive(Clone)]
        pub struct $name {
            state: [$word; 8],
            block: [u8; $block],
            filled: usize,
            /// Bytes compressed so far.
            count: u128,
            output: usize,
        }

        impl $name {
            /// The longest output, and the longest key.
            pub const MAX: usize = $max;
            pub const BLOCK: usize = $block;

            /// A hash of `output` bytes (1 to MAX), keyed with `key` (at
            /// most MAX bytes; empty for none).
            pub fn new(output: usize, key: &[u8]) -> Result<Self, Error> {
                if output == 0 || output > $max || key.len() > $max {
                    return Err(Error::Length);
                }
                let mut state = $iv;
                // The parameter block: output length, key length, fanout
                // and depth 1 (sequential mode); no salt or personal.
                state[0] ^= 0x0101_0000 ^ ((key.len() as $word) << 8) ^ output as $word;
                let mut hash = $name { state, block: [0; $block], filled: 0, count: 0, output };
                if !key.is_empty() {
                    let mut block = [0u8; $block];
                    block[..key.len()].copy_from_slice(key);
                    hash.update(&block);
                    crate::ct::wipe(&mut block);
                }
                Ok(hash)
            }

            pub fn update(&mut self, mut data: &[u8]) {
                while !data.is_empty() {
                    // A full block is compressed only once more comes:
                    // it might be the last.
                    if self.filled == $block {
                        self.count += $block;
                        let block = self.block;
                        self.compress(&block, false);
                        self.filled = 0;
                    }
                    let take = ($block - self.filled).min(data.len());
                    self.block[self.filled..self.filled + take].copy_from_slice(&data[..take]);
                    self.filled += take;
                    data = &data[take..];
                }
            }

            /// Writes the digest to `out`, which must be as long as the
            /// output asked for.
            pub fn finish_into(mut self, out: &mut [u8]) {
                self.count += self.filled as u128;
                self.block[self.filled..].fill(0);
                let block = self.block;
                self.compress(&block, true);
                let mut digest = [0u8; $max];
                for (bytes, word) in digest.chunks_exact_mut(core::mem::size_of::<$word>()).zip(self.state) {
                    bytes.copy_from_slice(&word.to_le_bytes());
                }
                out.copy_from_slice(&digest[..self.output.min(out.len())]);
            }

            fn compress(&mut self, block: &[u8; $block], last: bool) {
                const SIZE: usize = core::mem::size_of::<$word>();
                let mut m = [0 as $word; 16];
                for (word, bytes) in m.iter_mut().zip(block.chunks_exact(SIZE)) {
                    *word = <$word>::from_le_bytes(bytes.try_into().expect("a word"));
                }
                let mut v = [0 as $word; 16];
                v[..8].copy_from_slice(&self.state);
                v[8..].copy_from_slice(&$iv);
                v[12] ^= self.count as $word;
                v[13] ^= (self.count >> (8 * SIZE)) as $word;
                if last {
                    v[14] = !v[14];
                }
                let g = |v: &mut [$word; 16], a: usize, b: usize, c: usize, d: usize, x: $word, y: $word| {
                    v[a] = v[a].wrapping_add(v[b]).wrapping_add(x);
                    v[d] = (v[d] ^ v[a]).rotate_right($r1);
                    v[c] = v[c].wrapping_add(v[d]);
                    v[b] = (v[b] ^ v[c]).rotate_right($r2);
                    v[a] = v[a].wrapping_add(v[b]).wrapping_add(y);
                    v[d] = (v[d] ^ v[a]).rotate_right($r3);
                    v[c] = v[c].wrapping_add(v[d]);
                    v[b] = (v[b] ^ v[c]).rotate_right($r4);
                };
                for round in 0..$rounds {
                    let s = &SIGMA[round % 10];
                    g(&mut v, 0, 4, 8, 12, m[s[0]], m[s[1]]);
                    g(&mut v, 1, 5, 9, 13, m[s[2]], m[s[3]]);
                    g(&mut v, 2, 6, 10, 14, m[s[4]], m[s[5]]);
                    g(&mut v, 3, 7, 11, 15, m[s[6]], m[s[7]]);
                    g(&mut v, 0, 5, 10, 15, m[s[8]], m[s[9]]);
                    g(&mut v, 1, 6, 11, 12, m[s[10]], m[s[11]]);
                    g(&mut v, 2, 7, 8, 13, m[s[12]], m[s[13]]);
                    g(&mut v, 3, 4, 9, 14, m[s[14]], m[s[15]]);
                }
                for (i, s) in self.state.iter_mut().enumerate() {
                    *s ^= v[i] ^ v[i + 8];
                }
            }
        }

        /// The hash of `data`, keyed with `key` (empty for none), into
        /// all of `out` (1 to MAX bytes).
        pub fn $function(out: &mut [u8], key: &[u8], data: &[u8]) -> Result<(), Error> {
            let mut hash = $name::new(out.len(), key)?;
            hash.update(data);
            hash.finish_into(out);
            Ok(())
        }
    };
}

blake2!(Blake2b, blake2b, u64, 128, 64, 12, crate::sha2::H512, (32, 24, 16, 63), "BLAKE2b: 64-bit words, up to 64 bytes out.");
blake2!(Blake2s, blake2s, u32, 64, 32, 10, crate::sha2::H256, (16, 12, 8, 7), "BLAKE2s: 32-bit words, up to 32 bytes out.");

/// BLAKE2s-256 as a `Hash` (wireguard-1): WireGuard's HMAC and HKDF are
/// over it (the whitepaper's 5.4: HMAC-BLAKE2s, 64-byte blocks).
impl crate::Hash for Blake2s {
    const BLOCK: usize = 64;
    const OUTPUT: usize = 32;
    fn new() -> Self {
        Blake2s::new(32, &[]).expect("32 bytes, no key")
    }
    fn update(&mut self, data: &[u8]) {
        Blake2s::update(self, data);
    }
    fn finish_into(self, out: &mut [u8]) {
        let mut digest = [0u8; 32];
        Blake2s::finish_into(self, &mut digest);
        out.copy_from_slice(&digest[..out.len()]);
        crate::ct::wipe(&mut digest);
    }
}

/// BLAKE2b-512 as a `Hash`, for HMAC and HKDF.
impl crate::Hash for Blake2b {
    const BLOCK: usize = 128;
    const OUTPUT: usize = 64;
    fn new() -> Self {
        Blake2b::new(64, &[]).expect("64 bytes, no key")
    }
    fn update(&mut self, data: &[u8]) {
        Blake2b::update(self, data);
    }
    fn finish_into(self, out: &mut [u8]) {
        let mut digest = [0u8; 64];
        Blake2b::finish_into(self, &mut digest);
        out.copy_from_slice(&digest[..out.len()]);
    }
}
