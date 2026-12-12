//! ML-DSA-65 (FIPS 204, mldsa-1): signatures built on module lattices,
//! for post-quantum signing - what TheTaaJ signs (packages, updates) can
//! move past Ed25519 with it.
//!
//! - `keypair(seed)`: a signing key (secret, 4032 bytes) and a public key
//!   (1952 bytes) from 32 random bytes, FIPS 204's ξ.
//! - `sign(key, message, context, rnd)`: a signature (3309 bytes). `rnd`
//!   is 32 random bytes for the hedged signature (FIPS 204's default), or
//!   zeros for the deterministic one (`sign_deterministic`). `context`
//!   is at most 255 bytes, else None.
//! - `verify(public, message, context, signature)`.
//! - HashML-DSA: `sign_prehashed` and `verify_prehashed`, for a digest
//!   the caller made with one of FIPS 204's hash functions (`PreHash`).
//! - The "internal" forms, on M' or on μ, as NIST's ACVP tests them.
//!
//! Constant time in everything secret:
//! - arithmetic mod q = 8380417 by multiplication and masks (a Barrett
//!   reduction through a 128-bit product, masked subtractions); never `%`
//!   or `/` on a secret value;
//! - Decompose, Power2Round and the hints are the reference code's
//!   shifts and multiplications;
//! - one signing attempt computes everything - z, the low bits of
//!   w - cs2, ct0 and the hints - and folds all four of FIPS 204's checks
//!   into one bit without branching; the loop branches only on that bit,
//!   accept or reject. So the number of attempts is what leaks, as FIPS
//!   204 allows, and not which check failed or by how much;
//! - SampleInBall branches on its bytes (rejection); its input c~ is in
//!   the signature, and for rejected attempts revealing the challenge is
//!   allowed (see the mldsa-1 journal);
//! - sampling A (rejection) reads only ρ, which is public; sampling s1
//!   and s2 (rejection of nibbles above 2η) branches only on whether a
//!   nibble is taken - how many were refused, which says nothing about
//!   the values taken - and writes the value without a branch.
//!
//! Secrets are wiped: the signing key on drop, and the expanded key, the
//! seeds, y, z, w, cs1, cs2, ct0 and the hints before returning.

use alloc::vec;
use alloc::vec::Vec;

use crate::ct;
use crate::sha3::{self, Sponge};

const N: usize = 256;
const Q: u32 = 8_380_417;
/// The matrix A is K x L.
const K: usize = 6;
const L: usize = 5;
const ETA: u32 = 4;
/// The challenge's weight: the number of ±1 in c.
const TAU: usize = 49;
const BETA: u32 = 196;
const GAMMA1: u32 = 1 << 19;
const GAMMA2: u32 = (Q - 1) / 32;
/// At most this many hints.
const OMEGA: usize = 55;
/// The bits dropped from t.
const D: u32 = 13;
/// c~'s length: λ/4, with λ = 192.
const CTILDE: usize = 48;

/// The public key's size: 1952 bytes.
pub const PK: usize = 32 + 320 * K;
/// The signing key's size: 4032 bytes.
pub const SK: usize = 128 + 128 * (L + K) + 416 * K;
/// The signature's size: 3309 bytes.
pub const SIG: usize = CTILDE + 640 * L + OMEGA + K;

type Poly = [u32; N];

const ZERO: Poly = [0; N];

/// x mod q, for x < 2q: q taken away and put back by a mask.
#[inline(always)]
fn reduce_once(x: u32) -> u32 {
    let d = x.wrapping_sub(Q);
    d.wrapping_add(Q & 0u32.wrapping_sub(d >> 31))
}

#[inline(always)]
fn add(a: u32, b: u32) -> u32 {
    reduce_once(a + b)
}

#[inline(always)]
fn sub(a: u32, b: u32) -> u32 {
    reduce_once(a + Q - b)
}

/// floor(2^64 / q), for Barrett's reduction.
const BARRETT: u64 = u64::MAX / Q as u64;

/// a * b mod q: the product's quotient by q estimated through a 128-bit
/// multiplication (at most one short), then a masked subtraction.
#[inline(always)]
fn mul(a: u32, b: u32) -> u32 {
    let p = u64::from(a) * u64::from(b);
    let quotient = ((u128::from(p) * u128::from(BARRETT)) >> 64) as u64;
    reduce_once((p - quotient * u64::from(Q)) as u32)
}

/// x mod± q: in -(q-1)/2 ..= (q-1)/2.
#[inline(always)]
fn centered(x: u32) -> i32 {
    let x = x as i32;
    x - (Q as i32 & (((Q as i32 - 1) / 2 - x) >> 31))
}

/// v mod q, for -q < v < q.
#[inline(always)]
fn from_centered(v: i32) -> u32 {
    (v + (Q as i32 & (v >> 31))) as u32
}

#[inline(always)]
fn magnitude(v: i32) -> u32 {
    let sign = v >> 31;
    ((v ^ sign) - sign) as u32
}

/// 1 if |v| >= bound, without a branch.
#[inline(always)]
fn at_least(v: i32, bound: u32) -> u32 {
    (bound - 1).wrapping_sub(magnitude(v)) >> 31
}

/// 1 if any coefficient of `polys` (mod± q) is at least `bound` in size:
/// FIPS 204's ||.||∞ >= bound, without a branch.
fn exceeds(polys: &[Poly], bound: u32) -> u32 {
    let mut flag = 0;
    for poly in polys {
        for &c in poly {
            flag |= at_least(centered(c), bound);
        }
    }
    flag
}

const fn power(base: u64, mut exponent: u32) -> u64 {
    let mut result = 1;
    let mut square = base;
    while exponent > 0 {
        if exponent & 1 == 1 {
            result = result * square % Q as u64;
        }
        square = square * square % Q as u64;
        exponent >>= 1;
    }
    result
}

const fn bit_reverse8(i: u32) -> u32 {
    let mut reversed = 0;
    let mut bit = 0;
    while bit < 8 {
        reversed |= ((i >> bit) & 1) << (7 - bit);
        bit += 1;
    }
    reversed
}

/// ζ^BitRev8(i), ζ = 1753 (a 512th root of unity mod q): FIPS 204's
/// zetas, appendix B.
const ZETAS: [u32; N] = {
    let mut zetas = [0; N];
    let mut i = 0;
    while i < N {
        zetas[i] = power(1753, bit_reverse8(i as u32)) as u32;
        i += 1;
    }
    zetas
};

/// 256^-1 mod q.
const N_INVERSE: u32 = 8_347_681;

/// The NTT (FIPS 204, algorithm 41), in place.
#[inline(never)]
fn ntt(w: &mut Poly) {
    let mut m = 0;
    let mut len = 128;
    while len >= 1 {
        let mut start = 0;
        while start < N {
            m += 1;
            let z = ZETAS[m];
            for j in start..start + len {
                let t = mul(z, w[j + len]);
                w[j + len] = sub(w[j], t);
                w[j] = add(w[j], t);
            }
            start += 2 * len;
        }
        len /= 2;
    }
}

/// Its inverse (algorithm 42).
#[inline(never)]
fn inverse_ntt(w: &mut Poly) {
    let mut m = N;
    let mut len = 1;
    while len < N {
        let mut start = 0;
        while start < N {
            m -= 1;
            let z = Q - ZETAS[m];
            for j in start..start + len {
                let t = w[j];
                w[j] = add(t, w[j + len]);
                w[j + len] = mul(z, sub(t, w[j + len]));
            }
            start += 2 * len;
        }
        len *= 2;
    }
    for c in w.iter_mut() {
        *c = mul(N_INVERSE, *c);
    }
}

/// h += f ∘ g, in the NTT domain (coefficient by coefficient: q splits
/// X^256 + 1 completely).
#[inline(never)]
fn multiply_add(h: &mut Poly, f: &Poly, g: &Poly) {
    for i in 0..N {
        h[i] = add(h[i], mul(f[i], g[i]));
    }
}

/// NTT^-1(f ∘ g).
fn product(f: &Poly, g: &Poly) -> Poly {
    let mut h = ZERO;
    multiply_add(&mut h, f, g);
    inverse_ntt(&mut h);
    h
}

/// RejNTTPoly (algorithm 30): A's entry from SHAKE128(ρ || s || r),
/// three bytes a try, 23 bits below q taken. ρ is public.
fn sample_ntt(rho: &[u8], s: u8, r: u8) -> Poly {
    let mut xof = Sponge::shake128();
    xof.update(rho);
    xof.update(&[s, r]);
    let mut a = ZERO;
    let mut j = 0;
    let mut block = [0u8; 168];
    while j < N {
        xof.squeeze(&mut block);
        for bytes in block.chunks_exact(3) {
            let z = u32::from(bytes[0]) | u32::from(bytes[1]) << 8 | u32::from(bytes[2] & 0x7f) << 16;
            if z < Q && j < N {
                a[j] = z;
                j += 1;
            }
        }
    }
    a
}

/// RejBoundedPoly (algorithm 31): s1's or s2's entry from
/// SHAKE256(ρ' || r), a nibble b at a time: η - b, for b <= 2η. The value
/// is written whether the nibble is taken or not (a refused one is
/// overwritten by the next); the only branch is the loop's own count.
#[inline(never)]
fn sample_eta(rho_prime: &[u8], r: u16) -> Poly {
    let mut prf = Sponge::shake256();
    prf.update(rho_prime);
    prf.update(&r.to_le_bytes());
    let mut a = ZERO;
    let mut j = 0;
    let mut block = [0u8; 136];
    while j < N {
        prf.squeeze(&mut block);
        for &byte in &block {
            for b in [u32::from(byte & 15), u32::from(byte >> 4)] {
                if j < N {
                    a[j] = sub(ETA, b);
                    j += (b.wrapping_sub(2 * ETA + 1) >> 31) as usize;
                }
            }
        }
    }
    ct::wipe(&mut block);
    a
}

/// ExpandMask's polynomial r (algorithm 34): y's entry from
/// SHAKE256(ρ'' || κ + r), 20 bits each, γ1 minus them.
fn sample_mask(rho2: &[u8; 64], kappa: u16) -> Poly {
    let mut bytes = [0u8; 640];
    sha3::shake256(&[rho2, &kappa.to_le_bytes()], &mut bytes);
    let y = unpack_signed(&bytes, 20, GAMMA1);
    ct::wipe(&mut bytes);
    y
}

/// SampleInBall (algorithm 29): c, with τ coefficients ±1, from c~.
fn sample_in_ball(ctilde: &[u8]) -> Poly {
    let mut xof = Sponge::shake256();
    xof.update(ctilde);
    let mut signs = [0u8; 8];
    xof.squeeze(&mut signs);
    let signs = u64::from_le_bytes(signs);
    let mut c = ZERO;
    let mut byte = [0u8];
    for i in N - TAU..N {
        let j = loop {
            xof.squeeze(&mut byte);
            if usize::from(byte[0]) <= i {
                break usize::from(byte[0]);
            }
        };
        c[i] = c[j];
        let negative = ((signs >> (i + TAU - N)) & 1) as u32;
        c[j] = 1 + negative * (Q - 2);
    }
    c
}

/// Decompose (algorithm 36) for γ2 = (q-1)/32, as the reference code
/// does it: (r1, r0) with r = r1 * 2γ2 + r0 mod q, r1 in 0..16.
#[inline(always)]
fn decompose(r: u32) -> (u32, i32) {
    let a = r as i32;
    let mut r1 = (a + 127) >> 7;
    r1 = (r1 * 1025 + (1 << 21)) >> 22;
    r1 &= 15;
    let mut r0 = a - r1 * 2 * GAMMA2 as i32;
    r0 -= (((Q as i32 - 1) / 2 - r0) >> 31) & Q as i32;
    (r1 as u32, r0)
}

/// Power2Round (algorithm 35): (r1, r0 mod q) with r = r1 * 2^13 + r0.
#[inline(always)]
fn power2round(r: u32) -> (u32, u32) {
    let r1 = (r + (1 << (D - 1)) - 1) >> D;
    (r1, from_centered(r as i32 - (r1 << D) as i32))
}

/// UseHint (algorithm 40). Public values only (verification).
fn use_hint(hint: bool, r: u32) -> u32 {
    let (r1, r0) = decompose(r);
    match (hint, r0 > 0) {
        (false, _) => r1,
        (true, true) => (r1 + 1) & 15,
        (true, false) => (r1 + 15) & 15,
    }
}

/// `bits` bits of each value, least significant first (SimpleBitPack).
fn pack(values: &Poly, bits: u32, out: &mut [u8]) {
    let mut acc = 0u64;
    let mut held = 0;
    let mut at = 0;
    for &v in values {
        acc |= u64::from(v) << held;
        held += bits;
        while held >= 8 {
            out[at] = acc as u8;
            acc >>= 8;
            held -= 8;
            at += 1;
        }
    }
}

fn unpack(bytes: &[u8], bits: u32) -> Poly {
    let mut values = ZERO;
    let mut acc = 0u64;
    let mut held = 0;
    let mut at = 0;
    for v in values.iter_mut() {
        while held < bits {
            acc |= u64::from(bytes[at]) << held;
            held += 8;
            at += 1;
        }
        *v = (acc & ((1 << bits) - 1)) as u32;
        acc >>= bits;
        held -= bits;
    }
    values
}

/// BitPack(f, a, b): b - f, in `bits` bits.
fn pack_signed(f: &Poly, bits: u32, b: u32, out: &mut [u8]) {
    let mut values = ZERO;
    for (v, &c) in values.iter_mut().zip(f) {
        *v = sub(b, c);
    }
    pack(&values, bits, out);
    ct::wipe_value(&mut values, ZERO);
}

/// BitUnpack: b minus each value, mod q.
fn unpack_signed(bytes: &[u8], bits: u32, b: u32) -> Poly {
    let mut f = unpack(bytes, bits);
    for c in f.iter_mut() {
        *c = sub(b, *c);
    }
    f
}

/// HintBitUnpack (algorithm 21): None for an encoding that is not the
/// one HintBitPack makes - indices out of order, too many, a count that
/// goes back, or bytes after the last that are not zero.
fn hint_unpack(y: &[u8]) -> Option<[[u8; N]; K]> {
    let mut h = [[0u8; N]; K];
    let mut index = 0;
    for (i, row) in h.iter_mut().enumerate() {
        let end = usize::from(y[OMEGA + i]);
        if end < index || end > OMEGA {
            return None;
        }
        let first = index;
        while index < end {
            if index > first && y[index - 1] >= y[index] {
                return None;
            }
            row[usize::from(y[index])] = 1;
            index += 1;
        }
    }
    if y[index..OMEGA].iter().any(|&b| b != 0) {
        return None;
    }
    Some(h)
}

/// The secret vectors of a signing key, s1 then s2, as stored: η minus
/// each, in four bits.
const S_BYTES: usize = 128 * (L + K);

/// An ML-DSA-65 signing key: FIPS 204's encoding (ρ, K, tr, s1, s2, t0).
/// Wiped on drop.
pub struct SigningKey([u8; SK]);

impl SigningKey {
    /// A key from its 4032 bytes; None if s1 or s2 has a coefficient
    /// outside -η..=η (a nibble above 2η), which no key generation makes.
    pub fn from_bytes(bytes: &[u8; SK]) -> Option<SigningKey> {
        let mut bad = 0u32;
        for &byte in &bytes[128..128 + S_BYTES] {
            for nibble in [u32::from(byte & 15), u32::from(byte >> 4)] {
                bad |= (2 * ETA).wrapping_sub(nibble) >> 31;
            }
        }
        (bad == 0).then(|| SigningKey(*bytes))
    }

    /// A key made whole by a key generation (the audited suite's):
    /// nothing to check.
    #[cfg(feature = "audited")]
    pub(crate) fn checked(bytes: &[u8; SK]) -> SigningKey {
        SigningKey(*bytes)
    }

    pub fn as_bytes(&self) -> &[u8; SK] {
        &self.0
    }

    /// Its public key, made again from ρ, s1 and s2.
    pub fn public_key(&self) -> [u8; PK] {
        let rho: [u8; 32] = self.0[..32].try_into().unwrap();
        let k: [u8; 32] = self.0[32..64].try_into().unwrap();
        let mut s = vec![ZERO; L + K];
        for (i, poly) in s.iter_mut().enumerate() {
            *poly = unpack_signed(&self.0[128 + 128 * i..][..128], 4, ETA);
        }
        let (key, public) = from_secrets(&rho, &k, &mut s);
        drop(key);
        public
    }

    fn tr(&self) -> &[u8] {
        &self.0[64..128]
    }
}

impl Drop for SigningKey {
    fn drop(&mut self) {
        ct::wipe(&mut self.0);
    }
}

impl core::fmt::Debug for SigningKey {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("SigningKey(..)")
    }
}

/// The rest of key generation, from ρ, K and s = s1 || s2 (wiped here):
/// t = A s1 + s2, split by Power2Round; the encodings; tr = H(pk).
#[inline(never)]
fn from_secrets(rho: &[u8; 32], k: &[u8; 32], s: &mut [Poly]) -> (SigningKey, [u8; PK]) {
    let mut sk = [0u8; SK];
    let mut pk = [0u8; PK];
    pk[..32].copy_from_slice(rho);
    sk[..32].copy_from_slice(rho);
    sk[32..64].copy_from_slice(k);
    for (i, poly) in s.iter().enumerate() {
        pack_signed(poly, 4, ETA, &mut sk[128 + 128 * i..][..128]);
    }
    let mut s1_hat = vec![ZERO; L];
    for (hat, poly) in s1_hat.iter_mut().zip(&s[..L]) {
        *hat = *poly;
        ntt(hat);
    }
    let mut t1 = ZERO;
    let mut t0 = ZERO;
    for i in 0..K {
        let mut t = ZERO;
        for (j, hat) in s1_hat.iter().enumerate() {
            multiply_add(&mut t, &sample_ntt(rho, j as u8, i as u8), hat);
        }
        inverse_ntt(&mut t);
        for x in 0..N {
            (t1[x], t0[x]) = power2round(add(t[x], s[L + i][x]));
        }
        pack(&t1, 10, &mut pk[32 + 320 * i..][..320]);
        pack_signed(&t0, 13, 1 << (D - 1), &mut sk[128 + S_BYTES + 416 * i..][..416]);
        ct::wipe_value(&mut t, ZERO);
    }
    sha3::shake256(&[&pk], &mut sk[64..128]);
    let key = SigningKey(sk);
    ct::wipe(&mut sk);
    for poly in s1_hat.iter_mut().chain(s.iter_mut()).chain([&mut t0]) {
        ct::wipe_value(poly, ZERO);
    }
    (key, pk)
}

/// ML-DSA.KeyGen_internal (algorithm 6): the keys from ξ.
#[inline(never)]
pub fn keygen_internal(xi: &[u8; 32]) -> (SigningKey, [u8; PK]) {
    let mut seeds = [0u8; 128];
    sha3::shake256(&[xi, &[K as u8, L as u8]], &mut seeds);
    let rho: [u8; 32] = seeds[..32].try_into().unwrap();
    let mut k: [u8; 32] = seeds[96..].try_into().unwrap();
    let mut s = vec![ZERO; L + K];
    for (r, poly) in s.iter_mut().enumerate() {
        *poly = sample_eta(&seeds[32..96], r as u16);
    }
    let keys = from_secrets(&rho, &k, &mut s);
    ct::wipe(&mut seeds);
    ct::wipe(&mut k);
    keys
}

/// The keys from 32 random bytes.
pub fn keypair(seed: &[u8; 32]) -> (SigningKey, [u8; PK]) {
    keygen_internal(seed)
}

/// Key generation after ExpandS, for timing it apart from ExpandS's
/// rejection (the timing example): s1 and s2 given in the signing key's
/// encoding, every nibble at most 2η.
#[doc(hidden)]
pub fn keygen_from_secrets(rho: &[u8; 32], k: &[u8; 32], s: &[u8; S_BYTES]) -> (SigningKey, [u8; PK]) {
    let mut polys = vec![ZERO; L + K];
    for (i, poly) in polys.iter_mut().enumerate() {
        *poly = unpack_signed(&s[128 * i..][..128], 4, ETA);
    }
    from_secrets(rho, k, &mut polys)
}

// Where the expanded key's polynomials are: A (row by row), then ŝ1, ŝ2
// and t̂0.
const S1_AT: usize = K * L;
const S2_AT: usize = S1_AT + L;
const T0_AT: usize = S2_AT + K;
const EXPANDED: usize = T0_AT + K;

/// A signing key decoded and in the NTT domain, with A: what every
/// signing attempt reads. On the heap (47 KiB), wiped on drop (A too).
struct Expanded {
    polys: Vec<Poly>,
    k: [u8; 32],
}

impl Expanded {
    fn new(key: &SigningKey) -> Expanded {
        let sk = &key.0;
        let mut polys = vec![ZERO; EXPANDED];
        for i in 0..K {
            for j in 0..L {
                polys[i * L + j] = sample_ntt(&sk[..32], j as u8, i as u8);
            }
        }
        for i in 0..L + K {
            polys[S1_AT + i] = unpack_signed(&sk[128 + 128 * i..][..128], 4, ETA);
        }
        for i in 0..K {
            polys[T0_AT + i] = unpack_signed(&sk[128 + S_BYTES + 416 * i..][..416], 13, 1 << (D - 1));
        }
        for poly in &mut polys[S1_AT..] {
            ntt(poly);
        }
        Expanded { polys, k: sk[32..64].try_into().unwrap() }
    }
}

impl Drop for Expanded {
    // A is public, but wiped too: cheap beside signing, and then no
    // freed block holds anything (the wiping test checks them).
    fn drop(&mut self) {
        for poly in &mut self.polys {
            ct::wipe_value(poly, ZERO);
        }
        ct::wipe(&mut self.k);
    }
}

// A signing attempt's polynomials: y, ŷ, w, z, w - cs2, ct0, then c and
// one more for a product.
const Y_AT: usize = 0;
const Y_HAT_AT: usize = Y_AT + L;
const W_AT: usize = Y_HAT_AT + L;
const Z_AT: usize = W_AT + K;
const R_AT: usize = Z_AT + L;
const CT0_AT: usize = R_AT + K;
const C_AT: usize = CT0_AT + K;
const PRODUCT_AT: usize = C_AT + 1;
const WORK: usize = PRODUCT_AT + 1;

/// One attempt's workspace, on the heap, wiped on drop.
struct Work {
    polys: Vec<Poly>,
    hints: [[u8; N]; K],
    w1: [u8; 128 * K],
}

impl Work {
    fn new() -> Work {
        Work { polys: vec![ZERO; WORK], hints: [[0; N]; K], w1: [0; 128 * K] }
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        for poly in &mut self.polys {
            ct::wipe_value(poly, ZERO);
        }
        ct::wipe_value(&mut self.hints, [[0; N]; K]);
        ct::wipe(&mut self.w1);
    }
}

/// One attempt of Sign_internal's loop (algorithm 7), for κ: the
/// signature into `signature` and true, or false for a rejection.
fn attempt(key: &Expanded, work: &mut Work, mu: &[u8; 64], rho2: &[u8; 64], kappa: u16, signature: &mut [u8; SIG]) -> bool {
    let mut ctilde = [0u8; CTILDE];
    let reject = check(key, work, mu, rho2, kappa, &mut ctilde);
    if reject != 0 {
        ct::wipe(&mut ctilde);
        return false;
    }
    encode(work, &ctilde, signature);
    true
}

/// An attempt's secret part: y, w, c~ (into `ctilde`), z, w - cs2, ct0
/// and the hints into `work`, and FIPS 204's four checks folded into one
/// bit without a branch: 1 to reject.
#[inline(never)]
fn check(key: &Expanded, work: &mut Work, mu: &[u8; 64], rho2: &[u8; 64], kappa: u16, ctilde: &mut [u8; CTILDE]) -> u32 {
    let p = &mut work.polys;
    for r in 0..L {
        p[Y_AT + r] = sample_mask(rho2, kappa.wrapping_add(r as u16));
        p[Y_HAT_AT + r] = p[Y_AT + r];
        ntt(&mut p[Y_HAT_AT + r]);
    }
    // w = A y, and w1 = HighBits(w) for the commitment.
    for i in 0..K {
        let mut w = ZERO;
        for j in 0..L {
            multiply_add(&mut w, &key.polys[i * L + j], &p[Y_HAT_AT + j]);
        }
        inverse_ntt(&mut w);
        let mut w1 = ZERO;
        for x in 0..N {
            w1[x] = decompose(w[x]).0;
        }
        pack(&w1, 4, &mut work.w1[128 * i..][..128]);
        p[W_AT + i] = w;
        ct::wipe_value(&mut w, ZERO);
    }
    sha3::shake256(&[mu, &work.w1], ctilde);
    p[C_AT] = sample_in_ball(ctilde);
    ntt(&mut p[C_AT]);
    // z = y + cs1; r = w - cs2; ct0.
    for j in 0..L {
        p[PRODUCT_AT] = product(&p[C_AT], &key.polys[S1_AT + j]);
        for x in 0..N {
            p[Z_AT + j][x] = add(p[Y_AT + j][x], p[PRODUCT_AT][x]);
        }
    }
    for i in 0..K {
        p[PRODUCT_AT] = product(&p[C_AT], &key.polys[S2_AT + i]);
        for x in 0..N {
            p[R_AT + i][x] = sub(p[W_AT + i][x], p[PRODUCT_AT][x]);
        }
        p[CT0_AT + i] = product(&p[C_AT], &key.polys[T0_AT + i]);
    }
    // The checks: ||z|| < γ1 - β, ||LowBits(w - cs2)|| < γ2 - β,
    // ||ct0|| < γ2, and at most ω hints, where the hint is MakeHint(-ct0,
    // w - cs2 + ct0): whether adding ct0 changes w - cs2's high bits.
    let mut reject = exceeds(&p[Z_AT..Z_AT + L], GAMMA1 - BETA) | exceeds(&p[CT0_AT..CT0_AT + K], GAMMA2);
    let mut count = 0u32;
    for i in 0..K {
        for x in 0..N {
            let (high, low) = decompose(p[R_AT + i][x]);
            reject |= at_least(low, GAMMA2 - BETA);
            let (high_with, _) = decompose(add(p[R_AT + i][x], p[CT0_AT + i][x]));
            let hint = (high ^ high_with).wrapping_neg() >> 31;
            work.hints[i][x] = hint as u8;
            count += hint;
        }
    }
    reject |= (OMEGA as u32).wrapping_sub(count) >> 31;
    core::hint::black_box(reject)
}

/// sigEncode (algorithm 26) of an accepted attempt: public.
#[inline(never)]
fn encode(work: &Work, ctilde: &[u8; CTILDE], signature: &mut [u8; SIG]) {
    let p = &work.polys;
    signature[..CTILDE].copy_from_slice(ctilde);
    for j in 0..L {
        pack_signed(&p[Z_AT + j], 20, GAMMA1, &mut signature[CTILDE + 640 * j..][..640]);
    }
    let hints = &mut signature[CTILDE + 640 * L..];
    hints.fill(0);
    let mut index = 0;
    for i in 0..K {
        for x in 0..N {
            if work.hints[i][x] != 0 {
                hints[index] = x as u8;
                index += 1;
            }
        }
        hints[OMEGA + i] = index as u8;
    }
}

/// ML-DSA.Sign_internal (algorithm 7) from μ = H(tr || M', 64): FIPS 204's
/// "external μ" form. `rnd` as in `sign`.
#[inline(never)]
pub fn sign_mu(key: &SigningKey, mu: &[u8; 64], rnd: &[u8; 32]) -> [u8; SIG] {
    let expanded = Expanded::new(key);
    let mut work = Work::new();
    let mut rho2 = [0u8; 64];
    sha3::shake256(&[&expanded.k, rnd, mu], &mut rho2);
    let mut signature = [0u8; SIG];
    let mut kappa = 0u16;
    while !attempt(&expanded, &mut work, mu, &rho2, kappa, &mut signature) {
        kappa = kappa.wrapping_add(L as u16);
    }
    ct::wipe(&mut rho2);
    signature
}

/// One signing attempt's secret part alone - without the loop, and
/// without encoding an accepted signature - for timing apart from the
/// number of attempts (the timing example): whether it would be accepted.
#[doc(hidden)]
pub fn sign_attempt(key: &SigningKey, mu: &[u8; 64], rho2: &[u8; 64], kappa: u16) -> bool {
    let mut ctilde = [0u8; CTILDE];
    check(&Expanded::new(key), &mut Work::new(), mu, rho2, kappa, &mut ctilde) == 0
}

/// μ = H(tr || pieces, 64).
fn mu(tr: &[u8], pieces: &[&[u8]]) -> [u8; 64] {
    let mut h = Sponge::shake256();
    h.update(tr);
    for piece in pieces {
        h.update(piece);
    }
    let mut mu = [0u8; 64];
    h.squeeze(&mut mu);
    mu
}

/// ML-DSA.Sign_internal on M' as given (NIST's "internal" interface).
pub fn sign_internal(key: &SigningKey, message: &[u8], rnd: &[u8; 32]) -> [u8; SIG] {
    sign_mu(key, &mu(key.tr(), &[message]), rnd)
}

/// ML-DSA.Sign (algorithm 2): `message` signed in `context` (at most 255
/// bytes, else None). `rnd`: 32 random bytes (hedged), or zeros
/// (deterministic).
pub fn sign(key: &SigningKey, message: &[u8], context: &[u8], rnd: &[u8; 32]) -> Option<[u8; SIG]> {
    let length = u8::try_from(context.len()).ok()?;
    Some(sign_mu(key, &mu(key.tr(), &[&[0, length], context, message]), rnd))
}

/// The deterministic variant: `sign` with rnd all zeros.
pub fn sign_deterministic(key: &SigningKey, message: &[u8], context: &[u8]) -> Option<[u8; SIG]> {
    sign(key, message, context, &[0; 32])
}

/// HashML-DSA's hash functions, by their OIDs (FIPS 204, 5.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreHash {
    Sha224,
    Sha256,
    Sha384,
    Sha512,
    Sha512_224,
    Sha512_256,
    Sha3_224,
    Sha3_256,
    Sha3_384,
    Sha3_512,
    /// SHAKE128 with 256 bits of output.
    Shake128,
    /// SHAKE256 with 512 bits of output.
    Shake256,
}

impl PreHash {
    /// The digest's length in bytes.
    pub fn length(self) -> usize {
        match self {
            PreHash::Sha224 | PreHash::Sha512_224 | PreHash::Sha3_224 => 28,
            PreHash::Sha256 | PreHash::Sha512_256 | PreHash::Sha3_256 | PreHash::Shake128 => 32,
            PreHash::Sha384 | PreHash::Sha3_384 => 48,
            PreHash::Sha512 | PreHash::Sha3_512 | PreHash::Shake256 => 64,
        }
    }

    /// The DER of its OID, 2.16.840.1.101.3.4.2.x.
    fn oid(self) -> [u8; 11] {
        let last = match self {
            PreHash::Sha256 => 1,
            PreHash::Sha384 => 2,
            PreHash::Sha512 => 3,
            PreHash::Sha224 => 4,
            PreHash::Sha512_224 => 5,
            PreHash::Sha512_256 => 6,
            PreHash::Sha3_224 => 7,
            PreHash::Sha3_256 => 8,
            PreHash::Sha3_384 => 9,
            PreHash::Sha3_512 => 10,
            PreHash::Shake128 => 11,
            PreHash::Shake256 => 12,
        };
        [0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, last]
    }
}

/// HashML-DSA.Sign (algorithm 4) of a digest made with `hash`. None if
/// the context is longer than 255 bytes or the digest is not `hash`'s
/// length.
pub fn sign_prehashed(key: &SigningKey, hash: PreHash, digest: &[u8], context: &[u8], rnd: &[u8; 32]) -> Option<[u8; SIG]> {
    let length = u8::try_from(context.len()).ok()?;
    if digest.len() != hash.length() {
        return None;
    }
    Some(sign_mu(key, &mu(key.tr(), &[&[1, length], context, &hash.oid(), digest]), rnd))
}

/// ML-DSA.Verify_internal (algorithm 8) from μ.
#[inline(never)]
pub fn verify_mu(public: &[u8; PK], mu: &[u8; 64], signature: &[u8; SIG]) -> bool {
    let (ctilde, rest) = signature.split_at(CTILDE);
    let Some(hints) = hint_unpack(&rest[640 * L..]) else {
        return false;
    };
    let mut z = vec![ZERO; L];
    for (j, poly) in z.iter_mut().enumerate() {
        *poly = unpack_signed(&rest[640 * j..][..640], 20, GAMMA1);
    }
    if exceeds(&z, GAMMA1 - BETA) != 0 {
        return false;
    }
    for poly in z.iter_mut() {
        ntt(poly);
    }
    let mut c = sample_in_ball(ctilde);
    ntt(&mut c);
    let rho = &public[..32];
    let mut w1 = [0u8; 128 * K];
    for i in 0..K {
        let mut w = ZERO;
        for (j, hat) in z.iter().enumerate() {
            multiply_add(&mut w, &sample_ntt(rho, j as u8, i as u8), hat);
        }
        let mut t1 = unpack(&public[32 + 320 * i..][..320], 10);
        for v in t1.iter_mut() {
            *v <<= D;
        }
        ntt(&mut t1);
        for x in 0..N {
            w[x] = sub(w[x], mul(c[x], t1[x]));
        }
        inverse_ntt(&mut w);
        let mut high = ZERO;
        for x in 0..N {
            high[x] = use_hint(hints[i][x] != 0, w[x]);
        }
        pack(&high, 4, &mut w1[128 * i..][..128]);
    }
    let mut expected = [0u8; CTILDE];
    sha3::shake256(&[mu, &w1], &mut expected);
    expected[..] == ctilde[..]
}

/// tr = H(pk, 64).
fn tr(public: &[u8; PK]) -> [u8; 64] {
    let mut tr = [0u8; 64];
    sha3::shake256(&[public], &mut tr);
    tr
}

/// ML-DSA.Verify_internal on M' as given.
pub fn verify_internal(public: &[u8; PK], message: &[u8], signature: &[u8; SIG]) -> bool {
    verify_mu(public, &mu(&tr(public), &[message]), signature)
}

/// ML-DSA.Verify (algorithm 3).
pub fn verify(public: &[u8; PK], message: &[u8], context: &[u8], signature: &[u8; SIG]) -> bool {
    let Ok(length) = u8::try_from(context.len()) else {
        return false;
    };
    verify_mu(public, &mu(&tr(public), &[&[0, length], context, message]), signature)
}

/// HashML-DSA.Verify (algorithm 5).
pub fn verify_prehashed(public: &[u8; PK], hash: PreHash, digest: &[u8], context: &[u8], signature: &[u8; SIG]) -> bool {
    let Ok(length) = u8::try_from(context.len()) else {
        return false;
    };
    if digest.len() != hash.length() {
        return false;
    }
    verify_mu(public, &mu(&tr(public), &[&[1, length], context, &hash.oid(), digest]), signature)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables() {
        // FIPS 204, appendix B.
        assert_eq!(ZETAS[..4], [1, 4808194, 3765607, 3761513]);
        // ζ is a primitive 512th root of unity.
        assert_eq!(power(1753, 256), u64::from(Q - 1));
        assert_eq!(mul(N_INVERSE, 256), 1);
        assert_eq!((PK, SK, SIG), (1952, 4032, 3309));
    }

    /// FIPS 204's check ||ct0|| < γ2 cannot fail for ML-DSA-65: c has τ
    /// coefficients ±1 and |t0| <= 2^12, so |ct0| <= τ 2^12 = 200704, below
    /// γ2 = 261888 (it can for ML-DSA-44). So no test can see the check
    /// go (mldsa-1's mutations); it stays, as the standard writes it.
    #[test]
    fn the_ct0_check_cannot_fail() {
        assert!(TAU as u32 * (1 << (D - 1)) < GAMMA2);
        let (key, _) = keypair(&[3; 32]);
        let expanded = Expanded::new(&key);
        let mut work = Work::new();
        let mut signature = [0u8; SIG];
        for kappa in 0..10u16 {
            attempt(&expanded, &mut work, &[4; 64], &[5; 64], kappa * L as u16, &mut signature);
            assert_eq!(exceeds(&work.polys[CT0_AT..CT0_AT + K], TAU as u32 * (1 << (D - 1)) + 1), 0);
        }
    }

    #[test]
    fn arithmetic() {
        for (a, b) in [(0, 0), (Q - 1, Q - 1), (1, Q - 1), (4_000_000, 5_000_000), (12345, 678910)] {
            assert_eq!(u64::from(mul(a, b)), u64::from(a) * u64::from(b) % u64::from(Q));
            assert_eq!(add(a, b), (a + b) % Q);
            assert_eq!(sub(a, b), (a + Q - b) % Q);
        }
        for v in [-(Q as i32 - 1) / 2, -1, 0, 1, (Q as i32 - 1) / 2] {
            assert_eq!(centered(from_centered(v)), v);
        }
        assert_eq!(centered((Q + 1) / 2), -(Q as i32 - 1) / 2);
    }

    /// Decompose and Power2Round against FIPS 204's definitions, for
    /// every r mod q.
    #[test]
    fn rounding_for_every_value() {
        let two_gamma2 = 2 * GAMMA2 as i64;
        for r in 0..Q {
            let (r1, r0) = decompose(r);
            // r0 = r mod± 2γ2, and r1 = (r - r0) / 2γ2, except at q - 1.
            let mut expected0 = i64::from(r) % two_gamma2;
            if expected0 > two_gamma2 / 2 {
                expected0 -= two_gamma2;
            }
            let (expected1, expected0) = if i64::from(r) - expected0 == i64::from(Q) - 1 {
                (0, expected0 - 1)
            } else {
                ((i64::from(r) - expected0) / two_gamma2, expected0)
            };
            assert_eq!((i64::from(r1), i64::from(r0)), (expected1, expected0), "decompose({r})");
            let (t1, t0) = power2round(r);
            let t0 = centered(t0);
            assert!(t0 > -(1 << 12) && t0 <= 1 << 12, "power2round({r})");
            assert_eq!(i64::from(t1) * 8192 + i64::from(t0), i64::from(r));
        }
    }

    /// UseHint(MakeHint(z, r), r) = HighBits(r + z) for small z.
    #[test]
    fn hints() {
        for r in (0..Q).step_by(997) {
            for z in [-(GAMMA2 as i32), -1000, -1, 0, 1, 1000, GAMMA2 as i32] {
                let z = from_centered(z);
                let high_with = decompose(add(r, z)).0;
                let hint = decompose(r).0 != high_with;
                assert_eq!(use_hint(hint, r), high_with, "r {r} z {z}");
            }
        }
    }

    #[test]
    fn ntt_is_a_negacyclic_product() {
        let f: Poly = core::array::from_fn(|i| (i as u32 * 7919 + 3) % Q);
        let g: Poly = core::array::from_fn(|i| (i as u32 * 104_729 + 11) % Q);
        let mut expected = ZERO;
        for i in 0..N {
            for j in 0..N {
                let term = mul(f[i], g[j]);
                if i + j < N {
                    expected[i + j] = add(expected[i + j], term);
                } else {
                    expected[i + j - N] = sub(expected[i + j - N], term);
                }
            }
        }
        let (mut f_hat, mut g_hat) = (f, g);
        ntt(&mut f_hat);
        ntt(&mut g_hat);
        assert_eq!(product(&f_hat, &g_hat), expected);
        inverse_ntt(&mut f_hat);
        assert_eq!(f_hat, f);
    }

    #[test]
    fn packing() {
        let f: Poly = core::array::from_fn(|i| (i as u32 * 31) % 1024);
        let mut bytes = [0u8; 320];
        pack(&f, 10, &mut bytes);
        assert_eq!(unpack(&bytes, 10), f);
        let s: Poly = core::array::from_fn(|i| from_centered(i as i32 % 9 - 4));
        let mut bytes = [0u8; 128];
        pack_signed(&s, 4, ETA, &mut bytes);
        assert_eq!(unpack_signed(&bytes, 4, ETA), s);
    }

    #[test]
    fn signs_and_verifies() {
        let (key, public) = keypair(&[7; 32]);
        assert_eq!(key.public_key(), public);
        assert_eq!(alloc::format!("{key:?}"), "SigningKey(..)");
        let signature = sign(&key, b"message", b"context", &[9; 32]).unwrap();
        assert!(verify(&public, b"message", b"context", &signature));
        assert!(!verify(&public, b"message", b"other", &signature));
        assert!(!verify(&public, b"massage", b"context", &signature));
        // Deterministic: the same each time; hedged: not.
        assert_eq!(sign_deterministic(&key, b"m", b"").unwrap(), sign_deterministic(&key, b"m", b"").unwrap());
        assert_ne!(sign(&key, b"m", b"", &[1; 32]).unwrap(), sign(&key, b"m", b"", &[2; 32]).unwrap());
        // Contexts: 255 bytes is the most.
        assert!(sign(&key, b"m", &[0; 256], &[0; 32]).is_none());
        let signature = sign(&key, b"m", &[3; 255], &[0; 32]).unwrap();
        assert!(verify(&public, b"m", &[3; 255], &signature));
        assert!(!verify(&public, b"m", &[3; 256], &signature));
        // HashML-DSA: the digest's length is the hash's.
        let digest = crate::sha2::sha256(b"m");
        let signature = sign_prehashed(&key, PreHash::Sha256, &digest, b"", &[0; 32]).unwrap();
        assert!(verify_prehashed(&public, PreHash::Sha256, &digest, b"", &signature));
        assert!(!verify_prehashed(&public, PreHash::Sha3_256, &digest, b"", &signature));
        assert!(!verify(&public, &digest, b"", &signature));
        assert!(sign_prehashed(&key, PreHash::Sha512, &digest, b"", &[0; 32]).is_none());
        assert!(!verify_prehashed(&public, PreHash::Sha512, &digest, b"", &signature));
        assert!(!verify_prehashed(&public, PreHash::Sha256, &digest, &[0; 256], &signature));
        for hash in [PreHash::Sha224, PreHash::Sha384, PreHash::Sha512_224, PreHash::Sha512_256, PreHash::Sha3_224, PreHash::Sha3_384, PreHash::Sha3_512, PreHash::Shake128, PreHash::Shake256] {
            let digest = vec![5u8; hash.length()];
            let signature = sign_prehashed(&key, hash, &digest, b"", &[0; 32]).unwrap();
            assert!(verify_prehashed(&public, hash, &digest, b"", &signature), "{hash:?}");
        }
    }

    #[test]
    fn refuses_bad_keys_and_hints() {
        let (key, public) = keypair(&[8; 32]);
        let mut bytes = *key.as_bytes();
        assert!(SigningKey::from_bytes(&bytes).is_some());
        bytes[128] |= 0x0f;
        assert!(SigningKey::from_bytes(&bytes).is_none());
        let mut bytes = *key.as_bytes();
        bytes[128 + S_BYTES - 1] |= 0x90;
        assert!(SigningKey::from_bytes(&bytes).is_none());

        let signature = sign_internal(&key, b"m'", &[0; 32]);
        assert!(verify_internal(&public, b"m'", &signature));
        let at = CTILDE + 640 * L;
        let count = usize::from(signature[at + OMEGA + K - 1]);
        // A count that goes back, past ω, indices not increasing, and a
        // byte after the last that is not zero.
        let mut bad = signature;
        bad[at + OMEGA] = 1;
        bad[at + OMEGA + 1] = 0;
        assert!(!verify_internal(&public, b"m'", &bad));
        let mut bad = signature;
        bad[at + OMEGA + K - 1] = OMEGA as u8 + 1;
        assert!(!verify_internal(&public, b"m'", &bad));
        if count < OMEGA {
            let mut bad = signature;
            bad[at + OMEGA - 1] = 1;
            assert!(!verify_internal(&public, b"m'", &bad));
        }
        if count >= 2 {
            let mut bad = signature;
            bad.swap(at, at + 1);
            let first_row = usize::from(signature[at + OMEGA]);
            assert!(first_row < 2 || !verify_internal(&public, b"m'", &bad));
        }
        // z too big: γ1 - β.
        let mut bad = signature;
        bad[CTILDE..CTILDE + 3].copy_from_slice(&[0, 0, 0]);
        assert!(!verify_internal(&public, b"m'", &bad));
    }

    #[test]
    fn an_attempt_alone() {
        let (key, _) = keypair(&[9; 32]);
        let accepted = (0..20u16).filter(|&kappa| sign_attempt(&key, &[1; 64], &[2; 64], kappa * L as u16)).count();
        assert!(accepted > 0 && accepted < 20, "{accepted}");
        let (again, public) = keygen_from_secrets(&key.as_bytes()[..32].try_into().unwrap(), &key.as_bytes()[32..64].try_into().unwrap(), &key.as_bytes()[128..128 + S_BYTES].try_into().unwrap());
        assert_eq!(again.as_bytes(), key.as_bytes());
        assert_eq!(public, key.public_key());
    }
}
