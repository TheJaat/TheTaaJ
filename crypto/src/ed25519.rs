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
//! no special cases to branch on. Scalar multiplication goes through
//! every bit the same way, choosing with masks.
//!
//! Verifying is strict, as Wycheproof expects: S must be below L, and
//! the public key and R must be the canonical encodings of points
//! (R is checked by encoding S * B - k * A and comparing the bytes).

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

/// d = -121665 / 121666.
fn d() -> Fe {
    Fe::small(121_665).negate().mul(&Fe::small(121_666).invert())
}

/// sqrt(-1) = 2^((p - 1) / 4).
fn sqrt_minus_one() -> Fe {
    // (p - 1) / 4 = 2 * (p - 5) / 8 + 1.
    let two = Fe::small(2);
    two.pow_p58().square().mul(&two)
}

impl Point {
    const IDENTITY: Point = Point { x: Fe::ZERO, y: Fe::ONE, z: Fe::ONE, t: Fe::ZERO };

    /// The base point: y = 4/5, x even.
    fn base() -> Point {
        let mut encoded = [0x66u8; 32];
        encoded[0] = 0x58;
        Point::decode(&encoded).expect("the base point decodes")
    }

    fn add(&self, other: &Point, two_d: &Fe) -> Point {
        let a = self.y.sub(&self.x).mul(&other.y.sub(&other.x));
        let b = self.y.add(&self.x).mul(&other.y.add(&other.x));
        let c = self.t.mul(two_d).mul(&other.t);
        let d = self.z.add(&self.z).mul(&other.z);
        let e = b.sub(&a);
        let f = d.sub(&c);
        let g = d.add(&c);
        let h = b.add(&a);
        Point { x: e.mul(&f), y: g.mul(&h), t: e.mul(&h), z: f.mul(&g) }
    }

    fn negate(&self) -> Point {
        Point { x: self.x.negate(), y: self.y, z: self.z, t: self.t.negate() }
    }

    /// scalar * self, every bit the same work.
    fn multiply(&self, scalar: &[u8; 32]) -> Point {
        let two_d = d().add(&d());
        let mut result = Point::IDENTITY;
        for bit in (0..256).rev() {
            result = result.add(&result, &two_d);
            let mut sum = result.add(self, &two_d);
            let take = u64::from((scalar[bit / 8] >> (bit % 8)) & 1);
            // result = take ? sum : result, by swapping with a mask.
            Fe::swap(take, &mut result.x, &mut sum.x);
            Fe::swap(take, &mut result.y, &mut sum.y);
            Fe::swap(take, &mut result.z, &mut sum.z);
            Fe::swap(take, &mut result.t, &mut sum.t);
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
        let v = d().mul(&y2).add(&Fe::ONE);
        // x = u v^3 (u v^7)^((p-5)/8), a square root of u/v if one is.
        let v3 = v.square().mul(&v);
        let v7 = v3.square().mul(&v);
        let mut x = u.mul(&v3).mul(&u.mul(&v7).pow_p58());
        let check = v.mul(&x.square());
        if !check.equals(&u) {
            if !check.equals(&u.negate()) {
                return None;
            }
            x = x.mul(&sqrt_minus_one());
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
    let public = Point::base().multiply(&a).encode();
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
    let base = Point::base();
    let public = base.multiply(&a).encode();
    let mut r = hash_mod_l(&[&prefix, message]);
    let big_r = base.multiply(&r).encode();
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
    let two_d = d().add(&d());
    let check = Point::base().multiply(&s).add(&a.negate().multiply(&k), &two_d).encode();
    if crate::ct::equal(&check, &big_r) {
        Ok(())
    } else {
        Err(Error::Forged)
    }
}
