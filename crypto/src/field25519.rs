//! Numbers modulo p = 2^255 - 19, for X25519 and Ed25519: five limbs of
//! 51 bits, so that a product of two limbs, times 19, still fits in 128
//! bits. A number above p is folded back by multiplying its top part by
//! 19, because 2^255 = 19 (mod p). Nothing branches on a value; the
//! only branches are on lengths and on public exponents.

use crate::ct::mask64;

const MASK: u64 = (1 << 51) - 1;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Fe(pub(crate) [u64; 5]);

impl Fe {
    pub(crate) const ZERO: Fe = Fe([0; 5]);
    pub(crate) const ONE: Fe = Fe([1, 0, 0, 0, 0]);

    pub(crate) fn small(n: u64) -> Fe {
        Fe([n, 0, 0, 0, 0])
    }

    /// From 32 bytes, little-endian, the top bit ignored (as X25519
    /// asks; Ed25519 takes it off itself first).
    pub(crate) fn from_bytes(bytes: &[u8; 32]) -> Fe {
        let w = |i: usize| u64::from_le_bytes(bytes[8 * i..8 * i + 8].try_into().expect("eight bytes"));
        let (w0, w1, w2, w3) = (w(0), w(1), w(2), w(3));
        Fe([w0 & MASK, ((w0 >> 51) | (w1 << 13)) & MASK, ((w1 >> 38) | (w2 << 26)) & MASK, ((w2 >> 25) | (w3 << 39)) & MASK, (w3 >> 12) & MASK])
    }

    /// Carries each limb's overflow into the next, the top one's back to
    /// the bottom times 19: every limb below 2^52 after.
    fn carry(mut self) -> Fe {
        let l = &mut self.0;
        for i in 0..4 {
            l[i + 1] += l[i] >> 51;
            l[i] &= MASK;
        }
        let top = l[4] >> 51;
        l[4] &= MASK;
        l[0] += top * 19;
        l[1] += l[0] >> 51;
        l[0] &= MASK;
        self
    }

    /// The one 32-byte form: wholly reduced, below p.
    pub(crate) fn to_bytes(self) -> [u8; 32] {
        let mut l = self.carry().carry().0;
        // Whether l >= p: l + 19 reaches 2^255 exactly then.
        let mut q = (l[0] + 19) >> 51;
        for limb in &l[1..] {
            q = (limb + q) >> 51;
        }
        l[0] += 19 * q;
        for i in 0..4 {
            l[i + 1] += l[i] >> 51;
            l[i] &= MASK;
        }
        l[4] &= MASK;
        let mut out = [0u8; 32];
        let mut accumulator: u128 = 0;
        let mut bits = 0;
        let mut at = 0;
        for limb in l {
            accumulator |= u128::from(limb) << bits;
            bits += 51;
            while bits >= 8 && at < 32 {
                out[at] = accumulator as u8;
                accumulator >>= 8;
                bits -= 8;
                at += 1;
            }
        }
        if at < 32 {
            out[at] = accumulator as u8;
        }
        out
    }

    pub(crate) fn add(&self, other: &Fe) -> Fe {
        let mut l = [0u64; 5];
        for (i, limb) in l.iter_mut().enumerate() {
            *limb = self.0[i] + other.0[i];
        }
        Fe(l).carry()
    }

    pub(crate) fn sub(&self, other: &Fe) -> Fe {
        // + 4p first, so that no limb goes below zero (limbs are below
        // 2^52; 4p's are about 2^53).
        const FOUR_P: [u64; 5] = [0x1f_ffff_ffff_ffb4, 0x1f_ffff_ffff_fffc, 0x1f_ffff_ffff_fffc, 0x1f_ffff_ffff_fffc, 0x1f_ffff_ffff_fffc];
        let mut l = [0u64; 5];
        for (i, limb) in l.iter_mut().enumerate() {
            *limb = self.0[i] + FOUR_P[i] - other.0[i];
        }
        Fe(l).carry()
    }

    pub(crate) fn negate(&self) -> Fe {
        Fe::ZERO.sub(self)
    }

    pub(crate) fn mul(&self, other: &Fe) -> Fe {
        let [a0, a1, a2, a3, a4] = self.0;
        let [b0, b1, b2, b3, b4] = other.0;
        let m = |x: u64, y: u64| u128::from(x) * u128::from(y);
        let (b1_19, b2_19, b3_19, b4_19) = (b1 * 19, b2 * 19, b3 * 19, b4 * 19);
        let t0 = m(a0, b0) + m(a1, b4_19) + m(a2, b3_19) + m(a3, b2_19) + m(a4, b1_19);
        let t1 = m(a0, b1) + m(a1, b0) + m(a2, b4_19) + m(a3, b3_19) + m(a4, b2_19);
        let t2 = m(a0, b2) + m(a1, b1) + m(a2, b0) + m(a3, b4_19) + m(a4, b3_19);
        let t3 = m(a0, b3) + m(a1, b2) + m(a2, b1) + m(a3, b0) + m(a4, b4_19);
        let t4 = m(a0, b4) + m(a1, b3) + m(a2, b2) + m(a3, b1) + m(a4, b0);
        Fe::reduce([t0, t1, t2, t3, t4])
    }

    fn reduce(mut t: [u128; 5]) -> Fe {
        let mask = u128::from(MASK);
        for i in 0..4 {
            t[i + 1] += t[i] >> 51;
            t[i] &= mask;
        }
        let top = t[4] >> 51;
        t[4] &= mask;
        t[0] += top * 19;
        t[1] += t[0] >> 51;
        t[0] &= mask;
        Fe([t[0] as u64, t[1] as u64, t[2] as u64, t[3] as u64, t[4] as u64])
    }

    pub(crate) fn square(&self) -> Fe {
        self.mul(self)
    }

    pub(crate) fn mul_small(&self, n: u32) -> Fe {
        let mut t = [0u128; 5];
        for (i, limb) in t.iter_mut().enumerate() {
            *limb = u128::from(self.0[i]) * u128::from(n);
        }
        Fe::reduce(t)
    }

    /// self ^ exponent, the exponent (public) little-endian.
    fn pow(&self, exponent: &[u8; 32]) -> Fe {
        let mut result = Fe::ONE;
        for bit in (0..256).rev() {
            result = result.square();
            if (exponent[bit / 8] >> (bit % 8)) & 1 == 1 {
                result = result.mul(self);
            }
        }
        result
    }

    /// 1 / self (0 for 0): self^(p - 2).
    pub(crate) fn invert(&self) -> Fe {
        let mut exponent = [0xffu8; 32];
        exponent[0] = 0xeb;
        exponent[31] = 0x7f;
        self.pow(&exponent)
    }

    /// self^((p - 5) / 8) = self^(2^252 - 3), for square roots.
    pub(crate) fn pow_p58(&self) -> Fe {
        let mut exponent = [0xffu8; 32];
        exponent[0] = 0xfd;
        exponent[31] = 0x0f;
        self.pow(&exponent)
    }

    pub(crate) fn is_zero(&self) -> bool {
        self.to_bytes() == [0; 32]
    }

    pub(crate) fn equals(&self, other: &Fe) -> bool {
        crate::ct::equal(&self.to_bytes(), &other.to_bytes())
    }

    /// Whether the reduced number is odd ("negative", in RFC 8032).
    pub(crate) fn is_odd(&self) -> bool {
        self.to_bytes()[0] & 1 == 1
    }

    /// Swaps a and b if `bit` is 1, the same work either way.
    pub(crate) fn swap(bit: u64, a: &mut Fe, b: &mut Fe) {
        let mask = mask64(bit);
        for i in 0..5 {
            let t = mask & (a.0[i] ^ b.0[i]);
            a.0[i] ^= t;
            b.0[i] ^= t;
        }
    }
}
