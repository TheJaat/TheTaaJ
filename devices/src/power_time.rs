//! The time at each CPU speed and each device's time in each D-state
//! (K247, small-power-1), as ENERGY_INFO's longest reply gives them
//! (abi::energy's SPEEDS_* and DEVICES_* words, after the idle part):
//! read, and said for `energy`.
//!
//! - **Speeds:** the kernel's governor chooses each CPU's P-state from
//!   the table the power service handed over (`_PSS`); the kernel counts
//!   the time each CPU ran at each entry. Against the fastest entry's
//!   power, each slower entry saved (P_fastest - P_entry) x its time -
//!   only where the firmware gave every power the time was spent at;
//!   otherwise the times are said and no joules. This covers the speed
//!   cap's saving too (passive cooling, `_TPC`): a capped CPU's time is
//!   at the slower entries.
//! - **Devices:** a driver puts its PCI function in D3hot (or D1/D2)
//!   through the kernel (K83); the kernel counts the time in each. No
//!   power figure comes with a D-state (the PCI power management
//!   capability's Data register is optional and rare), so the time is
//!   said, never joules.
//!
//! Host-tested.

use abi::energy::{DEVICES_HEADER, DEVICES_MORE, DEVICES_VERSION, DEVICE_WORDS, IDLE_HEADER, IDLE_PER_CPU, SPEEDS_HEADER, SPEEDS_PER_CPU, SPEEDS_VERSION, WORDS};
use abi::perf::ENTRIES_MAX;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// One speed of the table in force.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Speed {
    pub mhz: u32,
    /// The firmware's milliwatts, 0 not known.
    pub power_mw: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Speeds {
    pub table: Vec<Speed>,
    /// Per CPU reported: its changes, and its microseconds at each entry.
    pub per_cpu: Vec<(u64, Vec<u64>)>,
}

/// One PCI function whose D-state a driver changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Function {
    /// bus << 8 | device << 3 | function.
    pub address: u16,
    pub state: u8,
    pub left_d0: u64,
    /// Microseconds in D1, D2, D3hot.
    pub us: [u64; 3],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Devices {
    /// Functions changed, those over the kernel's table included (each
    /// once); `more`: there were more than that.
    pub changed: usize,
    pub more: bool,
    pub functions: Vec<Function>,
}

/// The speeds' and the devices' parts; None from a kernel without them
/// (the reply ends after the idle part) or of another version.
pub fn parse(words: &[u64]) -> Option<(Speeds, Devices)> {
    let idle = words.get(WORDS..)?;
    if idle.len() < IDLE_HEADER {
        return None;
    }
    let reported = usize::try_from(idle[2]).ok()?;
    let rest = idle.get(IDLE_PER_CPU.checked_mul(reported)?.checked_add(IDLE_HEADER)?..)?;
    let (speeds, rest) = parse_speeds(rest)?;
    Some((speeds, parse_devices(rest)?))
}

fn parse_speeds(w: &[u64]) -> Option<(Speeds, &[u64])> {
    if w.len() < SPEEDS_HEADER || w[0] != SPEEDS_VERSION {
        return None;
    }
    let count = usize::try_from(w[1]).ok()?.min(ENTRIES_MAX);
    let reported = usize::try_from(w[2]).ok()?;
    let table = (0..count).map(|n| Speed { mhz: w[3 + 2 * n] as u32, power_mw: w[4 + 2 * n] as u32 }).collect();
    let end = SPEEDS_PER_CPU.checked_mul(reported)?.checked_add(SPEEDS_HEADER)?;
    let cpus = w.get(SPEEDS_HEADER..end)?;
    let per_cpu = cpus.chunks_exact(SPEEDS_PER_CPU).map(|c| (c[0], c[1..1 + count].to_vec())).collect();
    Some((Speeds { table, per_cpu }, &w[end..]))
}

fn parse_devices(w: &[u64]) -> Option<Devices> {
    if w.len() < DEVICES_HEADER || w[0] != DEVICES_VERSION {
        return None;
    }
    let more = w[1] & DEVICES_MORE != 0;
    let changed = usize::try_from(w[1] & !DEVICES_MORE).ok()?;
    let reported = usize::try_from(w[2]).ok()?;
    let end = DEVICE_WORDS.checked_mul(reported)?.checked_add(DEVICES_HEADER)?;
    let functions = w
        .get(DEVICES_HEADER..end)?
        .chunks_exact(DEVICE_WORDS)
        .map(|f| Function { address: f[0] as u16, state: f[1].min(3) as u8, left_d0: f[2], us: [f[3], f[4], f[5]] })
        .collect();
    Some(Devices { changed, more, functions })
}

/// Seconds with two decimals from microseconds, rounded up: "12.35".
fn seconds(us: u64) -> String {
    let hundredths = us.div_ceil(10_000);
    format!("{}.{:02}", hundredths / 100, hundredths % 100)
}

/// The millijoules the slower speeds saved against the fastest - None
/// unless the firmware gave the fastest's power and that of every entry
/// any time was spent at.
pub fn saved_mj(speeds: &Speeds) -> Option<u64> {
    let fastest = speeds.table.first()?.power_mw;
    if fastest == 0 {
        return None;
    }
    let mut nj: u128 = 0;
    for (n, speed) in speeds.table.iter().enumerate() {
        let us: u64 = speeds.per_cpu.iter().map(|(_, t)| t.get(n).copied().unwrap_or(0)).fold(0, u64::saturating_add);
        if us == 0 {
            continue;
        }
        if speed.power_mw == 0 {
            return None;
        }
        // us x mW is nJ.
        nj += u128::from(us) * u128::from(fastest.saturating_sub(speed.power_mw));
    }
    Some(u64::try_from(nj / 1_000_000).unwrap_or(u64::MAX))
}

/// What `energy` says of the speeds: a line for the table (or why there
/// is none), the time at each speed of all CPUs together, the changes,
/// and what was saved where the firmware's powers allow.
pub fn describe_speeds(speeds: &Speeds) -> Vec<String> {
    if speeds.table.is_empty() {
        return alloc::vec![String::from(
            "speeds: none chosen by the kernel (no P-state table taken: the CPU chooses its own (HWP), a virtual machine, or no _PSS) - no time at each speed to say"
        )];
    }
    let changes: u64 = speeds.per_cpu.iter().map(|(c, _)| *c).fold(0, u64::saturating_add);
    let mut out = alloc::vec![format!("speeds (the kernel's choice from the firmware's _PSS), {} CPU(s), {changes} changes:", speeds.per_cpu.len())];
    for (n, speed) in speeds.table.iter().enumerate() {
        let us: u64 = speeds.per_cpu.iter().map(|(_, t)| t.get(n).copied().unwrap_or(0)).fold(0, u64::saturating_add);
        let power = if speed.power_mw == 0 { String::from("power not known") } else { format!("{} mW", speed.power_mw) };
        out.push(format!("  {} MHz ({power}): {} s", speed.mhz, seconds(us)));
    }
    let fastest = speeds.table[0];
    out.push(match saved_mj(speeds) {
        Some(mj) => format!("  about {}.{:02} J saved against the fastest's {} mW (the firmware's _PSS powers; all CPUs; the speed cap's share included)", mj / 1000, mj % 1000 / 10, fastest.power_mw),
        None => String::from("  saved: not worked out (the firmware gave no power for a speed run at)"),
    });
    out
}

/// A D-state's name.
fn d(state: u8) -> &'static str {
    match state {
        0 => "D0",
        1 => "D1",
        2 => "D2",
        _ => "D3hot",
    }
}

/// What `energy` says of the devices: a line per function whose driver
/// changed its D-state, with its time in each lower state.
pub fn describe_devices(devices: &Devices) -> Vec<String> {
    if devices.changed == 0 {
        return alloc::vec![String::from("devices: no driver has changed its device's power state (D-state) since boot")];
    }
    let mut out = alloc::vec![String::from("devices' power states (D-states set by their drivers; time only - a D-state gives no power figure):")];
    for f in &devices.functions {
        let a = f.address;
        let mut line = format!("  {:02x}:{:02x}.{} now {}: left D0 {} time(s)", a >> 8, (a >> 3) & 0x1F, a & 7, d(f.state), f.left_d0);
        for (n, &us) in f.us.iter().enumerate() {
            if us > 0 || f.state as usize == n + 1 {
                line.push_str(&format!("; {} {} s", d(n as u8 + 1), seconds(us)));
            }
        }
        out.push(line);
    }
    let over = devices.changed.saturating_sub(devices.functions.len());
    // `more` comes only with some over: the kernel notes it once its
    // second table, past the first, is full.
    if over > 0 {
        let at_least = if devices.more { "at least " } else { "" };
        out.push(format!("  ({}{} more not counted: the kernel keeps {})", at_least, over, devices.functions.len()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use abi::energy::IDLE_VERSION;
    use alloc::vec;

    /// A reply: WORDS words, an idle part for `cpus` CPUs with no
    /// states, then `speeds` and `devices` words.
    fn reply(cpus: usize, speeds: &[u64], devices: &[u64]) -> Vec<u64> {
        let mut w = vec![0u64; WORDS];
        let mut idle = vec![0u64; IDLE_HEADER + IDLE_PER_CPU * cpus];
        idle[..4].copy_from_slice(&[IDLE_VERSION, cpus as u64, cpus as u64, 0]);
        w.extend(idle);
        w.extend(speeds);
        w.extend(devices);
        w
    }

    fn speeds_part(table: &[(u64, u64)], cpus: &[(u64, &[u64])]) -> Vec<u64> {
        let mut w = vec![SPEEDS_VERSION, table.len() as u64, cpus.len() as u64];
        for n in 0..ENTRIES_MAX {
            let (mhz, mw) = table.get(n).copied().unwrap_or((0, 0));
            w.extend([mhz, mw]);
        }
        for (changes, us) in cpus {
            w.push(*changes);
            w.extend((0..ENTRIES_MAX).map(|n| us.get(n).copied().unwrap_or(0)));
        }
        w
    }

    #[test]
    fn the_time_at_each_speed_and_what_it_saved() {
        // Two CPUs: 2400 MHz at 15 W, 1600 at 9 W, 800 at 4 W.
        let s = speeds_part(&[(2400, 15_000), (1600, 9_000), (800, 4_000)], &[(5, &[1_000_000, 2_000_000, 10_000_000]), (2, &[0, 500_000, 2_345_000])]);
        let d = vec![DEVICES_VERSION, 0, 0];
        let (speeds, devices) = parse(&reply(2, &s, &d)).unwrap();
        assert_eq!(speeds.table.len(), 3);
        // 1600: 2.5 s x 6000 mW = 15000 mJ; 800: 12.345 s x 11000 mW =
        // 135795 mJ - 150.79 J.
        assert_eq!(saved_mj(&speeds), Some(150_795));
        assert_eq!(
            describe_speeds(&speeds),
            vec![
                "speeds (the kernel's choice from the firmware's _PSS), 2 CPU(s), 7 changes:",
                "  2400 MHz (15000 mW): 1.00 s",
                "  1600 MHz (9000 mW): 2.50 s",
                "  800 MHz (4000 mW): 12.35 s",
                "  about 150.79 J saved against the fastest's 15000 mW (the firmware's _PSS powers; all CPUs; the speed cap's share included)",
            ]
        );
        assert_eq!(describe_devices(&devices), vec!["devices: no driver has changed its device's power state (D-state) since boot"]);
    }

    #[test]
    fn no_power_for_a_speed_run_at_no_joules() {
        let s = speeds_part(&[(2400, 15_000), (800, 0)], &[(1, &[1_000, 1_000])]);
        let (speeds, _) = parse(&reply(1, &s, &[DEVICES_VERSION, 0, 0])).unwrap();
        assert_eq!(saved_mj(&speeds), None);
        assert_eq!(describe_speeds(&speeds).last().unwrap(), "  saved: not worked out (the firmware gave no power for a speed run at)");
        // An entry with no power but never run at: still worked out.
        let s = speeds_part(&[(2400, 15_000), (800, 0)], &[(1, &[1_000, 0])]);
        let (speeds, _) = parse(&reply(1, &s, &[DEVICES_VERSION, 0, 0])).unwrap();
        assert_eq!(saved_mj(&speeds), Some(0));
        // The fastest's power not known: nothing to save against.
        let s = speeds_part(&[(2400, 0), (800, 4_000)], &[(1, &[0, 1_000])]);
        let (speeds, _) = parse(&reply(1, &s, &[DEVICES_VERSION, 0, 0])).unwrap();
        assert_eq!(saved_mj(&speeds), None);
        // No table: why.
        let (speeds, _) = parse(&reply(1, &speeds_part(&[], &[(0, &[])]), &[DEVICES_VERSION, 0, 0])).unwrap();
        assert!(describe_speeds(&speeds)[0].starts_with("speeds: none chosen by the kernel"));
    }

    #[test]
    fn each_devices_time_in_its_d_states() {
        let s = speeds_part(&[], &[]);
        // 00:04.0 in D3hot now, 3.5 s, left D0 twice; 01:00.1 back in
        // D0 after 0.25 s in D1 and 8.75 s in D2; one more not kept.
        // 00:06.0 just put in D1: its state said, though no time yet.
        let d = vec![DEVICES_VERSION, 4, 3, 0x20, 3, 2, 0, 0, 3_500_000, 0x101, 0, 1, 250_000, 8_750_000, 0, 0x30, 1, 1, 0, 0, 0];
        let (_, devices) = parse(&reply(0, &s, &d)).unwrap();
        assert_eq!(
            describe_devices(&devices),
            vec![
                "devices' power states (D-states set by their drivers; time only - a D-state gives no power figure):",
                "  00:04.0 now D3hot: left D0 2 time(s); D3hot 3.50 s",
                "  01:00.1 now D0: left D0 1 time(s); D1 0.25 s; D2 8.75 s",
                "  00:06.0 now D1: left D0 1 time(s); D1 0.00 s",
                "  (1 more not counted: the kernel keeps 3)",
            ]
        );
        // More than the kernel noted: "at least".
        let d = vec![DEVICES_VERSION, 3 | DEVICES_MORE, 1, 0x20, 3, 2, 0, 0, 3_500_000];
        let (_, devices) = parse(&reply(0, &s, &d)).unwrap();
        assert_eq!((devices.changed, devices.more), (3, true));
        assert_eq!(describe_devices(&devices).last().unwrap(), "  (at least 2 more not counted: the kernel keeps 1)");
        // Every one kept: no line of those not counted.
        let d = vec![DEVICES_VERSION, 1, 1, 0x20, 0, 1, 0, 0, 0];
        let (_, devices) = parse(&reply(0, &s, &d)).unwrap();
        assert_eq!(describe_devices(&devices), vec![
            "devices' power states (D-states set by their drivers; time only - a D-state gives no power figure):",
            "  00:04.0 now D0: left D0 1 time(s)",
        ]);
    }

    #[test]
    fn an_old_kernel_or_a_short_reply() {
        // Only the idle part: an older kernel.
        assert_eq!(parse(&reply(2, &[], &[])), None);
        // Another version of either part.
        let mut s = speeds_part(&[(2400, 1)], &[(0, &[0])]);
        assert!(parse(&reply(1, &s, &[DEVICES_VERSION, 0, 0])).is_some());
        assert_eq!(parse(&reply(1, &s, &[DEVICES_VERSION + 1, 0, 0])), None);
        s[0] = SPEEDS_VERSION + 1;
        assert_eq!(parse(&reply(1, &s, &[DEVICES_VERSION, 0, 0])), None);
        // A count of CPUs or functions past the words: refused, not read past.
        let s = speeds_part(&[(2400, 1)], &[(0, &[0])]);
        let mut cut = reply(1, &s, &[DEVICES_VERSION, 1, 1, 0x20]);
        assert_eq!(parse(&cut), None);
        cut.truncate(cut.len() - 5);
        assert_eq!(parse(&cut), None);
        assert_eq!(parse(&[0; 3]), None);
        // The reply's words, then less than the idle part's header: none
        // of its words read.
        for short in 0..IDLE_HEADER {
            assert_eq!(parse(&vec![0; WORDS + short]), None, "{short} words of the idle part");
        }
        let mut huge = reply(1, &s, &[DEVICES_VERSION, 0, 0]);
        huge[WORDS + 2] = u64::MAX;
        assert_eq!(parse(&huge), None);
    }
}
