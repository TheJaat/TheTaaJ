//! THROTTLE_STATES' table (kernel/kernel64/src/throttle.rs,
//! tstates-apply-1): what the power service hands the kernel from the
//! firmware's `_TSS`, checked before any of it reaches
//! IA32_CLOCK_MODULATION. The first byte chooses the CPU's features and
//! the state in force; the rest is the table. A table taken must be one
//! the MSR takes, as slow as it says and no slower.
#![no_main]
use kernel64::throttle::{check, describe, duty, parse, Features};
fuzz::fuzz_target!(|data: &[u8]| {
    let Some((&first, table)) = data.split_first() else { return 0 };
    let features = Features { intel: first & 1 != 0, clock_modulation: first & 2 != 0, extended: first & 4 != 0, hypervisor: first & 8 != 0 };
    let limit = usize::from(first >> 4);
    let Ok((entries, n)) = parse(table) else { return 0 };
    let entries = &entries[..n];
    if check(entries, limit, &features).is_err() {
        return 0;
    }
    let _ = describe(entries, limit);
    if n == 0 {
        return 0;
    }
    assert!(features.intel && features.clock_modulation && !features.hypervisor);
    assert!(limit < n);
    assert_eq!((entries[0].percent, entries[0].control), (100, 0));
    let half = if features.extended { 10_000 / 32 } else { 10_000 / 16 };
    for (k, e) in entries.iter().enumerate() {
        assert!(e.control <= 0x1F, "a bit past the MSR's five");
        assert!(e.percent >= 1 && e.percent <= 100);
        if k > 0 {
            assert!(e.percent < entries[k - 1].percent);
            assert!(e.control & abi::throttle::CONTROL_ENABLE != 0);
            assert!(features.extended || e.control & 1 == 0);
        }
        let d = duty(e.control, features.extended).expect("a value the CPU takes");
        assert!(d > 0 && d.abs_diff(e.percent * 100) <= half);
    }
});
