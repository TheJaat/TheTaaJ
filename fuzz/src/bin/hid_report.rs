//! HID report descriptors and reports (hid/src/report.rs): a USB or
//! I2C device's own description of its reports, then reports it sends.
//! The first byte splits the input: that many bytes of descriptor, the
//! rest reports (`fuzz::pieces`). Nothing may panic, an absolute
//! pointer's position and a touchscreen's fingers must be on the screen,
//! a keyboard's report its boot form (each key once, or rollover),
//! and a touchscreen's frame no bigger than the display's.
#![no_main]
fuzz::fuzz_target!(|data: &[u8]| {
    let (&split, rest) = match data.split_first() {
        Some(x) => x,
        None => return 0,
    };
    let split = (usize::from(split) * 16).min(rest.len());
    let (descriptor, reports) = rest.split_at(split);
    if let Ok(d) = hid::report::Descriptor::parse(descriptor) {
        let mut frames = hid::report::Frames::new();
        let on_screen = |v: i32| (0..=hid::report::ABSOLUTE_MAX).contains(&v);
        for report in fuzz::pieces(reports) {
            let _ = hid::report::pointer(&d, report);
            if let Some(boot) = hid::report::keyboard(&d, report) {
                // The boot form: modifiers, a zero byte, six keys, each
                // a key (4 to 0xDF), each once, or all ErrorRollOver.
                assert_eq!(boot[1], 0);
                let keys = &boot[2..];
                if !keys.iter().all(|&k| k == 1) {
                    let held: Vec<u8> = keys.iter().copied().filter(|&k| k != 0).collect();
                    assert!(held.iter().all(|&k| (4..=0xDF).contains(&k)));
                    assert!(keys[held.len()..].iter().all(|&k| k == 0), "keys first, then zeros");
                    assert!(held.iter().enumerate().all(|(i, k)| !held[..i].contains(k)));
                }
            }
            let _ = hid::report::touchpad(&d, report);
            let _ = hid::report::pointing(&d);
            if let Some(a) = hid::report::absolute(&d, report) {
                assert!(on_screen(a.x) && on_screen(a.y));
            }
            if let Some(t) = hid::report::touchscreen(&d, report) {
                assert!(t.contacts.iter().flatten().all(|c| on_screen(c.x) && on_screen(c.y)));
                if let Some(frame) = frames.feed(&t) {
                    assert!(frame.count <= hid::report::FRAME_FINGERS);
                    assert!(frame.fingers().iter().all(|f| usize::from(f.0) < hid::report::FRAME_FINGERS));
                }
            }
        }
    }
});
