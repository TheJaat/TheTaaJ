//! Montgomery arithmetic on fixed-size integers of L 64-bit limbs
//! (lowest first), for the NIST curves' fields and orders (P-256: 4
//! limbs, P-384: 6), and the complete point addition they share.
//!
//! Constant time throughout: every result is chosen by a mask, never a
//! branch; loops run a fixed number of times. (P-256's secret-handling
//! functions are counted by `make crypto-ct-test`.)

/// A modulus: its limbs, -m^-1 mod 2^64, and R^2 mod m (R = 2^(64 L)).
pub(crate) struct Modulus<const L: usize> {
    pub(crate) m: [u64; L],
    pub(crate) inv: u64,
    pub(crate) r2: [u64; L],
}

/// All ones if `bit` is 1, zero if 0.
pub(crate) fn mask(bit: u64) -> u64 {
    0u64.wrapping_sub(bit & 1)
}

pub(crate) fn select<const L: usize>(mask: u64, a: &[u64; L], b: &[u64; L]) -> [u64; L] {
    core::array::from_fn(|i| (a[i] & mask) | (b[i] & !mask))
}

/// a - b, and the borrow out (0 or 1).
pub(crate) fn sub_borrow<const L: usize>(a: &[u64; L], b: &[u64; L]) -> ([u64; L], u64) {
    let mut out = [0u64; L];
    let mut borrow = 0u64;
    for i in 0..L {
        let (d, b1) = a[i].overflowing_sub(b[i]);
        let (d, b2) = d.overflowing_sub(borrow);
        out[i] = d;
        borrow = (b1 | b2) as u64;
    }
    (out, borrow)
}

/// a + b, and the carry out.
pub(crate) fn add_carry<const L: usize>(a: &[u64; L], b: &[u64; L]) -> ([u64; L], u64) {
    let mut out = [0u64; L];
    let mut carry = 0u64;
    for i in 0..L {
        let (s, c1) = a[i].overflowing_add(b[i]);
        let (s, c2) = s.overflowing_add(carry);
        out[i] = s;
        carry = (c1 | c2) as u64;
    }
    (out, carry)
}

/// `value + high * R` minus m if that is at least m; for values below 2m.
pub(crate) fn reduce_once<const L: usize>(value: &[u64; L], high: u64, m: &Modulus<L>) -> [u64; L] {
    let (less, borrow) = sub_borrow(value, &m.m);
    // At least m when there was a high bit, or no borrow.
    select(mask(high | (borrow ^ 1)), &less, value)
}

pub(crate) fn add_mod<const L: usize>(a: &[u64; L], b: &[u64; L], m: &Modulus<L>) -> [u64; L] {
    let (sum, carry) = add_carry(a, b);
    reduce_once(&sum, carry, m)
}

pub(crate) fn sub_mod<const L: usize>(a: &[u64; L], b: &[u64; L], m: &Modulus<L>) -> [u64; L] {
    let (difference, borrow) = sub_borrow(a, b);
    let modulus = select(mask(borrow), &m.m, &[0; L]);
    add_carry(&difference, &modulus).0
}

/// a * b / R mod m (CIOS Montgomery multiplication). The running total
/// is `t` and two more limbs, `t_l` and `t_top`.
pub(crate) fn mont_mul<const L: usize>(a: &[u64; L], b: &[u64; L], m: &Modulus<L>) -> [u64; L] {
    let mut t = [0u64; L];
    let mut t_l = 0u64;
    for &ai in a.iter() {
        let mut carry = 0u64;
        for j in 0..L {
            let v = t[j] as u128 + ai as u128 * b[j] as u128 + carry as u128;
            t[j] = v as u64;
            carry = (v >> 64) as u64;
        }
        let v = t_l as u128 + carry as u128;
        t_l = v as u64;
        let t_top = (v >> 64) as u64;
        let k = t[0].wrapping_mul(m.inv);
        let v = t[0] as u128 + k as u128 * m.m[0] as u128;
        let mut carry = (v >> 64) as u64;
        for j in 1..L {
            let v = t[j] as u128 + k as u128 * m.m[j] as u128 + carry as u128;
            t[j - 1] = v as u64;
            carry = (v >> 64) as u64;
        }
        let v = t_l as u128 + carry as u128;
        t[L - 1] = v as u64;
        t_l = t_top + (v >> 64) as u64;
    }
    reduce_once(&t, t_l, m)
}

/// base^exponent in Montgomery form (`one` is R mod m), for a public
/// exponent: every multiplication done, kept or not by mask.
pub(crate) fn mont_pow<const L: usize>(base: &[u64; L], exponent: &[u64; L], one: &[u64; L], m: &Modulus<L>) -> [u64; L] {
    let mut result = *one;
    for i in (0..64 * L).rev() {
        result = mont_mul(&result, &result, m);
        let product = mont_mul(&result, base, m);
        result = select(mask(exponent[i / 64] >> (i % 64)), &product, &result);
    }
    result
}

/// Limbs from 8 L big-endian bytes.
pub(crate) fn from_be<const L: usize>(bytes: &[u8]) -> [u64; L] {
    let top = 8 * L;
    core::array::from_fn(|i| bytes.get(top - 8 - 8 * i..top - 8 * i).and_then(|b| b.try_into().ok()).map_or(0, u64::from_be_bytes))
}

/// The limbs as 8 L big-endian bytes into `out`.
pub(crate) fn to_be<const L: usize>(limbs: &[u64; L], out: &mut [u8]) {
    let top = 8 * L;
    for i in 0..L {
        out[top - 8 - 8 * i..top - 8 * i].copy_from_slice(&limbs[i].to_be_bytes());
    }
}

/// Whether a < m (public values only: it returns a bool).
pub(crate) fn below<const L: usize>(a: &[u64; L], m: &Modulus<L>) -> bool {
    sub_borrow(a, &m.m).1 == 1
}

/// Big-endian bytes of any length reduced mod m (m above 2^(64 L - 1)):
/// each 8 L-byte piece from the top folded in as value * R + piece.
pub(crate) fn reduce_bytes<const L: usize>(bytes: &[u8], m: &Modulus<L>) -> [u64; L] {
    let size = 8 * L;
    let first = bytes.len() % size;
    let mut value = [0u64; L];
    let mut pieces = bytes[first..].chunks(size);
    let mut head = [0u8; 64];
    let head = &mut head[..size];
    if first != 0 {
        head[size - first..].copy_from_slice(&bytes[..first]);
        value = reduce_once(&from_be(head), 0, m);
    } else if let Some(piece) = pieces.next() {
        value = reduce_once(&from_be(piece), 0, m);
    }
    for piece in pieces {
        // value * R mod m is mont_mul(value, R^2).
        let shifted = mont_mul(&value, &m.r2, m);
        value = add_mod(&shifted, &reduce_once(&from_be(piece), 0, m), m);
    }
    value
}

/// What the complete addition needs of a field element.
pub(crate) trait Field: Copy {
    fn add(self, other: Self) -> Self;
    fn sub(self, other: Self) -> Self;
    fn mul(self, other: Self) -> Self;
}

/// Complete addition of projective points (Renes, Costello, Batina 2016,
/// algorithm 4, for a = -3, as every NIST prime curve has): one formula
/// for every pair, the identity and doubling included.
#[inline(always)]
pub(crate) fn complete_add<F: Field>(p: (F, F, F), q: (F, F, F), b: F) -> (F, F, F) {
    let ((x1, y1, z1), (x2, y2, z2)) = (p, q);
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
    let mut z3 = b.mul(t2);
    x3 = y3.sub(z3);
    z3 = x3.add(x3);
    x3 = x3.add(z3);
    z3 = t1.sub(x3);
    x3 = t1.add(x3);
    y3 = b.mul(y3);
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
    (x3, y3, z3)
}
