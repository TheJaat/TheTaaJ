//! profile: where the CPUs spend their time (K140). The timer samples
//! where each CPU is, a hundred times a second or more (tracing's
//! `sample` events, K139); this counts them for a while and says where
//! the time went - each sample standing for the time since its CPU's
//! last one, as the timer comes more often to a CPU that sleeps (its
//! wake-ups) than the tick alone would: counted plainly, idle would
//! look busier than it is. Where it went:
//! the kernel's functions by name (the kernel's symbols come with
//! tracing's handle), programs by name and address (programs are built
//! without their symbols).
//!
//!   profile -s 10    ten seconds, the 15 busiest places
//!   profile -n 30    the 30 busiest, in five seconds
//!   profile -p fs    only the places of the processes named `fs`: their
//!                    own addresses, and the kernel's functions while one
//!                    of them was the CPU's (fs-pages-1)
//!   profile -r       and every place counted, one `raw` line each, for
//!                    tools/profile-names.py to name a program's
//!                    addresses on the host from its unstripped build
//!                    (with the kernel's `aslr=off`, where it was linked)
//!
//! By program, the time a program's threads spent in the kernel - its
//! system calls, its messages, its page faults - is shown on its own as
//! well (fs-pages-1): the kernel's places are counted as the kernel's,
//! as before, and again for the process the CPU was running.
//!
//! In the shell, `profile` with no option is the shell's own command,
//! the power profile (K246).
//!
//! A program on the disk; the shell gives it tracing's handle, the
//! kernel's symbols and the system's (to name the processes).

#![no_std]
#![no_main]

extern crate alloc;

use abi::symbols::Table;
use abi::trace::{kind, Trace};
use abi::ProcessEntry;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use taaj::{eprintln, println};

taaj::program!(main);

/// Addresses from here up are the kernel's (both CPUs' kernels live in
/// the top half).
const KERNEL: u64 = 0xffff_8000_0000_0000;

fn usage() -> i64 {
    eprintln!("usage: profile [-s SECONDS] [-n PLACES] [-p PROGRAM] [-r]");
    2
}

/// A place the time went: the kernel in one of its functions, or a
/// process at an address.
#[derive(PartialEq, Eq, Clone)]
enum Place {
    Kernel(String),
    Program(u32, u64),
}

fn main() -> i64 {
    let (mut seconds, mut places) = (5u64, 15usize);
    let (mut only, mut raw): (Option<String>, bool) = (None, false);
    let arguments = taaj::arguments();
    let mut words = arguments.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "-r" => {
                raw = true;
                continue;
            }
            "-p" => match words.next() {
                Some(name) if !name.is_empty() => {
                    only = Some(name.clone());
                    continue;
                }
                _ => return usage(),
            },
            _ => {}
        }
        let number = words.next().and_then(|n| n.parse::<u64>().ok());
        match (word.as_str(), number) {
            ("-s", Some(n)) if (1..=60).contains(&n) => seconds = n,
            ("-n", Some(n)) if n > 0 => places = n as usize,
            _ => return usage(),
        }
    }
    let services = taaj::services();
    let lookup = |name: &str| services.as_ref().and_then(|s| s.lookup(name).ok());
    let Some(handle) = lookup("trace") else {
        eprintln!("profile: this program was not given tracing's handle");
        return 1;
    };
    let trace = match (taaj::memory_size(handle), taaj::memory_map(handle, true)) {
        // SAFETY: the kernel's rings, mapped for as long as this runs.
        (Ok(size), Ok(base)) => unsafe { Trace::open(base, size as usize) },
        _ => None,
    };
    let Some(trace) = trace else {
        eprintln!("profile: the handle is not tracing's rings");
        return 1;
    };
    let symbols: Option<&[u8]> = lookup("trace.symbols").and_then(|h| match (taaj::memory_size(h), taaj::memory_map(h, false)) {
        // SAFETY: the kernel's symbols, `size` bytes, mapped for as long
        // as this runs, and only read.
        (Ok(size), Ok(base)) => Some(unsafe { core::slice::from_raw_parts(base, size as usize) }),
        _ => None,
    });
    let table = symbols.and_then(Table::parse);
    if trace.on() {
        eprintln!("profile: tracing is on already - a trace or a profile is recording");
        return 1;
    }

    // Record, reading every tenth of a second (as `trace` does); only
    // the samples count.
    let mut from: Vec<u64> = (0..trace.cpus()).map(|cpu| trace.written(cpu)).collect();
    // Each place with the process the CPU was running there (0: the
    // kernel's own threads, idle among them).
    let mut counted: Vec<(Place, u32, u64, u64)> = Vec::new();
    let mut by_program: Vec<(u32, u64)> = Vec::new();
    // The kernel's time, by the process it was working for.
    let mut in_kernel: Vec<(u32, u64)> = Vec::new();
    let (mut samples, mut lost, mut total) = (0u64, 0u64, 0u64);
    // Each CPU's last sample: the time each sample stands for.
    let mut last: Vec<Option<u64>> = (0..trace.cpus()).map(|_| None).collect();
    let start = taaj::monotonic_ns();
    // The samples alone (fs-pages-1): every other kind written too made
    // each system call and message slower under the profile (a file
    // request 55 -> 200 us) and overflowed the rings.
    trace.set_only(&[kind::SAMPLE]);
    trace.set_on(true);
    for tenth in 0..=seconds * 10 {
        if tenth == seconds * 10 {
            trace.set_on(false);
            trace.set_only(&[]);
        } else {
            taaj::sleep(10);
        }
        lost += trace.read(&mut from, |event| {
            if event.kind != kind::SAMPLE {
                return;
            }
            samples += 1;
            // The time since this CPU's last sample - a tick (10 ms) for
            // the first, and at most two: a CPU asleep for long was not
            // anywhere in particular.
            let previous = last.get_mut(usize::from(event.cpu)).and_then(|l| l.replace(event.time));
            let weight = previous.map_or(10_000_000, |p| event.time.saturating_sub(p).min(20_000_000));
            total += weight;
            let (place, pid) = if event.value >= KERNEL {
                let name = table.as_ref().and_then(|t| t.lookup(event.value)).map_or_else(|| format!("{:#x}", event.value), |(n, _)| String::from(n));
                (Place::Kernel(name), 0)
            } else {
                (Place::Program(event.pid, event.value), event.pid)
            };
            add(&mut by_program, pid, weight);
            if pid == 0 && event.pid != 0 {
                add(&mut in_kernel, event.pid, weight);
            }
            match counted.iter_mut().find(|(p, current, _, _)| *current == event.pid && *p == place) {
                Some((_, _, n, c)) => {
                    *n += weight;
                    *c += 1;
                }
                None => counted.push((place, event.pid, weight, 1)),
            }
        });
    }
    let span = taaj::monotonic_ns() - start;

    let mut names = alloc::vec![ProcessEntry::default(); taaj::PROCESS_LIST_MAX];
    let known = lookup("system").and_then(|system| taaj::process_list(system, &mut names).ok()).map_or(0, |t| t.min(names.len()));
    let name = |pid: u32| -> &str {
        if pid == 0 {
            return "kernel";
        }
        names[..known].iter().find(|e| e.pid == u64::from(pid)).map_or("?", |e| e.name())
    };
    // Of all the time the samples stand for; and that time in ms.
    let percent = |n: u64| {
        let tenths = n * 1000 / total.max(1);
        format!("{:>3}.{}%  {:>6} ms", tenths / 10, tenths % 10, n / 1_000_000)
    };

    println!(
        "profile: {}.{:02} s on {} CPUs: {} samples ({} lost){}",
        span / 1_000_000_000,
        span / 10_000_000 % 100,
        trace.cpus(),
        samples,
        lost,
        if table.is_some() { "" } else { " - no kernel symbols: the kernel's places are addresses" }
    );
    by_program.sort_by(|a, b| b.1.cmp(&a.1));
    println!("  by program:");
    for (pid, n) in by_program.iter().take(8) {
        println!("    {}  {:>5} {}", percent(*n), pid, name(*pid));
    }
    in_kernel.sort_by(|a, b| b.1.cmp(&a.1));
    println!("  in the kernel, for:");
    for (pid, n) in in_kernel.iter().take(8) {
        println!("    {}  {:>5} {}", percent(*n), pid, name(*pid));
    }
    // The places to show: every process's, the kernel's added up over
    // the processes it ran for; or with -p, only the named program's.
    let mut shown: Vec<(Place, u64, u64)> = Vec::new();
    for (place, current, n, c) in &counted {
        let owner = match place {
            Place::Program(pid, _) => *pid,
            Place::Kernel(_) => *current,
        };
        if only.as_deref().is_some_and(|wanted| owner == 0 || name(owner) != wanted) {
            continue;
        }
        // A kernel function is one line, whichever process it ran for.
        add_place(&mut shown, place.clone(), *n, *c);
    }
    shown.sort_by(|a, b| b.1.cmp(&a.1));
    match &only {
        Some(wanted) => println!("  the {} busiest places of {}:", shown.len().min(places), wanted),
        None => println!("  the {} busiest places:", shown.len().min(places)),
    }
    for (place, n, _) in shown.iter().take(places) {
        match place {
            Place::Kernel(function) => println!("    {}  kernel  {}", percent(*n), function),
            Place::Program(pid, address) => println!("    {}  {} ({})  at {:#x}", percent(*n), name(*pid), pid, address),
        }
    }
    // Every place, its time in ns and its samples, for the host
    // (tools/profile-names.py): `raw PID u ADDRESS NS SAMPLES` for a
    // program's, `raw - k FUNCTION NS SAMPLES` for the kernel's, then
    // `raw name PID NAME` for each program with a place. The
    // samples counted plainly rank busy code best: a CPU idle with its
    // ticks stopped is sampled once as it wakes - often just after it
    // switched to the thread it woke, inside that thread's wait in the
    // kernel - and that sample stands for the whole idle span.
    if raw {
        for (place, n, c) in &shown {
            match place {
                Place::Kernel(function) => println!("raw - k {} {} {}", function, n, c),
                Place::Program(pid, address) => println!("raw {} u {:#x} {} {}", pid, address, n, c),
            }
        }
        // Each program's name, for every process with a place: the
        // lists above show only the top eight.
        let mut pids: Vec<u32> = shown.iter().filter_map(|(place, _, _)| match place {
            Place::Program(pid, _) => Some(*pid),
            Place::Kernel(_) => None,
        }).collect();
        pids.sort_unstable();
        pids.dedup();
        for pid in pids {
            println!("raw name {} {}", pid, name(pid));
        }
        println!("raw end {} {}", total, samples);
    }
    0
}

/// Adds `weight` to `pid`'s count.
fn add(counts: &mut Vec<(u32, u64)>, pid: u32, weight: u64) {
    match counts.iter_mut().find(|(p, _)| *p == pid) {
        Some((_, n)) => *n += weight,
        None => counts.push((pid, weight)),
    }
}

/// Adds `weight` and `samples` to `place`'s.
fn add_place(counts: &mut Vec<(Place, u64, u64)>, place: Place, weight: u64, samples: u64) {
    match counts.iter_mut().find(|(p, _, _)| *p == place) {
        Some((_, n, c)) => {
            *n += weight;
            *c += samples;
        }
        None => counts.push((place, weight, samples)),
    }
}
