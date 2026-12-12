//! ML-KEM-768 and ML-DSA-65, each build of mlkem-native and mldsa-native
//! this CPU can run, timed (pq-avx2-1): keypair, encapsulate and
//! decapsulate; keypair, sign and verify. The median of ROUNDS (default
//! 2000; an argument changes it), in microseconds - with ours beside
//! them for scale.
//!
//!   cargo run --release --features audited --example pq_speed [ROUNDS]

use std::time::Instant;

use crypto::audited::{avx2_usable, AuditedOn, AVX2, BASELINE};
use crypto::{Ours, Suite};

fn median(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
    samples[samples.len() / 2]
}

fn time(rounds: usize, mut f: impl FnMut(usize)) -> f64 {
    for i in 0..rounds / 10 + 1 {
        f(i);
    }
    median(
        (0..rounds)
            .map(|i| {
                let start = Instant::now();
                f(i);
                start.elapsed().as_secs_f64() * 1e6
            })
            .collect(),
    )
}

fn row<S: Suite>(rounds: usize) -> [f64; 6] {
    let seed = |i: usize| -> [u8; 64] { core::array::from_fn(|j| (i * 31 + j) as u8) };
    let (dk, ek) = S::mlkem768_keypair(&seed(1));
    let (_, ciphertext) = S::mlkem768_encapsulate(&ek, &[2; 32]).unwrap();
    let (key, public) = S::mldsa65_keypair(&[3; 32]);
    let message = [4u8; 64];
    let signature = S::mldsa65_sign(&key, &message, b"", &[5; 32]).unwrap();
    [
        time(rounds, |i| {
            std::hint::black_box(S::mlkem768_keypair(&seed(i)));
        }),
        time(rounds, |i| {
            let _ = std::hint::black_box(S::mlkem768_encapsulate(&ek, &[i as u8; 32]));
        }),
        time(rounds, |_| {
            std::hint::black_box(S::mlkem768_decapsulate(&dk, &ciphertext));
        }),
        time(rounds, |i| {
            std::hint::black_box(S::mldsa65_keypair(&[i as u8; 32]));
        }),
        // A different rnd each time: ML-DSA's signing loops a varying
        // number of times, and the median is over those.
        time(rounds, |i| {
            let _ = std::hint::black_box(S::mldsa65_sign(&key, &message, b"", &[i as u8; 32]));
        }),
        time(rounds, |_| {
            let _ = std::hint::black_box(S::mldsa65_verify(&public, &message, b"", &signature));
        }),
    ]
}

fn main() {
    let rounds = std::env::args().nth(1).and_then(|r| r.parse().ok()).unwrap_or(2000);
    println!("median of {rounds}, microseconds");
    println!("| | ML-KEM keypair | encaps | decaps | ML-DSA keypair | sign | verify |");
    println!("|---|---|---|---|---|---|---|");
    let print = |name: &str, r: [f64; 6]| println!("| {name} | {:.1} | {:.1} | {:.1} | {:.1} | {:.1} | {:.1} |", r[0], r[1], r[2], r[3], r[4], r[5]);
    let baseline = row::<AuditedOn<BASELINE>>(rounds);
    print(crypto::audited::AuditedOn::<BASELINE>::NAME, baseline);
    if avx2_usable() {
        let avx2 = row::<AuditedOn<AVX2>>(rounds);
        print(AuditedOn::<AVX2>::NAME, avx2);
        let ratio: Vec<String> = (0..6).map(|i| format!("{:.1}x", baseline[i] / avx2[i])).collect();
        println!("| AVX2 faster by | {} |", ratio.join(" | "));
    } else {
        println!("(no AVX2 here: its build not timed)");
    }
    print(Ours::NAME, row::<Ours>(rounds / 4 + 1));
}
