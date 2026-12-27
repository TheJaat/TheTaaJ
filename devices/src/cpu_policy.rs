//! The CPUs' power policy (K157, k157-cpu-power-1): what the cpupower
//! service asks of the kernel for each power profile - the rules, with
//! no machine in them, tested on the host.
//!
//! The kernel keeps the mechanism: it enters the idle state that pays
//! for the time to its next timer, and chooses each CPU's speed from its
//! load each window (perf-loop-1), or lets HWP choose. This policy sets
//! the limits it works inside, through the cpu-power handle that only
//! cpupower holds (call::CPU_POWER):
//! - **the idle limit**, the longest exit latency an idle CPU may take:
//!   a woken thread waits that long at most for its CPU to wake;
//! - **the speed floor and ceiling** (percent of the fastest) and HWP's
//!   **energy-performance preference** (EPP).
//!
//! The profile itself stays the user's choice (`profile`, Settings);
//! `auto` and passive cooling are already folded into the profile the
//! kernel says is in force. The thermal cap stays over all of it.
//!
//! No latency hint exists from the scheduler or the sound services (no
//! PM-QoS-like request yet): the idle limit is the only bound on a
//! wake-up's exit latency, which is why balanced keeps idle-loop-1's
//! 200 us.

use alloc::format;
use alloc::string::String;

/// What the policy asks of the kernel for a profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CpuPolicy {
    /// The profile's name (devices::power's).
    pub name: &'static str,
    /// The longest idle-state exit latency, microseconds.
    pub idle_limit_us: u64,
    /// The speed floor and ceiling, percent of the fastest.
    pub min_percent: u8,
    pub max_percent: u8,
    /// HWP's preference; None leaves the profile's (devices::power's,
    /// the kernel's Profile::epp: 0xC0 saver, 0x80 balanced).
    pub epp: Option<u8>,
}

impl CpuPolicy {
    /// CPU_POWER's SPEED value for every CPU.
    pub fn speed(&self) -> u64 {
        abi::cpu_power::speed(self.min_percent, self.max_percent, self.epp)
    }

    /// The line cpupower logs: `balanced: idle states up to 200 us,
    /// speed 0-100 %, the profile's EPP`.
    pub fn describe(&self) -> String {
        let idle = match self.idle_limit_us {
            0 => String::from("halt only"),
            us if us >= u64::from(abi::idle::LATENCY_MAX_US) => String::from("idle states as deep as pays"),
            us => format!("idle states up to {us} us"),
        };
        let epp = match self.epp {
            Some(e) => format!("EPP {e}"),
            None => String::from("the profile's EPP"),
        };
        format!("{}: {idle}, speed {}-{} %, {epp}", self.name, self.min_percent, self.max_percent)
    }
}

/// The policy for the profile in force (abi::energy::PROFILE_*; any
/// other number - none should come - as balanced):
/// - **performance**: C1-class idle states only (20 us: C1 and C1E,
///   no deep state's wake on a woken thread's path), the speed never
///   under half the fastest, EPP 0 (all for performance);
/// - **balanced**: idle states up to 200 us (idle-loop-1's limit, the
///   kernel's default), the whole speed range, the profile's EPP;
/// - **saver**: idle states as deep as pay (10 ms, abi::idle's most),
///   the whole range - the governor's saver rule already keeps the
///   speed under the middle - and the profile's EPP.
pub fn for_profile(profile: u64) -> CpuPolicy {
    match profile {
        abi::energy::PROFILE_PERFORMANCE => CpuPolicy { name: "performance", idle_limit_us: 20, min_percent: 50, max_percent: 100, epp: Some(0) },
        abi::energy::PROFILE_SAVER => {
            CpuPolicy { name: "saver", idle_limit_us: u64::from(abi::idle::LATENCY_MAX_US), min_percent: 0, max_percent: 100, epp: None }
        }
        _ => CpuPolicy { name: "balanced", idle_limit_us: abi::cpu_power::IDLE_LIMIT_DEFAULT_US, min_percent: 0, max_percent: 100, epp: None },
    }
}

/// What to do after a look (cpupower's loop): the policy to apply when
/// the profile in force differs from the one last applied (None at the
/// start: always), nothing otherwise.
pub fn changed(applied: Option<u64>, now: u64) -> Option<CpuPolicy> {
    (applied != Some(now)).then(|| for_profile(now))
}

#[cfg(test)]
mod tests {
    use super::*;
    use abi::energy::{PROFILE_BALANCED, PROFILE_PERFORMANCE, PROFILE_SAVER};

    #[test]
    fn each_profile_has_its_limits() {
        let b = for_profile(PROFILE_BALANCED);
        assert_eq!((b.idle_limit_us, b.min_percent, b.max_percent, b.epp), (200, 0, 100, None), "balanced is the kernel's default");
        assert_eq!(b.speed(), kernel_default_speed());
        let p = for_profile(PROFILE_PERFORMANCE);
        assert_eq!((p.idle_limit_us, p.min_percent, p.max_percent, p.epp), (20, 50, 100, Some(0)));
        let s = for_profile(PROFILE_SAVER);
        assert_eq!((s.idle_limit_us, s.min_percent, s.max_percent, s.epp), (10_000, 0, 100, None));
        assert_eq!(for_profile(77), b, "a number that is none: balanced");
        // The limits order the profiles: deeper idle and no floor towards the saver.
        assert!(p.idle_limit_us < b.idle_limit_us && b.idle_limit_us < s.idle_limit_us);
        assert!(p.min_percent > b.min_percent && b.min_percent == s.min_percent);
        // Every one is a value the kernel takes (kernel64::cpupower::parse_speed's rules).
        for c in [p, b, s] {
            assert!(c.min_percent <= c.max_percent && (1..=100).contains(&c.max_percent));
            assert!(c.idle_limit_us <= u64::from(abi::idle::LATENCY_MAX_US));
        }
    }

    /// SPEED's value for no limits: what the kernel holds before any.
    fn kernel_default_speed() -> u64 {
        abi::cpu_power::speed(0, 100, None)
    }

    #[test]
    fn the_lines() {
        assert_eq!(for_profile(PROFILE_BALANCED).describe(), "balanced: idle states up to 200 us, speed 0-100 %, the profile's EPP");
        assert_eq!(for_profile(PROFILE_PERFORMANCE).describe(), "performance: idle states up to 20 us, speed 50-100 %, EPP 0");
        assert_eq!(for_profile(PROFILE_SAVER).describe(), "saver: idle states as deep as pays, speed 0-100 %, the profile's EPP");
        let none = CpuPolicy { idle_limit_us: 0, ..for_profile(PROFILE_BALANCED) };
        assert!(none.describe().starts_with("balanced: halt only,"));
    }

    #[test]
    fn applied_again_only_on_a_change() {
        assert_eq!(changed(None, PROFILE_BALANCED), Some(for_profile(PROFILE_BALANCED)), "the start: always");
        assert_eq!(changed(Some(PROFILE_BALANCED), PROFILE_BALANCED), None);
        assert_eq!(changed(Some(PROFILE_BALANCED), PROFILE_PERFORMANCE), Some(for_profile(PROFILE_PERFORMANCE)));
        assert_eq!(changed(Some(PROFILE_PERFORMANCE), PROFILE_SAVER).map(|c| c.name), Some("saver"));
    }
}
