//! Poly1305 (RFC 8439): a one-time authenticator. The message, in
//! 16-byte pieces each with a 1 above its top byte, is the coefficients
//! of a polynomial, evaluated at the key's first half `r` modulo the
//! prime 2^130 - 5; the key's second half `s` is added. A key must be
//! used once: ChaCha20-Poly1305 makes a new one per message.
//!
//! The arithmetic is in three limbs of 44, 44 and 42 bits, so that the
//! products fit in 128 bits (Andrew Moon's poly1305-donna, 64-bit
//! version). Every step is the same whatever the numbers: no branches.

const M44: u64 = (1 << 44) - 1;
const M42: u64 = (1 << 42) - 1;

/// Poly1305, a piece at a time.
#[derive(Clone)]
pub struct Poly1305 {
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
    pub fn new(key: &[u8; 32]) -> Self {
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

    pub fn finish(mut self) -> [u8; 16] {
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

/// The state holds the key (r, s, the pad) and what was hashed: wiped
/// when it goes, `finish` included (K179).
impl Drop for Poly1305 {
    fn drop(&mut self) {
        crate::ct::wipe_words(&mut self.r);
        crate::ct::wipe_words(&mut self.s);
        crate::ct::wipe_words(&mut self.h);
        crate::ct::wipe_words(&mut self.pad);
        crate::ct::wipe(&mut self.block);
    }
}

/// The tag of `data` under the one-time `key`.
pub fn poly1305(key: &[u8; 32], data: &[u8]) -> [u8; 16] {
    let mut mac = Poly1305::new(key);
    mac.update(data);
    mac.finish()
}
