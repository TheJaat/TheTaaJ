//! constant_time - does the time a secret-dependent function takes say
//! anything about the secret? (K179). dudect's method (Reparaz, Balasch
//! and Verbauwhede, 2017): run the function many times, each time with
//! either a fixed secret (all zeros) or a random one, the two classes
//! interleaved at random, and time every call. If the time does not
//! depend on the secret, the two classes' times are samples of one
//! distribution, and Welch's t-test says so: |t| stays small. A leak
//! makes |t| grow with the number of samples.
//!
//!   cargo run --release --features audited --example constant_time [SECONDS [WORDS]]
//!
//! SECONDS (default 2) is each function's budget; with WORDS, only the
//! rows whose name holds them are run (the control always), as
//! `constant_time 20 ecdsa-keyd-1` for one step's rows. The times are the
//! CPU's cycle counter where there is one (x86_64's `rdtsc`), else the
//! clock in nanoseconds. As dudect does, the test is also run on only the
//! fastest calls (below several percentiles): noise from interrupts and
//! the other programs lands in the slow tail, and a leak often shows
//! better without it. The biggest |t| of those is reported.
//!
//! |t| above 10: it leaks. 4.5 to 10: perhaps - run it longer. Below 4.5:
//! no leak seen in this many samples - which is evidence, not proof.
//! A deliberately leaky comparison is the first row: the control, to
//! show the method sees a leak when there is one.

use std::time::{Duration, Instant};

#[cfg(target_arch = "x86_64")]
use crypto::audited::AVX2;
use crypto::audited::{AuditedOn, BASELINE};
use crypto::{Audited, Ours, Suite};

/// mlkem-native's polynomial (mlkem-2): 256 coefficients, aligned to 32.
#[repr(C, align(32))]
struct Poly([i16; 256]);

/// mldsa-native's polynomial (mldsa-2): 256 coefficients, aligned to 32;
/// its vectors of l = 5 and k = 6 of them, and its matrix A, k rows of l.
#[repr(C, align(32))]
#[derive(Clone, Copy)]
struct Poly32([i32; 256]);
type VecL = [Poly32; 5];
type VecK = [Poly32; 6];
type Matrix = [VecL; 6];

/// mlkem-native's and mldsa-native's own functions under the audited
/// suite, for timing the secret halves its API does not reach alone (ML-KEM's key
/// generation; one ML-DSA signing attempt; ML-DSA's key generation,
/// below): in libtaaj_audited.a, named by crypto/c/mlkem_config.h and
/// mldsa_config.h - one set for each build (pq-avx2-1: the baseline, and
/// on x86_64 the AVX2 build, whose polynomials in the NTT domain have
/// their own order, so a build's functions are used only with each other).
struct Native {
    poly_getnoise_eta1_4x: unsafe extern "C" fn(*mut Poly, *mut Poly, *mut Poly, *mut Poly, *const u8, u8, u8, u8, u8),
    polyvec_ntt: unsafe extern "C" fn(*mut [Poly; 3]),
    polyvec_matrix_expand_eager: unsafe extern "C" fn(*mut Matrix, *const u8),
    polyvecl_uniform_gamma1: unsafe extern "C" fn(*mut VecL, *const u8, u16),
    polyvec_matrix_pointwise_montgomery_yvec_eager: unsafe extern "C" fn(*mut VecK, *mut Matrix, *const VecL, *mut VecL),
    polyvec_matrix_pointwise_montgomery_row_eager: unsafe extern "C" fn(*mut Poly32, *mut Matrix, *const VecL, u32),
    polyveck_caddq: unsafe extern "C" fn(*mut VecK),
    polyveck_decompose_pack_w1: unsafe extern "C" fn(*mut u8, *mut VecK, *mut Poly32),
    polyvecl_ntt: unsafe extern "C" fn(*mut VecL),
    polyveck_invntt_tomont: unsafe extern "C" fn(*mut VecK),
    poly_challenge: unsafe extern "C" fn(*mut Poly32, *const u8),
    poly_ntt: unsafe extern "C" fn(*mut Poly32),
    poly_pointwise_montgomery: unsafe extern "C" fn(*mut Poly32, *const Poly32),
    poly_invntt_tomont: unsafe extern "C" fn(*mut Poly32),
    poly_add: unsafe extern "C" fn(*mut Poly32, *const Poly32),
    poly_reduce: unsafe extern "C" fn(*mut Poly32),
    poly_chknorm: unsafe extern "C" fn(*const Poly32, i32) -> u32,
    poly_power2round: unsafe extern "C" fn(*mut Poly32, *mut Poly32, *const Poly32),
}

/// A build's functions, by its two prefixes.
macro_rules! native {
    ($name:ident, $kem:literal, $dsa:literal) => {
        static $name: Native = {
            extern "C" {
                #[link_name = concat!($kem, "poly_getnoise_eta1_4x")]
                fn poly_getnoise_eta1_4x(r0: *mut Poly, r1: *mut Poly, r2: *mut Poly, r3: *mut Poly, seed: *const u8, n0: u8, n1: u8, n2: u8, n3: u8);
                #[link_name = concat!($kem, "polyvec_ntt")]
                fn polyvec_ntt(r: *mut [Poly; 3]);
                #[link_name = concat!($dsa, "polyvec_matrix_expand_eager")]
                fn polyvec_matrix_expand_eager(a: *mut Matrix, rho: *const u8);
                #[link_name = concat!($dsa, "polyvecl_uniform_gamma1")]
                fn polyvecl_uniform_gamma1(y: *mut VecL, seed: *const u8, kappa: u16);
                #[link_name = concat!($dsa, "polyvec_matrix_pointwise_montgomery_yvec_eager")]
                fn polyvec_matrix_pointwise_montgomery_yvec_eager(w: *mut VecK, a: *mut Matrix, y: *const VecL, scratch: *mut VecL);
                #[link_name = concat!($dsa, "polyvec_matrix_pointwise_montgomery_row_eager")]
                fn polyvec_matrix_pointwise_montgomery_row_eager(row: *mut Poly32, a: *mut Matrix, v: *const VecL, i: u32);
                #[link_name = concat!($dsa, "polyveck_caddq")]
                fn polyveck_caddq(v: *mut VecK);
                #[link_name = concat!($dsa, "polyveck_decompose_pack_w1")]
                fn polyveck_decompose_pack_w1(w1: *mut u8, v0: *mut VecK, scratch: *mut Poly32);
                #[link_name = concat!($dsa, "polyvecl_ntt")]
                fn polyvecl_ntt(v: *mut VecL);
                #[link_name = concat!($dsa, "polyveck_invntt_tomont")]
                fn polyveck_invntt_tomont(v: *mut VecK);
                #[link_name = concat!($dsa, "poly_challenge")]
                fn poly_challenge(c: *mut Poly32, seed: *const u8);
                #[link_name = concat!($dsa, "poly_ntt")]
                fn poly_ntt(a: *mut Poly32);
                #[link_name = concat!($dsa, "poly_pointwise_montgomery")]
                fn poly_pointwise_montgomery(a: *mut Poly32, b: *const Poly32);
                #[link_name = concat!($dsa, "poly_invntt_tomont")]
                fn poly_invntt_tomont(a: *mut Poly32);
                #[link_name = concat!($dsa, "poly_add")]
                fn poly_add(r: *mut Poly32, b: *const Poly32);
                #[link_name = concat!($dsa, "poly_reduce")]
                fn poly_reduce(a: *mut Poly32);
                #[link_name = concat!($dsa, "poly_chknorm")]
                fn poly_chknorm(a: *const Poly32, bound: i32) -> u32;
                #[link_name = concat!($dsa, "poly_power2round")]
                fn poly_power2round(a1: *mut Poly32, a0: *mut Poly32, a: *const Poly32);
            }
            Native {
                poly_getnoise_eta1_4x,
                polyvec_ntt,
                polyvec_matrix_expand_eager,
                polyvecl_uniform_gamma1,
                polyvec_matrix_pointwise_montgomery_yvec_eager,
                polyvec_matrix_pointwise_montgomery_row_eager,
                polyveck_caddq,
                polyveck_decompose_pack_w1,
                polyvecl_ntt,
                polyveck_invntt_tomont,
                poly_challenge,
                poly_ntt,
                poly_pointwise_montgomery,
                poly_invntt_tomont,
                poly_add,
                poly_reduce,
                poly_chknorm,
                poly_power2round,
            }
        };
    };
}
native!(BASELINE_NATIVE, "taaj_mlkem_", "taaj_mldsa_");
#[cfg(target_arch = "x86_64")]
native!(AVX2_NATIVE, "taaj_mlkem_avx2_", "taaj_mldsa_avx2_");

/// Polynomials with coefficients in -4..=3 (η = 4 allows -4..=4), from a
/// secret's SHAKE256 - for s1 and s2, without ExpandS's rejection.
fn small<const N: usize>(secret: &[u8; 32]) -> [Poly32; N] {
    let mut bytes = vec![0u8; N * 256];
    crypto::sha3::shake256(&[secret], &mut bytes);
    core::array::from_fn(|i| Poly32(core::array::from_fn(|j| i32::from(bytes[i * 256 + j] & 7) - 4)))
}

/// A cycle count, or nanoseconds.
#[inline(always)]
fn now() -> u64 {
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY: rdtsc reads a counter; lfence keeps it in order with
        // the code around it.
        unsafe {
            core::arch::x86_64::_mm_lfence();
            let t = core::arch::x86_64::_rdtsc();
            core::arch::x86_64::_mm_lfence();
            t
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        use std::sync::OnceLock;
        static START: OnceLock<Instant> = OnceLock::new();
        START.get_or_init(Instant::now).elapsed().as_nanos() as u64
    }
}

/// SplitMix64.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

/// Welch's t for two samples.
fn welch(a: &[u64], b: &[u64]) -> f64 {
    let stats = |x: &[u64]| {
        let n = x.len() as f64;
        let mean = x.iter().map(|&v| v as f64).sum::<f64>() / n;
        let variance = x.iter().map(|&v| (v as f64 - mean).powi(2)).sum::<f64>() / (n - 1.0);
        (n, mean, variance)
    };
    let ((na, ma, va), (nb, mb, vb)) = (stats(a), stats(b));
    let spread = (va / na + vb / nb).sqrt();
    if spread == 0.0 {
        0.0
    } else {
        (ma - mb) / spread
    }
}

/// The biggest |t|: all the samples, and those below each percentile.
fn biggest_t(times: &[(u8, u64)]) -> f64 {
    let mut sorted: Vec<u64> = times.iter().map(|&(_, t)| t).collect();
    sorted.sort_unstable();
    let mut biggest = 0f64;
    for percentile in [100, 99, 95, 90, 75, 50] {
        let limit = sorted[(sorted.len() - 1) * percentile / 100];
        let class = |c: u8| times.iter().filter(|&&(k, t)| k == c && t <= limit).map(|&(_, t)| t).collect::<Vec<_>>();
        let (fixed, random) = (class(0), class(1));
        if fixed.len() > 100 && random.len() > 100 {
            biggest = biggest.max(welch(&fixed, &random).abs());
        }
    }
    biggest
}

/// Times `function` on secrets of each class until `budget` is spent.
fn measure(what: &str, suite: &str, budget: Duration, mut function: impl FnMut(&[u8; 32])) {
    if let Some(words) = std::env::args().nth(2) {
        if !what.contains(&words) && !what.starts_with("control") {
            return;
        }
    }
    let mut random = Random(0x179);
    let mut times: Vec<(u8, u64)> = Vec::new();
    let start = Instant::now();
    // In rounds of 1000: the inputs made first, so that making them is
    // not in what is timed.
    while start.elapsed() < budget {
        let round: Vec<(u8, [u8; 32])> = (0..1000)
            .map(|_| {
                let class = (random.next() & 1) as u8;
                let secret = if class == 0 { [0u8; 32] } else { core::array::from_fn(|_| random.next() as u8) };
                (class, secret)
            })
            .collect();
        for (class, secret) in &round {
            let secret = core::hint::black_box(secret);
            let before = now();
            function(secret);
            let after = now();
            times.push((*class, after - before));
        }
    }
    let t = biggest_t(&times);
    let verdict = if t > 10.0 {
        "**leaks**"
    } else if t > 4.5 {
        "perhaps: run it longer"
    } else {
        "no leak seen"
    };
    println!("| {what} | {suite} | {} | {t:.1} | {verdict} |", times.len());
}

/// The control: a comparison that stops at the first difference. The
/// fixed secret (zeros) matches the public value all the way; a random
/// one, at once. It must show as a leak.
#[inline(never)]
fn early_exit_equal(a: &[u8], b: &[u8]) -> bool {
    for (x, y) in a.iter().zip(b) {
        if x != y {
            return false;
        }
    }
    true
}

fn suite<S: Suite>(budget: Duration, name: &str) {
    let message = [7u8; 64];
    let mut sink = 0u8;
    measure("HMAC-SHA-256, the key", name, budget, |key| sink ^= S::hmac_sha256(key, &message)[0]);
    measure("HMAC-SHA-512, the key (k180-1)", name, budget, |key| sink ^= S::hmac_sha512(key, &message)[0]);
    measure("BLAKE2b keyed, the key", name, budget, |key| {
        let mut out = [0u8; 32];
        let _ = S::blake2b(&mut out, key, &message);
        sink ^= out[0];
    });
    measure("BLAKE2s keyed, the key (k180-2)", name, budget, |key| {
        let mut out = [0u8; 32];
        let _ = S::blake2s(&mut out, key, &message);
        sink ^= out[0];
    });
    measure("ChaCha20-Poly1305 seal, the key", name, budget, |key| {
        let mut data = message;
        sink ^= S::chacha20poly1305_seal(key, &[1; 12], b"ad", &mut data)[0];
    });
    measure("ChaCha20 (Bernstein's, ssh-1), the key", name, budget, |key| {
        let mut data = message;
        S::chacha20_djb_xor(key, &[1; 8], 1, &mut data);
        sink ^= data[0];
    });
    measure("Poly1305 (ssh-1), the key", name, budget, |key| sink ^= S::poly1305(key, &message)[0]);
    measure("AES-128-GCM seal, the key", name, budget, |key| {
        let mut data = message;
        sink ^= S::aes_gcm_seal(&key[..16], &[1; 12], b"ad", &mut data).map_or(0, |t| t[0]);
    });
    measure("AES-256-GCM seal, the key", name, budget, |key| {
        let mut data = message;
        sink ^= S::aes_gcm_seal(key, &[1; 12], b"ad", &mut data).map_or(0, |t| t[0]);
    });
    // Over 1 KiB too: past 64 bytes, whole groups of blocks go to the
    // CPU's vector routines (AVX2 or Neon ChaCha20, 8-block AES-GCM;
    // crypto-fast-1), which 64 bytes do not reach.
    let long = [7u8; 1024];
    measure("ChaCha20-Poly1305 seal over 1 KiB, the key (crypto-fast-1)", name, budget, |key| {
        let mut data = long;
        sink ^= S::chacha20poly1305_seal(key, &[1; 12], b"ad", &mut data)[0];
    });
    measure("Poly1305 over 1 KiB, the key (crypto-fast-2)", name, budget, |key| sink ^= S::poly1305(key, &long)[0]);
    measure("AES-256-GCM seal over 1 KiB, the key (crypto-fast-1)", name, budget, |key| {
        let mut data = long;
        sink ^= S::aes_gcm_seal(key, &[1; 12], b"ad", &mut data).map_or(0, |t| t[0]);
    });
    measure("X25519, the scalar", name, budget, |scalar| sink ^= S::x25519(scalar, &[9; 32])[0]);
    measure("Ed25519 sign, the seed", name, budget, |seed| sink ^= S::ed25519_sign(seed, &message)[0]);
    // P-256 (k180-1). A scalar of zeros is refused at once, which would
    // time as a leak that is none: its first byte is 0x7f in both
    // classes, so each is a scalar from 1 to n - 1, the fixed one with
    // nearly every bit clear.
    let peer = crypto::ecdsa::public_p256(&[0x42; 32]).expect("a key");
    let scalar = |secret: &[u8; 32]| {
        let mut scalar = *secret;
        scalar[0] = 0x7f;
        scalar
    };
    measure("P-256 ECDH, the secret (k180-1)", name, budget, |secret| {
        sink ^= S::p256_ecdh(&scalar(secret), &peer).map_or(0, |shared| shared[0]);
    });
    measure("ECDSA P-256 sign, the private key (k180-1)", name, budget, |secret| {
        sink ^= S::ecdsa_p256_sign(&scalar(secret), &[3; 32], crypto::rsa::Digest::Sha256).map_or(0, |signature| signature[0]);
    });
    // keyd's P-256 public key (ecdsa-keyd-1): d G through p256_mul.
    let g = crypto::ecdsa::public_p256(&{
        let mut one = [0u8; 32];
        one[31] = 1;
        one
    })
    .expect("G");
    measure("P-256 public key d G, the private key (ecdsa-keyd-1)", name, budget, |secret| {
        sink ^= S::p256_mul(&g, &scalar(secret)).map_or(0, |point| point[0]);
    });
    core::hint::black_box(sink);
}

fn main() {
    let seconds: f64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(2.0);
    let budget = Duration::from_secs_f64(seconds);
    println!("| Function, what is secret | Suite | Samples | max \\|t\\| | Verdict |");
    println!("|---|---|---|---|---|");
    let public = [0u8; 32];
    measure("control: a comparison that stops early, the value compared", "-", budget, |secret| {
        core::hint::black_box(early_exit_equal(secret, &public));
    });
    measure("ct::equal, the value compared", "ours", budget, |secret| {
        core::hint::black_box(crypto::ct::equal(secret, &public));
    });
    measure("Poly1305, the key", "ours", budget, |key| {
        core::hint::black_box(crypto::poly1305::poly1305(key, &[3; 64]));
    });
    // keyd's P-256 keys (ecdsa-keyd-1): every new, imported and opened
    // key's range is asked (from_bytes_checked), and a derived key's 48
    // bytes are mapped into 1 to n - 1 (from_wide_nonzero, FIPS 186-5's
    // A.2.1). The fixed class (zeros) is out of range, the random one in
    // it: the answer differs, the time must not. The 48 bytes are the 32
    // secret ones and their first 16 again.
    measure("P-256 private key range check, the key (ecdsa-keyd-1)", "ours", budget, |secret| {
        core::hint::black_box(crypto::p256::Scalar::from_bytes_checked(secret).1);
    });
    measure("P-256 key from 48 bytes of HKDF (A.2.1), the bytes (ecdsa-keyd-1)", "ours", budget, |secret| {
        let wide: [u8; 48] = core::array::from_fn(|i| secret[i % 32]);
        core::hint::black_box(crypto::p256::Scalar::from_wide_nonzero(&wide).to_bytes());
    });
    // ML-KEM-768 (mlkem-1), ours. Decapsulation's secret
    // is whether the ciphertext was valid (the Fujisaki-Okamoto
    // transform's comparison and choice): the fixed class decapsulates
    // the ciphertext made for the key; the random class, it with the 32
    // random bytes XORed into its start - the implicit rejection.
    let (dk, ek) = crypto::mlkem::keypair(&[5; 64]);
    let (_, ciphertext) = crypto::mlkem::encapsulate(&ek, &[6; 32]).unwrap();
    measure("ML-KEM-768 decapsulate, whether the ciphertext is valid", "ours", budget, |change| {
        let mut c = ciphertext;
        for (byte, x) in c.iter_mut().zip(change) {
            *byte ^= x;
        }
        core::hint::black_box(crypto::mlkem::decapsulate(&dk, core::hint::black_box(&c)));
    });
    // Key generation's secret is σ. Its time depends on ρ, which the
    // encapsulation key publishes: sampling the matrix A from ρ is
    // rejection sampling, a varying number of SHAKE128 blocks - as in
    // every ML-KEM. Timed from d, that dependence shows as a "leak" of d
    // (|t| in the hundreds; mlkem-1's journal), and with ρ fixed it is
    // gone. So ρ is held fixed and σ is the secret.
    measure("ML-KEM-768 keypair, σ (ρ public, fixed)", "ours", budget, |sigma| {
        core::hint::black_box(crypto::mlkem::keygen_expanded(&[5; 32], sigma, &[6; 32]));
    });
    measure("ML-KEM-768 encapsulate, the randomness m", "ours", budget, |m| {
        core::hint::black_box(crypto::mlkem::encapsulate(&ek, m));
    });
    // ML-DSA-65 (mldsa-1). Signing's secret path is one attempt: y from
    // ρ'' (the secret here, with the key fixed), w, c, z = y + cs1, w -
    // cs2, ct0, the hints and the four checks folded into one bit. The
    // number of attempts is what FIPS 204 lets leak (accept or reject), so
    // one attempt is timed alone - without the loop, and without encoding
    // an accepted signature, which only an accepted one does.
    let (signing, _) = crypto::mldsa::keypair(&[8; 32]);
    measure("ML-DSA-65 sign, one attempt: ρ'' (y, z, the checks)", "ours", budget, |secret| {
        let rho2: [u8; 64] = core::array::from_fn(|i| secret[i % 32]);
        core::hint::black_box(crypto::mldsa::sign_attempt(&signing, &[9; 64], &rho2, 0));
    });
    // Key generation's secret is s1 and s2. Their sampling from ρ' is
    // rejection (nibbles above 2η refused), whose count says nothing about
    // the values kept; the rest - t = A s1 + s2, Power2Round, the
    // encodings - is timed here from s1 and s2 made from the secret (two
    // nibbles of 0..=7 a byte), ρ fixed.
    measure("ML-DSA-65 keypair after ExpandS: s1, s2 (ρ fixed)", "ours", budget, |secret| {
        let mut s = [0u8; 1408];
        crypto::sha3::shake256(&[secret], &mut s);
        for byte in s.iter_mut() {
            *byte &= 0x77;
        }
        core::hint::black_box(crypto::mldsa::keygen_from_secrets(&[1; 32], &[2; 32], &s));
    });
    // The same through the audited suite (mlkem-2, mldsa-2): each build
    // of mlkem-native and mldsa-native this CPU can run (pq-avx2-1).
    audited_pq::<BASELINE>(budget, &BASELINE_NATIVE);
    #[cfg(target_arch = "x86_64")]
    if crypto::audited::avx2_usable() {
        audited_pq::<AVX2>(budget, &AVX2_NATIVE);
    } else {
        println!("| (mlkem-native's and mldsa-native's AVX2 build: no AVX2 here) | - | - | - | - |");
    }
    // Ours on the CPU's own instructions where it has them (K181:
    // AES-NI, PCLMULQDQ, SHA-NI, SHA512), then on the portable code.
    let engine = crypto::hw::features().describe();
    if engine != "portable" {
        suite::<Ours>(budget, &format!("ours ({engine})"));
    }
    crypto::hw::set_portable(true);
    suite::<Ours>(budget, "ours (portable)");
    crypto::hw::set_portable(false);
    suite::<Audited>(budget, Audited::NAME);
}

/// mlkem-native's and mldsa-native's rows: build `B` of the audited
/// suite, and the same build's own functions `n`.
fn audited_pq<const B: u8>(budget: Duration, n: &Native) {
    let suite = AuditedOn::<B>::NAME;
    let (dk, ek) = AuditedOn::<B>::mlkem768_keypair(&[5; 64]);
    let (_, ciphertext) = AuditedOn::<B>::mlkem768_encapsulate(&ek, &[6; 32]).unwrap();
    measure("ML-KEM-768 decapsulate, whether the ciphertext is valid", suite, budget, |change| {
        let mut c = ciphertext;
        for (byte, x) in c.iter_mut().zip(change) {
            *byte ^= x;
        }
        core::hint::black_box(AuditedOn::<B>::mlkem768_decapsulate(&dk, core::hint::black_box(&c)));
    });
    // mlkem-native's API takes d, not ρ and σ: so its key generation's
    // secret half is timed in its own functions - s and e sampled from σ
    // (four polynomials at a time, as its key generation does), and s's
    // NTT.
    measure("ML-KEM-768 keypair, σ (noise sampling and NTT)", suite, budget, |sigma| {
        let mut v = [Poly([0; 256]), Poly([0; 256]), Poly([0; 256])];
        let mut e = Poly([0; 256]);
        // SAFETY: four distinct polynomials and a 32-byte seed, as it takes.
        unsafe {
            let [a, b, c] = &mut v;
            (n.poly_getnoise_eta1_4x)(a, b, c, &mut e, sigma.as_ptr(), 0, 1, 2, 3);
            (n.polyvec_ntt)(&mut v);
        }
        core::hint::black_box((&v, &e));
    });
    measure("ML-KEM-768 encapsulate, the randomness m", suite, budget, |m| {
        core::hint::black_box(AuditedOn::<B>::mlkem768_encapsulate(&ek, m)).ok();
    });
    // mldsa-native (mldsa-2). Its API signs whole - attempts and all - so
    // one attempt's secret path is timed in its own functions, as its
    // signing calls them, in two halves: y from ρ'' to w1 (ExpandMask, A
    // times y's NTT, Decompose and w1's encoding: what c~ is hashed
    // from); and from s1 to z = y + c s1 and its norm check, the check's
    // result kept, not branched on. What follows z's check - the low bits'
    // and ct0's checks and the hints - mldsa-native branches on, as
    // public once z is accepted (its sign.c; Round 3's 5.5), so they are
    // not timed as secret. A from a fixed ρ, c from a fixed c~.
    let mut matrix = [[Poly32([0; 256]); 5]; 6];
    // SAFETY (for every call below): each pointer is a value of the
    // type the C function takes, of the sizes in its declaration
    // (mldsa_native.h's ML-DSA-65), exclusive where it writes.
    unsafe { (n.polyvec_matrix_expand_eager)(&mut matrix, [1u8; 32].as_ptr()) };
    measure("ML-DSA-65 sign, an attempt's y to w1: ρ'' (ExpandMask, A y, Decompose)", suite, budget, |secret| {
        let rho2: [u8; 64] = core::array::from_fn(|i| secret[i % 32]);
        let mut y = [Poly32([0; 256]); 5];
        let mut scratch = [Poly32([0; 256]); 5];
        let mut w = [Poly32([0; 256]); 6];
        let mut w1 = [0u8; 6 * 128];
        let mut poly = Poly32([0; 256]);
        unsafe {
            (n.polyvecl_uniform_gamma1)(&mut y, rho2.as_ptr(), 0);
            (n.polyvec_matrix_pointwise_montgomery_yvec_eager)(&mut w, &mut matrix, &y, &mut scratch);
            (n.polyveck_caddq)(&mut w);
            (n.polyveck_decompose_pack_w1)(w1.as_mut_ptr(), &mut w, &mut poly);
        }
        core::hint::black_box((&w, &w1));
    });
    let mut c = Poly32([0; 256]);
    let mut y = [Poly32([0; 256]); 5];
    unsafe {
        (n.poly_challenge)(&mut c, [3u8; 48].as_ptr());
        (n.poly_ntt)(&mut c);
        (n.polyvecl_uniform_gamma1)(&mut y, [4u8; 64].as_ptr(), 0);
    }
    measure("ML-DSA-65 sign, an attempt's z and its check: s1 (c, y fixed)", suite, budget, |secret| {
        let mut s1: VecL = small(secret);
        let mut invalid = 0;
        unsafe {
            (n.polyvecl_ntt)(&mut s1);
            for (s, y) in s1.iter().zip(&y) {
                let mut z = c;
                (n.poly_pointwise_montgomery)(&mut z, s);
                (n.poly_invntt_tomont)(&mut z);
                (n.poly_add)(&mut z, y);
                (n.poly_reduce)(&mut z);
                invalid |= (n.poly_chknorm)(&z, (1 << 19) - 196);
            }
        }
        core::hint::black_box(invalid);
    });
    // Its key generation after ExpandS, as ours above: t = A s1 + s2 and
    // Power2Round, from s1 and s2 made from the secret, ρ fixed.
    measure("ML-DSA-65 keypair after ExpandS: s1, s2 (ρ fixed)", suite, budget, |secret| {
        let s: [Poly32; 11] = small(secret);
        let mut s1: VecL = core::array::from_fn(|i| s[i]);
        let s2: VecK = core::array::from_fn(|i| s[5 + i]);
        let mut t = [Poly32([0; 256]); 6];
        let (mut t1, mut t0) = (Poly32([0; 256]), Poly32([0; 256]));
        unsafe {
            (n.polyvecl_ntt)(&mut s1);
            for i in 0..6 {
                (n.polyvec_matrix_pointwise_montgomery_row_eager)(&mut t[i], &mut matrix, &s1, i as u32);
            }
            (n.polyveck_invntt_tomont)(&mut t);
            for (t, s) in t.iter_mut().zip(&s2) {
                (n.poly_add)(t, s);
            }
            (n.polyveck_caddq)(&mut t);
            for t in &t {
                (n.poly_power2round)(&mut t1, &mut t0, t);
                core::hint::black_box((&t1, &t0));
            }
        }
    });
}
