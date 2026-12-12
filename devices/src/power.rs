//! Power profiles (K246) and each program's share of the power (K247):
//! the rules, with no machine in them - tested on the host. The shell's
//! `profile` applies a profile; `top` shows the shares.
//!
//! A profile is three things:
//!   - **the CPU's speed policy** - the kernel's side (ENERGY_INFO):
//!     where the CPU chooses its own speed (Intel's HWP), its
//!     energy/performance preference; where the CPU has a table of
//!     speeds instead (ACPI's `_PSS`), K157's policy will read the same
//!     profile; under QEMU and KVM there is neither, and it says so;
//!   - **the screen's blank time** - the display's (K244's Blank);
//!   - **devices' idle timeouts** - none yet: the drivers with an idle
//!     state of their own (a disk's standby timer, a network card's
//!     power save, USB's selective suspend) do not have one yet. The
//!     field is here so that each takes it as it gets one.
//!
//! **On battery** (`profile auto`): the saver on battery, balanced on
//! mains - `automatic`. TheTaaJ does not read a battery yet (K17:
//! ACPI's `_BST` on the control-method battery, PNP0C0A), and QEMU has
//! no battery device to read (its `-device help` lists none; the ACPI
//! battery series was never merged): until then `auto` is balanced,
//! and says why.

/// A power profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Profile {
    pub name: &'static str,
    /// abi::energy::PROFILE_*.
    pub number: u64,
    /// The screen goes off after this many idle minutes.
    pub blank_minutes: u8,
    /// Devices' idle time before their low-power state, in seconds.
    pub device_idle_seconds: u32,
    pub about: &'static str,
}

pub const PROFILES: [Profile; 3] = [
    Profile { name: "saver", number: 0, blank_minutes: 2, device_idle_seconds: 30, about: "the CPU kept slow, the screen off after 2 minutes" },
    Profile { name: "balanced", number: 1, blank_minutes: 10, device_idle_seconds: 120, about: "the CPU's own choice, the screen off after 10 minutes" },
    Profile { name: "performance", number: 2, blank_minutes: 30, device_idle_seconds: 600, about: "the CPU kept fast, the screen off after 30 minutes" },
];

/// `profile auto` (thermal-1, battery-1): not a profile but "follow
/// the power source" - the kernel holds the saver on battery, balanced
/// on mains or when it is not known (`automatic`'s rule, now applied
/// whenever the `power` service reads the source change).
pub static AUTO: Profile = Profile { number: abi::energy::PROFILE_AUTO, ..PROFILES[1] };

pub fn by_name(name: &str) -> Option<&'static Profile> {
    PROFILES.iter().find(|p| p.name == name)
}

pub fn by_number(n: u64) -> Option<&'static Profile> {
    PROFILES.iter().find(|p| p.number == n)
}

/// `profile auto`: the saver on battery, balanced on mains or when the
/// battery is not known (None).
pub fn automatic(on_battery: Option<bool>) -> &'static Profile {
    if on_battery == Some(true) {
        &PROFILES[0]
    } else {
        &PROFILES[1]
    }
}

/// A wake-up weighed as this much CPU time: bringing a CPU out of a
/// deep idle state and refilling its caches costs about as much energy
/// as 50 µs of running (Intel's and Linux powertop's figures put it at
/// tens of µs; the exact number matters less than counting them).
pub const WAKEUP_AS_NS: u64 = 50_000;

/// Each program's share of the power over an interval, in tenths of a
/// percent of the whole: its CPU time and its wake-ups (weighed as
/// `WAKEUP_AS_NS` each) over everyone's. `use_` is (CPU ns, wake-ups)
/// each, over the interval; the shares go to `out` (as long). They add
/// up to at most 1000.
pub fn shares(use_: &[(u64, u64)], out: &mut [u64]) {
    let cost = |&(ns, wakeups): &(u64, u64)| u128::from(ns) + u128::from(wakeups) * u128::from(WAKEUP_AS_NS);
    let total: u128 = use_.iter().map(cost).sum();
    for (share, u) in out.iter_mut().zip(use_) {
        *share = if total == 0 { 0 } else { (cost(u) * 1000 / total) as u64 };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_are_found_by_name_and_number() {
        for (n, p) in PROFILES.iter().enumerate() {
            assert_eq!(by_name(p.name), Some(p));
            assert_eq!(by_number(n as u64), Some(p));
        }
        assert_eq!(by_name("turbo"), None);
        // Each step saves more: a shorter blank and shorter timeouts.
        assert!(PROFILES.windows(2).all(|w| w[0].blank_minutes < w[1].blank_minutes && w[0].device_idle_seconds < w[1].device_idle_seconds));
        assert!(PROFILES.iter().all(|p| p.blank_minutes <= 240), "within display blank's range (gui::idle::MOST_MINUTES)");
    }

    #[test]
    fn automatic_is_the_saver_only_on_battery() {
        assert_eq!(automatic(Some(true)).name, "saver");
        assert_eq!(automatic(Some(false)).name, "balanced");
        assert_eq!(automatic(None).name, "balanced", "no battery known");
    }

    #[test]
    fn shares_weigh_cpu_time_and_wake_ups() {
        let of = |u: &[(u64, u64)]| {
            let mut out = [7u64; 3];
            shares(u, &mut out[..u.len()]);
            out
        };
        assert_eq!(of(&[(0, 0), (0, 0)])[..2], [0, 0]);
        // 1 ms of CPU, against 20 wake-ups (20 x 50 µs = 1 ms): even.
        assert_eq!(of(&[(1_000_000, 0), (0, 20)])[..2], [500, 500]);
        // A busy program and an idle one that wakes often.
        let s = of(&[(900_000_000, 10), (1_000_000, 2_000), (0, 0)]);
        assert!(s[0] > 850 && s[1] >= 100 && s[2] == 0 && s.iter().sum::<u64>() <= 1000, "{s:?}");
    }
}
