//! `energy`: what the CPU's energy counters say (K247) - the package's
//! and the cores' power over the last second and their energy since
//! boot - and the power profile (K246). Where there are no counters
//! (a virtual machine, a CPU without RAPL, AArch64) it says why. Each
//! program's share is `top`'s POWER column. Then the idle states the
//! kernel's idle loop entered, per CPU (idle-stats-1). Last (K247,
//! small-power-1) the time at each CPU speed and what the slower ones
//! saved, and each device's time in its D-states; last (K247,
//! m7-power-1), what each power item saves, as the power service works
//! it out (SAVINGS, through power.watch).

#![no_std]
#![no_main]

extern crate alloc;

use taaj::{eprintln, println};

taaj::program!(main);

fn main() -> i64 {
    let Some(system) = taaj::services().and_then(|services| services.lookup("system").ok()) else {
        eprintln!("energy: this program was not given the system");
        return 2;
    };
    // With the idle states' counters (idle-stats-1), for as many CPUs
    // as the kernel may have.
    let w = match taaj::energy_info_with_more(system, 256) {
        Ok(words) => words,
        Err(error) => {
            eprintln!("energy: the kernel did not say ({error:?})");
            return 1;
        }
    };
    let profile = devices::power::by_number(w[6]).map_or("?", |p| p.name);
    let watts = |mw: u64| (mw / 1000, mw % 1000 / 10);
    match w[0] {
        abi::energy::SOURCE_NONE => {
            let why = match w[1] {
                abi::energy::ABSENT_VIRTUAL_MACHINE => "a virtual machine (a hypervisor counts no energy for its guests)",
                abi::energy::ABSENT_NOT_X86 => "not read on this architecture yet",
                _ => "this CPU has none the kernel knows (RAPL: Intel's from Sandy Bridge, AMD's from Zen)",
            };
            println!("energy: no energy counters: {why}; profile {profile}");
        }
        source => {
            let (pw, pc) = watts(w[4]);
            let (cw, cc) = watts(w[5]);
            println!(
                "energy: {} RAPL - package {pw}.{pc:02} W, cores {cw}.{cc:02} W (the last second); since boot {} J and {} J; profile {profile}",
                if source == abi::energy::SOURCE_INTEL { "Intel's" } else { "AMD's" },
                w[2] / 1_000_000,
                w[3] / 1_000_000
            );
        }
    }
    // The speed cap (energy-cap-1), read by length: a kernel before it
    // has no such word. Said only while there is one (never in QEMU,
    // which has no thermal zones), so the lines above stay as they were.
    if let Some(&cap) = w.get(abi::energy::CAP_PERCENT).filter(|&&c| (1..100).contains(&c)) {
        println!("energy: the CPU's speed capped at {cap} % of its fastest (passive cooling or the firmware's throttling limit)");
    }
    match devices::idle_stats::parse(&w) {
        Some(stats) => taaj::print!("{}", devices::idle_stats::describe(&stats)),
        None => println!("idle: this kernel does not count its idle states"),
    }
    // The time at each speed and the devices' D-states (K247,
    // small-power-1), before the power service's savings, whose speed
    // cap line points to them.
    match devices::power_time::parse(&w) {
        Some((speeds, devices)) => {
            for line in devices::power_time::describe_speeds(&speeds).iter().chain(&devices::power_time::describe_devices(&devices)) {
                println!("{line}");
            }
        }
        None => println!("speeds and devices: this kernel does not count them"),
    }
    match savings() {
        Some(lines) if lines.is_empty() => println!("savings: the power service has no firmware to work them out from (no ACPI)"),
        Some(lines) => {
            println!("savings (the power service's):");
            for line in lines.lines() {
                println!("  {line}");
            }
        }
        None => println!("savings: the power service did not answer"),
    }
    0
}

/// How long power has to answer SAVINGS: a read of the kernel's
/// counters and some arithmetic - 2 s is far beyond it.
const SAVINGS_PATIENCE: u64 = 2 * abi::TICKS_PER_SECOND;

/// power's answer to SAVINGS, through power.watch (K247): its lines, or
/// None if it could not be asked or did not answer in time.
fn savings() -> Option<alloc::string::String> {
    let watch = taaj::services().and_then(|s| s.lookup("power.watch").ok())?;
    let (answer, theirs) = taaj::channel_create().ok()?;
    if taaj::send(watch, &[abi::power::SAVINGS], &[theirs]).is_err() {
        let _ = taaj::close(theirs);
        let _ = taaj::close(answer);
        return None;
    }
    let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let got = taaj::receive_until(answer, &mut message, &mut [], taaj::ticks() + SAVINGS_PATIENCE);
    let _ = taaj::close(answer);
    let (n, _) = got.ok()?;
    let reply = protocols::power::SavingsLines::decode(&message[..n])?;
    core::str::from_utf8(reply.lines).ok().map(alloc::string::String::from)
}
