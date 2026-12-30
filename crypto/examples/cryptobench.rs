//! The timings of `crypto::bench` on the host (crypto-fast-1), beside
//! which `openssl speed` runs on the same CPU:
//!
//!   cargo run --release --example cryptobench [portable] [WORD...]
//!
//! `portable` turns the CPU's own instructions off (`hw::set_portable`);
//! with WORDs, only the rows whose name holds one of them run.

fn main() {
    let mut words: Vec<String> = std::env::args().skip(1).collect();
    let portable = words.first().map(String::as_str) == Some("portable");
    if portable {
        words.remove(0);
    }
    crypto::hw::set_portable(portable);
    let wanted = |name: &str| words.is_empty() || words.iter().any(|w| name.contains(w.as_str()));
    let start = std::time::Instant::now();
    println!("cryptobench: {}", crypto::hw::features().describe());
    crypto::bench::run(&|| start.elapsed().as_nanos() as u64, 100_000_000, &wanted, &mut |row| println!("cryptobench: {:<26} {:>10.1} {}", row.name, row.value, row.unit));
}
