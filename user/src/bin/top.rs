//! top: the processes, and what each is using - CPU, memory, threads,
//! handles - refreshed (K141). A program on the disk; the shell gives
//! it the system's handle to look with, as `ps` has.
//!
//!   top           every second, until Ctrl+C
//!   top -n 3      three times, then ends
//!   top -d 5      every five seconds
//!
//! CPU% is of one CPU, over the last interval: a program that keeps two
//! CPUs busy shows 200%. WAKE/S is how often its threads were woken;
//! POWER% its share of the power over the interval - its CPU time and
//! its wake-ups, each weighed as 50 µs of CPU (devices::power::shares,
//! K247) - and, where the CPU counts its energy (RAPL), that share of
//! the package's watts is in the header. The busiest first; ended
//! processes (still referenced) are left out.

#![no_std]
#![no_main]

extern crate alloc;

use abi::ProcessEntry;
use alloc::vec::Vec;
use taaj::{eprintln, print, println};

taaj::program!(main);

const MIB: u64 = 1 << 20;
/// The CPUs whose interrupt time is asked for (K282): the share is shown
/// for these; a machine with more says so.
const IRQ_CPUS: usize = 64;

/// Each CPU's interrupt nanoseconds since the boot, or none from a
/// kernel that does not keep them apart (K282 step 2).
fn irq_sample(system: taaj::Handle) -> Option<taaj::IrqSample> {
    // By kind too (irq-time-3): one sample, so the two lines agree.
    taaj::system_info_with_irq_sources(system, IRQ_CPUS).ok()
}

fn usage() -> i64 {
    eprintln!("usage: top [-n TIMES] [-d SECONDS]");
    2
}

/// The running processes now: their entries, and how many exist.
fn sample(system: taaj::Handle) -> Option<(Vec<ProcessEntry>, usize)> {
    let mut entries = alloc::vec![ProcessEntry::default(); taaj::PROCESS_LIST_MAX];
    let total = taaj::process_list(system, &mut entries).ok()?;
    Some((entries[..total.min(entries.len())].iter().filter(|e| e.exit_code.is_none()).copied().collect(), total))
}

/// The CPUs whose idle counters `top` asks for (as `energy` does).
const IDLE_CPUS: usize = 256;

fn main() -> i64 {
    let (mut times, mut seconds) = (None::<u64>, 1u64);
    let arguments = taaj::arguments();
    let mut words = arguments.iter();
    while let Some(word) = words.next() {
        let number = words.next().and_then(|n| n.parse::<u64>().ok()).filter(|&n| n > 0);
        match (word.as_str(), number) {
            ("-n", Some(n)) => times = Some(n),
            ("-d", Some(n)) => seconds = n,
            _ => return usage(),
        }
    }
    let Some(system) = taaj::services().and_then(|services| services.lookup("system").ok()) else {
        eprintln!("top: this program was not given the system's handle");
        return 1;
    };
    let Some((mut before, _)) = sample(system) else {
        eprintln!("top: the processes cannot be listed");
        return 1;
    };
    let mut then = taaj::monotonic_ns();
    let first = irq_sample(system);
    let mut irq_before = first.as_ref().and_then(|(_, irq, _)| irq.as_ref()).map(|(_, per_cpu)| per_cpu.clone());
    let mut kinds_before = first.and_then(|(_, _, kinds)| kinds);
    // The idle states' counters (top-idle-1, K157/K247), read with the
    // samples: each refresh says what the CPUs did while idle.
    let idle_sample = || taaj::energy_info_with_idle(system, IDLE_CPUS).ok().and_then(|words| devices::idle_stats::parse(&words));
    let mut idle_before = idle_sample();
    let mut shown = 0;
    while times.is_none_or(|n| shown < n) {
        taaj::sleep(seconds * 100);
        let Some((now_entries, total)) = sample(system) else { return 1 };
        let now = taaj::monotonic_ns();
        let elapsed = now.saturating_sub(then).max(1);
        // CPU in tenths of a percent of one CPU, over the interval; and
        // each one's CPU time and wake-ups in it, for its share.
        let used: Vec<(u64, u64)> = now_entries
            .iter()
            .map(|entry| {
                let earlier = before.iter().find(|b| b.pid == entry.pid);
                (entry.cpu_ns.saturating_sub(earlier.map_or(0, |b| b.cpu_ns)), entry.wakeups.saturating_sub(earlier.map_or(0, |b| b.wakeups)))
            })
            .collect();
        let mut shares = alloc::vec![0u64; used.len()];
        devices::power::shares(&used, &mut shares);
        let mut rows: Vec<(u64, ProcessEntry, u64, u64)> = now_entries
            .iter()
            .zip(used.iter().zip(&shares))
            .map(|(entry, (&(ns, wakes), &share))| (ns.saturating_mul(1000) / elapsed, *entry, wakes * 1_000_000_000 / elapsed, share))
            .collect();
        rows.sort_by(|a, b| b.0.cmp(&a.0).then(b.3.cmp(&a.3)).then(b.1.memory.cmp(&a.1.memory)));
        // The busiest 32 shown, of all the processes sampled.
        rows.truncate(32);
        // A clear screen first (as `clear`), then the frame.
        print!("\x0c");
        let sampled = irq_sample(system);
        match sampled.as_ref().map(|(info, _, _)| *info).ok_or(()) {
            Ok(info) => println!(
                "top: {} processes, {} threads, {} channels; memory {} MiB used of {}; {} CPUs",
                info.processes,
                info.threads,
                info.channels,
                (info.frames_total - info.frames_free) * taaj::page_size() / MIB,
                info.frames_total * taaj::page_size() / MIB,
                info.cpus
            ),
            Err(_) => println!("top: {total} processes"),
        }
        // Time in interrupt handlers over the interval (K282): the CPUs',
        // in no program's CPU% below since irq-time-1 - said here, or a
        // busy serial line or disk would be nobody's to see.
        let (irq_now, kinds_now) = match sampled {
            Some((_, irq, kinds)) => (irq, kinds),
            None => (None, None),
        };
        if let (Some((there, now_irq)), Some(earlier)) = (&irq_now, &irq_before) {
            let deltas: Vec<u64> = now_irq.iter().enumerate().map(|(cpu, ns)| ns.saturating_sub(earlier.get(cpu).copied().unwrap_or(*ns))).collect();
            let all = deltas.iter().sum::<u64>().saturating_mul(1000) / (elapsed * deltas.len().max(1) as u64);
            let (busiest, most) = deltas.iter().enumerate().max_by_key(|(_, ns)| **ns).map(|(cpu, ns)| (cpu, ns.saturating_mul(1000) / elapsed)).unwrap_or((0, 0));
            let shown_cpus = if *there as usize > deltas.len() { alloc::format!("the first {} of {there} CPUs'", deltas.len()) } else { alloc::format!("the CPUs'") };
            println!(
                "interrupts: {}.{}% of {shown_cpus} time, most on CPU {busiest} ({}.{}%) - in no program's CPU% below",
                all / 10,
                all % 10,
                most / 10,
                most % 10
            );
        }
        // What took it, over the interval (irq-time-3): each kind's share
        // of all the CPUs' time, the kinds with none left out.
        if let (Some(now), Some(earlier)) = (&kinds_now, &kinds_before) {
            let cpus = irq_now.as_ref().map_or(1, |(there, _)| (*there).max(1));
            let shares: Vec<alloc::string::String> = now
                .iter()
                .zip(earlier)
                .zip(abi::irq_source::NAMES)
                .filter_map(|((now, earlier), name)| {
                    let ns = now.saturating_sub(*earlier);
                    let per_mille = ns.saturating_mul(1000) / (elapsed * cpus);
                    (ns > 0).then(|| alloc::format!("{name} {}.{}%", per_mille / 10, per_mille % 10))
                })
                .collect();
            if !shares.is_empty() {
                println!("interrupts by kind: {}", shares.join(", "));
            }
        }
        kinds_before = kinds_now;
        irq_before = irq_now.map(|(_, per_cpu)| per_cpu);
        // The idle states over the interval (top-idle-1): how often each
        // was entered, and a timed one's share of the CPUs' time - a CPU
        // in a deep state draws least. Said only where the power service
        // gave the kernel a table (else halt alone, nothing to tell).
        let idle_now = idle_sample();
        if let (Some(earlier), Some(later)) = (&idle_before, &idle_now) {
            if let Some(line) = devices::idle_stats::interval(earlier, later, elapsed / 1000) {
                println!("{line}");
            }
        }
        idle_before = idle_now;
        // The package's power, where the CPU counts it (K247).
        let package_mw = taaj::energy_info(system, abi::energy::KEEP).ok().filter(|w| w[0] != abi::energy::SOURCE_NONE).map(|w| w[4]);
        match package_mw {
            Some(mw) => println!("power: the CPU package {}.{:02} W; POWER% is each program's share of it", mw / 1000, mw % 1000 / 10),
            None => println!("power: no energy counters here - POWER% is each program's share of the CPU time and wake-ups"),
        }
        println!("  PID  NAME            CPU%  WAKE/S  POWER%      CPU TIME    MEMORY  THREADS  HANDLES");
        for (tenths, entry, wakes, share) in &rows {
            let millis = entry.cpu_ns / 1_000_000;
            println!(
                "{:>5}  {:<12} {:>4}.{}%  {:>6}  {:>4}.{}%  {:>6}.{:03} s  {:>6} KiB  {:>7}  {:>7}",
                entry.pid,
                entry.name(),
                tenths / 10,
                tenths % 10,
                wakes,
                share / 10,
                share % 10,
                millis / 1000,
                millis % 1000,
                entry.memory / 1024,
                entry.threads,
                entry.handles
            );
        }
        if total > 32 {
            println!("({} more processes not shown)", total - 32);
        }
        before = now_entries;
        then = now;
        shown += 1;
    }
    0
}
