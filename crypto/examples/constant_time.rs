//! constant_time - does the time a secret-dependent function takes say
//! anything about the secret? (K179). dudect's method (Reparaz, Balasch
//! and Verbauwhede, 2017): run the function many times, each time with
//! either a fixed secret (all zeros) or a random one, the two classes
//! interleaved at random, and time every call. If the time does not
//! depend on the secret, the two classes' times are samples of one
//! distribution, and Welch's t-test says so: |t| stays small. A leak
//! makes |t| grow with the number of samples.
//!
//!   cargo run --release --features audited --example constant_time [SECONDS]
//!
//! SECONDS (default 2) is each function's budget. The times are the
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

use crypto::{Audited, Ours, Suite};

/// mlkem-native's polynomial (mlkem-2): 256 coefficients, aligned to 32.
#[repr(C, align(32))]
struct Poly([i16; 256]);

// mlkem-native's own functions under the audited suite's ML-KEM, for
// timing key generation's secret half (below): in libtaaj_audited.a,
// named by crypto/c/mlkem_config.h.
extern "C" {
    fn taaj_mlkem_poly_getnoise_eta1_4x(r0: *mut Poly, r1: *mut Poly, r2: *mut Poly, r3: *mut Poly, seed: *const u8, n0: u8, n1: u8, n2: u8, n3: u8);
    fn taaj_mlkem_polyvec_ntt(r: *mut [Poly; 3]);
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

fn suite<S: Suite>(budget: Duration) {
    let name = S::NAME;
    let message = [7u8; 64];
    let mut sink = 0u8;
    measure("HMAC-SHA-256, the key", name, budget, |key| sink ^= S::hmac_sha256(key, &message)[0]);
    measure("BLAKE2b keyed, the key", name, budget, |key| {
        let mut out = [0u8; 32];
        let _ = S::blake2b(&mut out, key, &message);
        sink ^= out[0];
    });
    measure("ChaCha20-Poly1305 seal, the key", name, budget, |key| {
        let mut data = message;
        sink ^= S::chacha20poly1305_seal(key, &[1; 12], b"ad", &mut data)[0];
    });
    measure("AES-128-GCM seal, the key", name, budget, |key| {
        let mut data = message;
        sink ^= S::aes_gcm_seal(&key[..16], &[1; 12], b"ad", &mut data).map_or(0, |t| t[0]);
    });
    measure("AES-256-GCM seal, the key", name, budget, |key| {
        let mut data = message;
        sink ^= S::aes_gcm_seal(key, &[1; 12], b"ad", &mut data).map_or(0, |t| t[0]);
    });
    measure("X25519, the scalar", name, budget, |scalar| sink ^= S::x25519(scalar, &[9; 32])[0]);
    measure("Ed25519 sign, the seed", name, budget, |seed| sink ^= S::ed25519_sign(seed, &message)[0]);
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
    // The same through the audited suite (mlkem-2): mlkem-native.
    let (dk, ek) = Audited::mlkem768_keypair(&[5; 64]);
    let (_, ciphertext) = Audited::mlkem768_encapsulate(&ek, &[6; 32]).unwrap();
    measure("ML-KEM-768 decapsulate, whether the ciphertext is valid", "audited", budget, |change| {
        let mut c = ciphertext;
        for (byte, x) in c.iter_mut().zip(change) {
            *byte ^= x;
        }
        core::hint::black_box(Audited::mlkem768_decapsulate(&dk, core::hint::black_box(&c)));
    });
    // mlkem-native's API takes d, not ρ and σ: so its key generation's
    // secret half is timed in its own functions - s and e sampled from σ
    // (four polynomials at a time, as its key generation does), and s's
    // NTT.
    measure("ML-KEM-768 keypair, σ (noise sampling and NTT)", "audited", budget, |sigma| {
        let mut v = [Poly([0; 256]), Poly([0; 256]), Poly([0; 256])];
        let mut e = Poly([0; 256]);
        // SAFETY: four distinct polynomials and a 32-byte seed, as it takes.
        unsafe {
            let [a, b, c] = &mut v;
            taaj_mlkem_poly_getnoise_eta1_4x(a, b, c, &mut e, sigma.as_ptr(), 0, 1, 2, 3);
            taaj_mlkem_polyvec_ntt(&mut v);
        }
        core::hint::black_box((&v, &e));
    });
    measure("ML-KEM-768 encapsulate, the randomness m", "audited", budget, |m| {
        core::hint::black_box(Audited::mlkem768_encapsulate(&ek, m)).ok();
    });
    suite::<Ours>(budget);
    suite::<Audited>(budget);
}
