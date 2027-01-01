//! trace: what the kernel does, for a while (K139) - system calls,
//! messages sent and received, threads switched, page faults,
//! interrupts - recorded on every CPU, then shown. A program on the
//! disk; the shell gives it tracing's handle (and the system's, to name
//! the processes).
//!
//!   trace            one second, then: the counts by kind, by CPU and
//!                    by process, and the last 20 events
//!   trace -s 5       five seconds
//!   trace -e 100     the last 100 events
//!   trace -c         and the round trips by channel_call it saw, taken
//!                    apart (K251): each step's median, caller and server
//!   trace -w         and the threads woken onto another CPU, taken
//!                    apart (K252): from the waker's system call to the
//!                    woken thread back in its program, each step's
//!                    median
//!
//! Tracing is on only while it records: off, each trace point costs the
//! kernel one load.

#![no_std]
#![no_main]

extern crate alloc;

use abi::trace::{cross_wake, kind, round_trip, Event, Trace};
use abi::ProcessEntry;
use alloc::vec::Vec;
use taaj::{eprintln, println};

taaj::program!(main);

const KINDS: [u16; 12] = [
    kind::SYSCALL,
    kind::SEND,
    kind::RECEIVE,
    kind::SWITCH,
    kind::FAULT,
    kind::INTERRUPT,
    kind::SAMPLE,
    kind::IPC,
    kind::SYSCALL_END,
    kind::CHOSEN,
    kind::POKE,
    kind::POKED,
];

/// The span's events, counted.
#[derive(Default)]
struct Counts {
    events: u64,
    by_kind: [u64; 12],
    by_cpu: Vec<u64>,
    by_pid: Vec<(u32, u64)>,
}

impl Counts {
    fn add(&mut self, event: &Event, cpus: usize) {
        self.events += 1;
        if let Some(n) = KINDS.iter().position(|&k| k == event.kind) {
            self.by_kind[n] += 1;
        }
        if self.by_cpu.len() < cpus {
            self.by_cpu.resize(cpus, 0);
        }
        if let Some(count) = self.by_cpu.get_mut(usize::from(event.cpu)) {
            *count += 1;
        }
        match self.by_pid.iter_mut().find(|(pid, _)| *pid == event.pid) {
            Some((_, count)) => *count += 1,
            None => self.by_pid.push((event.pid, 1)),
        }
    }
}

fn usage() -> i64 {
    eprintln!("usage: trace [-s SECONDS] [-e EVENTS] [-c] [-w]");
    2
}

fn main() -> i64 {
    let (mut seconds, mut shown, mut calls, mut wakes) = (1u64, 20usize, false, false);
    let arguments = taaj::arguments();
    let mut words = arguments.iter();
    while let Some(word) = words.next() {
        if word == "-c" {
            calls = true;
            continue;
        }
        if word == "-w" {
            wakes = true;
            continue;
        }
        let number = words.next().and_then(|n| n.parse::<u64>().ok());
        match (word.as_str(), number) {
            ("-s", Some(n)) if (1..=60).contains(&n) => seconds = n,
            ("-e", Some(n)) => shown = n as usize,
            _ => return usage(),
        }
    }
    let services = taaj::services();
    let Some(handle) = services.as_ref().and_then(|s| s.lookup("trace").ok()) else {
        eprintln!("trace: this program was not given tracing's handle");
        return 1;
    };
    let trace = match (taaj::memory_size(handle), taaj::memory_map(handle, true)) {
        // SAFETY: the kernel's rings, mapped for as long as this runs.
        (Ok(size), Ok(base)) => unsafe { Trace::open(base, size as usize) },
        _ => None,
    };
    let Some(trace) = trace else {
        eprintln!("trace: the handle is not tracing's rings");
        return 1;
    };
    if trace.on() {
        eprintln!("trace: tracing is on already - another trace is recording");
        return 1;
    }

    // The span: from where each CPU's ring is now, for `seconds`, read
    // every tenth of a second - a ring holds a second or two of a busy
    // CPU, a span may be longer. Counted as it goes; only the last
    // events are kept, to show.
    let mut from: Vec<u64> = (0..trace.cpus()).map(|cpu| trace.written(cpu)).collect();
    let mut counts = Counts::default();
    let mut last: alloc::collections::VecDeque<Event> = alloc::collections::VecDeque::new();
    let mut lost = 0;
    let mut batch: Vec<Event> = Vec::new();
    // -c: what a round trip is made of, kept for the end; -w: what a
    // wake onto another CPU is.
    let mut kept: Vec<Event> = Vec::new();
    let mut kept_wakes: Vec<Event> = Vec::new();
    let start = taaj::monotonic_ns();
    // Every kind: a profile that ended without saying so may have left
    // its samples-only mask (fs-pages-1).
    trace.set_only(&[]);
    trace.set_on(true);
    // -c and -w keep every event of what they take apart: the rings read
    // every tick, not every tenth of a second - a burst (a program
    // started, its pages filled) must not overrun them.
    let (reads, ticks) = if calls || wakes { (seconds * abi::TICKS_PER_SECOND, 1) } else { (seconds * 10, 10) };
    for read in 0..=reads {
        if read == reads {
            trace.set_on(false);
        } else {
            taaj::sleep(ticks);
        }
        batch.clear();
        lost += trace.read(&mut from, |event| batch.push(event));
        batch.sort_by_key(|event| event.time);
        if calls {
            const STEPS_OF_A_CALL: [u16; 7] = [kind::SYSCALL, kind::SYSCALL_END, kind::IPC, kind::CHOSEN, kind::SWITCH, kind::SEND, kind::RECEIVE];
            kept.extend(batch.iter().filter(|e| STEPS_OF_A_CALL.contains(&e.kind)));
        }
        if wakes {
            const STEPS_OF_A_WAKE: [u16; 7] = [kind::SYSCALL, kind::SYSCALL_END, kind::IPC, kind::CHOSEN, kind::SWITCH, kind::POKE, kind::POKED];
            kept_wakes.extend(batch.iter().filter(|e| STEPS_OF_A_WAKE.contains(&e.kind)));
        }
        for event in &batch {
            counts.add(event, trace.cpus());
            if last.len() == shown {
                last.pop_front();
            }
            if shown > 0 {
                last.push_back(*event);
            }
        }
    }
    let span = taaj::monotonic_ns() - start;

    // The processes' names, if the system's handle was given.
    let mut names = alloc::vec![ProcessEntry::default(); taaj::PROCESS_LIST_MAX];
    let known = services
        .as_ref()
        .and_then(|s| s.lookup("system").ok())
        .and_then(|system| taaj::process_list(system, &mut names).ok())
        .map_or(0, |total| total.min(names.len()));
    let name = |pid: u32| -> &str {
        if pid == 0 {
            return "kernel";
        }
        names[..known].iter().find(|e| e.pid == u64::from(pid)).map_or("?", |e| e.name())
    };

    println!(
        "trace: {}.{:02} s on {} CPUs: {} events ({} lost)",
        span / 1_000_000_000,
        span / 10_000_000 % 100,
        trace.cpus(),
        counts.events,
        lost
    );
    let mut line = alloc::string::String::from("  by kind:");
    for (n, k) in KINDS.iter().enumerate() {
        line += &alloc::format!("  {} {}", kind::name(*k), counts.by_kind[n]);
    }
    println!("{line}");
    let mut line = alloc::string::String::from("  by CPU:");
    for (cpu, count) in counts.by_cpu.iter().enumerate().take(trace.cpus()) {
        line += &alloc::format!("  cpu{cpu} {count}");
    }
    println!("{line}");
    // The busiest processes.
    counts.by_pid.sort_by(|a, b| b.1.cmp(&a.1));
    println!("  by process:");
    for (pid, count) in counts.by_pid.iter().take(8) {
        println!("    {:>5} {:<12} {}", pid, name(*pid), count);
    }
    println!("  the last {} events (ms from the start, CPU, process, what, value):", last.len());
    for event in &last {
        let at = event.time.saturating_sub(start);
        println!(
            "    {:>6}.{:03}  cpu{}  {:>5} {:<12} {:<9} {:#x}",
            at / 1_000_000,
            at / 1_000 % 1000,
            event.cpu,
            event.pid,
            name(event.pid),
            kind::name(event.kind),
            event.value
        );
    }
    if calls {
        show_round_trips(&mut kept, lost);
    }
    if wakes {
        show_cross_wakes(&mut kept_wakes, lost);
    }
    0
}

/// The threads woken onto another CPU among `events`, taken apart
/// (K252): onto a busy CPU and onto an idle one apart - each step's
/// median and 99th percentile, and the whole.
fn show_cross_wakes(events: &mut [Event], lost: u64) {
    events.sort_by_key(|e| (e.time, e.cpu, e.number));
    let mut wakes: Vec<cross_wake::Wake> = Vec::new();
    let mut seen = 0;
    for start in 0..events.len() {
        if cross_wake::starts(&events[start]) {
            seen += 1;
            wakes.extend(cross_wake::take_apart(events, start));
        }
    }
    println!("trace: wakes onto another CPU: {seen} seen, {} taken apart ({lost} events lost)", wakes.len());
    let spread = |times: &mut Vec<u64>| {
        times.sort_unstable();
        (times[times.len() / 2], times[times.len() * 99 / 100])
    };
    for (busy, what) in [(true, "a busy"), (false, "an idle")] {
        let these: Vec<&cross_wake::Wake> = wakes.iter().filter(|w| w.onto_busy == busy).collect();
        println!("trace: onto {what} CPU: {}", these.len());
        if these.is_empty() {
            continue;
        }
        for (step, name) in cross_wake::NAMES.iter().enumerate() {
            let (median, p99) = spread(&mut these.iter().map(|w| w.times[step]).collect());
            println!("trace:   {name:<58} median {median:>6} ns, 99% {p99:>7} ns");
        }
        let (median, p99) = spread(&mut these.iter().map(|w| w.times.iter().sum()).collect());
        println!("trace:   the whole wake, the waker's call to the woken program  median {median:>6} ns, 99% {p99:>7} ns");
    }
}

/// The round trips by channel_call among `events`, taken apart: each
/// step's median and 99th percentile. Medians of steps do not add up to
/// the median of the whole, quite: each is its own step's.
fn show_round_trips(events: &mut [Event], lost: u64) {
    events.sort_by_key(|e| (e.time, e.cpu, e.number));
    let mut steps: [Vec<u64>; round_trip::STEPS] = core::array::from_fn(|_| Vec::new());
    let mut wholes: Vec<u64> = Vec::new();
    let mut seen = 0;
    let mut replying = 0;
    for start in 0..events.len() {
        if !round_trip::starts(&events[start]) {
            continue;
        }
        seen += 1;
        if let Some((times, way)) = round_trip::take_apart_as(events, start) {
            replying += usize::from(way == round_trip::Way::Replying);
            for (step, time) in times.iter().enumerate() {
                steps[step].push(*time);
            }
            wholes.push(round_trip::whole(&times));
        }
    }
    println!("trace: round trips by channel_call: {seen} seen, {} taken apart ({lost} events lost)", wholes.len());
    // (K251: a server answering with channel_reply_receive has no send's
    // return and no receive's entry: those two steps take no time.)
    println!("trace: of those taken apart, answered by channel_reply_receive: {replying}");
    if wholes.is_empty() {
        return;
    }
    let spread = |times: &mut Vec<u64>| {
        times.sort_unstable();
        (times[times.len() / 2], times[times.len() * 99 / 100])
    };
    for (step, name) in round_trip::NAMES.iter().enumerate() {
        let (median, p99) = spread(&mut steps[step]);
        println!("trace:   {name:<58} median {median:>6} ns, 99% {p99:>7} ns");
    }
    let (median, p99) = spread(&mut wholes);
    println!("trace:   the whole round trip, in the kernel and both programs  median {median:>6} ns, 99% {p99:>7} ns");
}
