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
