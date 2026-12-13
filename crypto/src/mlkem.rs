//! ML-KEM-768 (FIPS 203, mlkem-1): a key encapsulation mechanism built on
//! module lattices, for post-quantum key exchange - TLS's X25519MLKEM768
//! puts it beside X25519.
//!
//! - `keypair(seed)`: a decapsulation key (secret) and an encapsulation
//!   key (public, 1184 bytes), from 64 random bytes (d || z).
//! - `encapsulate(ek, m)`: from 32 random bytes m, a shared secret and a
//!   ciphertext (1088 bytes) for the holder of the decapsulation key.
//!   None if `ek` fails FIPS 203's input check (a coefficient >= q).
//! - `decapsulate(dk, c)`: the shared secret. A ciphertext that is not
//!   what `encapsulate` would have made gives a different secret, made
//!   from z and the ciphertext ("implicit rejection"), never an error:
//!   the Fujisaki-Okamoto transform's re-encryption and comparison.
//!
//! Constant time in everything secret:
//! - arithmetic mod q = 3329 by multiplication and masks: Barrett
//!   reduction, a masked subtraction. No `%` or `/` on a secret:
//!   "KyberSlash" (2023) was a division by q that compilers made a `div`
//!   instruction, whose time depends on its operands.
//! - Compress is a multiplication and a shift, for the same reason;
//! - the comparison of the ciphertext with the re-encryption is a fold
//!   of every byte, and the choice of the key is a mask;
//! - sampling the matrix A (rejection, so branchy) reads only ρ, which
//!   is public; the secret vectors come from the centred binomial
//!   distribution, which is arithmetic on bits.
//!
//! Secrets are wiped: the decapsulation key on drop, and every
//! intermediate (s, e, y, e1, e2, the message, G's output, the
//! re-encryption) before returning.

use crate::ct;
use crate::sha3::{self, Sponge};

/// The module rank: 3 for ML-KEM-768.
const K: usize = 3;
const N: usize = 256;
const Q: u32 = 3329;
/// The compression of u and v (du, dv).
const DU: u32 = 10;
const DV: u32 = 4;

/// The encapsulation key's size: 1184 bytes.
pub const EK: usize = 384 * K + 32;
/// The decapsulation key's size: 2400 bytes.
pub const DK: usize = 768 * K + 96;
/// The ciphertext's size: 1088 bytes.
pub const CT: usize = 32 * (DU as usize * K + DV as usize);
/// The shared secret's size.
pub const SS: usize = 32;

type Poly = [u16; N];
type Vector = [Poly; K];

const ZERO: Poly = [0; N];

/// x mod q, for x < 2q: q taken away and put back by a mask.
#[inline(always)]
fn reduce_once(x: u32) -> u16 {
    let d = x.wrapping_sub(Q);
    let mask = 0u32.wrapping_sub(d >> 31);
    d.wrapping_add(Q & mask) as u16
}

/// x mod q, for any 32-bit x: Barrett's estimate of x / q, off by at
/// most one, then `reduce_once`.
#[inline(always)]
fn reduce(x: u32) -> u16 {
    // floor(2^32 / q)
    let quotient = ((u64::from(x) * 1_290_167) >> 32) as u32;
    reduce_once(x - quotient * Q)
}

#[inline(always)]
fn mul(a: u16, b: u16) -> u16 {
    reduce(u32::from(a) * u32::from(b))
}

#[inline(always)]
fn add(a: u16, b: u16) -> u16 {
    reduce_once(u32::from(a) + u32::from(b))
}

#[inline(always)]
fn sub(a: u16, b: u16) -> u16 {
    reduce_once(u32::from(a) + Q - u32::from(b))
}

const fn power(base: u32, mut exponent: u32) -> u32 {
    let mut result = 1;
    let mut base = base % Q;
    while exponent > 0 {
        if exponent & 1 == 1 {
            result = result * base % Q;
        }
        base = base * base % Q;
        exponent >>= 1;
    }
    result
}

const fn bit_reverse7(i: u32) -> u32 {
    let mut out = 0;
    let mut bit = 0;
    while bit < 7 {
        out |= ((i >> bit) & 1) << (6 - bit);
        bit += 1;
    }
    out
}

/// ζ^BitRev7(i), ζ = 17, the NTT's twiddles (FIPS 203, appendix A).
const ZETAS: [u16; 128] = {
    let mut table = [0u16; 128];
    let mut i = 0;
    while i < 128 {
        table[i] = power(17, bit_reverse7(i as u32)) as u16;
        i += 1;
    }
    table
};

/// ζ^(2 BitRev7(i) + 1), for multiplying in the NTT domain.
const GAMMAS: [u16; 128] = {
    let mut table = [0u16; 128];
    let mut i = 0;
    while i < 128 {
        table[i] = power(17, 2 * bit_reverse7(i as u32) + 1) as u16;
        i += 1;
    }
    table
};

/// The number-theoretic transform, in place (FIPS 203, algorithm 9).
#[inline(never)]
fn ntt(f: &mut Poly) {
    let mut i = 1;
    let mut len = 128;
    while len >= 2 {
        for start in (0..N).step_by(2 * len) {
            let zeta = ZETAS[i];
            i += 1;
            for j in start..start + len {
                let t = mul(zeta, f[j + len]);
                f[j + len] = sub(f[j], t);
                f[j] = add(f[j], t);
            }
        }
        len /= 2;
    }
}

/// Its inverse (algorithm 10), times 128^-1 = 3303.
#[inline(never)]
fn inverse_ntt(f: &mut Poly) {
    let mut i = 127;
    let mut len = 2;
    while len <= 128 {
        for start in (0..N).step_by(2 * len) {
            let zeta = ZETAS[i];
            i -= 1;
            for j in start..start + len {
                let t = f[j];
                f[j] = add(t, f[j + len]);
                f[j + len] = mul(zeta, sub(f[j + len], t));
            }
        }
        len *= 2;
    }
    for c in f.iter_mut() {
        *c = mul(*c, 3303);
    }
}

/// h += f g in the NTT domain (algorithms 11 and 12).
#[inline(never)]
fn multiply_add(h: &mut Poly, f: &Poly, g: &Poly) {
    for i in 0..128 {
        let (a0, a1, b0, b1) = (f[2 * i], f[2 * i + 1], g[2 * i], g[2 * i + 1]);
        let c0 = add(mul(a0, b0), mul(mul(a1, b1), GAMMAS[i]));
        let c1 = add(mul(a0, b1), mul(a1, b0));
        h[2 * i] = add(h[2 * i], c0);
        h[2 * i + 1] = add(h[2 * i + 1], c1);
    }
}

fn add_into(h: &mut Poly, f: &Poly) {
    for (a, b) in h.iter_mut().zip(f) {
        *a = add(*a, *b);
    }
}

/// A coefficient of A in the NTT domain, from SHAKE128(ρ || j || i) by
/// rejection (algorithm 7). Public: ρ is in the encapsulation key.
fn sample_ntt(rho: &[u8], j: u8, i: u8) -> Poly {
    let mut xof = Sponge::shake128();
    xof.update(rho);
    xof.update(&[j, i]);
    let mut a = ZERO;
    let mut count = 0;
    while count < N {
        let mut c = [0u8; 3];
        xof.squeeze(&mut c);
        let d1 = u16::from(c[0]) | (u16::from(c[1] & 0x0F) << 8);
        let d2 = u16::from(c[1] >> 4) | (u16::from(c[2]) << 4);
        if u32::from(d1) < Q {
            a[count] = d1;
            count += 1;
        }
        if u32::from(d2) < Q && count < N {
            a[count] = d2;
            count += 1;
        }
    }
    a
}

/// A, or its transpose: entry [i][j] is SampleNTT(ρ || j || i).
fn matrix(rho: &[u8], transpose: bool) -> [Vector; K] {
    let mut a = [[ZERO; K]; K];
    for (i, row) in a.iter_mut().enumerate() {
        for (j, entry) in row.iter_mut().enumerate() {
            let (i, j) = if transpose { (j, i) } else { (i, j) };
            *entry = sample_ntt(rho, j as u8, i as u8);
        }
    }
    a
}

/// A polynomial from the centred binomial distribution, η = 2, from
/// PRF(s, b) = SHAKE256(s || b), 128 bytes (algorithms 8 and 4.3's PRF).
/// Each coefficient is two bits' sum less two others': arithmetic, no
/// branch.
#[inline(never)]
fn cbd(seed: &[u8], b: u8) -> Poly {
    let mut bytes = [0u8; 128];
    sha3::shake256(&[seed, &[b]], &mut bytes);
    let mut f = ZERO;
    for (i, c) in f.iter_mut().enumerate() {
        // Four bits a coefficient: two a byte.
        let half = u32::from(bytes[i / 2] >> (4 * (i % 2)));
        let x = (half & 1) + ((half >> 1) & 1);
        let y = ((half >> 2) & 1) + ((half >> 3) & 1);
        *c = reduce_once(x + Q - y);
    }
    ct::wipe(&mut bytes);
    f
}

/// ByteEncode_d (algorithm 5): d bits a coefficient, little-endian.
fn encode(f: &Poly, d: u32, out: &mut [u8]) {
    let (mut buffer, mut bits, mut at) = (0u32, 0, 0);
    for &c in f {
        buffer |= u32::from(c) << bits;
        bits += d;
        while bits >= 8 {
            out[at] = buffer as u8;
            at += 1;
            buffer >>= 8;
            bits -= 8;
        }
    }
}

/// ByteDecode_d (algorithm 6); for d = 12, each value mod q (by
/// `reduce_once`: a 12-bit value is below 2q).
fn decode(bytes: &[u8], d: u32) -> Poly {
    let mut f = ZERO;
    let (mut buffer, mut bits, mut at) = (0u32, 0, 0);
    let mask = (1u32 << d) - 1;
    for c in f.iter_mut() {
        while bits < d {
            buffer |= u32::from(bytes[at]) << bits;
            at += 1;
            bits += 8;
        }
        let value = buffer & mask;
        buffer >>= d;
        bits -= d;
        *c = if d == 12 { reduce_once(value) } else { value as u16 };
    }
    f
}

/// Compress_d(x) = round(2^d x / q) mod 2^d: floor((2^d x + 1664) / q)
/// as a multiplication by ceil(2^35 / q) and a shift - exact for every
/// x < q and d <= 11 (the test checks every one).
#[inline(always)]
fn compress(x: u16, d: u32) -> u16 {
    let numerator = (u64::from(x) << d) + 1664;
    (((numerator * 10_321_340) >> 35) as u16) & ((1u16 << d) - 1)
}

/// Decompress_d(y) = round(q y / 2^d).
#[inline(always)]
fn decompress(y: u16, d: u32) -> u16 {
    ((u32::from(y) * Q + (1 << (d - 1))) >> d) as u16
}

#[inline(never)]
fn compress_poly(f: &mut Poly, d: u32) {
    for c in f.iter_mut() {
        *c = compress(*c, d);
    }
}

fn decompress_poly(f: &mut Poly, d: u32) {
    for c in f.iter_mut() {
        *c = decompress(*c, d);
    }
}

fn wipe_poly(f: &mut Poly) {
    ct::wipe_value(f, ZERO);
}

fn wipe_vector(v: &mut Vector) {
    for f in v.iter_mut() {
        wipe_poly(f);
    }
}

/// K-PKE.KeyGen (algorithm 13): the encapsulation key, and the secret
/// vector s encoded (the first 1152 bytes of the decapsulation key).
fn pke_keygen(d: &[u8; 32], ek: &mut [u8], dk_pke: &mut [u8]) {
    let mut g = sha3::sha3_512(&[d, &[K as u8]]);
    let (rho, sigma) = g.split_at(32);
    pke_keygen_expanded(rho, sigma, ek, dk_pke);
    ct::wipe(&mut g);
}

/// The rest of K-PKE.KeyGen, from ρ (public: it is in the encapsulation
/// key) and σ (secret). Its time depends on ρ - SampleNTT is rejection
/// sampling - and on nothing of σ's.
fn pke_keygen_expanded(rho: &[u8], sigma: &[u8], ek: &mut [u8], dk_pke: &mut [u8]) {
    let a = matrix(rho, false);
    let (mut s, mut e) = ([ZERO; K], [ZERO; K]);
    for i in 0..K {
        s[i] = cbd(sigma, i as u8);
        e[i] = cbd(sigma, (K + i) as u8);
        ntt(&mut s[i]);
        ntt(&mut e[i]);
    }
    for i in 0..K {
        let mut t = e[i];
        for j in 0..K {
            multiply_add(&mut t, &a[i][j], &s[j]);
        }
        encode(&t, 12, &mut ek[384 * i..384 * (i + 1)]);
        encode(&s[i], 12, &mut dk_pke[384 * i..384 * (i + 1)]);
        wipe_poly(&mut t);
    }
    ek[384 * K..].copy_from_slice(rho);
    wipe_vector(&mut s);
    wipe_vector(&mut e);
}

/// K-PKE.Encrypt (algorithm 14): m under `ek`, with the randomness r.
/// `ek` has passed its input check.
#[inline(never)]
fn pke_encrypt(ek: &[u8; EK], m: &[u8; 32], r: &[u8], c: &mut [u8; CT]) {
    let mut t = [ZERO; K];
    for (i, f) in t.iter_mut().enumerate() {
        *f = decode(&ek[384 * i..384 * (i + 1)], 12);
    }
    let a_transposed = matrix(&ek[384 * K..], true);
    let (mut y, mut e1) = ([ZERO; K], [ZERO; K]);
    for i in 0..K {
        y[i] = cbd(r, i as u8);
        e1[i] = cbd(r, (K + i) as u8);
        ntt(&mut y[i]);
    }
    let mut e2 = cbd(r, 2 * K as u8);
    for i in 0..K {
        let mut u = ZERO;
        for j in 0..K {
            multiply_add(&mut u, &a_transposed[i][j], &y[j]);
        }
        inverse_ntt(&mut u);
        add_into(&mut u, &e1[i]);
        compress_poly(&mut u, DU);
        encode(&u, DU, &mut c[320 * i..320 * (i + 1)]);
        wipe_poly(&mut u);
    }
    let mut v = ZERO;
    for j in 0..K {
        multiply_add(&mut v, &t[j], &y[j]);
    }
    inverse_ntt(&mut v);
    add_into(&mut v, &e2);
    let mut mu = decode(m, 1);
    decompress_poly(&mut mu, 1);
    add_into(&mut v, &mu);
    compress_poly(&mut v, DV);
    encode(&v, DV, &mut c[320 * K..]);
    wipe_vector(&mut y);
    wipe_vector(&mut e1);
    wipe_poly(&mut e2);
    wipe_poly(&mut mu);
    wipe_poly(&mut v);
}

/// K-PKE.Decrypt (algorithm 15): the message in c, with s.
#[inline(never)]
fn pke_decrypt(dk_pke: &[u8], c: &[u8; CT]) -> [u8; 32] {
    let mut w = ZERO;
    for i in 0..K {
        let mut u = decode(&c[320 * i..320 * (i + 1)], DU);
        decompress_poly(&mut u, DU);
        ntt(&mut u);
        let mut s = decode(&dk_pke[384 * i..384 * (i + 1)], 12);
        multiply_add(&mut w, &s, &u);
        wipe_poly(&mut s);
    }
    inverse_ntt(&mut w);
    let mut v = decode(&c[320 * K..], DV);
    decompress_poly(&mut v, DV);
    for (a, b) in v.iter_mut().zip(&w) {
        *a = sub(*a, *b);
    }
    compress_poly(&mut v, 1);
    let mut m = [0u8; 32];
    encode(&v, 1, &mut m);
    wipe_poly(&mut v);
    wipe_poly(&mut w);
    m
}

/// A decapsulation key: s, the encapsulation key, H(ek) and z (FIPS
/// 203's layout). Wiped when dropped.
pub struct DecapsulationKey([u8; DK]);

impl DecapsulationKey {
    /// A key from its bytes, if it passes FIPS 203's input check (7.3):
    /// the hash of its encapsulation key is the one it holds.
    pub fn from_bytes(bytes: &[u8; DK]) -> Option<DecapsulationKey> {
        let held = &bytes[768 * K + 32..768 * K + 64];
        if sha3::sha3_256(&[&bytes[384 * K..768 * K + 32]]) != held {
            return None;
        }
        Some(DecapsulationKey(*bytes))
    }

    /// A key made whole by a key generation (the audited suite's):
    /// nothing to check.
    #[cfg(feature = "audited")]
    pub(crate) fn checked(bytes: &[u8; DK]) -> DecapsulationKey {
        DecapsulationKey(*bytes)
    }

    pub fn as_bytes(&self) -> &[u8; DK] {
        &self.0
    }

    /// The encapsulation key it holds.
    pub fn encapsulation_key(&self) -> [u8; EK] {
        self.0[384 * K..768 * K + 32].try_into().unwrap_or([0; EK])
    }
}

impl Drop for DecapsulationKey {
    fn drop(&mut self) {
        ct::wipe(&mut self.0);
    }
}

impl core::fmt::Debug for DecapsulationKey {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        f.write_str("DecapsulationKey(..)")
    }
}

/// ML-KEM.KeyGen_internal (algorithm 16): the key pair from d and z.
pub fn keygen_internal(d: &[u8; 32], z: &[u8; 32]) -> (DecapsulationKey, [u8; EK]) {
    let mut ek = [0u8; EK];
    let mut dk = [0u8; DK];
    pke_keygen(d, &mut ek, &mut dk[..384 * K]);
    key_pair(ek, dk, z)
}

/// A key pair from ρ and σ as G(d || k) would give them (and z): for the
/// timing test, which holds ρ - public - fixed to see whether the time
/// says anything of σ (examples/constant_time.rs). Not for keys.
#[doc(hidden)]
pub fn keygen_expanded(rho: &[u8; 32], sigma: &[u8; 32], z: &[u8; 32]) -> (DecapsulationKey, [u8; EK]) {
    let mut ek = [0u8; EK];
    let mut dk = [0u8; DK];
    pke_keygen_expanded(rho, sigma, &mut ek, &mut dk[..384 * K]);
    key_pair(ek, dk, z)
}

/// The decapsulation key's layout around K-PKE's keys: s, ek, H(ek), z.
fn key_pair(ek: [u8; EK], mut dk: [u8; DK], z: &[u8; 32]) -> (DecapsulationKey, [u8; EK]) {
    dk[384 * K..768 * K + 32].copy_from_slice(&ek);
    dk[768 * K + 32..768 * K + 64].copy_from_slice(&sha3::sha3_256(&[&ek]));
    dk[768 * K + 64..].copy_from_slice(z);
    let key = DecapsulationKey(dk);
    ct::wipe(&mut dk);
    (key, ek)
}

/// ML-KEM.KeyGen from 64 random bytes: d, then z.
pub fn keypair(seed: &[u8; 64]) -> (DecapsulationKey, [u8; EK]) {
    let (d, z) = seed.split_at(32);
    keygen_internal(d.try_into().unwrap_or(&[0; 32]), z.try_into().unwrap_or(&[0; 32]))
}

/// FIPS 203's input check of an encapsulation key (7.2): every 12-bit
/// coefficient below q. Public data, so a branch is fine.
pub fn check_encapsulation_key(ek: &[u8; EK]) -> bool {
    ek[..384 * K].chunks(3).all(|c| {
        let d1 = u32::from(c[0]) | (u32::from(c[1] & 0x0F) << 8);
        let d2 = u32::from(c[1] >> 4) | (u32::from(c[2]) << 4);
        d1 < Q && d2 < Q
    })
}

/// ML-KEM.Encaps_internal (algorithm 17), with the input check: the
/// shared secret and the ciphertext, from the randomness m. None if the
/// key fails the check.
pub fn encapsulate(ek: &[u8; EK], m: &[u8; 32]) -> Option<([u8; SS], [u8; CT])> {
    if !check_encapsulation_key(ek) {
        return None;
    }
    let mut g = sha3::sha3_512(&[m, &sha3::sha3_256(&[ek])]);
    let mut c = [0u8; CT];
    pke_encrypt(ek, m, &g[32..], &mut c);
    let mut shared = [0u8; SS];
    shared.copy_from_slice(&g[..32]);
    ct::wipe(&mut g);
    Some((shared, c))
}

/// All ones if `a` and `b` are the same, else zeros; every byte read,
/// and the mask made from the difference arithmetically.
#[inline(never)]
fn equal_mask(a: &[u8], b: &[u8]) -> u8 {
    let difference = a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y));
    let difference = core::hint::black_box(difference);
    core::hint::black_box((u32::from(difference).wrapping_sub(1) >> 8) as u8)
}

/// ML-KEM.Decaps_internal (algorithm 18): the shared secret in c - or,
/// if c is not the re-encryption of what it decrypts to, the implicit
/// rejection's J(z || c). Chosen by a mask, so which one was taken
/// shows in no branch and no timing.
#[inline(never)]
pub fn decapsulate(dk: &DecapsulationKey, c: &[u8; CT]) -> [u8; SS] {
    let dk = &dk.0;
    let dk_pke = &dk[..384 * K];
    let ek: &[u8; EK] = dk[384 * K..768 * K + 32].try_into().unwrap_or(&[0; EK]);
    let h = &dk[768 * K + 32..768 * K + 64];
    let z = &dk[768 * K + 64..];
    let mut m = pke_decrypt(dk_pke, c);
    let mut g = sha3::sha3_512(&[&m, h]);
    let mut rejected = [0u8; SS];
    sha3::shake256(&[z, c], &mut rejected);
    let mut again = [0u8; CT];
    pke_encrypt(ek, &m, &g[32..], &mut again);
    let mask = equal_mask(c, &again);
    let mut shared = [0u8; SS];
    for i in 0..SS {
        shared[i] = (g[i] & mask) | (rejected[i] & !mask);
    }
    ct::wipe(&mut m);
    ct::wipe(&mut g);
    ct::wipe(&mut rejected);
    ct::wipe(&mut again);
    shared
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tables, from FIPS 203's appendix A: its first and last.
    #[test]
    fn the_tables() {
        assert_eq!((ZETAS[0], ZETAS[1], ZETAS[2], ZETAS[3], ZETAS[127]), (1, 1729, 2580, 3289, 2154));
        assert_eq!((GAMMAS[0], GAMMAS[1], GAMMAS[127]), (17, 3312, 1175));
        // And as made at run time, by the same functions.
        for i in 0..128u32 {
            assert_eq!(u32::from(ZETAS[i as usize]), power(17, bit_reverse7(i)));
            assert_eq!(bit_reverse7(bit_reverse7(i)), i);
        }
    }

    /// The arithmetic against plain `%` and `/`, on every value it is
    /// used for.
    #[test]
    fn reduction_and_compression_for_every_value() {
        for x in 0..2 * Q {
            assert_eq!(u32::from(reduce_once(x)), x % Q);
        }
        for x in (0..u32::MAX).step_by(65_537).chain([u32::MAX, Q * Q, (Q - 1) * (Q - 1)]) {
            assert_eq!(u32::from(reduce(x)), x % Q, "{x}");
        }
        for d in 1..=11 {
            for x in 0..Q as u16 {
                // round(2^d x / q), ties impossible (q odd)
                let exact = ((u64::from(x) << (d + 1)) + u64::from(Q)) / (2 * u64::from(Q)) % (1 << d);
                assert_eq!(u64::from(compress(x, d)), exact, "x {x} d {d}");
            }
            for y in 0..1u16 << d {
                let exact = (u64::from(y) * u64::from(Q) * 2 + (1 << d)) / (2 << d);
                assert_eq!(u64::from(decompress(y, d)), exact);
            }
        }
    }

    /// The NTT and its inverse undo each other; multiplication in the
    /// NTT domain is multiplication mod X^256 + 1.
    #[test]
    fn the_ntt() {
        let mut f = ZERO;
        let mut g = ZERO;
        for i in 0..N {
            f[i] = ((i * 7 + 3) as u32 % Q) as u16;
            g[i] = ((i * i + 11) as u32 % Q) as u16;
        }
        let mut schoolbook = [0i64; N];
        for i in 0..N {
            for j in 0..N {
                let product = i64::from(f[i]) * i64::from(g[j]);
                if i + j < N {
                    schoolbook[i + j] += product;
                } else {
                    schoolbook[i + j - N] -= product;
                }
            }
        }
        let original = f;
        ntt(&mut f);
        ntt(&mut g);
        let mut h = ZERO;
        multiply_add(&mut h, &f, &g);
        inverse_ntt(&mut h);
        for i in 0..N {
            assert_eq!(i64::from(h[i]), schoolbook[i].rem_euclid(i64::from(Q)), "{i}");
        }
        inverse_ntt(&mut f);
        assert_eq!(f, original);
    }

    /// A round trip, and implicit rejection: any changed byte of the
    /// ciphertext gives J(z || c), not the secret.
    #[test]
    fn a_round_trip_and_rejection() {
        let (dk, ek) = keypair(&[7; 64]);
        assert_eq!(ek, dk.encapsulation_key());
        let (shared, c) = encapsulate(&ek, &[9; 32]).unwrap();
        assert_eq!(decapsulate(&dk, &c), shared);
        for at in [0, 500, CT - 1] {
            let mut changed = c;
            changed[at] ^= 1;
            let mut expected = [0u8; 32];
            sha3::shake256(&[&[7; 32], &changed], &mut expected);
            assert_eq!(decapsulate(&dk, &changed), expected, "byte {at}");
        }
        // The input checks.
        let mut bad = ek;
        bad[0] = 0xFF;
        bad[1] |= 0x0F;
        assert!(encapsulate(&bad, &[9; 32]).is_none(), "a coefficient of 4095");
        let mut bytes = *dk.as_bytes();
        assert!(DecapsulationKey::from_bytes(&bytes).is_some());
        bytes[768 * K + 40] ^= 1;
        assert!(DecapsulationKey::from_bytes(&bytes).is_none(), "the hash changed");
        assert_eq!(format!("{dk:?}"), "DecapsulationKey(..)");
    }

    /// keygen_expanded, given G(d || k)'s halves, is keygen_internal.
    #[test]
    fn keygen_split_at_g() {
        let (d, z) = ([11u8; 32], [12u8; 32]);
        let g = sha3::sha3_512(&[&d, &[K as u8]]);
        let (whole, ek) = keygen_internal(&d, &z);
        let (split, ek2) = keygen_expanded(g[..32].try_into().unwrap(), g[32..].try_into().unwrap(), &z);
        assert_eq!((whole.as_bytes(), ek), (split.as_bytes(), ek2));
    }
}
