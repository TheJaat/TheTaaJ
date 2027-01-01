//! What each power item saves (K247, m7-power-1): the lines `power`
//! answers SAVINGS with, for `energy` - an item each, worked out from
//! what is measured and the firmware's own power figures, and saying
//! which is which. Nothing here is guessed: an item whose saving has no
//! figure behind it says so instead of a number.
//!
//! - **The idle states** (K157): the kernel times each mwait state's
//!   stays (idle-stats-1); `_CST` gives each state's power. Against the
//!   shallowest state's power - the halt the CPU would otherwise idle
//!   in - each timed state saved (P_shallowest - P_state) x its time.
//!   A halt's own time is not measured (its sleep ends inside the
//!   interrupt), and needs none: it is the baseline.
//! - **Throttling** (K157's T-states): `_TSS` gives each state's power;
//!   the saving now is the full clock's less the state in force's.
//! - **The speed cap** (passive cooling, `_TPC`): its saving is in the
//!   time at each speed, which `energy` reads from the kernel itself and
//!   says before these lines (`power_time`, small-power-1).
//! - **What is drawn**, all items together: the battery's rate (`_BST`)
//!   and the CPU package's power (RAPL), where either is measured.
//!
//! Host-tested; `power` gathers the figures.

use crate::idle_stats::Stats;
use abi::idle::KIND_HALT;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// Millijoules saved by the idle states, and their line - or the line
/// saying why there is no figure. `powers` are the firmware's milliwatts
/// of the states the kernel took, in its table's order (the power
/// service's `acpi_cstate::kernel_powers`).
pub fn idle(stats: Option<&Stats>, powers: &[u32]) -> (Option<u64>, String) {
    let Some(stats) = stats else { return (None, String::from("idle states: this kernel does not count them")) };
    if stats.states.is_empty() {
        return (None, String::from("idle states: none taken by the kernel (halt only) - nothing to save by them"));
    }
    if powers.len() != stats.states.len() {
        return (None, String::from("idle states: their powers are not known for the kernel's table - not worked out"));
    }
    let base = powers[0];
    let mut saved_nj: u128 = 0;
    let mut parts = Vec::new();
    for (n, state) in stats.states.iter().enumerate() {
        if state.kind == KIND_HALT {
            continue;
        }
        let us: u64 = stats.per_cpu.iter().map(|c| c.get(n).map_or(0, |e| e.1)).sum();
        let p = powers[n];
        // us x mW is nJ.
        saved_nj += u128::from(us) * u128::from(base.saturating_sub(p));
        let hundredths = us.div_ceil(10_000);
        parts.push(format!("C{} {}.{:02} s at {p} mW", state.c(), hundredths / 100, hundredths % 100));
    }
    if parts.is_empty() {
        return (Some(0), String::from("idle states: halts only - their time is not measured, nothing saved against them"));
    }
    let mj = u64::try_from(saved_nj / 1_000_000).unwrap_or(u64::MAX);
    let line = format!(
        "idle states: {} - about {}.{:02} J saved against C{}'s {base} mW (the firmware's _CST powers; all CPUs)",
        parts.join(", "),
        mj / 1000,
        mj % 1000 / 10,
        stats.states[0].c()
    );
    (Some(mj), line)
}

/// Throttling's line: `table` the T-states the kernel took (THROTTLE_
/// STATES' entries: percent, control, latency, power - 16 bytes each)
/// and `state` the one in force; `taken` false where the kernel refused
/// them, `cap` then `_TPC`'s share kept as the speed cap. None where
/// the firmware has no T-states.
pub fn throttling(table: Option<&[u8]>, state: u64, taken: bool, cap: u64) -> Option<String> {
    let table = table?;
    let entries: Vec<(u32, u32)> = table
        .chunks_exact(16)
        .map(|e| (u32::from_le_bytes([e[0], e[1], e[2], e[3]]), u32::from_le_bytes([e[12], e[13], e[14], e[15]])))
        .collect();
    let full = entries.first()?;
    if !taken {
        return Some(if cap < 100 {
            format!("throttling: not done by the kernel (it refused the T-states); _TPC's {cap} % kept as the speed cap")
        } else {
            String::from("throttling: not done by the kernel (it refused the T-states)")
        });
    }
    match entries.get(state as usize) {
        Some(&(percent, power)) if state > 0 => Some(format!(
            "throttling: {percent} % of the clock in force - {} mW under the full clock's {} mW (the firmware's _TSS), now",
            full.1.saturating_sub(power),
            full.1
        )),
        _ => Some(String::from("throttling: the full clock - nothing slowed, nothing saved")),
    }
}

/// The speed cap's line, while there is one (1-99 %).
pub fn cap(percent: u64) -> Option<String> {
    (1..100).contains(&percent).then(|| format!("speed cap: {percent} % of the fastest - its saving is in the speeds' lines (the time at each speed)"))
}

/// What is drawn now, measured: the batteries' rate while discharging
/// (`rate_mw`, 0 not known) and the CPU package's power by RAPL
/// (`package_mw`, None without counters).
pub fn drawn(discharging: bool, rate_mw: u32, package_mw: Option<u64>) -> Vec<String> {
    let mut out = Vec::new();
    if discharging && rate_mw > 0 {
        out.push(format!("drawn: {rate_mw} mW from the battery now (the firmware's _BST) - all items together"));
    }
    if let Some(mw) = package_mw {
        out.push(format!("drawn: the CPU package {}.{:02} W the last second (RAPL)", mw / 1000, mw % 1000 / 10));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::idle_stats::State;
    use abi::idle::KIND_MWAIT;
    use alloc::vec;

    fn stats(per_cpu: Vec<Vec<(u64, u64)>>) -> Stats {
        let states = vec![
            State { kind: KIND_HALT, hint: 0, exit_latency_us: 1 },
            State { kind: KIND_MWAIT, hint: 0x10, exit_latency_us: 50 },
            State { kind: KIND_MWAIT, hint: 0x20, exit_latency_us: 100 },
        ];
        Stats { cpus: per_cpu.len(), states, per_cpu }
    }

    #[test]
    fn the_idle_states_saving_against_the_halt() {
        // Two CPUs: C2 10 s + 2.345 s at 500 mW under C1's 1000 mW; C3
        // 1 s at 100 mW: 12.345 x 500 + 1 x 900 = 6172.5 + 900 = 7072.5
        // mJ - 7.07 J.
        let s = stats(vec![vec![(5, 0), (100, 10_000_000), (1, 1_000_000)], vec![(7, 0), (20, 2_345_000), (0, 0)]]);
        let (mj, line) = idle(Some(&s), &[1000, 500, 100]);
        assert_eq!(mj, Some(7072));
        assert_eq!(line, "idle states: C2 12.35 s at 500 mW, C3 1.00 s at 100 mW - about 7.07 J saved against C1's 1000 mW (the firmware's _CST powers; all CPUs)");
        // A state the firmware says costs more than the halt saves
        // nothing (never a negative saving).
        let (mj, _) = idle(Some(&s), &[400, 500, 100]);
        assert_eq!(mj, Some(300));
        // No counters, no table, a table whose powers do not match, halts only.
        assert_eq!(idle(None, &[]), (None, String::from("idle states: this kernel does not count them")));
        let none = Stats { cpus: 1, states: vec![], per_cpu: vec![vec![]] };
        assert_eq!(idle(Some(&none), &[]).1, "idle states: none taken by the kernel (halt only) - nothing to save by them");
        assert_eq!(idle(Some(&s), &[1000, 500]).0, None);
        let halts = Stats { cpus: 1, states: vec![State { kind: KIND_HALT, hint: 0, exit_latency_us: 1 }], per_cpu: vec![vec![(9, 0)]] };
        assert_eq!(idle(Some(&halts), &[1000]), (Some(0), String::from("idle states: halts only - their time is not measured, nothing saved against them")));
        // Huge counters do not overflow.
        let big = stats(vec![vec![(0, 0), (0, u64::MAX), (0, u64::MAX)]]);
        assert!(idle(Some(&big), &[u32::MAX, 0, 0]).0.is_some());
    }

    fn table(entries: &[(u32, u32)]) -> Vec<u8> {
        entries.iter().flat_map(|&(percent, power)| [percent, 0, 5, power].into_iter().flat_map(u32::to_le_bytes)).collect()
    }

    #[test]
    fn throttling_cap_and_what_is_drawn() {
        let t = table(&[(100, 4000), (75, 3000), (50, 2000), (25, 1000)]);
        assert_eq!(throttling(Some(&t), 1, true, 100).unwrap(), "throttling: 75 % of the clock in force - 1000 mW under the full clock's 4000 mW (the firmware's _TSS), now");
        assert_eq!(throttling(Some(&t), 3, true, 100).unwrap(), "throttling: 25 % of the clock in force - 3000 mW under the full clock's 4000 mW (the firmware's _TSS), now");
        assert_eq!(throttling(Some(&t), 0, true, 100).unwrap(), "throttling: the full clock - nothing slowed, nothing saved");
        assert_eq!(throttling(Some(&t), 9, true, 100).unwrap(), "throttling: the full clock - nothing slowed, nothing saved");
        assert_eq!(throttling(Some(&t), 1, false, 75).unwrap(), "throttling: not done by the kernel (it refused the T-states); _TPC's 75 % kept as the speed cap");
        assert_eq!(throttling(Some(&t), 0, false, 100).unwrap(), "throttling: not done by the kernel (it refused the T-states)");
        assert_eq!(throttling(None, 1, true, 100), None);
        assert_eq!(throttling(Some(&[]), 0, true, 100), None);
        assert_eq!(cap(94).unwrap(), "speed cap: 94 % of the fastest - its saving is in the speeds' lines (the time at each speed)");
        assert_eq!((cap(100), cap(0)), (None, None));
        assert_eq!(drawn(true, 10_000, None), ["drawn: 10000 mW from the battery now (the firmware's _BST) - all items together"]);
        assert_eq!(drawn(false, 10_000, Some(4_205)), ["drawn: the CPU package 4.20 W the last second (RAPL)"]);
        assert!(drawn(true, 0, None).is_empty());
    }
}
