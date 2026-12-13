//! Timing of the ssh crate's own code on secrets, dudect's method as
//! crypto/examples/constant_time.rs (K179) has it: two classes of secret,
//! all zeros and random, timed in random order; Welch's t between
//! them at several percentiles. Above 10 is a leak; under 4.5, none
//! seen. The cryptography under it has its own rows there; these are
//! the ways this crate uses it: the packet ciphers keyed with the
//! secret, the keys made from K, the exchange hash over K.
//!
//!   cargo run --release --features audited --example constant_time [SECONDS]
//!
//! K here is the hybrid's form, a string of 32 bytes. curve25519's is an
//! mpint, which leaves out leading zero bytes - so its length depends on
//! K, as RFC 8731 and every implementation have it (1 time in 256 a byte
//! shorter); that is the protocol's, and is not measured.

use std::time::{Duration, Instant};

use crypto::{Ours, Suite};
use ssh::kex;
use ssh::packet::{Direction, Keys, Random as Padding};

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

fn measure(what: &str, suite: &str, budget: Duration, mut function: impl FnMut(&[u8; 32])) {
    let mut random = Random(0x185);
    let mut times: Vec<(u8, u64)> = Vec::new();
    let start = Instant::now();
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

fn wide(secret: &[u8; 32]) -> [u8; 64] {
    let mut key = [0u8; 64];
    key[..32].copy_from_slice(secret);
    key[32..].copy_from_slice(secret);
    key
}

fn suite<S: Suite>(budget: Duration, name: &str) {
    let payload = [0x5eu8; 64];
    let mut padding = Padding::<S>::new([9; 32]);
    let mut sink = 0u8;
    measure("packet seal, chacha20-poly1305@openssh.com, the key", name, budget, |secret| {
        let mut send = Direction::<S>::default();
        send.keys = Keys::chacha(&wide(secret));
        let mut out = Vec::with_capacity(128);
        send.seal(&payload, &mut padding, &mut out);
        sink ^= out[out.len() - 1];
    });
    measure("packet seal, aes256-gcm@openssh.com, the key", name, budget, |secret| {
        let mut send = Direction::<S>::default();
        send.keys = Keys::Gcm { key: *secret, iv: [1; 12] };
        let mut out = Vec::with_capacity(128);
        send.seal(&payload, &mut padding, &mut out);
        sink ^= out[out.len() - 1];
    });
    measure("packet seal and open, chacha20-poly1305@openssh.com, the key", name, budget, |secret| {
        let (mut send, mut receive) = (Direction::<S>::default(), Direction::<S>::default());
        send.keys = Keys::chacha(&wide(secret));
        receive.keys = Keys::chacha(&wide(secret));
        let mut out = Vec::with_capacity(128);
        send.seal(&payload, &mut padding, &mut out);
        sink ^= receive.open(&out).map_or(0, |o| o.map_or(0, |(p, _)| p[0]));
    });
    measure("key derivation (7.2), K", name, budget, |secret| {
        let mut k = Vec::with_capacity(36);
        ssh::wire::string(&mut k, secret);
        let mut key = [0u8; 64];
        kex::derive::<S>(&k, &[3; 32], b'C', &[4; 32], &mut key);
        sink ^= key[0];
    });
    measure("exchange hash (8), K", name, budget, |secret| {
        let mut k = Vec::with_capacity(36);
        ssh::wire::string(&mut k, secret);
        sink ^= kex::exchange_hash::<S>(b"SSH-2.0-a", b"SSH-2.0-b", &[20; 40], &[20; 40], &[1; 51], &[2; 32], &[3; 32], &k)[0];
    });
    core::hint::black_box(sink);
}

fn main() {
    let seconds: f64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(2.0);
    let budget = Duration::from_secs_f64(seconds);
    println!("| Function, what is secret | Suite | Samples | max \\|t\\| | Verdict |");
    println!("|---|---|---|---|---|");
    let public = [0u8; 32];
    // The control: a comparison that stops at the first difference.
    measure("control: a comparison that stops early, the value compared", "-", budget, |secret| {
        core::hint::black_box(secret.iter().zip(&public).position(|(a, b)| a != b));
    });
    suite::<Ours>(budget, "ours");
    #[cfg(feature = "audited")]
    suite::<crypto::Audited>(budget, "audited");
}
