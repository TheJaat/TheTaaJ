//! The timings `cryptobench` prints (crypto-fast-1): each algorithm the
//! system's secrets go through, timed the same way on the host
//! (`cargo run --release --example cryptobench`) and on TheTaaJ (the
//! `cryptobench` program), so that both can be put beside OpenSSL's
//! `openssl speed` on the same CPU.
//!
//! Bulk algorithms over 16 KiB messages, in MB/s (10^6 bytes a second),
//! each message sealed with the key as the Suite takes it (set up each
//! time) - and AES-GCM with the key kept too, as `openssl speed` does;
//! the rest in operations a second. Each row is the best of ROUNDS runs
//! of about `budget_ns` each: the best, as `openssl speed` reports a
//! whole run, is what the code does when nothing else gets in its way.

use crate::argon2::Params;
use crate::{Ours, Suite};

/// The bulk algorithms' message: the size TLS records are at most, and
/// `openssl speed`'s 16384-byte column.
pub const SIZE: usize = 16 * 1024;

const ROUNDS: usize = 5;

/// One row: its name, the figure and its unit.
pub struct Row {
    pub name: &'static str,
    pub value: f64,
    pub unit: &'static str,
}

/// Times `f` (called with the message) for about `budget_ns` per round,
/// ROUNDS rounds; calls a second, the best round.
fn calls_a_second(now: &dyn Fn() -> u64, budget_ns: u64, data: &mut [u8], f: &mut dyn FnMut(&mut [u8])) -> f64 {
    // Warm: the code and the data in the caches, the CPU's clock up.
    f(data);
    let mut best = 0f64;
    for _ in 0..ROUNDS {
        let start = now();
        let mut calls = 0u64;
        let mut spent;
        loop {
            f(data);
            calls += 1;
            spent = now().saturating_sub(start);
            if spent >= budget_ns {
                break;
            }
        }
        let rate = calls as f64 * 1e9 / spent.max(1) as f64;
        if rate > best {
            best = rate;
        }
    }
    best
}

/// Every row whose name `wanted` accepts, handed to `out` as it is
/// measured. `now` is a clock in nanoseconds; `budget_ns` each round's
/// length (100 ms gives a run of about a minute).
pub fn run(now: &dyn Fn() -> u64, budget_ns: u64, wanted: &dyn Fn(&str) -> bool, out: &mut dyn FnMut(Row)) {
    let mut message = [0x5au8; SIZE];
    let data = &mut message[..];
    let mut bulk = |name: &'static str, f: &mut dyn FnMut(&mut [u8])| {
        if !wanted(name) {
            return;
        }
        let rate = calls_a_second(now, budget_ns, data, f);
        out(Row { name, value: rate * SIZE as f64 / 1e6, unit: "MB/s" });
    };
    bulk("AES-128-GCM seal", &mut |d| {
        core::hint::black_box(Ours::aes_gcm_seal(&[1; 16], &[2; 12], b"", d).ok());
    });
    bulk("AES-256-GCM seal", &mut |d| {
        core::hint::black_box(Ours::aes_gcm_seal(&[1; 32], &[2; 12], b"", d).ok());
    });
    // The two above set the key up for each message, as TLS's records
    // do (Suite::aes_gcm_seal takes the key); `openssl speed` sets it up
    // once. These two keep it, to compare with that.
    let kept128 = crate::gcm::AesGcm::new(&[1; 16]).ok();
    bulk("AES-128-GCM seal, key kept", &mut |d| {
        if let Some(gcm) = &kept128 {
            core::hint::black_box(gcm.seal(&[2; 12], b"", d).ok());
        }
    });
    let kept256 = crate::gcm::AesGcm::new(&[1; 32]).ok();
    bulk("AES-256-GCM seal, key kept", &mut |d| {
        if let Some(gcm) = &kept256 {
            core::hint::black_box(gcm.seal(&[2; 12], b"", d).ok());
        }
    });
    bulk("ChaCha20-Poly1305 seal", &mut |d| {
        core::hint::black_box(Ours::chacha20poly1305_seal(&[1; 32], &[2; 12], b"", d));
    });
    bulk("SHA-256", &mut |d| {
        core::hint::black_box(Ours::sha256(d));
    });
    bulk("SHA-512", &mut |d| {
        core::hint::black_box(Ours::sha512(d));
    });
    bulk("BLAKE2s-256", &mut |d| {
        let mut h = [0u8; 32];
        let _ = Ours::blake2s(&mut h, b"", d);
        core::hint::black_box(h);
    });
    bulk("BLAKE2b-512", &mut |d| {
        let mut h = [0u8; 64];
        let _ = Ours::blake2b(&mut h, b"", d);
        core::hint::black_box(h);
    });
    let mut small = [0u8; 64];
    let mut ops = |name: &'static str, f: &mut dyn FnMut(&mut [u8])| {
        if !wanted(name) {
            return;
        }
        let rate = calls_a_second(now, budget_ns, &mut small, f);
        out(Row { name, value: rate, unit: "ops/s" });
    };
    let seed = [7u8; 32];
    let public = Ours::ed25519_public(&seed);
    let signature = Ours::ed25519_sign(&seed, b"a message to sign");
    ops("X25519", &mut |d| {
        let shared = Ours::x25519(&seed, &[9; 32]);
        d[..32].copy_from_slice(&shared);
    });
    ops("Ed25519 sign", &mut |d| {
        let s = Ours::ed25519_sign(&seed, b"a message to sign");
        d.copy_from_slice(&s);
    });
    ops("Ed25519 verify", &mut |d| {
        d[0] = u8::from(Ours::ed25519_verify(&public, b"a message to sign", &signature).is_ok());
    });
    // RFC 9106's second recommendation: t=3, 64 MiB, p=4.
    ops("Argon2id t=3 m=64MiB p=4", &mut |d| {
        let _ = Ours::argon2id(Params { passes: 3, memory: 64 * 1024, lanes: 4 }, b"password", b"somesalt", b"", b"", &mut d[..32]);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::Cell;
    use std::vec::Vec;

    /// Every row is measured and handed out once, in order, with its
    /// unit, and `wanted` leaves out the rest: a clock that moves 1 ms a
    /// reading and a budget of 1 ns make each round one call. Argon2id
    /// (64 MiB, three passes, six times) is left out: too slow for a
    /// debug test. (stack-batch-2: crypto-fast-1's bench had no host test,
    /// and crypto fell under its coverage floor.)
    #[test]
    fn each_wanted_row_is_measured_once_with_its_unit() {
        let clock = Cell::new(0u64);
        let now = || {
            clock.set(clock.get() + 1_000_000);
            clock.get()
        };
        let mut rows: Vec<(&'static str, f64, &'static str)> = Vec::new();
        run(&now, 1, &|name: &str| !name.starts_with("Argon2id"), &mut |row| rows.push((row.name, row.value, row.unit)));
        let names: Vec<&str> = rows.iter().map(|row| row.0).collect();
        assert_eq!(
            names,
            [
                "AES-128-GCM seal",
                "AES-256-GCM seal",
                "AES-128-GCM seal, key kept",
                "AES-256-GCM seal, key kept",
                "ChaCha20-Poly1305 seal",
                "SHA-256",
                "SHA-512",
                "BLAKE2s-256",
                "BLAKE2b-512",
                "X25519",
                "Ed25519 sign",
                "Ed25519 verify",
            ]
        );
        for &(name, value, unit) in &rows {
            assert!(value > 0.0 && value.is_finite(), "{name}: {value}");
            assert_eq!(unit, if matches!(name, "X25519" | "Ed25519 sign" | "Ed25519 verify") { "ops/s" } else { "MB/s" }, "{name}");
        }
        // One call a round at 1 ms a reading: 1000 calls a second.
        let x25519 = rows.iter().find(|row| row.0 == "X25519").unwrap();
        assert_eq!(x25519.1, 1000.0);
        // Nothing wanted: nothing measured.
        let mut none = 0;
        run(&now, 1, &|_: &str| false, &mut |_| none += 1);
        assert_eq!(none, 0);
    }
}
