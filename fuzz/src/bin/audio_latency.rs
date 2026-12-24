//! The driver's LATENCY answer (abi::audio::Latency, k239-lead-1), as
//! `soundlag` reads it: any bytes - the driver is another program. What
//! must hold: no panic; what is taken is exactly `BYTES` long, written
//! back the same, and keeps the rules `decode` says (the least within
//! the average within the most, nothing measured all zero, the lead
//! within its longest).
#![no_main]
use abi::audio::Latency;

fuzz::fuzz_target!(|data: &[u8]| {
    if let Some(l) = Latency::decode(data) {
        assert_eq!(data.len(), Latency::BYTES);
        assert_eq!(&l.encode()[..], data, "written back as read");
        assert!(l.lead <= l.lead_most);
        if l.ahead_count == 0 {
            assert_eq!((l.ahead_least, l.ahead_most, l.ahead_average), (0, 0, 0));
        } else {
            assert!(l.ahead_least <= l.ahead_average && l.ahead_average <= l.ahead_most);
        }
    }
});
