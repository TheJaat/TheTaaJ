//! HID report descriptors and reports (hid/src/report.rs): a USB or
//! I2C device's own description of its reports, then reports it sends.
//! The first byte splits the input: that many bytes of descriptor, the
//! rest reports (`fuzz::pieces`). Nothing may panic, and an absolute
//! pointer's position must be on the screen.
#![no_main]
fuzz::fuzz_target!(|data: &[u8]| {
    let (&split, rest) = match data.split_first() {
        Some(x) => x,
        None => return 0,
    };
    let split = (usize::from(split) * 16).min(rest.len());
    let (descriptor, reports) = rest.split_at(split);
    if let Ok(d) = hid::report::Descriptor::parse(descriptor) {
        for report in fuzz::pieces(reports) {
            let _ = hid::report::pointer(&d, report);
            let _ = hid::report::touchpad(&d, report);
            let _ = hid::report::pointing(&d);
            if let Some(a) = hid::report::absolute(&d, report) {
                assert!((0..=hid::report::ABSOLUTE_MAX).contains(&a.x) && (0..=hid::report::ABSOLUTE_MAX).contains(&a.y));
            }
        }
    }
});
