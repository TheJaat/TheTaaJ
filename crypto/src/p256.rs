//! NIST P-256 (FIPS 186-5, SEC 2's secp256r1): for WPA3's SAE (group
//! 19), with the hash-to-curve map SAE's hash-to-element uses (RFC 9380's
//! simplified SWU).
//!
//! Written for constant time, as the rest of the crate:
//! - field and scalar arithmetic is Montgomery multiplication on four
//!   64-bit limbs, the final subtraction chosen by a mask, not a branch;
//! - points are projective (X:Y:Z) with Renes, Costello and Batina's
//!   complete addition for a = -3 (2016, algorithm 4): one formula for
//!   every pair of points, the identity and doubling included, so no
//!   case depends on a secret;
//! - multiplication by a scalar is a Montgomery ladder over all 256 bits,
//!   its swaps by mask;
//! - inversion and square roots are powers by fixed, public exponents,
//!   every multiplication done and kept or not by mask.
//!
//! Branches are on lengths, loop counters and public values (a point's
//! bytes as received, whether a result is the identity) only; `make
//! crypto-ct-test` counts them.

use crate::ct;

/// A modulus for Montgomery arithmetic: its limbs (lowest first),
/// -m^-1 mod 2^64, and R^2 mod m (R = 2^256).
struct Modulus {
    m: [u64; 4],
    inv: u64,
    r2: [u64; 4],
}

/// The field's prime p = 2^256 - 2^224 + 2^192 + 2^96 - 1.
const P: Modulus = Modulus {
    m: [0xffffffffffffffff, 0x00000000ffffffff, 0x0000000000000000, 0xffffffff00000001],
    inv: 0x0000000000000001,
    r2: [0x0000000000000003, 0xfffffffbffffffff, 0xfffffffffffffffe, 0x00000004fffffffd],
};

/// The group's order n (SAE's r).
const N: Modulus = Modulus {
    m: [0xf3b9cac2fc632551, 0xbce6faada7179e84, 0xffffffffffffffff, 0xffffffff00000000],
    inv: 0xccd1c8aaee00bc4f,
    r2: [0x83244c95be79eea2, 0x4699799c49bd6fa6, 0x2845b2392b6bec59, 0x66e12d94f3d95620],
};

/// The curve's b, in Montgomery form.
const B: Fp = Fp([0xd89cdf6229c4bddf, 0xacf005cd78843090, 0xe5a220abf7212ed6, 0xdc30061d04874834]);
/// 1, in Montgomery form (R mod p).
const ONE: Fp = Fp([0x0000000000000001, 0xffffffff00000000, 0xffffffffffffffff, 0x00000000fffffffe]);

/// The generator, as big-endian bytes.
const GX: [u8; 32] = [
    0x6b, 0x17, 0xd1, 0xf2, 0xe1, 0x2c, 0x42, 0x47, 0xf8, 0xbc, 0xe6, 0xe5, 0x63, 0xa4, 0x40, 0xf2, 0x77, 0x03, 0x7d, 0x81, 0x2d, 0xeb, 0x33, 0xa0, 0xf4, 0xa1, 0x39, 0x45, 0xd8, 0x98, 0xc2, 0x96,
];
const GY: [u8; 32] = [
    0x4f, 0xe3, 0x42, 0xe2, 0xfe, 0x1a, 0x7f, 0x9b, 0x8e, 0xe7, 0xeb, 0x4a, 0x7c, 0x0f, 0x9e, 0x16, 0x2b, 0xce, 0x33, 0x57, 0x6b, 0x31, 0x5e, 0xce, 0xcb, 0xb6, 0x40, 0x68, 0x37, 0xbf, 0x51, 0xf5,
];

/// All ones if `bit` is 1, zero if 0.
fn mask(bit: u64) -> u64 {
    0u64.wrapping_sub(bit & 1)
}

fn select(mask: u64, a: &[u64; 4], b: &[u64; 4]) -> [u64; 4] {
    core::array::from_fn(|i| (a[i] & mask) | (b[i] & !mask))
}

/// a - b, and the borrow out (0 or 1).
fn sub_borrow(a: &[u64; 4], b: &[u64; 4]) -> ([u64; 4], u64) {
    let mut out = [0u64; 4];
    let mut borrow = 0u64;
    for i in 0..4 {
        let (d, b1) = a[i].overflowing_sub(b[i]);
        let (d, b2) = d.overflowing_sub(borrow);
        out[i] = d;
        borrow = (b1 | b2) as u64;
    }
    (out, borrow)
}

/// a + b, and the carry out.
fn add_carry(a: &[u64; 4], b: &[u64; 4]) -> ([u64; 4], u64) {
    let mut out = [0u64; 4];
    let mut carry = 0u64;
    for i in 0..4 {
        let (s, c1) = a[i].overflowing_add(b[i]);
        let (s, c2) = s.overflowing_add(carry);
        out[i] = s;
        carry = (c1 | c2) as u64;
    }
    (out, carry)
}

/// `value + high * 2^256` minus m if that is at least m; for values
/// below 2m.
fn reduce_once(value: &[u64; 4], high: u64, m: &Modulus) -> [u64; 4] {
    let (less, borrow) = sub_borrow(value, &m.m);
    // At least m when there was a high bit, or no borrow.
    select(mask(high | (borrow ^ 1)), &less, value)
}

fn add_mod(a: &[u64; 4], b: &[u64; 4], m: &Modulus) -> [u64; 4] {
    let (sum, carry) = add_carry(a, b);
    reduce_once(&sum, carry, m)
}

fn sub_mod(a: &[u64; 4], b: &[u64; 4], m: &Modulus) -> [u64; 4] {
    let (difference, borrow) = sub_borrow(a, b);
    let modulus = select(mask(borrow), &m.m, &[0; 4]);
    add_carry(&difference, &modulus).0
}

/// a * b / R mod m (CIOS Montgomery multiplication).
fn mont_mul(a: &[u64; 4], b: &[u64; 4], m: &Modulus) -> [u64; 4] {
    let mut t = [0u64; 6];
    for &ai in a.iter() {
        let mut carry = 0u64;
        for j in 0..4 {
            let v = t[j] as u128 + ai as u128 * b[j] as u128 + carry as u128;
            t[j] = v as u64;
            carry = (v >> 64) as u64;
        }
        let v = t[4] as u128 + carry as u128;
        t[4] = v as u64;
        t[5] = (v >> 64) as u64;
        let k = t[0].wrapping_mul(m.inv);
        let v = t[0] as u128 + k as u128 * m.m[0] as u128;
        let mut carry = (v >> 64) as u64;
        for j in 1..4 {
            let v = t[j] as u128 + k as u128 * m.m[j] as u128 + carry as u128;
            t[j - 1] = v as u64;
            carry = (v >> 64) as u64;
        }
        let v = t[4] as u128 + carry as u128;
        t[3] = v as u64;
        t[4] = t[5] + (v >> 64) as u64;
        t[5] = 0;
    }
    reduce_once(&[t[0], t[1], t[2], t[3]], t[4], m)
}

/// Limbs from 32 big-endian bytes.
fn from_be(bytes: &[u8; 32]) -> [u64; 4] {
    core::array::from_fn(|i| u64::from_be_bytes(bytes[24 - 8 * i..32 - 8 * i].try_into().unwrap_or([0; 8])))
}

fn to_be(limbs: &[u64; 4]) -> [u8; 32] {
    let mut out = [0u8; 32];
    for i in 0..4 {
        out[24 - 8 * i..32 - 8 * i].copy_from_slice(&limbs[i].to_be_bytes());
    }
    out
}

/// Whether a < m (public values only: it returns a bool).
fn below(a: &[u64; 4], m: &Modulus) -> bool {
    sub_borrow(a, &m.m).1 == 1
}

/// Big-endian bytes of any length reduced mod m: hashes reduced to field
/// or scalar elements. Each 32-byte piece from the top is folded in as
/// value * 2^256 + piece.
fn reduce_bytes(bytes: &[u8], m: &Modulus) -> [u64; 4] {
    let mut value = [0u64; 4];
    let first = bytes.len() % 32;
    let mut pieces = bytes[first..].chunks(32);
    if first != 0 {
        let mut head = [0u8; 32];
        head[32 - first..].copy_from_slice(&bytes[..first]);
        value = reduce_once(&from_be(&head), 0, m);
    } else if let Some(piece) = pieces.next() {
        let mut head = [0u8; 32];
        head.copy_from_slice(piece);
        value = reduce_once(&from_be(&head), 0, m);
    }
    for piece in pieces {
        let mut low = [0u8; 32];
        low.copy_from_slice(piece);
        // value * R mod m is mont_mul(value, R^2).
        let shifted = mont_mul(&value, &m.r2, m);
        value = add_mod(&shifted, &reduce_once(&from_be(&low), 0, m), m);
    }
    value
}

/// A field element, in Montgomery form.
#[derive(Clone, Copy, Debug)]
pub struct Fp([u64; 4]);

impl Fp {
    const ZERO: Fp = Fp([0; 4]);

    /// From 32 big-endian bytes; None if not below p.
    pub fn from_bytes(bytes: &[u8; 32]) -> Option<Fp> {
        let limbs = from_be(bytes);
        below(&limbs, &P).then(|| Fp(mont_mul(&limbs, &P.r2, &P)))
    }

    /// From 32 big-endian bytes, in constant time: the value reduced, and
    /// a mask, all ones if it was below p (SAE's hunting and pecking
    /// tries values that may not be, and must not say which).
    pub fn from_bytes_masked(bytes: &[u8; 32]) -> (Fp, u64) {
        let limbs = from_be(bytes);
        let in_range = mask(sub_borrow(&limbs, &P.m).1);
        (Fp(mont_mul(&reduce_once(&limbs, 0, &P), &P.r2, &P)), in_range)
    }

    /// `a` where `mask` is all ones, else `b`.
    pub fn select(mask: u64, a: Fp, b: Fp) -> Fp {
        Fp(select(mask, &a.0, &b.0))
    }

    /// Whether some point has this x: all ones if x^3 - 3x + b is a
    /// square, in constant time.
    pub fn is_x_mask(self) -> u64 {
        curve_rhs(self).is_square_mask()
    }

    /// Big-endian bytes of any length, reduced mod p.
    pub fn reduce(bytes: &[u8]) -> Fp {
        Fp(mont_mul(&reduce_bytes(bytes, &P), &P.r2, &P))
    }

    pub fn to_bytes(self) -> [u8; 32] {
        to_be(&mont_mul(&self.0, &[1, 0, 0, 0], &P))
    }

    fn add(self, other: Fp) -> Fp {
        Fp(add_mod(&self.0, &other.0, &P))
    }

    fn sub(self, other: Fp) -> Fp {
        Fp(sub_mod(&self.0, &other.0, &P))
    }

    fn mul(self, other: Fp) -> Fp {
        Fp(mont_mul(&self.0, &other.0, &P))
    }

    fn square(self) -> Fp {
        self.mul(self)
    }

    fn negate(self) -> Fp {
        Fp::ZERO.sub(self)
    }

    /// self^e for a public exponent, every multiplication done.
    #[inline(never)]
    pub fn pow(self, exponent: &[u64; 4]) -> Fp {
        let mut result = ONE;
        for i in (0..256).rev() {
            result = result.square();
            let product = result.mul(self);
            result = Fp(select(mask(exponent[i / 64] >> (i % 64)), &product.0, &result.0));
        }
        result
    }

    /// 1/self (0 for 0): self^(p-2).
    pub fn invert(self) -> Fp {
        self.pow(&[0xfffffffffffffffd, 0x00000000ffffffff, 0x0000000000000000, 0xffffffff00000001])
    }

    /// A square root: self^((p+1)/4), right when there is one.
    pub fn sqrt(self) -> Fp {
        self.pow(&[0x0000000000000000, 0x0000000040000000, 0x4000000000000000, 0x3fffffffc0000000])
    }

    /// All ones if self is zero or a square, else zero: Euler's
    /// criterion, self^((p-1)/2) is 0 or 1.
    fn is_square_mask(self) -> u64 {
        let e = self.pow(&[0xffffffffffffffff, 0x000000007fffffff, 0x8000000000000000, 0x7fffffff80000000]);
        e.equal_mask(ONE) | e.equal_mask(Fp::ZERO)
    }

    /// All ones if equal.
    fn equal_mask(self, other: Fp) -> u64 {
        let d = self.0.iter().zip(other.0.iter()).fold(0u64, |d, (a, b)| d | (a ^ b));
        // Zero only if every bit of d is zero.
        mask(((d | d.wrapping_neg()) >> 63) ^ 1)
    }

    /// The low bit of the value (not of its Montgomery form): the sign
    /// RFC 9380's sgn0 and SAE use.
    fn parity(self) -> u64 {
        mont_mul(&self.0, &[1, 0, 0, 0], &P)[0] & 1
    }

}

/// x^3 - 3x + b.
fn curve_rhs(x: Fp) -> Fp {
    let three_x = x.add(x).add(x);
    x.square().mul(x).sub(three_x).add(B)
}

/// A scalar: an integer mod n, as plain limbs (not Montgomery form).
#[derive(Clone, Copy, Debug)]
pub struct Scalar([u64; 4]);

impl Scalar {
    /// From 32 big-endian bytes; None unless below n.
    pub fn from_bytes(bytes: &[u8; 32]) -> Option<Scalar> {
        let limbs = from_be(bytes);
        below(&limbs, &N).then_some(Scalar(limbs))
    }

    /// Big-endian bytes of any length, reduced mod n.
    pub fn reduce(bytes: &[u8]) -> Scalar {
        Scalar(reduce_bytes(bytes, &N))
    }

    /// From 32 big-endian bytes, in constant time: the value, and a mask -
    /// all ones if it is in 1 to n - 1. For secret candidates (RFC 6979's
    /// nonces): `from_bytes` answers with a bool, and the compiler turned
    /// its comparison into branches on the value's top words (tls-3).
    pub fn from_bytes_checked(bytes: &[u8; 32]) -> (Scalar, u64) {
        let limbs = from_be(bytes);
        let (_, borrow) = sub_borrow(&limbs, &N.m);
        let below = mask(core::hint::black_box(borrow));
        let any = limbs.iter().fold(0u64, |any, limb| any | limb);
        let nonzero = mask((any | any.wrapping_neg()) >> 63);
        (Scalar(limbs), below & nonzero)
    }

    pub fn to_bytes(self) -> [u8; 32] {
        to_be(&self.0)
    }

    /// (self + other) mod n.
    pub fn add(self, other: Scalar) -> Scalar {
        Scalar(add_mod(&self.0, &other.0, &N))
    }

    /// (self * other) mod n.
    pub fn mul(self, other: Scalar) -> Scalar {
        let montgomery = mont_mul(&self.0, &other.0, &N);
        Scalar(mont_mul(&montgomery, &N.r2, &N))
    }

    /// Whether 1 < self (public scalars: a bool).
    pub fn above_one(self) -> bool {
        self.0[1] | self.0[2] | self.0[3] != 0 || self.0[0] > 1
    }

    /// For 32 bytes of a hash: their value mod (n - 1), plus 1 - in 1 to
    /// n - 1 (SAE's PWE from PT, 802.11-2020 12.4.4.2.3). The value is
    /// below 2^256 < 2(n - 1), so one subtraction by mask reduces it.
    pub fn from_hash_nonzero(bytes: &[u8; 32]) -> Scalar {
        let value = from_be(bytes);
        let n_minus_one = [N.m[0] - 1, N.m[1], N.m[2], N.m[3]];
        let (less, borrow) = sub_borrow(&value, &n_minus_one);
        let reduced = select(mask(borrow ^ 1), &less, &value);
        Scalar(add_carry(&reduced, &[1, 0, 0, 0]).0)
    }

    /// Whether two are equal, in constant time.
    pub fn equal(self, other: Scalar) -> bool {
        ct::equal(&self.to_bytes(), &other.to_bytes())
    }

    pub fn wipe(&mut self) {
        ct::wipe_value(&mut self.0, [0; 4]);
    }
}

/// A point, projective: (X/Z, Y/Z), the identity (0:1:0).
#[derive(Clone, Copy, Debug)]
pub struct EcPoint {
    x: Fp,
    y: Fp,
    z: Fp,
}

impl EcPoint {
    pub const IDENTITY: EcPoint = EcPoint { x: Fp::ZERO, y: ONE, z: Fp::ZERO };

    pub fn generator() -> EcPoint {
        EcPoint::from_affine_bytes(&GX, &GY).unwrap_or(EcPoint::IDENTITY)
    }

    /// From its affine coordinates; None if either is not below p or the
    /// point is not on the curve. (P-256's order is prime: a point on the
    /// curve is in the group.)
    pub fn from_affine_bytes(x: &[u8; 32], y: &[u8; 32]) -> Option<EcPoint> {
        let x = Fp::from_bytes(x)?;
        let y = Fp::from_bytes(y)?;
        let on_curve = y.square().equal_mask(curve_rhs(x)) != 0;
        on_curve.then_some(EcPoint { x, y, z: ONE })
    }

    /// From x || y (64 bytes), as SAE's elements are sent.
    pub fn from_bytes(bytes: &[u8]) -> Option<EcPoint> {
        let x: &[u8; 32] = bytes.get(..32)?.try_into().ok()?;
        let y: &[u8; 32] = bytes.get(32..64)?.try_into().ok()?;
        if bytes.len() != 64 {
            return None;
        }
        EcPoint::from_affine_bytes(x, y)
    }

    /// From SEC 1's encoding (2.3.4), strictly: 65 bytes `04 || x || y`,
    /// or 33 bytes `02 || x` (y even) or `03 || x` (y odd). x and y below
    /// p, the point on the curve; the identity (`00`), any other prefix
    /// or length, None (p256-points-1).
    ///
    /// The compressed form's y is the square root of x^3 - 3x + b,
    /// rhs^((p+1)/4) as p = 3 mod 4, by the fixed power (`Fp::sqrt`), the
    /// sign chosen by mask (`from_x`), and checked by squaring: x with no
    /// point has no root. The point is public, but the code is the same
    /// as for a secret one.
    pub fn from_sec1(bytes: &[u8]) -> Option<EcPoint> {
        match (bytes.first(), bytes.len()) {
            (Some(4), 65) => EcPoint::from_bytes(&bytes[1..]),
            (Some(&prefix @ (2 | 3)), 33) => {
                let x = Fp::from_bytes(bytes[1..].try_into().ok()?)?;
                let point = EcPoint::from_x(x, u64::from(prefix & 1));
                let on_curve = point.y.square().equal_mask(curve_rhs(x));
                (core::hint::black_box(on_curve) != 0).then_some(point)
            }
            _ => None,
        }
    }

    /// SEC 1's uncompressed form, `04 || x || y`; None for the identity.
    pub fn to_uncompressed(&self) -> Option<[u8; 65]> {
        let affine = self.to_bytes()?;
        let mut out = [4u8; 65];
        out[1..].copy_from_slice(&affine);
        Some(out)
    }

    /// SEC 1's compressed form, `02 || x` or `03 || x` by y's low bit;
    /// None for the identity.
    pub fn to_compressed(&self) -> Option<[u8; 33]> {
        let affine = self.to_bytes()?;
        let mut out = [0u8; 33];
        out[0] = 2 | (affine[63] & 1);
        out[1..].copy_from_slice(&affine[..32]);
        Some(out)
    }

    /// Whether this is the identity (Z = 0).
    pub fn is_identity(&self) -> bool {
        self.z.equal_mask(Fp::ZERO) != 0
    }

    /// The affine coordinates, x || y; None for the identity.
    pub fn to_bytes(&self) -> Option<[u8; 64]> {
        if self.is_identity() {
            return None;
        }
        let inverse = self.z.invert();
        let mut out = [0u8; 64];
        out[..32].copy_from_slice(&self.x.mul(inverse).to_bytes());
        out[32..].copy_from_slice(&self.y.mul(inverse).to_bytes());
        Some(out)
    }

    /// The point with this x (which must be one, `Fp::is_x_mask`) and the
    /// y whose low bit is `odd`'s, in constant time.
    pub fn from_x(x: Fp, odd: u64) -> EcPoint {
        let y = curve_rhs(x).sqrt();
        let keep = mask((y.parity() ^ odd) ^ 1);
        EcPoint { x, y: Fp::select(keep, y, y.negate()), z: ONE }
    }

    pub fn negate(&self) -> EcPoint {
        EcPoint { x: self.x, y: self.y.negate(), z: self.z }
    }

    /// Complete addition (Renes, Costello, Batina 2016, algorithm 4, a = -3).
    pub fn add(&self, other: &EcPoint) -> EcPoint {
        let (x1, y1, z1) = (self.x, self.y, self.z);
        let (x2, y2, z2) = (other.x, other.y, other.z);
        let mut t0 = x1.mul(x2);
        let mut t1 = y1.mul(y2);
        let mut t2 = z1.mul(z2);
        let mut t3 = x1.add(y1);
        let mut t4 = x2.add(y2);
        t3 = t3.mul(t4);
        t4 = t0.add(t1);
        t3 = t3.sub(t4);
        t4 = y1.add(z1);
        let mut x3 = y2.add(z2);
        t4 = t4.mul(x3);
        x3 = t1.add(t2);
        t4 = t4.sub(x3);
        x3 = x1.add(z1);
        let mut y3 = x2.add(z2);
        x3 = x3.mul(y3);
        y3 = t0.add(t2);
        y3 = x3.sub(y3);
        let mut z3 = B.mul(t2);
        x3 = y3.sub(z3);
        z3 = x3.add(x3);
        x3 = x3.add(z3);
        z3 = t1.sub(x3);
        x3 = t1.add(x3);
        y3 = B.mul(y3);
        t1 = t2.add(t2);
        t2 = t1.add(t2);
        y3 = y3.sub(t2);
        y3 = y3.sub(t0);
        t1 = y3.add(y3);
        y3 = t1.add(y3);
        t1 = t0.add(t0);
        t0 = t1.add(t0);
        t0 = t0.sub(t2);
        t1 = t4.mul(y3);
        t2 = t0.mul(y3);
        y3 = x3.mul(z3);
        y3 = y3.add(t2);
        x3 = t3.mul(x3);
        x3 = x3.sub(t1);
        z3 = t4.mul(z3);
        t1 = t3.mul(t0);
        z3 = z3.add(t1);
        EcPoint { x: x3, y: y3, z: z3 }
    }

    fn swap(mask: u64, a: &mut EcPoint, b: &mut EcPoint) {
        let (a2, b2) = (*a, *b);
        *a = EcPoint { x: Fp::select(mask, b2.x, a2.x), y: Fp::select(mask, b2.y, a2.y), z: Fp::select(mask, b2.z, a2.z) };
        *b = EcPoint { x: Fp::select(mask, a2.x, b2.x), y: Fp::select(mask, a2.y, b2.y), z: Fp::select(mask, a2.z, b2.z) };
    }

    /// scalar * self: a Montgomery ladder over all 256 bits.
    #[inline(never)]
    pub fn multiply(&self, scalar: &Scalar) -> EcPoint {
        let mut r0 = EcPoint::IDENTITY;
        let mut r1 = *self;
        for i in (0..256).rev() {
            let bit = mask(scalar.0[i / 64] >> (i % 64));
            EcPoint::swap(bit, &mut r0, &mut r1);
            r1 = r0.add(&r1);
            r0 = r0.add(&r0);
            EcPoint::swap(bit, &mut r0, &mut r1);
        }
        // The ladder's working points go (p256-ecdh-1): with a secret
        // scalar, r1 is the product plus the point.
        let product = r0;
        r0.wipe();
        r1.wipe();
        product
    }

    /// Overwrites the point's coordinates with zeros.
    pub fn wipe(&mut self) {
        ct::wipe_value(&mut self.x.0, [0; 4]);
        ct::wipe_value(&mut self.y.0, [0; 4]);
        ct::wipe_value(&mut self.z.0, [0; 4]);
    }

    /// Whether two points are the same, in constant time:
    /// X1 Z2 = X2 Z1 and Y1 Z2 = Y2 Z1.
    pub fn equal(&self, other: &EcPoint) -> bool {
        let x = self.x.mul(other.z).equal_mask(other.x.mul(self.z));
        let y = self.y.mul(other.z).equal_mask(other.y.mul(self.z));
        core::hint::black_box(x & y) != 0
    }
}

/// ECDH on P-256 (SEC 1, 3.3.1; NIST SP 800-56A's primitive): the X
/// coordinate of `secret` times the peer's point, big-endian - the shared
/// secret. `peer` is x || y. None if the peer's point is not one (a
/// coordinate not below p, or not on the curve - the identity has no x
/// and y), if the secret is not in 1 to n - 1, or if the product is the
/// identity.
///
/// Secret-key code: the secret's range checked by mask
/// (`Scalar::from_bytes_checked`), the product by the constant-time
/// ladder, its x by the fixed power's inverse; the secret scalar, the
/// product and its coordinates wiped. The one branch on the secret is
/// whether it is in range at all.
pub fn ecdh(secret: &[u8; 32], peer: &[u8; 64]) -> Option<[u8; 32]> {
    let point = EcPoint::from_bytes(peer)?;
    let (mut scalar, valid) = Scalar::from_bytes_checked(secret);
    if core::hint::black_box(valid) == 0 {
        scalar.wipe();
        return None;
    }
    let shared = shared_x(&point, &scalar);
    scalar.wipe();
    shared
}

/// `ecdh` with the peer's point in SEC 1's uncompressed form, `04 || x ||
/// y` - TLS 1.3's P-256 key share (RFC 8446, 4.2.8.2), which allows no
/// other. None for any other prefix, and as `ecdh`.
pub fn ecdh_uncompressed(secret: &[u8; 32], peer: &[u8; 65]) -> Option<[u8; 32]> {
    if peer[0] != 4 {
        return None;
    }
    ecdh(secret, peer[1..].try_into().ok()?)
}

/// A private key that wipes itself when dropped (`keypair`).
pub struct SecretKey([u8; 32]);

impl SecretKey {
    /// The key's 32 big-endian bytes, for `ecdh`.
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl Drop for SecretKey {
    fn drop(&mut self) {
        ct::wipe(&mut self.0);
    }
}

impl core::fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("SecretKey(..)")
    }
}

/// How many draws `keypair` makes before giving up: a draw is refused
/// only if it is 0 or n or more, about once in 2^32, so 32 refusals in a
/// row mean the random source is broken (SAE's `draw` has the same).
const DRAWS: usize = 32;

/// A new P-256 key pair from `random` (32 bytes a call, from a
/// cryptographic source): the private key, drawn until it is in 1 to
/// n - 1, and its public key x || y, by the constant-time ladder on the
/// generator. None if `DRAWS` draws in a row were refused. Every draw and
/// the scalar are wiped; the key wipes itself when dropped.
pub fn keypair(random: &mut dyn FnMut() -> [u8; 32]) -> Option<(SecretKey, [u8; 64])> {
    for _ in 0..DRAWS {
        let key = SecretKey(random());
        let (mut scalar, valid) = Scalar::from_bytes_checked(key.as_bytes());
        if core::hint::black_box(valid) != 0 {
            let public = public_of(&scalar);
            scalar.wipe();
            return Some((key, public?));
        }
        scalar.wipe();
    }
    None
}

/// scalar * G, as x || y; the product wiped. (Its own function, for
/// `make crypto-ct-test`.)
#[inline(never)]
fn public_of(scalar: &Scalar) -> Option<[u8; 64]> {
    let mut product = EcPoint::generator().multiply(scalar);
    let public = product.to_bytes();
    product.wipe();
    public
}

/// x of scalar * point, everything else wiped. (Its own function, for
/// `make crypto-ct-test` to count.)
#[inline(never)]
fn shared_x(point: &EcPoint, scalar: &Scalar) -> Option<[u8; 32]> {
    let mut product = point.multiply(scalar);
    let affine = product.to_bytes();
    product.wipe();
    let mut affine = affine?;
    let mut x = [0u8; 32];
    x.copy_from_slice(&affine[..32]);
    ct::wipe(&mut affine);
    Some(x)
}

/// RFC 9380's simplified SWU map to P-256 (6.6.2, Z = -10), in constant
/// time, as 802.11-2020 12.4.4.2.3 writes it for SAE: the sign of y
/// follows u's.
#[inline(never)]
pub fn map_to_curve(u: Fp) -> EcPoint {
    let a = Fp::ZERO.sub(ONE).sub(ONE).sub(ONE);
    let ten = ONE.add(ONE).add(ONE).add(ONE).add(ONE).add(ONE).add(ONE).add(ONE).add(ONE).add(ONE);
    let z = ten.negate();
    let u2 = u.square();
    // m = z^2 u^4 + z u^2; t = 1/m (0 when m is 0).
    let zu2 = z.mul(u2);
    let m = zu2.square().add(zu2);
    let zero = m.equal_mask(Fp::ZERO);
    let t = m.invert();
    // x1 = b / (z a) when m is 0, else (-b / a)(1 + t).
    let exceptional = B.mul(z.mul(a).invert());
    let usual = B.negate().mul(a.invert()).mul(ONE.add(t));
    let x1 = Fp::select(zero, exceptional, usual);
    let gx1 = curve_rhs(x1);
    let x2 = zu2.mul(x1);
    let gx2 = curve_rhs(x2);
    let first = gx1.is_square_mask();
    let x = Fp::select(first, x1, x2);
    let v = Fp::select(first, gx1, gx2);
    let y = v.sqrt();
    let same = mask((u.parity() ^ y.parity()) ^ 1);
    let y = Fp::select(same, y, y.negate());
    EcPoint { x, y, z: ONE }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> alloc::vec::Vec<u8> {
        let text: alloc::string::String = text.split_whitespace().collect();
        (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
    }

    fn fe(text: &str) -> Fp {
        Fp::from_bytes(&hex(text).try_into().unwrap()).unwrap()
    }

    fn point(x: &str, y: &str) -> EcPoint {
        EcPoint::from_affine_bytes(&hex(x).try_into().unwrap(), &hex(y).try_into().unwrap()).unwrap()
    }

    fn scalar(text: &str) -> Scalar {
        Scalar::from_bytes(&hex(text).try_into().unwrap()).unwrap()
    }

    #[test]
    fn the_montgomery_constants() {
        // R^2 mod m by doubling 1 512 times; -m^-1 times m is -1 mod 2^64.
        for m in [&P, &N] {
            let mut value = [1u64, 0, 0, 0];
            for _ in 0..512 {
                value = add_mod(&value, &value, m);
            }
            assert_eq!(value, m.r2);
            assert_eq!(m.inv.wrapping_mul(m.m[0]), u64::MAX);
        }
        assert_eq!(ONE.to_bytes(), { let mut one = [0u8; 32]; one[31] = 1; one });
        assert_eq!(B.to_bytes().to_vec(), hex("5ac635d8aa3a93e7b3ebbd55769886bc651d06b0cc53b0f63bce3c3e27d2604b"));
    }

    #[test]
    fn field_arithmetic() {
        let x = fe("6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296");
        assert_eq!(x.mul(x.invert()).to_bytes(), ONE.to_bytes());
        assert_eq!(Fp::ZERO.invert().to_bytes(), [0; 32]);
        let square = x.square();
        let root = square.sqrt();
        assert!(root.square().equal_mask(square) != 0);
        assert!(square.is_square_mask() != 0);
        // -1 is not a square mod p (p = 3 mod 4).
        assert_eq!(ONE.negate().is_square_mask(), 0);
        // p itself and above are refused; p - 1 is read.
        assert!(Fp::from_bytes(&hex("ffffffff00000001000000000000000000000000ffffffffffffffffffffffff").try_into().unwrap()).is_none());
        let minus_one = fe("ffffffff00000001000000000000000000000000fffffffffffffffffffffffe");
        assert_eq!(minus_one.add(ONE).to_bytes(), [0; 32]);
        // 48 bytes reduced: 2^256 + 5 is (2^256 mod p) + 5.
        let mut wide = [0u8; 48];
        wide[15] = 1;
        wide[47] = 5;
        assert_eq!(Fp::reduce(&wide).to_bytes().to_vec(), hex("00000000fffffffeffffffffffffffffffffffff000000000000000000000006"));
        assert_eq!(Fp::reduce(&[]).to_bytes(), [0; 32]);
        assert_eq!(Scalar::reduce(&wide[16..]).to_bytes(), { let mut five = [0u8; 32]; five[31] = 5; five });
    }

    #[test]
    fn multiples_of_the_generator() {
        // k G for k from Python's `cryptography` (OpenSSL), and NIST's 2G.
        let g = EcPoint::generator();
        let two = point("7cf27b188d034f7e8a52380304b51ac3c08969e277f21b35a60b48fc47669978", "07775510db8ed040293d9ac69f7430dbba7dade63ce982299e04b79d227873d1");
        assert!(g.add(&g).equal(&two));
        assert!(g.multiply(&scalar("0000000000000000000000000000000000000000000000000000000000000002")).equal(&two));
        for (k, x, y) in VECTORS {
            let product = g.multiply(&scalar(k));
            assert_eq!(product.to_bytes().unwrap().to_vec(), [hex(x), hex(y)].concat(), "k = {k}");
        }
        // n - 1 gives -G; n is refused as a scalar, and 0 gives the identity.
        let minus_g = g.multiply(&scalar("ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632550"));
        assert!(minus_g.equal(&g.negate()));
        assert!(minus_g.add(&g).is_identity());
        assert!(Scalar::from_bytes(&hex("ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551").try_into().unwrap()).is_none());
        assert!(g.multiply(&Scalar([0; 4])).is_identity());
        assert!(EcPoint::IDENTITY.to_bytes().is_none());
        assert!(EcPoint::IDENTITY.add(&g).equal(&g));
    }

    /// (k, x, y) of k G, from Python's `cryptography` 46.0.5
    /// (`ec.derive_private_key(k, SECP256R1()).public_key()`).
    const VECTORS: [(&str, &str, &str); 4] = [
        ("0000000000000000000000000000000000000000000000000000000000000003", "5ecbe4d1a6330a44c8f7ef951d4bf165e6c6b721efada985fb41661bc6e7fd6c", "8734640c4998ff7e374b06ce1a64a2ecd82ab036384fb83d9a79b127a27d5032"),
        ("c51e4753afdec1e6b6c6a5b992f43f8dd0c7a8933072708b6522468b2ffb06fd", "942c9f408ead9d82d34a1b9a6a827ebe3e2ddf782b448d23be1b6143988ccef4", "8c9eaf6c0d14d992fc63bad3e2496be2eee61cb5b97f65f428ca94a5d0ee19a1"),
        ("ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc63254f", "7cf27b188d034f7e8a52380304b51ac3c08969e277f21b35a60b48fc47669978", "f888aaee24712fc0d6c26539608bcf244582521ac3167dd661fb4862dd878c2e"),
        ("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef", "d8cd12ea5c67f2f8a00c1124893edcfa6754c4d6cede6be13bdf2295c810a97f", "a5a89d2d2a360c0ca9a4d6c7c9ed4b28d3e199d6627f2e696d689c310a5b0f48"),
    ];

    #[test]
    fn points_off_the_curve_are_refused() {
        let g = EcPoint::generator().to_bytes().unwrap();
        assert!(EcPoint::from_bytes(&g).is_some());
        let mut off = g;
        off[63] ^= 1;
        assert!(EcPoint::from_bytes(&off).is_none());
        assert!(EcPoint::from_bytes(&g[..63]).is_none());
        assert!(EcPoint::from_bytes(&[g.as_slice(), &[0]].concat()).is_none());
        assert!(EcPoint::from_bytes(&[0; 64]).is_none());
        let mut big = g;
        big[..32].copy_from_slice(&[0xff; 32]);
        assert!(EcPoint::from_bytes(&big).is_none());
    }

    #[test]
    fn scalar_arithmetic() {
        let a = scalar("ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632550");
        let one = scalar("0000000000000000000000000000000000000000000000000000000000000001");
        assert_eq!(a.add(one).to_bytes(), [0; 32]);
        assert_eq!(a.mul(a).to_bytes(), one.to_bytes(), "(-1)^2");
        assert!(!one.above_one() && a.above_one());
        // A hash's value mod (n - 1) plus 1: n - 1 gives 1, n - 2 gives n - 1.
        let n_minus_1: [u8; 32] = hex("ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632550").try_into().unwrap();
        assert_eq!(Scalar::from_hash_nonzero(&n_minus_1).to_bytes(), one.to_bytes());
        let n_minus_2: [u8; 32] = hex("ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc63254f").try_into().unwrap();
        assert_eq!(Scalar::from_hash_nonzero(&n_minus_2).to_bytes(), n_minus_1);
        assert_eq!(Scalar::from_hash_nonzero(&[0xff; 32]).to_bytes().to_vec(), hex("00000000ffffffff00000000000000004319055258e8617b0c46353d039cdab0"));
        // Multiplying by scalars agrees with multiplying points.
        let g = EcPoint::generator();
        let (x, y) = (scalar("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"), a);
        assert!(g.multiply(&x).multiply(&y).equal(&g.multiply(&x.mul(y))));
        assert!(g.multiply(&x).add(&g.multiply(&y)).equal(&g.multiply(&x.add(y))));
    }

    #[test]
    fn rfc_9380s_map_to_curve() {
        // P256_XMD:SHA-256_SSWU_RO_ (RFC 9380 J.1.1): u -> Q, and P = Q0 + Q1.
        for (u0, u1, q0, q1, p) in SSWU {
            let a = map_to_curve(fe(u0));
            let b = map_to_curve(fe(u1));
            assert!(a.equal(&point(q0.0, q0.1)), "{u0}");
            assert!(b.equal(&point(q1.0, q1.1)), "{u1}");
            assert!(a.add(&b).equal(&point(p.0, p.1)));
        }
        // from_x gives either y as asked, both on the curve.
        let x = fe("ab640a12220d3ff283510ff3f4b1953d09fad35795140b1c5d64f313967934d5");
        assert!(x.is_x_mask() != 0);
        let q0 = point("ab640a12220d3ff283510ff3f4b1953d09fad35795140b1c5d64f313967934d5", "dccb558863804a881d4fff3455716c836cef230e5209594ddd33d85c565b19b1");
        assert!(EcPoint::from_x(x, 1).equal(&q0));
        assert!(EcPoint::from_x(x, 0).equal(&q0.negate()));
        let (_, in_range) = Fp::from_bytes_masked(&[0xff; 32]);
        assert_eq!(in_range, 0);
        let (one, in_range) = Fp::from_bytes_masked(&{ let mut b = [0u8; 32]; b[31] = 1; b });
        assert_eq!((one.to_bytes()[31], in_range), (1, u64::MAX));
        // u = 0: m is 0, the exceptional case; still on the curve.
        let zero = map_to_curve(Fp::ZERO).to_bytes().unwrap();
        assert!(EcPoint::from_bytes(&zero).is_some());
    }

    type Pair = (&'static str, &'static str);
    const SSWU: [(&str, &str, Pair, Pair, Pair); 3] = [
        (
            "ad5342c66a6dd0ff080df1da0ea1c04b96e0330dd89406465eeba11582515009",
            "8c0f1d43204bd6f6ea70ae8013070a1518b43873bcd850aafa0a9e220e2eea5a",
            ("ab640a12220d3ff283510ff3f4b1953d09fad35795140b1c5d64f313967934d5", "dccb558863804a881d4fff3455716c836cef230e5209594ddd33d85c565b19b1"),
            ("51cce63c50d972a6e51c61334f0f4875c9ac1cd2d3238412f84e31da7d980ef5", "b45d1a36d00ad90e5ec7840a60a4de411917fbe7c82c3949a6e699e5a1b66aac"),
            ("2c15230b26dbc6fc9a37051158c95b79656e17a1a920b11394ca91c44247d3e4", "8a7a74985cc5c776cdfe4b1f19884970453912e9d31528c060be9ab5c43e8415"),
        ),
        (
            "afe47f2ea2b10465cc26ac403194dfb68b7f5ee865cda61e9f3e07a537220af1",
            "379a27833b0bfe6f7bdca08e1e83c760bf9a338ab335542704edcd69ce9e46e0",
            ("5219ad0ddef3cc49b714145e91b2f7de6ce0a7a7dc7406c7726c7e373c58cb48", "7950144e52d30acbec7b624c203b1996c99617d0b61c2442354301b191d93ecf"),
            ("019b7cb4efcfeaf39f738fe638e31d375ad6837f58a852d032ff60c69ee3875f", "589a62d2b22357fed5449bc38065b760095ebe6aeac84b01156ee4252715446e"),
            ("0bb8b87485551aa43ed54f009230450b492fead5f1cc91658775dac4a3388a0f", "5c41b3d0731a27a7b14bc0bf0ccded2d8751f83493404c84a88e71ffd424212e"),
        ),
        (
            "0fad9d125a9477d55cf9357105b0eb3a5c4259809bf87180aa01d651f53d312c",
            "b68597377392cd3419d8fcc7d7660948c8403b19ea78bbca4b133c9d2196c0fb",
            ("a17bdf2965eb88074bc01157e644ed409dac97cfcf0c61c998ed0fa45e79e4a2", "4f1bc80c70d411a3cc1d67aeae6e726f0f311639fee560c7f5a664554e3c9c2e"),
            ("7da48bb67225c1a17d452c983798113f47e438e4202219dd0715f8419b274d66", "b765696b2913e36db3016c47edb99e24b1da30e761a8a3215dc0ec4d8f96e6f9"),
            ("65038ac8f2b1def042a5df0b33b1f4eca6bff7cb0f9c6c15268118 64e544ed80", "cad44d40a656e7aff4002a8de287abc8ae0482b5ae825822bb870d6df9b56ca3"),
        ),
    ];
}
