//! cryptobench - how fast the crypto crate is on TheTaaJ itself
//! (crypto-fast-1):
//!
//!   cryptobench [portable] [WORD...]
//!
//! The same rows as the host's `cargo run --release --example
//! cryptobench` (crypto::bench): AES-128/256-GCM, ChaCha20-Poly1305,
//! SHA-256/512 and BLAKE2s/b over 16 KiB messages in MB/s; X25519,
//! Ed25519 signing and verifying, and Argon2id (RFC 9106's second
//! recommendation, 64 MiB) in operations a second. Each row the best of
//! five runs of about 100 ms, timed with the monotonic clock.
//!
//! `portable` turns the CPU's own instructions off first
//! (crypto::hw::set_portable), to compare; WORDs pick the rows whose name
//! holds one of them. Under an emulated CPU (QEMU's TCG) the numbers say
//! nothing about the code: run it under KVM with the host's CPU
//! (tools/cryptobench-guest.sh).
//!
//! Prints "cryptobench: NAME VALUE UNIT" a row, then "cryptobench: done".

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

use taaj::println;

taaj::program!(main);

fn main() -> i64 {
    let mut words: Vec<String> = taaj::arguments();
    let portable = words.first().map(String::as_str) == Some("portable");
    if portable {
        words.remove(0);
    }
    crypto::hw::set_portable(portable);
    let features = crypto::hw::features();
    println!("cryptobench: {}; ChaCha20 {}; X25519 {}", features.describe(), features.chacha_engine(), features.x25519_engine());
    let wanted = |name: &str| words.is_empty() || words.iter().any(|w| name.contains(w.as_str()));
    crypto::bench::run(&taaj::monotonic_ns, 100_000_000, &wanted, &mut |row| {
        // Tenths, in integers: the numbers line up as the host's do.
        let tenths = (row.value * 10.0) as u64;
        println!("cryptobench: {:<26} {:>8}.{} {}", row.name, tenths / 10, tenths % 10, row.unit);
    });
    println!("cryptobench: done");
    0
}
