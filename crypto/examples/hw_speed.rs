//! Ours, on the CPU's own instructions (K181, aes-ni-1) and on the
//! portable code: AES-128-GCM and, for comparison, ChaCha20-Poly1305
//! sealing, SHA-256 and SHA-512 - throughput in MB/s over 16 KiB
//! messages, the median of ROUNDS (default 200; an argument changes it).
//!
//!   cargo run --release --example hw_speed [ROUNDS]

use std::time::Instant;

use crypto::{Ours, Suite};

const SIZE: usize = 16 * 1024;

fn throughput(rounds: usize, mut f: impl FnMut(&mut [u8])) -> f64 {
    let mut data = vec![0x5au8; SIZE];
    for _ in 0..rounds / 10 + 1 {
        f(&mut data);
    }
    let mut times: Vec<f64> = (0..rounds)
        .map(|_| {
            let start = Instant::now();
            f(&mut data);
            start.elapsed().as_secs_f64()
        })
        .collect();
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    std::hint::black_box(&data);
    SIZE as f64 / times[rounds / 2] / 1e6
}

fn row(rounds: usize) -> [f64; 4] {
    [
        throughput(rounds, |data| {
            std::hint::black_box(Ours::aes_gcm_seal(&[1; 16], &[2; 12], b"", data).unwrap());
        }),
        throughput(rounds, |data| {
            std::hint::black_box(Ours::chacha20poly1305_seal(&[1; 32], &[2; 12], b"", data));
        }),
        throughput(rounds, |data| {
            std::hint::black_box(Ours::sha256(data));
        }),
        throughput(rounds, |data| {
            std::hint::black_box(Ours::sha512(data));
        }),
    ]
}

fn main() {
    let rounds = std::env::args().nth(1).and_then(|r| r.parse().ok()).unwrap_or(200);
    let engine = crypto::hw::offered().describe();
    println!("median of {rounds}, 16 KiB, MB/s; this CPU: {engine}");
    println!("| Ours on | AES-128-GCM seal | ChaCha20-Poly1305 seal | SHA-256 | SHA-512 |");
    println!("|---|---|---|---|---|");
    crypto::hw::set_portable(true);
    let portable = row(rounds);
    println!("| portable | {:.0} | {:.0} | {:.0} | {:.0} |", portable[0], portable[1], portable[2], portable[3]);
    crypto::hw::set_portable(false);
    if engine != "portable" {
        let hardware = row(rounds);
        println!("| {engine} | {:.0} | {:.0} | {:.0} | {:.0} |", hardware[0], hardware[1], hardware[2], hardware[3]);
        let ratio: Vec<String> = (0..4).map(|i| format!("{:.1}x", hardware[i] / portable[i])).collect();
        println!("| faster by | {} |", ratio.join(" | "));
    }
}
