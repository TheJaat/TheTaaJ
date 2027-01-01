//! Ed25519 (RFC 8032): signatures on the twisted Edwards curve
//! -x^2 + y^2 = 1 + d x^2 y^2, birationally the same as Curve25519.
//!
//! A secret key is a 32-byte seed. Its SHA-512 gives the scalar `a`
//! (clamped as X25519's) and a prefix; the public key is A = a * B. To
//! sign M: r = SHA-512(prefix || M) mod L - the nonce, from the key and
//! the message, never from a random generator: one nonce on two
//! signatures gives the key away (the PS3's ECDSA nonce never changed) - R = r * B, k = SHA-512(R || A || M) mod L, and
//! S = r + k * a mod L. The signature is R || S. To verify, S * B must
//! equal R + k * A.
//!
//! Points are in extended coordinates (X : Y : Z : T), x = X/Z, y = Y/Z,
//! xy = T/Z, where one formula adds any two points, doubling included -
//! no special cases to branch on.
//!
//! **Secret scalars times B** (the public key, R; crypto-fast-1): B's
//! multiples are a table (ed25519_table.rs, ref10's layout): j * 256^i * B
//! for j in 1..=8. The scalar is written in 64 signed digits of 4 bits,
//! -8..=8, and each digit picks its entry by reading all eight and
//! keeping one with masks - the same reads and arithmetic whatever the
//! digit - and negates it with a mask: 64 additions and 4 doublings,
//! where a bit at a time took 256 of each.
//!
//! **Verifying** has no secret in it (the signature, the key and the
//! message are public), so S * B - k * A is one chain of doublings with
//! both scalars in sliding windows of odd digits (ref10's double-scalar
//! multiplication): about 256 doublings and 85 additions, with branches.
//!
//! Verifying is strict, as Wycheproof expects: S must be below L, and
//! the public key and R must be the canonical encodings of points
//! (R is checked by encoding S * B - k * A and comparing the bytes).

use crate::ed25519_table::{BASE, BASE_X, BASE_Y, D, D2, SQRT_M1};
use crate::field25519::Fe;
use crate::scalar25519;
use crate::sha2::Sha512;
use crate::Error;

#[derive(Clone, Copy)]
struct Point {
    x: Fe,
    y: Fe,
    z: Fe,
    t: Fe,
}

/// A point ready to be added, Z = 1: (y + x, y - x, 2d x y) - the
/// table's entries.
#[derive(Clone, Copy)]
struct Affine {
    ypx: Fe,
    ymx: Fe,
    xy2d: Fe,
}

impl Affine {
    const IDENTITY: Affine = Affine { ypx: Fe::ONE, ymx: Fe::ONE, xy2d: Fe::ZERO };

    /// self = other if `bit` is 1, the same work either way.
    fn take(&mut self, other: &Affine, bit: u64) {
        Fe::select(bit, &mut self.ypx, &other.ypx);
        Fe::select(bit, &mut self.ymx, &other.ymx);
        Fe::select(bit, &mut self.xy2d, &other.xy2d);
    }
}

/// A point ready to be added, any Z: (Y + X, Y - X, Z, 2d T).
#[derive(Clone, Copy)]
struct Cached {
    ypx: Fe,
    ymx: Fe,
    z: Fe,
    t2d: Fe,
}

impl Point {
    const IDENTITY: Point = Point { x: Fe::ZERO, y: Fe::ONE, z: Fe::ONE, t: Fe::ZERO };

    /// The base point: y = 4/5, x even.
    fn base() -> Point {
        Point { x: BASE_X, y: BASE_Y, z: Fe::ONE, t: BASE_X.mul(&BASE_Y) }
    }

    fn cached(&self) -> Cached {
        Cached { ypx: self.y.add(&self.x), ymx: self.y.sub(&self.x), z: self.z, t2d: self.t.mul(&D2) }
    }

    /// The sum's four products, from A = (Y1 - X1)(Y2 - X2),
    /// B = (Y1 + X1)(Y2 + X2), C = 2d T1 T2 and D = 2 Z1 Z2 (Hisil,
    /// Wong, Carter and Dawson's unified addition for a = -1).
    fn finish_add(a: Fe, b: Fe, c: Fe, d: Fe) -> Point {
        let e = b.sub(&a);
        let f = d.sub(&c);
        let g = d.add(&c);
        let h = b.add(&a);
        Point { x: e.mul(&f), y: g.mul(&h), t: e.mul(&h), z: f.mul(&g) }
    }

    fn add_affine(&self, other: &Affine) -> Point {
        let a = self.y.sub(&self.x).mul(&other.ymx);
        let b = self.y.add(&self.x).mul(&other.ypx);
        let c = self.t.mul(&other.xy2d);
        let d = self.z.add(&self.z);
        Point::finish_add(a, b, c, d)
    }

    fn add_cached(&self, other: &Cached) -> Point {
        let a = self.y.sub(&self.x).mul(&other.ymx);
        let b = self.y.add(&self.x).mul(&other.ypx);
        let c = self.t.mul(&other.t2d);
        let zz = self.z.mul(&other.z);
        Point::finish_add(a, b, c, zz.add(&zz))
    }

    /// self - other: other's negation is (Y - X, Y + X, Z, -2d T).
    fn sub_cached(&self, other: &Cached) -> Point {
        let a = self.y.sub(&self.x).mul(&other.ypx);
        let b = self.y.add(&self.x).mul(&other.ymx);
        let c = self.t.mul(&other.t2d).negate();
        let zz = self.z.mul(&other.z);
        Point::finish_add(a, b, c, zz.add(&zz))
    }

    /// 2 * self: four squares and four products (dbl-2008-hwcd, a = -1).
    fn double(&self) -> Point {
        let a = self.x.square();
        let b = self.y.square();
        let zz = self.z.square();
        let c = zz.add(&zz);
        let e = self.x.add(&self.y).square().sub(&a).sub(&b);
        let g = b.sub(&a);
        let f = g.sub(&c);
        let h = a.add(&b).negate();
        Point { x: e.mul(&f), y: g.mul(&h), t: e.mul(&h), z: f.mul(&g) }
    }

    fn negate(&self) -> Point {
        Point { x: self.x.negate(), y: self.y, z: self.z, t: self.t.negate() }
    }

    /// scalar * B, for a secret scalar below 2^255 (see the top): the
    /// same reads and arithmetic for every scalar.
    fn base_multiply(scalar: &[u8; 32]) -> Point {
        // Below 2^255, or the top digit would be 16, which no row has:
        // both callers' are (a clamped scalar, r mod L). A debug check
        // only - a hard one would branch on the secret's top byte.
        debug_assert!(scalar[31] <= 127);
        let mut digits = [0i8; 64];
        for (i, byte) in scalar.iter().enumerate() {
            digits[2 * i] = (byte & 15) as i8;
            digits[2 * i + 1] = (byte >> 4) as i8;
        }
        // Each digit into -8..=8, its excess carried up; the top one
        // gets at most 7 + 1.
        let mut carry = 0i8;
        for digit in digits.iter_mut().take(63) {
            *digit += carry;
            carry = (*digit + 8) >> 4;
            *digit -= carry << 4;
        }
        digits[63] += carry;
        let mut h = Point::IDENTITY;
        for i in (1..64).step_by(2) {
            h = h.add_affine(&Point::look_up(i / 2, digits[i]));
        }
        h = h.double().double().double().double();
        for i in (0..64).step_by(2) {
            h = h.add_affine(&Point::look_up(i / 2, digits[i]));
        }
        crate::ct::wipe_value(&mut digits, [0; 64]);
        h
    }

    /// digit * 256^row * B, digit in -8..=8: every entry of the row read,
    /// one kept by masks, negated by a mask.
    fn look_up(row: usize, digit: i8) -> Affine {
        let negative = u64::from((digit as u8) >> 7);
        // |digit|: digit - 2 digit if negative.
        let absolute = (digit as i64 - ((-(negative as i64) & digit as i64) << 1)) as u64;
        let mut entry = Affine::IDENTITY;
        for (j, candidate) in BASE[row].iter().enumerate() {
            // 1 when absolute == j + 1: (x ^ y) - 1 borrows only from 0.
            let same = ((absolute ^ (j as u64 + 1)).wrapping_sub(1)) >> 63;
            entry.take(&Affine { ypx: candidate[0], ymx: candidate[1], xy2d: candidate[2] }, same);
        }
        let minus = Affine { ypx: entry.ymx, ymx: entry.ypx, xy2d: entry.xy2d.negate() };
        entry.take(&minus, negative);
        entry
    }

    /// a * self + b * B, for public scalars below 2^253 only (k and S,
    /// both below L): it branches on their digits (see the top).
    fn double_multiply_public(&self, a: &[u8; 32], b: &[u8; 32]) -> Point {
        // Below 2^253, or `slide` would lose the top carry.
        assert!(a[31] < 0x20 && b[31] < 0x20);
        let (a_digits, b_digits) = (slide(a), slide(b));
        let odd_multiples = |point: &Point| -> [Cached; 8] {
            let twice = point.double().cached();
            let mut multiples = [point.cached(); 8];
            let mut current = *point;
            for multiple in multiples.iter_mut().skip(1) {
                current = current.add_cached(&twice);
                *multiple = current.cached();
            }
            multiples
        };
        let (a_table, b_table) = (odd_multiples(self), odd_multiples(&Point::base()));
        let mut result = Point::IDENTITY;
        let top = (0..256).rev().find(|&i| a_digits[i] != 0 || b_digits[i] != 0);
        for i in (0..=top.unwrap_or(0)).rev() {
            result = result.double();
            for (digits, table) in [(&a_digits, &a_table), (&b_digits, &b_table)] {
                let digit = digits[i];
                if digit > 0 {
                    result = result.add_cached(&table[(digit / 2) as usize]);
                } else if digit < 0 {
                    result = result.sub_cached(&table[(-digit / 2) as usize]);
                }
            }
        }
        result
    }

    fn encode(&self) -> [u8; 32] {
        let z = self.z.invert();
        let x = self.x.mul(&z);
        let mut bytes = self.y.mul(&z).to_bytes();
        bytes[31] |= u8::from(x.is_odd()) << 7;
        bytes
    }

    /// RFC 8032's 5.1.3, strictly: y must be below p, and x = 0 must not
    /// come with the sign bit set.
    fn decode(bytes: &[u8; 32]) -> Option<Point> {
        let sign = bytes[31] >> 7;
        let mut y_bytes = *bytes;
        y_bytes[31] &= 0x7f;
        let y = Fe::from_bytes(&y_bytes);
        if y.to_bytes() != y_bytes {
            return None; // y >= p
        }
        let y2 = y.square();
        let u = y2.sub(&Fe::ONE);
        let v = D.mul(&y2).add(&Fe::ONE);
        // x = u v^3 (u v^7)^((p-5)/8), a square root of u/v if one is.
        let v3 = v.square().mul(&v);
        let v7 = v3.square().mul(&v);
        let mut x = u.mul(&v3).mul(&u.mul(&v7).pow_p58());
        let check = v.mul(&x.square());
        if !check.equals(&u) {
            if !check.equals(&u.negate()) {
                return None;
            }
            x = x.mul(&SQRT_M1);
        }
        if x.is_zero() && sign == 1 {
            return None;
        }
        if u8::from(x.is_odd()) != sign {
            x = x.negate();
        }
        Some(Point { x, y, z: Fe::ONE, t: x.mul(&y) })
    }
}

/// A public scalar in sliding windows (ref10's `slide`): 256 digits,
/// each 0 or odd in -15..=15, with sum(digit_i 2^i) the scalar - for a
/// scalar below 2^255 (a carry past the top digit would be lost).
fn slide(scalar: &[u8; 32]) -> [i8; 256] {
    let mut r = [0i32; 256];
    for (i, digit) in r.iter_mut().enumerate() {
        *digit = i32::from((scalar[i / 8] >> (i % 8)) & 1);
    }
    for i in 0..256 {
        if r[i] == 0 {
            continue;
        }
        for b in 1..=6 {
            if i + b >= 256 {
                break;
            }
            if r[i + b] == 0 {
                continue;
            }
            if r[i] + (r[i + b] << b) <= 15 {
                r[i] += r[i + b] << b;
                r[i + b] = 0;
            } else if r[i] - (r[i + b] << b) >= -15 {
                r[i] -= r[i + b] << b;
                for k in i + b..256 {
                    if r[k] == 0 {
                        r[k] = 1;
                        break;
                    }
                    r[k] = 0;
                }
            } else {
                break;
            }
        }
    }
    core::array::from_fn(|i| r[i] as i8)
}

/// The seed's hash: the clamped scalar `a` and the `prefix`, into the
/// caller's arrays - returned by value, they would leave copies (K179) -
/// and the hash wiped.
fn expand(seed: &[u8; 32], a: &mut [u8; 32], prefix: &mut [u8; 32]) {
    let mut hash = [0u8; 64];
    let mut hasher = Sha512::new();
    hasher.update(seed);
    hasher.finish_to(&mut hash);
    a.copy_from_slice(&hash[..32]);
    a[0] &= 248;
    a[31] &= 127;
    a[31] |= 64;
    prefix.copy_from_slice(&hash[32..]);
    crate::ct::wipe(&mut hash);
}

/// The public key of the secret `seed`.
pub fn public(seed: &[u8; 32]) -> [u8; 32] {
    let (mut a, mut prefix) = ([0u8; 32], [0u8; 32]);
    expand(seed, &mut a, &mut prefix);
    let public = Point::base_multiply(&a).encode();
    crate::ct::wipe(&mut a);
    crate::ct::wipe(&mut prefix);
    public
}

/// SHA-512 of the pieces, mod L.
fn hash_mod_l(pieces: &[&[u8]]) -> [u8; 32] {
    let mut hash = Sha512::new();
    for piece in pieces {
        hash.update(piece);
    }
    let mut digest = [0u8; 64];
    hash.finish_to(&mut digest);
    let reduced = scalar25519::reduce(&digest);
    crate::ct::wipe(&mut digest);
    reduced
}

/// `message`'s signature with the secret `seed`.
pub fn sign(seed: &[u8; 32], message: &[u8]) -> [u8; 64] {
    let (mut a, mut prefix) = ([0u8; 32], [0u8; 32]);
    expand(seed, &mut a, &mut prefix);
    let public = Point::base_multiply(&a).encode();
    let mut r = hash_mod_l(&[&prefix, message]);
    let big_r = Point::base_multiply(&r).encode();
    let k = hash_mod_l(&[&big_r, &public, message]);
    let mut a_reduced = scalar25519::reduce(&a);
    let s = scalar25519::multiply_add(&k, &a_reduced, &r);
    for secret in [&mut a, &mut prefix, &mut r, &mut a_reduced] {
        crate::ct::wipe(secret);
    }
    let mut signature = [0u8; 64];
    signature[..32].copy_from_slice(&big_r);
    signature[32..].copy_from_slice(&s);
    signature
}

/// Whether `signature` is `public`'s on `message`. Forged if not;
/// BadKey if `public` is no point.
pub fn verify(public: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> Result<(), Error> {
    let a = Point::decode(public).ok_or(Error::BadKey)?;
    let big_r: [u8; 32] = signature[..32].try_into().expect("32 bytes");
    let s: [u8; 32] = signature[32..].try_into().expect("32 bytes");
    if !scalar25519::is_canonical(&s) {
        return Err(Error::Forged);
    }
    let k = hash_mod_l(&[&big_r, public, message]);
    // S * B - k * A, which must be R, encoded as R was.
    let check = a.negate().double_multiply_public(&k, &s).encode();
    if crate::ct::equal(&check, &big_r) {
        Ok(())
    } else {
        Err(Error::Forged)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// scalar * point a bit at a time, branching: the plain way, to
    /// check the table and the two multiplications against.
    fn plain_multiply(point: &Point, scalar: &[u8; 32]) -> Point {
        let mut result = Point::IDENTITY;
        for bit in (0..256).rev() {
            result = result.double();
            if (scalar[bit / 8] >> (bit % 8)) & 1 == 1 {
                result = result.add_cached(&point.cached());
            }
        }
        result
    }

    fn scalar(seed: u64) -> [u8; 32] {
        let mut out = [0u8; 32];
        let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        for byte in out.iter_mut() {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            *byte = x as u8;
        }
        out
    }

    /// The generated table and constants (crypto-fast-1) are what the
    /// curve says: d, sqrt(-1), B decoded from its encoding, and every
    /// entry j * 256^i * B rebuilt from B.
    #[test]
    fn table_is_the_base_points_multiples() {
        let d = Fe::small(121_665).negate().mul(&Fe::small(121_666).invert());
        assert_eq!(D.to_bytes(), d.to_bytes());
        assert_eq!(D2.to_bytes(), d.add(&d).to_bytes());
        assert_eq!(SQRT_M1.square().to_bytes(), Fe::ONE.negate().to_bytes());
        let mut encoded = [0x66u8; 32];
        encoded[0] = 0x58;
        let decoded = Point::decode(&encoded).expect("B decodes");
        assert_eq!(decoded.encode(), Point::base().encode());
        assert_eq!(Point::base().encode(), encoded);
        let mut row = Point::base();
        for (i, entries) in BASE.iter().enumerate() {
            let mut multiple = row;
            for (j, entry) in entries.iter().enumerate() {
                let z = multiple.z.invert();
                let (x, y) = (multiple.x.mul(&z), multiple.y.mul(&z));
                assert_eq!(entry[0].to_bytes(), y.add(&x).to_bytes(), "{i} {j}");
                assert_eq!(entry[1].to_bytes(), y.sub(&x).to_bytes(), "{i} {j}");
                assert_eq!(entry[2].to_bytes(), D2.mul(&x).mul(&y).to_bytes(), "{i} {j}");
                multiple = multiple.add_cached(&row.cached());
            }
            for _ in 0..8 {
                row = row.double();
            }
        }
    }

    /// The fixed-base and the double-scalar multiplications against the
    /// plain one, edge scalars included (0, 1, digits of 8 and -8).
    #[test]
    fn multiplications_match_the_plain_way() {
        let mut edges = vec![[0u8; 32], [0x88u8; 32], [0x77u8; 32], [0xf8u8; 32]];
        let mut one = [0u8; 32];
        one[0] = 1;
        edges.push(one);
        for s in edges.iter_mut() {
            s[31] &= 127;
        }
        let other = plain_multiply(&Point::base(), &scalar(99));
        for (i, mut s) in (0..64).map(scalar).chain(edges).enumerate() {
            s[31] &= 127;
            let expected = plain_multiply(&Point::base(), &s);
            assert_eq!(Point::base_multiply(&s).encode(), expected.encode(), "fixed base {i}");
            let mut t = scalar(1000 + i as u64);
            t[31] &= 0x1f;
            s[31] &= 0x1f;
            let expected = plain_multiply(&Point::base(), &s);
            let both = plain_multiply(&other, &t).add_cached(&expected.cached());
            assert_eq!(other.double_multiply_public(&t, &s).encode(), both.encode(), "double {i}");
            let negated = plain_multiply(&other.negate(), &t).add_cached(&expected.cached());
            assert_eq!(other.negate().double_multiply_public(&t, &s).encode(), negated.encode(), "negated {i}");
        }
    }

    /// The sliding windows add up to the scalar.
    #[test]
    fn slide_sums_to_the_scalar() {
        for i in 0..200 {
            let mut s = scalar(i);
            s[31] &= 127;
            let digits = slide(&s);
            let mut sum = [0i64; 33];
            for (bit, &digit) in digits.iter().enumerate() {
                assert!(digit == 0 || (digit % 2 != 0 && (-15..=15).contains(&digit)));
                sum[bit / 8] += i64::from(digit) << (bit % 8);
            }
            let mut carry = 0i64;
            for (k, byte) in sum.iter().enumerate().take(32) {
                let v = byte + carry;
                assert_eq!(v.rem_euclid(256) as u8, s[k], "{i} byte {k}");
                carry = v.div_euclid(256);
            }
            assert_eq!(carry + sum[32], 0);
        }
    }
}
