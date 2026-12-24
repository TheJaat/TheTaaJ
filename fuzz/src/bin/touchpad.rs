//! A precision touchpad's reports made into a pointer (hid/src/touchpad.rs,
//! i2c-hid-1, K220): its descriptor, its Input Mode feature report, and
//! its reports turned into fingers, then into a mouse's motion, wheel
//! and clicks - what the i2chid driver does with every report. The
//! first byte splits the input: that many 16-byte steps of descriptor,
//! the rest reports (`fuzz::pieces`), each report's first byte also the
//! milliseconds since the last. Nothing may panic, the feature report
//! fits its buffer and starts with its ID, and only the left and right
//! buttons are ever pressed.
#![no_main]
use hid::report::{self, Descriptor, Frames};
use hid::touchpad::{self, Motion};

fuzz::fuzz_target!(|data: &[u8]| {
    let (&split, rest) = match data.split_first() {
        Some(x) => x,
        None => return 0,
    };
    let split = (usize::from(split) * 16).min(rest.len());
    let (descriptor, reports) = rest.split_at(split);
    let Ok(d) = Descriptor::parse(descriptor) else { return 0 };
    let mut feature = [0u8; 16];
    if let Some((id, n)) = touchpad::input_mode_report(&d, &mut feature) {
        assert!(n <= feature.len());
        if d.has_ids {
            assert!(n >= 1 && feature[0] == id);
        }
    }
    let (x_min, x_max) = touchpad::x_range(&d).unwrap_or((0, 4095));
    let mut motion = Motion::new(x_min, x_max);
    let mut frames = Frames::new();
    let mut now = 0u64;
    for r in fuzz::pieces(reports) {
        now += u64::from(r.first().copied().unwrap_or(0));
        let Some(touches) = report::touchpad(&d, r) else { continue };
        if let Some(frame) = frames.feed(&touches) {
            motion.frame(now, &frame, touches.button, &mut |e| assert!(e.buttons <= 2, "{e:?}"));
        }
    }
});
