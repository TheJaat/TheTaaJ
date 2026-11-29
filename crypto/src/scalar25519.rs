//! Numbers modulo L = 2^252 + 27742317777372353535851937790883648493,
//! the order of Ed25519's base point: what a signature's S is, and what
//! hashes are reduced to.
//!
//! Done the plain way: a number is reduced a bit at a time, from the
//! top - double, add the bit, take L away if that is not below L (with
//! a mask, not a branch). 512 steps for a hash; slow beside Barrett or
//! Montgomery reduction, but there is little to get wrong.

use crate::ct::mask64;

const L: [u64; 4] = [0x5812631a5cf5d3ed, 0x14def9dea2f79cd6, 0, 0x1000000000000000];

/// a - b with the borrow out (1 if b > a).
fn subtract(a: &[u64; 4], b: &[u64; 4]) -> ([u64; 4], u64) {
    let mut out = [0u64; 4];
    let mut borrow = 0u64;
    for i in 0..4 {
        let (d, b1) = a[i].overflowing_sub(b[i]);
        let (d, b2) = d.overflowing_sub(borrow);
        out[i] = d;
        borrow = u64::from(b1 | b2);
    }
    (out, borrow)
}

/// `bytes` (little-endian, any length) mod L.
pub(crate) fn reduce(bytes: &[u8]) -> [u8; 32] {
    let mut r = [0u64; 4];
    for bit in (0..bytes.len() * 8).rev() {
        // r = 2r + bit: r < L < 2^253, so it fits.
        let incoming = u64::from((bytes[bit / 8] >> (bit % 8)) & 1);
        let mut carry = incoming;
        for limb in r.iter_mut() {
            let top = *limb >> 63;
            *limb = (*limb << 1) | carry;
            carry = top;
        }
        let (less, borrow) = subtract(&r, &L);
        let keep = mask64(borrow); // all ones: r was below L, keep it
        for i in 0..4 {
            r[i] = (r[i] & keep) | (less[i] & !keep);
        }
    }
    let mut out = [0u8; 32];
    for (bytes, limb) in out.chunks_exact_mut(8).zip(r) {
        bytes.copy_from_slice(&limb.to_le_bytes());
    }
    out
}

/// (a * b + c) mod L, all three 32 bytes little-endian.
pub(crate) fn multiply_add(a: &[u8; 32], b: &[u8; 32], c: &[u8; 32]) -> [u8; 32] {
    let limbs = |x: &[u8; 32]| -> [u64; 4] { core::array::from_fn(|i| u64::from_le_bytes(x[8 * i..8 * i + 8].try_into().expect("eight bytes"))) };
    let (a, b, c) = (limbs(a), limbs(b), limbs(c));
    // The 512-bit product, then + c.
    let mut product = [0u64; 9];
    for i in 0..4 {
        let mut carry = 0u128;
        for j in 0..4 {
            let t = u128::from(a[i]) * u128::from(b[j]) + u128::from(product[i + j]) + carry;
            product[i + j] = t as u64;
            carry = t >> 64;
        }
        product[i + 4] = carry as u64;
    }
    let mut carry = 0u128;
    for (i, limb) in product.iter_mut().enumerate() {
        let t = u128::from(*limb) + u128::from(if i < 4 { c[i] } else { 0 }) + carry;
        *limb = t as u64;
        carry = t >> 64;
    }
    let mut bytes = [0u8; 72];
    for (chunk, limb) in bytes.chunks_exact_mut(8).zip(product) {
        chunk.copy_from_slice(&limb.to_le_bytes());
    }
    reduce(&bytes)
}

/// Whether `s` is below L: a signature's S must be (else it is
/// malleable: S + L would verify too).
pub(crate) fn is_canonical(s: &[u8; 32]) -> bool {
    let limbs: [u64; 4] = core::array::from_fn(|i| u64::from_le_bytes(s[8 * i..8 * i + 8].try_into().expect("eight bytes")));
    subtract(&limbs, &L).1 == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reduces_mod_l() {
        let mut l = [0u8; 32];
        for (chunk, limb) in l.chunks_exact_mut(8).zip(L) {
            chunk.copy_from_slice(&limb.to_le_bytes());
        }
        assert_eq!(reduce(&l), [0; 32]);
        assert!(!is_canonical(&l));
        let mut l_minus_1 = l;
        l_minus_1[0] -= 1;
        assert!(is_canonical(&l_minus_1));
        assert_eq!(reduce(&l_minus_1), l_minus_1);
        // (L - 1) * (L - 1) + 0 = 1 (mod L): (-1)(-1).
        let mut one = [0u8; 32];
        one[0] = 1;
        assert_eq!(multiply_add(&l_minus_1, &l_minus_1, &[0; 32]), one);
        // 2^512 - 1, reduced: what a hash of all ones would be.
        assert!(is_canonical(&reduce(&[0xff; 64])));
    }
}
