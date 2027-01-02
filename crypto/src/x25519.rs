//! X25519 (RFC 7748): Diffie-Hellman on Curve25519. Each side picks 32
//! random bytes, sends `public(secret)`, and `shared(mine, theirs)` is
//! the same number on both sides - which nobody watching can compute.
//!
//! The Montgomery ladder: one step per bit of the scalar, each the same
//! arithmetic, with a masked swap in place of "if the bit is set" - so
//! the time says nothing about the secret.

use crate::field25519::Fe;
use crate::Error;

/// The scalar as the RFC uses it: the low three bits cleared (a
/// multiple of the cofactor, 8), bit 255 cleared and bit 254 set.
fn clamp(scalar: &[u8; 32]) -> [u8; 32] {
    let mut k = *scalar;
    k[0] &= 248;
    k[31] &= 127;
    k[31] |= 64;
    k
}

/// scalar * u, the RFC's function: any 32 bytes are a u (the top bit
/// ignored, numbers above p taken mod p), and the result may be zero.
pub fn x25519(scalar: &[u8; 32], u: &[u8; 32]) -> [u8; 32] {
    #[cfg(target_arch = "x86_64")]
    if crate::hw::mulx() {
        return wide::x25519(scalar, u);
    }
    let mut k = clamp(scalar);
    let x1 = Fe::from_bytes(u);
    let (mut x2, mut z2, mut x3, mut z3) = (Fe::ONE, Fe::ZERO, x1, Fe::ONE);
    let mut swap = 0u64;
    for t in (0..255).rev() {
        let bit = u64::from((k[t / 8] >> (t % 8)) & 1);
        swap ^= bit;
        Fe::swap(swap, &mut x2, &mut x3);
        Fe::swap(swap, &mut z2, &mut z3);
        swap = bit;
        let a = x2.add(&z2);
        let aa = a.square();
        let b = x2.sub(&z2);
        let bb = b.square();
        let e = aa.sub(&bb);
        let c = x3.add(&z3);
        let d = x3.sub(&z3);
        let da = d.mul(&a);
        let cb = c.mul(&b);
        x3 = da.add(&cb).square();
        z3 = x1.mul(&da.sub(&cb).square());
        x2 = aa.mul(&bb);
        z2 = e.mul(&aa.add(&e.mul_small(121_665)));
    }
    Fe::swap(swap, &mut x2, &mut x3);
    Fe::swap(swap, &mut z2, &mut z3);
    crate::ct::wipe(&mut k);
    x2.mul(&z2.invert()).to_bytes()
}

/// The public key for `secret`: secret * 9, the curve's base point.
pub fn public(secret: &[u8; 32]) -> [u8; 32] {
    let mut nine = [0u8; 32];
    nine[0] = 9;
    x25519(secret, &nine)
}

/// The shared secret, refused (BadKey) if it is zero: their public key
/// was a point of small order, chosen so that the secret is known to
/// all (RFC 7748, section 6.1, asks for this check).
pub fn shared(secret: &[u8; 32], their_public: &[u8; 32]) -> Result<[u8; 32], Error> {
    let shared = x25519(secret, their_public);
    if crate::ct::equal(&shared, &[0; 32]) {
        return Err(Error::BadKey);
    }
    Ok(shared)
}

/// The same ladder on the field in four 64-bit words (crypto-fast-2),
/// multiplied by MULX and ADX (`crate::hw::fe64_mul`): the way OpenSSL's
/// x25519-x86_64 does it. A number is any 256-bit value; 2^256 = 38 mod
/// p folds what passes 2^256 back in; `to_bytes` reduces it wholly. The
/// same steps for every scalar: the masked swap, no branch on a secret.
#[cfg(target_arch = "x86_64")]
mod wide {
    use crate::hw::{fe64_mul, fe64_sqr};

    #[derive(Clone, Copy)]
    struct Fe([u64; 4]);

    /// Adds `c` times 38 (c below 2^32 or so) to w, with what that
    /// carries out folded in once more: it cannot carry twice.
    fn fold(w: [u64; 4], c: u64) -> Fe {
        let (w0, k0) = w[0].overflowing_add(c * 38);
        let (w1, k1) = w[1].overflowing_add(u64::from(k0));
        let (w2, k2) = w[2].overflowing_add(u64::from(k1));
        let (w3, k3) = w[3].overflowing_add(u64::from(k2));
        // A wrap: 2^256 is 38; w0 is then small, so this cannot carry.
        Fe([w0.wrapping_add(38 * u64::from(k3)), w1, w2, w3])
    }

    impl Fe {
        const ONE: Fe = Fe([1, 0, 0, 0]);
        const ZERO: Fe = Fe([0; 4]);

        fn from_bytes(bytes: &[u8; 32]) -> Fe {
            let w = |i: usize| u64::from_le_bytes(bytes[8 * i..8 * i + 8].try_into().expect("eight bytes"));
            // The top bit ignored (RFC 7748, 5).
            Fe([w(0), w(1), w(2), w(3) & (u64::MAX >> 1)])
        }

        fn add(&self, other: &Fe) -> Fe {
            let (a, b) = (self.0, other.0);
            let (w0, k0) = a[0].overflowing_add(b[0]);
            let (w1, k1) = carrying(a[1], b[1], k0);
            let (w2, k2) = carrying(a[2], b[2], k1);
            let (w3, k3) = carrying(a[3], b[3], k2);
            fold([w0, w1, w2, w3], u64::from(k3))
        }

        /// self - other: a borrow out of 2^256 is 38 too many, taken
        /// off; that can borrow once more, then not again.
        fn sub(&self, other: &Fe) -> Fe {
            let (a, b) = (self.0, other.0);
            let (w0, k0) = a[0].overflowing_sub(b[0]);
            let (w1, k1) = borrowing(a[1], b[1], k0);
            let (w2, k2) = borrowing(a[2], b[2], k1);
            let (w3, k3) = borrowing(a[3], b[3], k2);
            let (w0, k0) = w0.overflowing_sub(38 * u64::from(k3));
            let (w1, k1) = w1.overflowing_sub(u64::from(k0));
            let (w2, k2) = w2.overflowing_sub(u64::from(k1));
            let (w3, k3) = w3.overflowing_sub(u64::from(k2));
            Fe([w0.wrapping_sub(38 * u64::from(k3)), w1, w2, w3])
        }

        fn mul(&self, other: &Fe) -> Fe {
            Fe(fe64_mul(&self.0, &other.0))
        }

        fn square(&self) -> Fe {
            Fe(fe64_sqr(&self.0))
        }

        fn square_times(&self, n: u32) -> Fe {
            let mut x = *self;
            for _ in 0..n {
                x = x.square();
            }
            x
        }

        fn mul_small(&self, n: u64) -> Fe {
            let m = |x: u64| u128::from(x) * u128::from(n);
            let t0 = m(self.0[0]);
            let t1 = m(self.0[1]) + (t0 >> 64);
            let t2 = m(self.0[2]) + (t1 >> 64);
            let t3 = m(self.0[3]) + (t2 >> 64);
            fold([t0 as u64, t1 as u64, t2 as u64, t3 as u64], (t3 >> 64) as u64)
        }

        /// self^(p - 2): ref10's addition chain, as field25519's.
        fn invert(&self) -> Fe {
            let z2 = self.square();
            let z9 = z2.square_times(2).mul(self);
            let z11 = z9.mul(&z2);
            let z_5_0 = z11.square().mul(&z9);
            let z_10_0 = z_5_0.square_times(5).mul(&z_5_0);
            let z_20_0 = z_10_0.square_times(10).mul(&z_10_0);
            let z_40_0 = z_20_0.square_times(20).mul(&z_20_0);
            let z_50_0 = z_40_0.square_times(10).mul(&z_10_0);
            let z_100_0 = z_50_0.square_times(50).mul(&z_50_0);
            let z_200_0 = z_100_0.square_times(100).mul(&z_100_0);
            let z_250_0 = z_200_0.square_times(50).mul(&z_50_0);
            z_250_0.square_times(5).mul(&z11)
        }

        /// Wholly reduced, the 32 bytes: first below 2^255 + 19 (bit 255
        /// folded in as 19), then p taken off if it fits (x + 19 reaches
        /// 2^255), chosen with a mask.
        fn to_bytes(self) -> [u8; 32] {
            let w = self.0;
            let top = w[3] >> 63;
            let x = fold19([w[0], w[1], w[2], w[3] & (u64::MAX >> 1)], 19 * top);
            let y = fold19(x, 19);
            let take = crate::ct::mask64(y[3] >> 63);
            let mut out = [0u8; 32];
            for i in 0..4 {
                let word = (x[i] & !take) | (y[i] & take);
                let word = if i == 3 { word & (u64::MAX >> 1) } else { word };
                out[8 * i..8 * i + 8].copy_from_slice(&word.to_le_bytes());
            }
            out
        }

        fn swap(bit: u64, a: &mut Fe, b: &mut Fe) {
            let mask = crate::ct::mask64(bit);
            for i in 0..4 {
                let t = mask & (a.0[i] ^ b.0[i]);
                a.0[i] ^= t;
                b.0[i] ^= t;
            }
        }

        fn wipe(&mut self) {
            crate::ct::wipe_words(&mut self.0);
        }
    }

    fn carrying(a: u64, b: u64, carry: bool) -> (u64, bool) {
        let (s, k1) = a.overflowing_add(b);
        let (s, k2) = s.overflowing_add(u64::from(carry));
        (s, k1 | k2)
    }

    fn borrowing(a: u64, b: u64, borrow: bool) -> (u64, bool) {
        let (d, k1) = a.overflowing_sub(b);
        let (d, k2) = d.overflowing_sub(u64::from(borrow));
        (d, k1 | k2)
    }

    /// w + c, w below 2^255 + 19 and c at most 19: no carry out of 2^256.
    fn fold19(w: [u64; 4], c: u64) -> [u64; 4] {
        let (w0, k0) = w[0].overflowing_add(c);
        let (w1, k1) = w[1].overflowing_add(u64::from(k0));
        let (w2, k2) = w[2].overflowing_add(u64::from(k1));
        [w0, w1, w2, w[3] + u64::from(k2)]
    }

    #[cfg(test)]
    mod tests {
        use super::Fe;
        use crate::field25519::Fe as Portable;

        /// The portable field's value of any 256 bits: bit 255 is 19.
        fn portable(w: [u64; 4]) -> Portable {
            let mut bytes = [0u8; 32];
            for (i, word) in w.iter().enumerate() {
                bytes[8 * i..8 * i + 8].copy_from_slice(&word.to_le_bytes());
            }
            Portable::from_bytes(&bytes).add(&Portable::small(19 * (w[3] >> 63)))
        }

        /// The carries random ladder values almost never reach - add's
        /// and mul_small's wrap, sub's second borrow, the routines' last
        /// +38, to_bytes on [2^255, 2^256) - on the values at their
        /// edges, each operation against the portable field's.
        #[test]
        fn the_rare_carries_agree_with_the_portable_field() {
            if !crate::hw::mulx() {
                return;
            }
            let p = [0xffff_ffff_ffff_ffed, u64::MAX, u64::MAX, 0x7fff_ffff_ffff_ffff];
            let m = u64::MAX;
            let mut values = vec![
                [0, 0, 0, 0],
                [1, 0, 0, 0],
                [37, 0, 0, 0],
                [38, 0, 0, 0],
                [39, 0, 0, 0],
                [p[0] - 1, p[1], p[2], p[3]],
                p,
                [p[0] + 1, p[1], p[2], p[3]],
                [p[0] + 18, p[1], p[2], p[3]],
                [m, m, m, 0x7fff_ffff_ffff_ffff],
                [0, 0, 0, 1 << 63],
                [19, 0, 0, 1 << 63],
                [m - 37, m, m, m],
                [m - 36, m, m, m],
                [m - 18, m, m, m],
                [m - 1, m, m, m],
                [m, m, m, m],
                [m, 0, m, 0],
                [0, m, 0, m],
            ];
            let mut x = 0x2551_9u64;
            for _ in 0..40 {
                values.push(core::array::from_fn(|_| {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    x
                }));
            }
            for &a in &values {
                let (fa, pa) = (Fe(a), portable(a));
                assert_eq!(fa.to_bytes(), pa.to_bytes(), "to_bytes {a:x?}");
                assert_eq!(fa.square().to_bytes(), pa.square().to_bytes(), "square {a:x?}");
                assert_eq!(fa.mul_small(121_665).to_bytes(), pa.mul_small(121_665).to_bytes(), "mul_small {a:x?}");
                for &b in &values {
                    let (fb, pb) = (Fe(b), portable(b));
                    assert_eq!(fa.mul(&fb).to_bytes(), pa.mul(&pb).to_bytes(), "mul {a:x?} {b:x?}");
                    assert_eq!(fa.add(&fb).to_bytes(), pa.add(&pb).to_bytes(), "add {a:x?} {b:x?}");
                    assert_eq!(fa.sub(&fb).to_bytes(), pa.sub(&pb).to_bytes(), "sub {a:x?} {b:x?}");
                }
            }
            for &a in &values[1..] {
                let pa = portable(a);
                if pa.is_zero() {
                    continue;
                }
                assert_eq!(Fe(a).invert().to_bytes(), pa.invert().to_bytes(), "invert {a:x?}");
            }
        }
    }

    pub(super) fn x25519(scalar: &[u8; 32], u: &[u8; 32]) -> [u8; 32] {
        let mut k = super::clamp(scalar);
        let x1 = Fe::from_bytes(u);
        let (mut x2, mut z2, mut x3, mut z3) = (Fe::ONE, Fe::ZERO, x1, Fe::ONE);
        let mut swap = 0u64;
        for t in (0..255).rev() {
            let bit = u64::from((k[t / 8] >> (t % 8)) & 1);
            swap ^= bit;
            Fe::swap(swap, &mut x2, &mut x3);
            Fe::swap(swap, &mut z2, &mut z3);
            swap = bit;
            let a = x2.add(&z2);
            let aa = a.square();
            let b = x2.sub(&z2);
            let bb = b.square();
            let e = aa.sub(&bb);
            let c = x3.add(&z3);
            let d = x3.sub(&z3);
            let da = d.mul(&a);
            let cb = c.mul(&b);
            x3 = da.add(&cb).square();
            z3 = x1.mul(&da.sub(&cb).square());
            x2 = aa.mul(&bb);
            z2 = e.mul(&aa.add(&e.mul_small(121_665)));
        }
        Fe::swap(swap, &mut x2, &mut x3);
        Fe::swap(swap, &mut z2, &mut z3);
        crate::ct::wipe(&mut k);
        let out = x2.mul(&z2.invert()).to_bytes();
        for value in [&mut x2, &mut z2, &mut x3, &mut z3] {
            value.wipe();
        }
        out
    }
}
