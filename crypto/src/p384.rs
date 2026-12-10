//! NIST P-384 (FIPS 186-5, SEC 2's secp384r1), for checking ECDSA
//! signatures: the curve of Let's Encrypt's and Google's ECDSA roots and
//! intermediates. Verification only - public values - but on the same
//! constant-time arithmetic as P-256 (`montgomery`, six limbs): field
//! and order in Montgomery form, projective points with the complete
//! addition, a ladder for multiplication.

use crate::montgomery::{self, add_mod, mont_mul, mont_pow, sub_mod, Field};

type Modulus = montgomery::Modulus<6>;

/// p = 2^384 - 2^128 - 2^96 + 2^32 - 1.
const P: Modulus = Modulus {
    m: [0x00000000ffffffff, 0xffffffff00000000, 0xfffffffffffffffe, 0xffffffffffffffff, 0xffffffffffffffff, 0xffffffffffffffff],
    inv: 0x0000000100000001,
    r2: [0xfffffffe00000001, 0x0000000200000000, 0xfffffffe00000000, 0x0000000200000000, 0x0000000000000001, 0x0000000000000000],
};

/// The group's order n.
const N: Modulus = Modulus {
    m: [0xecec196accc52973, 0x581a0db248b0a77a, 0xc7634d81f4372ddf, 0xffffffffffffffff, 0xffffffffffffffff, 0xffffffffffffffff],
    inv: 0x6ed46089e88fdc45,
    r2: [0x2d319b2419b409a9, 0xff3d81e5df1aa419, 0xbc3e483afcb82947, 0xd40d49174aab1cc5, 0x3fb05b7a28266895, 0x0c84ee012b39bf21],
};

/// b and 1 in Montgomery form; p - 2 and n - 2 (the inverses' powers).
const B: Fe = Fe([0x081188719d412dcc, 0xf729add87a4c32ec, 0x77f2209b1920022e, 0xe3374bee94938ae2, 0xb62b21f41f022094, 0xcd08114b604fbff9]);
const ONE: Fe = Fe([0xffffffff00000001, 0x00000000ffffffff, 0x0000000000000001, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000]);
const P_MINUS_2: [u64; 6] = [0x00000000fffffffd, 0xffffffff00000000, 0xfffffffffffffffe, 0xffffffffffffffff, 0xffffffffffffffff, 0xffffffffffffffff];
const N_MINUS_2: [u64; 6] = [0xecec196accc52971, 0x581a0db248b0a77a, 0xc7634d81f4372ddf, 0xffffffffffffffff, 0xffffffffffffffff, 0xffffffffffffffff];

const GX: [u8; 48] = [
    0xaa, 0x87, 0xca, 0x22, 0xbe, 0x8b, 0x05, 0x37, 0x8e, 0xb1, 0xc7, 0x1e, 0xf3, 0x20, 0xad, 0x74, 0x6e, 0x1d, 0x3b, 0x62, 0x8b, 0xa7, 0x9b, 0x98, 0x59, 0xf7, 0x41, 0xe0, 0x82, 0x54, 0x2a, 0x38,
    0x55, 0x02, 0xf2, 0x5d, 0xbf, 0x55, 0x29, 0x6c, 0x3a, 0x54, 0x5e, 0x38, 0x72, 0x76, 0x0a, 0xb7,
];
const GY: [u8; 48] = [
    0x36, 0x17, 0xde, 0x4a, 0x96, 0x26, 0x2c, 0x6f, 0x5d, 0x9e, 0x98, 0xbf, 0x92, 0x92, 0xdc, 0x29, 0xf8, 0xf4, 0x1d, 0xbd, 0x28, 0x9a, 0x14, 0x7c, 0xe9, 0xda, 0x31, 0x13, 0xb5, 0xf0, 0xb8, 0xc0,
    0x0a, 0x60, 0xb1, 0xce, 0x1d, 0x7e, 0x81, 0x9d, 0x7a, 0x43, 0x1d, 0x7c, 0x90, 0xea, 0x0e, 0x5f,
];

/// A field element, in Montgomery form.
#[derive(Clone, Copy, Debug)]
struct Fe([u64; 6]);

impl Field for Fe {
    fn add(self, other: Fe) -> Fe {
        Fe(add_mod(&self.0, &other.0, &P))
    }
    fn sub(self, other: Fe) -> Fe {
        Fe(sub_mod(&self.0, &other.0, &P))
    }
    fn mul(self, other: Fe) -> Fe {
        Fe(mont_mul(&self.0, &other.0, &P))
    }
}

impl Fe {
    const ZERO: Fe = Fe([0; 6]);

    fn from_bytes(bytes: &[u8]) -> Option<Fe> {
        let limbs = montgomery::from_be(bytes);
        montgomery::below(&limbs, &P).then(|| Fe(mont_mul(&limbs, &P.r2, &P)))
    }

    fn to_bytes(self) -> [u8; 48] {
        let mut out = [0u8; 48];
        montgomery::to_be(&mont_mul(&self.0, &[1, 0, 0, 0, 0, 0], &P), &mut out);
        out
    }

    fn invert(self) -> Fe {
        Fe(mont_pow(&self.0, &P_MINUS_2, &ONE.0, &P))
    }

    fn is_zero(self) -> bool {
        self.to_bytes() == [0; 48]
    }
}

/// A scalar mod n, plain (not Montgomery form).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scalar([u64; 6]);

impl Scalar {
    /// From 48 big-endian bytes; None unless below n.
    pub fn from_bytes(bytes: &[u8; 48]) -> Option<Scalar> {
        let limbs = montgomery::from_be(bytes);
        montgomery::below(&limbs, &N).then_some(Scalar(limbs))
    }

    /// Big-endian bytes of any length, reduced mod n.
    pub fn reduce(bytes: &[u8]) -> Scalar {
        Scalar(montgomery::reduce_bytes(bytes, &N))
    }

    pub fn is_zero(self) -> bool {
        self.0 == [0; 6]
    }

    pub fn mul(self, other: Scalar) -> Scalar {
        Scalar(mont_mul(&mont_mul(&self.0, &other.0, &N), &N.r2, &N))
    }

    /// 1/self mod n (0 for 0).
    pub fn invert(self) -> Scalar {
        let base = mont_mul(&self.0, &N.r2, &N);
        let one = mont_mul(&[1, 0, 0, 0, 0, 0], &N.r2, &N);
        Scalar(mont_mul(&mont_pow(&base, &N_MINUS_2, &one, &N), &[1, 0, 0, 0, 0, 0], &N))
    }
}

/// A point, projective; the identity (0:1:0).
#[derive(Clone, Copy, Debug)]
pub struct EcPoint384 {
    x: Fe,
    y: Fe,
    z: Fe,
}

impl EcPoint384 {
    const IDENTITY: EcPoint384 = EcPoint384 { x: Fe::ZERO, y: ONE, z: Fe::ZERO };

    pub fn generator() -> EcPoint384 {
        EcPoint384::from_bytes(&[GX, GY].concat()).unwrap_or(EcPoint384::IDENTITY)
    }

    /// From x || y (96 bytes); None if either is not below p or the point
    /// is not on the curve (P-384's order is prime: on the curve is in
    /// the group).
    pub fn from_bytes(bytes: &[u8]) -> Option<EcPoint384> {
        if bytes.len() != 96 {
            return None;
        }
        let x = Fe::from_bytes(&bytes[..48])?;
        let y = Fe::from_bytes(&bytes[48..])?;
        let rhs = x.mul(x).mul(x).sub(x.add(x).add(x)).add(B);
        let on_curve = y.mul(y).sub(rhs).is_zero();
        on_curve.then_some(EcPoint384 { x, y, z: ONE })
    }

    pub fn is_identity(&self) -> bool {
        self.z.is_zero()
    }

    /// x || y; None for the identity.
    pub fn to_bytes(&self) -> Option<[u8; 96]> {
        if self.is_identity() {
            return None;
        }
        let inverse = self.z.invert();
        let mut out = [0u8; 96];
        out[..48].copy_from_slice(&self.x.mul(inverse).to_bytes());
        out[48..].copy_from_slice(&self.y.mul(inverse).to_bytes());
        Some(out)
    }

    pub fn add(&self, other: &EcPoint384) -> EcPoint384 {
        let (x, y, z) = montgomery::complete_add((self.x, self.y, self.z), (other.x, other.y, other.z), B);
        EcPoint384 { x, y, z }
    }

    /// scalar * self: a Montgomery ladder over all 384 bits.
    pub fn multiply(&self, scalar: &Scalar) -> EcPoint384 {
        let mut r0 = EcPoint384::IDENTITY;
        let mut r1 = *self;
        for i in (0..384).rev() {
            let bit = montgomery::mask(scalar.0[i / 64] >> (i % 64));
            swap(bit, &mut r0, &mut r1);
            r1 = r0.add(&r1);
            r0 = r0.add(&r0);
            swap(bit, &mut r0, &mut r1);
        }
        r0
    }
}

fn swap(mask: u64, a: &mut EcPoint384, b: &mut EcPoint384) {
    let pick = |m: u64, p: Fe, q: Fe| Fe(montgomery::select(m, &p.0, &q.0));
    let (a2, b2) = (*a, *b);
    *a = EcPoint384 { x: pick(mask, b2.x, a2.x), y: pick(mask, b2.y, a2.y), z: pick(mask, b2.z, a2.z) };
    *b = EcPoint384 { x: pick(mask, a2.x, b2.x), y: pick(mask, a2.y, b2.y), z: pick(mask, a2.z, b2.z) };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> alloc::vec::Vec<u8> {
        (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
    }

    fn scalar(text: &str) -> Scalar {
        Scalar::from_bytes(&hex(text).try_into().unwrap()).unwrap()
    }

    #[test]
    fn the_constants() {
        for m in [&P, &N] {
            let mut value = [1u64, 0, 0, 0, 0, 0];
            for _ in 0..768 {
                value = add_mod(&value, &value, m);
            }
            assert_eq!(value, m.r2);
            assert_eq!(m.inv.wrapping_mul(m.m[0]), u64::MAX);
        }
        let mut one = [0u8; 48];
        one[47] = 1;
        assert_eq!(ONE.to_bytes(), one);
        assert_eq!(B.to_bytes().to_vec(), hex("b3312fa7e23ee7e4988e056be3f82d19181d9c6efe8141120314088f5013875ac656398d8a2ed19d2a85c8edd3ec2aef"));
        let g = EcPoint384::generator();
        assert!(!g.is_identity());
        assert_eq!(g.to_bytes().unwrap().to_vec(), [GX, GY].concat());
    }

    #[test]
    fn multiples_of_the_generator() {
        // From Python's `cryptography` (OpenSSL): k G for 2, a pattern
        // and n - 2.
        let g = EcPoint384::generator();
        for (k, xy) in VECTORS {
            assert_eq!(g.multiply(&scalar(k)).to_bytes().unwrap().to_vec(), hex(xy), "{k}");
        }
        let n_minus_1 = scalar("ffffffffffffffffffffffffffffffffffffffffffffffffc7634d81f4372ddf581a0db248b0a77aecec196accc52972");
        assert!(g.multiply(&n_minus_1).add(&g).is_identity());
        assert!(Scalar::from_bytes(&hex("ffffffffffffffffffffffffffffffffffffffffffffffffc7634d81f4372ddf581a0db248b0a77aecec196accc52973").try_into().unwrap()).is_none());
        let x = scalar(VECTORS[1].0);
        assert_eq!(x.mul(x.invert()), Scalar::reduce(&[1]));
        // Off the curve, or a coordinate of p.
        let mut off = g.to_bytes().unwrap();
        off[95] ^= 1;
        assert!(EcPoint384::from_bytes(&off).is_none());
        assert!(EcPoint384::from_bytes(&[0xff; 96]).is_none());
        assert!(EcPoint384::from_bytes(&off[..95]).is_none());
    }

    const VECTORS: [(&str, &str); 3] = [("000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000002", "08d999057ba3d2d969260045c55b97f089025959a6f434d651d207d19fb96e9e4fe0e86ebe0e64f85b96a9c75295df618e80f1fa5b1b3cedb7bfe8dffd6dba74b275d875bc6cc43e904e505f256ab4255ffd43e94d39e22d61501e700a940e80"), ("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef", "5c86a47f40f6edcd68ca1e3d112522dc8ac91ce4c10b743ad3e8e2538f30be488d50037a01b940ddc6df8d7465ae1626789e5cd6244c79a83bb7d3a3e7138eb9d1f216aafd215b9debc8950d86cc401a11ebc929d03e3aae321f375608aa3143"), ("ffffffffffffffffffffffffffffffffffffffffffffffffc7634d81f4372ddf581a0db248b0a77aecec196accc52971", "08d999057ba3d2d969260045c55b97f089025959a6f434d651d207d19fb96e9e4fe0e86ebe0e64f85b96a9c75295df61717f0e05a4e4c312484017200292458b4d8a278a43933bc16fb1afa0da954bd9a002bc15b2c61dd29eafe190f56bf17f")];
}
