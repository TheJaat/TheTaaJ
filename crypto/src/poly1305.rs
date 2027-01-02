//! Poly1305 (RFC 8439): a one-time authenticator. The message, in
//! 16-byte pieces each with a 1 above its top byte, is the coefficients
//! of a polynomial, evaluated at the key's first half `r` modulo the
//! prime 2^130 - 5; the key's second half `s` is added. A key must be
//! used once: ChaCha20-Poly1305 makes a new one per message.
//!
//! The arithmetic is in 64-bit words (crypto-fast-1; OpenSSL's
//! poly1305.c's base 2^64): h in two words and a few bits, r in two, so
//! a block is four 64x64-bit products where three limbs of 44 bits took
//! nine. Every step is the same whatever the numbers: no branches; the
//! carries are the CPU's (add with carry). The 44-bit way stays in the
//! tests, to check this one against.

/// Poly1305, a piece at a time.
#[derive(Clone)]
pub struct Poly1305 {
    /// r, clamped, in two words.
    r: [u64; 2],
    /// r1 + r1 / 4 = r1 * 5 / 4 (r1's low two bits are 0): what folds
    /// back in from 2^130.
    s1: u64,
    /// The running value, h0 + h1 2^64 + h2 2^128, not wholly reduced.
    h: [u64; 3],
    pad: [u64; 2],
    block: [u8; 16],
    filled: usize,
    /// r's powers for the vector routine (`vector_table`), made the
    /// first time a long run of blocks comes; `has_table` says so.
    table: [u64; 80],
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
    has_table: bool,
}

fn le64(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes.try_into().expect("eight bytes"))
}

impl Poly1305 {
    pub fn new(key: &[u8; 32]) -> Self {
        // r is "clamped": some of its bits always 0, as the RFC says.
        let r0 = le64(&key[0..8]) & 0x0fff_fffc_0fff_ffff;
        let r1 = le64(&key[8..16]) & 0x0fff_fffc_0fff_fffc;
        Poly1305 {
            r: [r0, r1],
            s1: r1 + (r1 >> 2),
            h: [0; 3],
            pad: [le64(&key[16..24]), le64(&key[24..32])],
            block: [0; 16],
            filled: 0,
            table: [0; 80],
            has_table: false,
        }
    }

    /// The vector routine's table (hw::poly1305_blocks, crypto-fast-2):
    /// r^4 in five 26-bit limbs, each in all four 64-bit lanes, then 5
    /// times limbs 1 to 4 (what folds back from 2^130); the same for the
    /// last product, whose lanes - blocks 0, 2, 1, 3 of a group, as the
    /// routine's unpack leaves them - take r^4, r^2, r^3 and r; then the
    /// 26-bit mask and 2^24 in all four lanes. Powers wholly reduced, so
    /// each limb is below 2^26.
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
    fn vector_table(&mut self) {
        let [r0, r1] = self.r;
        let mut power = [[0u64; 5]; 4];
        let mut x = [r0, r1, 0];
        for (k, limbs) in power.iter_mut().enumerate() {
            if k > 0 {
                x = multiply(x, r0, r1, self.s1);
            }
            *limbs = limbs26(reduce_fully(x));
        }
        crate::ct::wipe_words(&mut x);
        let t = &mut self.table;
        for lane in 0..4 {
            for k in 0..5 {
                t[4 * k + lane] = power[3][k];
            }
            for k in 1..5 {
                t[20 + 4 * (k - 1) + lane] = 5 * power[3][k];
            }
            // (Indexed in place: no copy of a power to wipe.)
            let last = [3, 1, 2, 0][lane];
            for k in 0..5 {
                t[36 + 4 * k + lane] = power[last][k];
            }
            for k in 1..5 {
                t[56 + 4 * (k - 1) + lane] = 5 * power[last][k];
            }
            t[72 + lane] = (1 << 26) - 1;
            t[76 + lane] = 1 << 24;
        }
        for limbs in power.iter_mut() {
            crate::ct::wipe_words(limbs);
        }
        self.has_table = true;
    }

    /// h = (h + block + high 2^128) * r, mod 2^130 - 5 (not wholly
    /// reduced: h2 stays below 8), for each 16-byte block of `blocks`.
    #[cfg_attr(not(target_arch = "x86_64"), allow(unused_mut))]
    fn blocks(&mut self, mut blocks: &[u8], high: u64) {
        // Long runs of whole blocks four at a time on the vector
        // registers (AVX2; crypto-fast-2), the same sums.
        #[cfg(target_arch = "x86_64")]
        if high == 1 && blocks.len() >= VECTOR_FROM && crate::hw::poly1305() {
            if !self.has_table {
                self.vector_table();
            }
            let run = blocks.len() & !63;
            let mut limbs = limbs26(self.h);
            crate::hw::poly1305_blocks(&self.table, &mut limbs, &blocks[..run]);
            self.h = from_limbs26(limbs);
            crate::ct::wipe_words(&mut limbs);
            blocks = &blocks[run..];
        }
        let [r0, r1] = self.r;
        let s1 = self.s1;
        let [mut h0, mut h1, mut h2] = self.h;
        let m = |a: u64, b: u64| u128::from(a) * u128::from(b);
        for block in blocks.chunks_exact(16) {
            // h += block.
            let (t0, t1) = (le64(&block[0..8]), le64(&block[8..16]));
            let (sum0, c0) = h0.overflowing_add(t0);
            let (sum1, c1) = h1.overflowing_add(t1);
            let (sum1, c2) = sum1.overflowing_add(u64::from(c0));
            h0 = sum0;
            h1 = sum1;
            h2 += u64::from(c1) + u64::from(c2) + high;
            // h *= r: 2^128 r1 is 2^130 r1 / 4 = 5 r1 / 4 = s1.
            let d0 = m(h0, r0) + m(h1, s1);
            let d1 = m(h0, r1) + m(h1, r0) + u128::from(h2 * s1) + (d0 >> 64);
            let d2 = h2 * r0 + (d1 >> 64) as u64;
            h0 = d0 as u64;
            h1 = d1 as u64;
            // What is past 2^130 back in, times 5.
            let c = (d2 >> 2) + (d2 & !3);
            h2 = d2 & 3;
            let (sum0, c0) = h0.overflowing_add(c);
            let (sum1, c1) = h1.overflowing_add(u64::from(c0));
            h0 = sum0;
            h1 = sum1;
            h2 += u64::from(c1);
        }
        self.h = [h0, h1, h2];
    }

    pub fn update(&mut self, mut data: &[u8]) {
        if self.filled > 0 {
            let take = (16 - self.filled).min(data.len());
            self.block[self.filled..self.filled + take].copy_from_slice(&data[..take]);
            self.filled += take;
            data = &data[take..];
            if self.filled < 16 {
                return;
            }
            let block = self.block;
            self.blocks(&block, 1);
            self.filled = 0;
        }
        let whole = data.len() & !15;
        self.blocks(&data[..whole], 1);
        let rest = &data[whole..];
        self.block[..rest.len()].copy_from_slice(rest);
        self.filled = rest.len();
    }

    pub fn finish(mut self) -> [u8; 16] {
        if self.filled > 0 {
            // The last piece: its 1 just above it, in the block.
            self.block[self.filled] = 1;
            self.block[self.filled + 1..].fill(0);
            let block = self.block;
            self.blocks(&block, 0);
        }
        let [mut h0, mut h1, h2] = self.h;
        // g = h + 5: if that reaches 2^130, h was at least p (h is below
        // 2p here), and g's low 128 bits are h reduced. Chosen with a
        // mask.
        let (g0, c0) = h0.overflowing_add(5);
        let (g1, c1) = h1.overflowing_add(u64::from(c0));
        let g2 = h2 + u64::from(c1);
        let take_g = crate::ct::mask64(g2 >> 2);
        h0 = (h0 & !take_g) | (g0 & take_g);
        h1 = (h1 & !take_g) | (g1 & take_g);
        // + s, mod 2^128.
        let [t0, t1] = self.pad;
        let (low, c) = h0.overflowing_add(t0);
        let high = h1.wrapping_add(t1).wrapping_add(u64::from(c));
        let mut out = [0u8; 16];
        out[..8].copy_from_slice(&low.to_le_bytes());
        out[8..].copy_from_slice(&high.to_le_bytes());
        out
    }
}

/// The state holds the key (r, s, the pad) and what was hashed: wiped
/// when it goes, `finish` included (K179).
impl Drop for Poly1305 {
    fn drop(&mut self) {
        crate::ct::wipe_words(&mut self.r);
        crate::ct::wipe_value(&mut self.s1, 0);
        crate::ct::wipe_words(&mut self.h);
        crate::ct::wipe_words(&mut self.pad);
        crate::ct::wipe(&mut self.block);
        // Only if made: most messages are short, and never make it.
        if self.has_table {
            crate::ct::wipe_words(&mut self.table);
        }
    }
}

/// From how many bytes a run of blocks goes to the vector routine: below
/// it, making the table (three products) costs more than it saves.
#[cfg(target_arch = "x86_64")]
const VECTOR_FROM: usize = 256;

/// h * r mod 2^130 - 5, not wholly reduced (h2 at most 4 after), as
/// `blocks` multiplies.
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
fn multiply(h: [u64; 3], r0: u64, r1: u64, s1: u64) -> [u64; 3] {
    let m = |a: u64, b: u64| u128::from(a) * u128::from(b);
    let [h0, h1, h2] = h;
    let d0 = m(h0, r0) + m(h1, s1);
    let d1 = m(h0, r1) + m(h1, r0) + u128::from(h2 * s1) + (d0 >> 64);
    let d2 = h2 * r0 + (d1 >> 64) as u64;
    let c = (d2 >> 2) + (d2 & !3);
    let (sum0, c0) = (d0 as u64).overflowing_add(c);
    let (sum1, c1) = (d1 as u64).overflowing_add(u64::from(c0));
    [sum0, sum1, (d2 & 3) + u64::from(c1)]
}

/// h below 2p, wholly reduced (below p): h + 5 reaches 2^130 when h is
/// at least p, and is then h - p in its low 130 bits; chosen with a mask.
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
fn reduce_fully(h: [u64; 3]) -> [u64; 3] {
    let (g0, c0) = h[0].overflowing_add(5);
    let (g1, c1) = h[1].overflowing_add(u64::from(c0));
    let g2 = h[2] + u64::from(c1);
    let take = crate::ct::mask64(g2 >> 2);
    [(h[0] & !take) | (g0 & take), (h[1] & !take) | (g1 & take), (h[2] & !take) | (g2 & 3 & take)]
}

/// h (below 2^131) in five 26-bit limbs, the top one below 2^27.
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
fn limbs26(h: [u64; 3]) -> [u64; 5] {
    const M: u64 = (1 << 26) - 1;
    [h[0] & M, (h[0] >> 26) & M, ((h[0] >> 52) | (h[1] << 12)) & M, (h[1] >> 14) & M, (h[1] >> 40) | (h[2] << 24)]
}

/// Five limbs (each below 2^32) back into h0 + h1 2^64 + h2 2^128, what
/// is past 2^130 folded back in (times 5): h2 at most 4 after.
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
fn from_limbs26(l: [u64; 5]) -> [u64; 3] {
    let low = u128::from(l[0]) + (u128::from(l[1]) << 26) + (u128::from(l[2]) << 52) + (u128::from(l[3]) << 78);
    let (sum, carry) = low.overflowing_add(u128::from(l[4]) << 104);
    let h2 = (l[4] >> 24) + u64::from(carry);
    let (sum, carry) = sum.overflowing_add(u128::from((h2 >> 2) * 5));
    [sum as u64, (sum >> 64) as u64, (h2 & 3) + u64::from(carry)]
}

/// The tag of `data` under the one-time `key`.
pub fn poly1305(key: &[u8; 32], data: &[u8]) -> [u8; 16] {
    let mut mac = Poly1305::new(key);
    mac.update(data);
    mac.finish()
}

#[cfg(test)]
mod tests {
    /// The 44-bit limbs (poly1305-donna) this file had before.
    mod donna44 {
        const M44: u64 = (1 << 44) - 1;
        const M42: u64 = (1 << 42) - 1;

        /// Poly1305, a piece at a time.
        pub(super) struct Poly1305 {
            r: [u64; 3],
            /// r1 and r2 times 4 * 5: folded back in from above 2^130.
            s: [u64; 2],
            h: [u64; 3],
            pad: [u64; 2],
            block: [u8; 16],
            filled: usize,
        }

        fn le64(bytes: &[u8]) -> u64 {
            u64::from_le_bytes(bytes.try_into().expect("eight bytes"))
        }

        impl Poly1305 {
            pub(super) fn new(key: &[u8; 32]) -> Self {
                let (t0, t1) = (le64(&key[0..8]), le64(&key[8..16]));
                // r is "clamped": some of its bits always 0, as the RFC says.
                let r0 = t0 & 0xffc0fffffff;
                let r1 = ((t0 >> 44) | (t1 << 20)) & 0xfffffc0ffff;
                let r2 = (t1 >> 24) & 0x00ffffffc0f;
                Poly1305 {
                    r: [r0, r1, r2],
                    s: [r1 * 20, r2 * 20],
                    h: [0; 3],
                    pad: [le64(&key[16..24]), le64(&key[24..32])],
                    block: [0; 16],
                    filled: 0,
                }
            }

            /// h = (h + block) * r, mod 2^130 - 5 (not wholly reduced).
            fn blocks(&mut self, block: &[u8; 16], high: u64) {
                let [r0, r1, r2] = self.r;
                let [s1, s2] = self.s;
                let [mut h0, mut h1, mut h2] = self.h;
                let (t0, t1) = (le64(&block[0..8]), le64(&block[8..16]));
                h0 += t0 & M44;
                h1 += ((t0 >> 44) | (t1 << 20)) & M44;
                h2 += ((t1 >> 24) & M42) | high;
                let m = |a: u64, b: u64| u128::from(a) * u128::from(b);
                let d0 = m(h0, r0) + m(h1, s2) + m(h2, s1);
                let mut d1 = m(h0, r1) + m(h1, r0) + m(h2, s2);
                let mut d2 = m(h0, r2) + m(h1, r1) + m(h2, r0);
                let mut c = (d0 >> 44) as u64;
                h0 = d0 as u64 & M44;
                d1 += u128::from(c);
                c = (d1 >> 44) as u64;
                h1 = d1 as u64 & M44;
                d2 += u128::from(c);
                c = (d2 >> 42) as u64;
                h2 = d2 as u64 & M42;
                h0 += c * 5;
                c = h0 >> 44;
                h0 &= M44;
                h1 += c;
                self.h = [h0, h1, h2];
            }

            pub(super) fn update(&mut self, mut data: &[u8]) {
                if self.filled > 0 {
                    let take = (16 - self.filled).min(data.len());
                    self.block[self.filled..self.filled + take].copy_from_slice(&data[..take]);
                    self.filled += take;
                    data = &data[take..];
                    if self.filled < 16 {
                        return;
                    }
                    let block = self.block;
                    self.blocks(&block, 1 << 40);
                    self.filled = 0;
                }
                let mut blocks = data.chunks_exact(16);
                for block in &mut blocks {
                    self.blocks(block.try_into().expect("16 bytes"), 1 << 40);
                }
                let rest = blocks.remainder();
                self.block[..rest.len()].copy_from_slice(rest);
                self.filled = rest.len();
            }

            pub(super) fn finish(mut self) -> [u8; 16] {
                if self.filled > 0 {
                    // The last piece: its 1 just above it, in the block.
                    self.block[self.filled] = 1;
                    self.block[self.filled + 1..].fill(0);
                    let block = self.block;
                    self.blocks(&block, 0);
                }
                let [mut h0, mut h1, mut h2] = self.h;
                // Carry all the way round, twice.
                for _ in 0..2 {
                    let mut c = h1 >> 44;
                    h1 &= M44;
                    h2 += c;
                    c = h2 >> 42;
                    h2 &= M42;
                    h0 += c * 5;
                    c = h0 >> 44;
                    h0 &= M44;
                    h1 += c;
                }
                // g = h - p = h + 5 - 2^130; if that did not go below zero, h
                // was at least p, and g is h reduced. Chosen with a mask.
                let mut g0 = h0 + 5;
                let mut c = g0 >> 44;
                g0 &= M44;
                let mut g1 = h1 + c;
                c = g1 >> 44;
                g1 &= M44;
                let g2 = h2.wrapping_add(c).wrapping_sub(1 << 42);
                let keep_g = (g2 >> 63).wrapping_sub(1); // all ones if g >= 0
                h0 = (h0 & !keep_g) | (g0 & keep_g);
                h1 = (h1 & !keep_g) | (g1 & keep_g);
                h2 = (h2 & !keep_g) | (g2 & keep_g);
                // + s, mod 2^128.
                let [t0, t1] = self.pad;
                h0 += t0 & M44;
                c = h0 >> 44;
                h0 &= M44;
                h1 += (((t0 >> 44) | (t1 << 20)) & M44) + c;
                c = h1 >> 44;
                h1 &= M44;
                h2 += ((t1 >> 24) & M42) + c;
                h2 &= M42;
                let low = h0 | (h1 << 44);
                let high = (h1 >> 20) | (h2 << 24);
                let mut out = [0u8; 16];
                out[..8].copy_from_slice(&low.to_le_bytes());
                out[8..].copy_from_slice(&high.to_le_bytes());
                out
            }
        }
    }

    /// The 64-bit words against the 44-bit limbs: random keys and
    /// messages of every length to 100 and some longer, fed in pieces;
    /// and the edges - r at its largest, messages of all 0xff (h near
    /// 2^130 and p), and s that carries.
    #[test]
    fn words_match_the_44_bit_limbs() {
        let mut x = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        };
        let mut cases: Vec<([u8; 32], Vec<u8>)> = Vec::new();
        for length in (0..100).chain([255, 256, 1000, 4096]) {
            let key: [u8; 32] = core::array::from_fn(|_| next());
            cases.push((key, (0..length).map(|_| next()).collect()));
        }
        for length in [0, 1, 15, 16, 17, 32, 63, 64, 500] {
            cases.push(([0xff; 32], vec![0xff; length]));
            let mut key = [0xffu8; 32];
            key[16..].fill(0);
            cases.push((key, vec![0xff; length]));
            cases.push(([0; 32], vec![0xff; length]));
            let mut key = [0u8; 32];
            key[0] = 1;
            key[16..].fill(0xff);
            cases.push((key, vec![0xfe; length]));
        }
        for (i, (key, message)) in cases.iter().enumerate() {
            let mut ours = super::Poly1305::new(key);
            let mut old = donna44::Poly1305::new(key);
            for piece in message.chunks(7 + i % 23) {
                ours.update(piece);
                old.update(piece);
            }
            assert_eq!(ours.finish(), old.finish(), "case {i}");
            assert_eq!(super::poly1305(key, message), donna44_once(key, message), "case {i} whole");
        }
    }

    fn donna44_once(key: &[u8; 32], message: &[u8]) -> [u8; 16] {
        let mut old = donna44::Poly1305::new(key);
        old.update(message);
        old.finish()
    }
}
