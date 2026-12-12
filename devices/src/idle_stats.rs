//! The idle states' counters, as ENERGY_INFO's longer reply gives them
//! (idle-stats-1, K157; the kernel's idle loop is Track A's idle-loop-1):
//! read from abi::energy's IDLE_* words, and said for `energy`.

use abi::energy::{IDLE_HEADER, IDLE_PER_CPU, IDLE_VERSION, WORDS};
use abi::idle::{ENTRIES_MAX, KIND_HALT, KIND_MWAIT};
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

/// One state in force: its kind, mwait hint and exit latency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct State {
    pub kind: u32,
    pub hint: u32,
    pub exit_latency_us: u32,
}

impl State {
    /// Its C-state: C1 for a halt; an mwait hint's bits 7:4, plus one.
    pub fn c(&self) -> u32 {
        if self.kind == KIND_MWAIT {
            ((self.hint >> 4) & 0xF) + 1
        } else {
            1
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stats {
    /// The CPUs there are, and those reported.
    pub cpus: usize,
    pub states: Vec<State>,
    /// Per CPU reported, per state in force: entered, microseconds.
    pub per_cpu: Vec<Vec<(u64, u64)>>,
}

/// None from a kernel without them (only WORDS words), or another
/// version.
pub fn parse(words: &[u64]) -> Option<Stats> {
    let idle = words.get(WORDS..)?;
    if idle.len() < IDLE_HEADER || idle[0] != IDLE_VERSION {
        return None;
    }
    let (cpus, reported, count) = (idle[1] as usize, idle[2] as usize, (idle[3] as usize).min(ENTRIES_MAX));
    let states = (0..count)
        .map(|n| State { kind: idle[4 + 3 * n] as u32, hint: idle[5 + 3 * n] as u32, exit_latency_us: idle[6 + 3 * n] as u32 })
        .collect();
    let per_cpu = (0..reported)
        .map_while(|cpu| idle.get(IDLE_HEADER + IDLE_PER_CPU * cpu..IDLE_HEADER + IDLE_PER_CPU * (cpu + 1)))
        .map(|w| (0..count).map(|n| (w[2 * n], w[2 * n + 1])).collect())
        .collect();
    Some(Stats { cpus, states, per_cpu })
}

/// Seconds with two decimals from microseconds: "12.35 s".
fn seconds(us: u64) -> (u64, u64) {
    let hundredths = us.div_ceil(10_000);
    (hundredths / 100, hundredths % 100)
}

/// What `energy` says: a line per state, all CPUs together, then one a
/// CPU.
pub fn describe(stats: &Stats) -> String {
    let mut out = String::new();
    if stats.states.is_empty() {
        let _ = writeln!(out, "idle: halt only - no idle-state table from the power service");
        return out;
    }
    let _ = writeln!(out, "idle states (the firmware's, chosen by the kernel), {} CPU(s):", stats.cpus);
    for (n, state) in stats.states.iter().enumerate() {
        let entered: u64 = stats.per_cpu.iter().map(|c| c[n].0).sum();
        let us: u64 = stats.per_cpu.iter().map(|c| c[n].1).sum();
        let how = match state.kind {
            KIND_HALT => String::from("halt"),
            _ => alloc::format!("mwait {:#04x}", state.hint),
        };
        let _ = write!(out, "  C{} {how}, exit {} us: entered {entered}", state.c(), state.exit_latency_us);
        if state.kind == KIND_HALT {
            let _ = writeln!(out, " (time not measured)");
        } else {
            let (s, h) = seconds(us);
            let _ = writeln!(out, ", {s}.{h:02} s");
        }
    }
    for (cpu, counts) in stats.per_cpu.iter().enumerate() {
        let _ = write!(out, "  cpu{cpu}:");
        for (state, &(entered, us)) in stats.states.iter().zip(counts) {
            let _ = write!(out, " C{} {entered}", state.c());
            if state.kind != KIND_HALT {
                let (s, h) = seconds(us);
                let _ = write!(out, " ({s}.{h:02} s)");
            }
        }
        let _ = writeln!(out);
    }
    if stats.per_cpu.len() < stats.cpus {
        let _ = writeln!(out, "  ({} more CPUs not shown)", stats.cpus - stats.per_cpu.len());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn reply() -> Vec<u64> {
        let mut w = vec![0u64; WORDS];
        w.extend([IDLE_VERSION, 2, 2, 2]);
        w.extend([u64::from(KIND_HALT), 0, 1, u64::from(KIND_MWAIT), 0x20, 150]);
        w.extend([0; 3 * (ENTRIES_MAX - 2)]);
        w.extend([10, 0, 5, 1_234_567, 0, 0, 0, 0]);
        w.extend([3, 0, 7, 2_000_000, 0, 0, 0, 0]);
        w
    }

    #[test]
    fn the_counters_are_read_and_said() {
        let stats = parse(&reply()).unwrap();
        assert_eq!(stats.cpus, 2);
        assert_eq!(stats.states[1], State { kind: KIND_MWAIT, hint: 0x20, exit_latency_us: 150 });
        assert_eq!(stats.states[1].c(), 3);
        assert_eq!(stats.per_cpu, vec![vec![(10, 0), (5, 1_234_567)], vec![(3, 0), (7, 2_000_000)]]);
        assert_eq!(
            describe(&stats),
            "idle states (the firmware's, chosen by the kernel), 2 CPU(s):\n  C1 halt, exit 1 us: entered 13 (time not measured)\n  C3 mwait 0x20, exit 150 us: entered 12, 3.24 s\n  cpu0: C1 10 C3 5 (1.24 s)\n  cpu1: C1 3 C3 7 (2.00 s)\n"
        );
    }

    #[test]
    fn an_old_kernel_or_no_table() {
        // Only the WORDS words: an older kernel.
        assert_eq!(parse(&[0; WORDS]), None);
        // Another version.
        let mut w = reply();
        w[WORDS] = 2;
        assert_eq!(parse(&w), None);
        // No table: halt only.
        let mut w = vec![0u64; WORDS];
        w.extend([IDLE_VERSION, 1, 1, 0]);
        w.extend([0; 3 * ENTRIES_MAX]);
        w.extend([0; IDLE_PER_CPU]);
        assert_eq!(describe(&parse(&w).unwrap()), "idle: halt only - no idle-state table from the power service\n");
        // Fewer CPUs reported than there are; a reply cut short.
        let mut w = reply();
        w[WORDS + 1] = 5;
        assert!(describe(&parse(&w).unwrap()).ends_with("  (3 more CPUs not shown)\n"));
        let w = reply();
        assert_eq!(parse(&w[..w.len() - 1]).unwrap().per_cpu.len(), 1);
    }
}
