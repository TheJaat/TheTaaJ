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

    #[cfg(test)]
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

    /// self * self in 15 products, not 25 (crypto-fast-1): the cross
    /// terms a_i a_j once, doubled.
    pub(crate) fn square(&self) -> Fe {
        let [a0, a1, a2, a3, a4] = self.0;
        let m = |x: u64, y: u64| u128::from(x) * u128::from(y);
        let (a0_2, a1_2) = (2 * a0, 2 * a1);
        let (a1_38, a2_38, a3_38) = (38 * a1, 38 * a2, 38 * a3);
        let (a3_19, a4_19) = (19 * a3, 19 * a4);
        let t0 = m(a0, a0) + m(a1_38, a4) + m(a2_38, a3);
        let t1 = m(a0_2, a1) + m(a2_38, a4) + m(a3_19, a3);
        let t2 = m(a0_2, a2) + m(a1, a1) + m(a3_38, a4);
        let t3 = m(a0_2, a3) + m(a1_2, a2) + m(a4_19, a4);
        let t4 = m(a0_2, a4) + m(a1_2, a3) + m(a2, a2);
        Fe::reduce([t0, t1, t2, t3, t4])
    }

    /// self^(2^n): n squarings.
    fn square_times(&self, n: u32) -> Fe {
        let mut x = *self;
        for _ in 0..n {
            x = x.square();
        }
        x
    }

    /// (self^(2^250 - 1), self^11): the addition chain both exponents
    /// below share (ref10's): 250 squarings and 10 products, where the
    /// square-and-multiply over the exponent's bits took about 250 of
    /// each.
    fn pow_2_250_1(&self) -> (Fe, Fe) {
        let z2 = self.square();
        let z9 = z2.square_times(2).mul(self);
        let z11 = z9.mul(&z2);
        let z_5_0 = z11.square().mul(&z9); // 2^5 - 1
        let z_10_0 = z_5_0.square_times(5).mul(&z_5_0);
        let z_20_0 = z_10_0.square_times(10).mul(&z_10_0);
        let z_40_0 = z_20_0.square_times(20).mul(&z_20_0);
        let z_50_0 = z_40_0.square_times(10).mul(&z_10_0);
        let z_100_0 = z_50_0.square_times(50).mul(&z_50_0);
        let z_200_0 = z_100_0.square_times(100).mul(&z_100_0);
        let z_250_0 = z_200_0.square_times(50).mul(&z_50_0);
        (z_250_0, z11)
    }

    pub(crate) fn mul_small(&self, n: u32) -> Fe {
        let mut t = [0u128; 5];
        for (i, limb) in t.iter_mut().enumerate() {
            *limb = u128::from(self.0[i]) * u128::from(n);
        }
        Fe::reduce(t)
    }

    /// self ^ exponent, the exponent (public) little-endian: the plain
    /// square-and-multiply, kept for the tests to check the chains with.
    #[cfg(test)]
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

    /// 1 / self (0 for 0): self^(p - 2) = self^(2^255 - 21).
    pub(crate) fn invert(&self) -> Fe {
        let (z_250_0, z11) = self.pow_2_250_1();
        z_250_0.square_times(5).mul(&z11)
    }

    /// self^((p - 5) / 8) = self^(2^252 - 3), for square roots.
    pub(crate) fn pow_p58(&self) -> Fe {
        let (z_250_0, _) = self.pow_2_250_1();
        z_250_0.square_times(2).mul(self)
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

    /// a = b if `bit` is 1, the same work either way.
    pub(crate) fn select(bit: u64, a: &mut Fe, b: &Fe) {
        let mask = mask64(bit);
        for i in 0..5 {
            a.0[i] ^= mask & (a.0[i] ^ b.0[i]);
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(seed: u64) -> Fe {
        let mut bytes = [0u8; 32];
        let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        for byte in bytes.iter_mut() {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            *byte = x as u8;
        }
        Fe::from_bytes(&bytes)
    }

    /// The faster square and the two chains (crypto-fast-1) against the
    /// plain product and square-and-multiply, on numbers of every size
    /// the code meets, the largest limbs included.
    #[test]
    fn square_and_chains_match_the_plain_ways() {
        let mut inverse_exponent = [0xffu8; 32];
        inverse_exponent[0] = 0xeb;
        inverse_exponent[31] = 0x7f;
        let mut p58_exponent = [0xffu8; 32];
        p58_exponent[0] = 0xfd;
        p58_exponent[31] = 0x0f;
        let big = Fe([(1 << 52) - 1; 5]);
        for (i, x) in (0..200).map(sample).chain([Fe::ZERO, Fe::ONE, big, big.add(&big)]).enumerate() {
            assert_eq!(x.square().to_bytes(), x.mul(&x).to_bytes(), "square {i}");
            if i % 20 == 0 || i >= 200 {
                assert_eq!(x.invert().to_bytes(), x.pow(&inverse_exponent).to_bytes(), "invert {i}");
                assert_eq!(x.pow_p58().to_bytes(), x.pow(&p58_exponent).to_bytes(), "pow_p58 {i}");
            }
        }
        let x = sample(7);
        assert_eq!(x.mul(&x.invert()).to_bytes(), Fe::ONE.to_bytes());
    }
}
