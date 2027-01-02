//! Numbers modulo L = 2^252 + 27742317777372353535851937790883648493,
//! the order of Ed25519's base point: what a signature's S is, and what
//! hashes are reduced to.
//!
//! Barrett's reduction (crypto-fast-1; the Handbook of Applied
//! Cryptography's algorithm 14.42, in 64-bit words): with
//! mu = floor(2^512 / L), the quotient's estimate from the number's top
//! words times mu is at most 2 short, so the number less that many L is
//! below 3L, and two subtractions of L - each kept or not by a mask, not
//! a branch - finish it. The same steps for every number. (It was a bit
//! at a time, 512 steps for a hash, 1.7 us; that way stays in the tests,
//! to check this one against.)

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

/// floor(2^512 / L), 260 bits.
const MU: [u64; 5] = [0xed9ce5a30a2c131b, 0x2106215d086329a7, 0xffffffffffffffeb, 0xffffffffffffffff, 0xf];

/// x - L if that does not borrow, else x, by a mask: five words.
fn subtract_l_if_above(x: &mut [u64; 5]) {
    let mut less = [0u64; 5];
    let mut borrow = 0u64;
    for i in 0..5 {
        let l = if i < 4 { L[i] } else { 0 };
        let (d, b1) = x[i].overflowing_sub(l);
        let (d, b2) = d.overflowing_sub(borrow);
        less[i] = d;
        borrow = u64::from(b1 | b2);
    }
    let keep = mask64(borrow); // all ones: x was below L, keep it
    for i in 0..5 {
        x[i] = (x[i] & keep) | (less[i] & !keep);
    }
}

/// A 512-bit number (eight words, little-endian) mod L (see the top).
fn reduce_words(x: &[u64; 8]) -> [u64; 4] {
    // q1 = x / 2^192 (five words), q3 = q1 * mu / 2^320.
    let q1 = &x[3..8];
    let mut product = [0u64; 10];
    for i in 0..5 {
        let mut carry = 0u128;
        for j in 0..5 {
            let t = u128::from(q1[i]) * u128::from(MU[j]) + u128::from(product[i + j]) + carry;
            product[i + j] = t as u64;
            carry = t >> 64;
        }
        product[i + 5] = carry as u64;
    }
    let q3 = &product[5..10];
    // r = x - q3 * L, mod 2^320: the low five words of each.
    let mut q3l = [0u64; 5];
    for i in 0..5 {
        let mut carry = 0u128;
        for j in 0..4 {
            if i + j >= 5 {
                break;
            }
            let t = u128::from(q3[i]) * u128::from(L[j]) + u128::from(q3l[i + j]) + carry;
            q3l[i + j] = t as u64;
            carry = t >> 64;
        }
        if i + 4 < 5 {
            q3l[i + 4] = carry as u64;
        }
    }
    let mut r = [0u64; 5];
    let mut borrow = 0u64;
    for i in 0..5 {
        let (d, b1) = x[i].overflowing_sub(q3l[i]);
        let (d, b2) = d.overflowing_sub(borrow);
        r[i] = d;
        borrow = u64::from(b1 | b2);
    }
    // r < 3L now.
    subtract_l_if_above(&mut r);
    subtract_l_if_above(&mut r);
    let out = [r[0], r[1], r[2], r[3]];
    crate::ct::wipe_words(&mut r);
    crate::ct::wipe_words(&mut product);
    crate::ct::wipe_words(&mut q3l);
    out
}

fn to_bytes(words: [u64; 4]) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (bytes, limb) in out.chunks_exact_mut(8).zip(words) {
        bytes.copy_from_slice(&limb.to_le_bytes());
    }
    out
}

/// `bytes` (little-endian, at most 64) mod L.
pub(crate) fn reduce(bytes: &[u8]) -> [u8; 32] {
    assert!(bytes.len() <= 64);
    let mut padded = [0u8; 64];
    padded[..bytes.len()].copy_from_slice(bytes);
    let mut words: [u64; 8] = core::array::from_fn(|i| u64::from_le_bytes(padded[8 * i..8 * i + 8].try_into().expect("eight bytes")));
    let out = to_bytes(reduce_words(&words));
    crate::ct::wipe(&mut padded);
    crate::ct::wipe_words(&mut words);
    out
}

/// `bytes` mod L a bit at a time: the old way, for the tests.
#[cfg(test)]
fn reduce_bitwise(bytes: &[u8]) -> [u8; 32] {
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
        let keep = mask64(borrow);
        for i in 0..4 {
            r[i] = (r[i] & keep) | (less[i] & !keep);
        }
    }
    to_bytes(r)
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
    // + c: below 2^512 still ((2^256 - 1)^2 + 2^256 - 1).
    let mut carry = 0u128;
    for (i, limb) in product.iter_mut().enumerate() {
        let t = u128::from(*limb) + u128::from(if i < 4 { c[i] } else { 0 }) + carry;
        *limb = t as u64;
        carry = t >> 64;
    }
    debug_assert!(product[8] == 0);
    let words: [u64; 8] = core::array::from_fn(|i| product[i]);
    let out = to_bytes(reduce_words(&words));
    crate::ct::wipe_words(&mut product);
    out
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

    /// Barrett's reduction against the bit-at-a-time one (crypto-fast-1):
    /// random numbers of 32 and 64 bytes, and the edges - 0, multiples
    /// of L and their neighbours, 2^512 - 1, numbers just under 2^k.
    #[test]
    fn barrett_matches_the_bitwise_way() {
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let mut cases: Vec<Vec<u8>> = Vec::new();
        for _ in 0..3000 {
            let bytes: Vec<u8> = (0..64).map(|_| next() as u8).collect();
            cases.push(bytes[..32].to_vec());
            cases.push(bytes);
        }
        cases.push(vec![0; 64]);
        cases.push(vec![0xff; 64]);
        for top in 0..64 {
            let mut v = vec![0xffu8; top + 1];
            v[top] = 0x7f;
            cases.push(v);
        }
        // k * L - 1, k * L and k * L + 1 for k up to 2^64 in steps.
        for k in [1u128, 2, 3, 15, 16, 255, 1 << 32, (1 << 64) - 1, 1 << 100, (1 << 127) + 12345] {
            let mut product = [0u64; 8];
            let k_words = [k as u64, (k >> 64) as u64];
            for i in 0..2 {
                let mut carry = 0u128;
                for j in 0..4 {
                    let t = u128::from(k_words[i]) * u128::from(L[j]) + u128::from(product[i + j]) + carry;
                    product[i + j] = t as u64;
                    carry = t >> 64;
                }
                product[i + 4] = carry as u64;
            }
            let bytes: Vec<u8> = product.iter().flat_map(|w| w.to_le_bytes()).collect();
            cases.push(bytes.clone());
            let mut plus = bytes.clone();
            plus[0] = plus[0].wrapping_add(1);
            cases.push(plus);
            let mut minus = bytes;
            let mut i = 0;
            loop {
                let (v, borrow) = minus[i].overflowing_sub(1);
                minus[i] = v;
                if !borrow {
                    break;
                }
                i += 1;
            }
            cases.push(minus);
        }
        for (i, case) in cases.iter().enumerate() {
            assert_eq!(reduce(case), reduce_bitwise(case), "case {i}");
        }
        // multiply_add against the old way: the product's 72 bytes, a bit
        // at a time.
        for _ in 0..1000 {
            let w = |next: &mut dyn FnMut() -> u64| -> [u8; 32] { core::array::from_fn(|_| next() as u8) };
            let (a, b, c) = (w(&mut next), w(&mut next), w(&mut next));
            let limbs = |x: &[u8; 32]| -> [u64; 4] { core::array::from_fn(|i| u64::from_le_bytes(x[8 * i..8 * i + 8].try_into().unwrap())) };
            let (la, lb, lc) = (limbs(&a), limbs(&b), limbs(&c));
            let mut product = [0u64; 9];
            for i in 0..4 {
                let mut carry = 0u128;
                for j in 0..4 {
                    let t = u128::from(la[i]) * u128::from(lb[j]) + u128::from(product[i + j]) + carry;
                    product[i + j] = t as u64;
                    carry = t >> 64;
                }
                product[i + 4] = carry as u64;
            }
            let mut carry = 0u128;
            for (i, limb) in product.iter_mut().enumerate() {
                let t = u128::from(*limb) + u128::from(if i < 4 { lc[i] } else { 0 }) + carry;
                *limb = t as u64;
                carry = t >> 64;
            }
            let bytes: Vec<u8> = product.iter().flat_map(|w| w.to_le_bytes()).collect();
            assert_eq!(multiply_add(&a, &b, &c), reduce_bitwise(&bytes));
        }
    }
}
