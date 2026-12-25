//! Report descriptors as real devices give them, a precision touchpad's
//! reports taken apart, and HID over I2C through a simulated DesignWare
//! controller with a simulated touchpad on its bus.

use crate::designware::{self, reg, Controller, Speed};
use crate::i2c::{self, Bus, Device, Failure, HidDescriptor};
use crate::report::{self, Descriptor, Error, Kind};
use crate::touchpad;
use std::collections::VecDeque;
use std::vec::Vec;

/// A wheel mouse's descriptor (the common one: three buttons, 8-bit X
/// and Y, a wheel).
const MOUSE: &[u8] = &[
    0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x09, 0x01, 0xA1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29, 0x03, 0x15, 0x00, 0x25, 0x01, 0x95, 0x03,
    0x75, 0x01, 0x81, 0x02, 0x95, 0x01, 0x75, 0x05, 0x81, 0x03, 0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x09, 0x38, 0x15, 0x81, 0x25, 0x7F,
    0x75, 0x08, 0x95, 0x03, 0x81, 0x06, 0xC0, 0xC0,
];

/// A precision touchpad's descriptor, laid out as Microsoft's sample is:
/// report 1, two fingers (tip switch, confidence, contact ID, 12-bit X
/// and Y), scan time, contact count, the button; and a feature report
/// (2) with the most contacts.
fn touchpad_descriptor() -> Vec<u8> {
    let finger = [
        0x05, 0x0D, 0x09, 0x22, 0xA1, 0x02, // Digitizer, Finger, Collection (Logical)
        0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x01, // 0..1, 1 bit
        0x09, 0x47, 0x81, 0x02, // Confidence
        0x09, 0x42, 0x81, 0x02, // Tip Switch
        0x95, 0x06, 0x81, 0x03, // 6 bits of padding
        0x75, 0x08, 0x95, 0x01, 0x25, 0x05, 0x09, 0x51, 0x81, 0x02, // Contact ID, 8 bits
        0x05, 0x01, 0x75, 0x10, 0x26, 0xFF, 0x0F, // Generic Desktop, 16 bits, max 4095
        0x09, 0x30, 0x81, 0x02, // X
        0x26, 0xFF, 0x07, 0x09, 0x31, 0x81, 0x02, // max 2047, Y
        0xC0,
    ];
    let mut d = vec![0x05, 0x0D, 0x09, 0x05, 0xA1, 0x01, 0x85, 0x01]; // Digitizer, Touch Pad, Application, ID 1
    d.extend_from_slice(&finger);
    d.extend_from_slice(&finger);
    d.extend_from_slice(&[
        0x05, 0x0D, 0x55, 0x0C, 0x66, 0x01, 0x10, 0x47, 0xFF, 0xFF, 0x00, 0x00, 0x27, 0xFF, 0xFF, 0x00, 0x00, // unit, scan-time range
        0x75, 0x10, 0x95, 0x01, 0x09, 0x56, 0x81, 0x02, // Scan Time
        0x09, 0x54, 0x25, 0x7F, 0x95, 0x01, 0x75, 0x08, 0x81, 0x02, // Contact Count
        0x05, 0x09, 0x09, 0x01, 0x25, 0x01, 0x75, 0x01, 0x95, 0x01, 0x81, 0x02, // Button 1
        0x95, 0x07, 0x81, 0x03, // padding
        0x05, 0x0D, 0x85, 0x02, 0x09, 0x55, 0x25, 0x0A, 0x75, 0x08, 0x95, 0x01, 0xB1, 0x02, // feature: Contact Count Maximum
        0xC0,
    ]);
    d
}

#[test]
fn a_wheel_mouse_report_is_taken_apart() {
    let d = Descriptor::parse(MOUSE).unwrap();
    assert!(!d.has_ids);
    assert_eq!(d.applications().collect::<Vec<_>>(), [report::MOUSE]);
    assert_eq!(d.report_length(Kind::Input, 0), 4);
    // Buttons 1 and 3, X -5, Y +3, the wheel down one.
    assert_eq!(report::pointer(&d, &[0b101, (-5i8) as u8, 3, 0xFF]), Some((0b101, -5, 3, -1)));
    assert_eq!(report::pointer(&d, &[0b101, 1]), None, "a report cut short");
    assert!(report::touchpad(&d, &[0; 4]).is_none());
}

#[test]
fn a_precision_touchpads_fingers_are_read() {
    let d = Descriptor::parse(&touchpad_descriptor()).unwrap();
    assert!(d.has_ids);
    assert_eq!(d.applications().collect::<Vec<_>>(), [report::TOUCH_PAD]);
    // Two fingers of 6 bytes, scan time 2, count 1, button 1: 16 bytes.
    assert_eq!(d.report_length(Kind::Input, 1), 16);
    assert_eq!(d.report_length(Kind::Feature, 2), 1);
    let mut r = vec![1u8];
    // Finger 0: confident, touching, ID 3, X 1000, Y 500.
    r.extend_from_slice(&[0b11, 3, 0xE8, 0x03, 0xF4, 0x01]);
    // Finger 1: lifted, ID 4, X 4095, Y 2047.
    r.extend_from_slice(&[0b01, 4, 0xFF, 0x0F, 0xFF, 0x07]);
    r.extend_from_slice(&[0x10, 0x27, 2, 1]);
    let t = report::touchpad(&d, &r).unwrap();
    assert_eq!(t.contacts[0], Some(report::Contact { id: 3, touching: true, x: 1000, y: 500 }));
    assert_eq!(t.contacts[1], Some(report::Contact { id: 4, touching: false, x: 4095, y: 2047 }));
    assert_eq!(t.contacts[2], None);
    assert_eq!(t.count, Some(2));
    assert!(t.button);
    // Another report ID is not this report.
    r[0] = 2;
    assert!(report::touchpad(&d, &r).is_none());
}

/// A touchscreen's descriptor (usb-touch-1), as a hybrid one is: report
/// 1 with two fingers (tip switch, contact ID, X 0..4095, Y 0..2047)
/// and the contact count - the touchpad's layout under a Touch Screen
/// application, with no button.
fn touchscreen_descriptor() -> Vec<u8> {
    let mut d = touchpad_descriptor();
    // Touch Pad (0x05) becomes Touch Screen (0x04).
    assert_eq!(d[3], 0x05);
    d[3] = 0x04;
    d
}

/// Report 1 of `touchscreen_descriptor`: two fingers (tip, ID, X, Y),
/// the contact count.
fn screen_report(fingers: [(bool, u8, u16, u16); 2], count: u8) -> Vec<u8> {
    let mut r = vec![1u8];
    for (tip, id, x, y) in fingers {
        r.extend_from_slice(&[u8::from(tip) << 1 | 1, id]);
        r.extend_from_slice(&x.to_le_bytes());
        r.extend_from_slice(&y.to_le_bytes());
    }
    r.extend_from_slice(&[0, 0, count, 0]);
    r
}

const UP: (bool, u8, u16, u16) = (false, 0, 0, 0);

#[test]
fn a_touchscreen_is_told_from_a_touchpad_and_a_tablet_and_its_fingers_scaled() {
    let screen = Descriptor::parse(&touchscreen_descriptor()).unwrap();
    assert_eq!(report::pointing(&screen), report::Pointing::Touchscreen);
    // A touchpad's fingers move a pointer: not a touchscreen.
    let pad = Descriptor::parse(&touchpad_descriptor()).unwrap();
    assert_ne!(report::pointing(&pad), report::Pointing::Touchscreen);
    assert_eq!(report::pointing(&Descriptor::parse(&qemu_tablet()).unwrap()), report::Pointing::Absolute);
    assert_eq!(report::pointing(&Descriptor::parse(MOUSE).unwrap()), report::Pointing::Relative);
    // X 4095 of 0..4095 is the right edge; Y 1024 of 0..2047 about the middle.
    let t = report::touchscreen(&screen, &screen_report([(true, 7, 4095, 1024), (false, 9, 0, 0)], 1)).unwrap();
    assert_eq!(t.contacts[0], Some(report::Contact { id: 7, touching: true, x: report::ABSOLUTE_MAX, y: 1024 * 0x7FFF / 2047 }));
    // Past the range: on the edge, never off the screen.
    let t = report::touchscreen(&screen, &screen_report([(true, 7, 0xFFFF, 0xFFFF), UP], 1)).unwrap();
    assert_eq!((t.contacts[0].unwrap().x, t.contacts[0].unwrap().y), (report::ABSOLUTE_MAX, report::ABSOLUTE_MAX));
    assert!(report::touchscreen(&screen, &[2, 0, 0]).is_none(), "another report");
}

#[test]
fn fingers_are_numbered_while_down_and_hybrid_reports_collected() {
    let d = Descriptor::parse(&touchscreen_descriptor()).unwrap();
    // X 2047 of 0..4095.
    const HALF: i32 = 2047 * 0x7FFF / 4095;
    let mut frames = report::Frames::new();
    let mut feed = |fingers, count| frames.feed(&report::touchscreen(&d, &screen_report(fingers, count)).unwrap()).map(|f| f.fingers().to_vec());
    // One finger, ID 40: number 0. The unused second slot is not read
    // (the count says 1).
    assert_eq!(feed([(true, 40, 0, 0), (true, 99, 10, 10)], 1), Some(vec![(0, 0, 0)]));
    // A second finger, ID 41: number 1, the first keeps 0.
    assert_eq!(feed([(true, 41, 2047, 0), (true, 40, 0, 0)], 2), Some(vec![(1, HALF, 0), (0, 0, 0)]));
    // The first lifts (tip off, still reported this once): the second
    // keeps its number.
    assert_eq!(feed([(false, 40, 0, 0), (true, 41, 2047, 0)], 2), Some(vec![(1, HALF, 0)]));
    // A new finger takes the lowest free number, 0 again.
    assert_eq!(feed([(true, 41, 2047, 0), (true, 42, 0, 2047)], 2), Some(vec![(1, HALF, 0), (0, 0, 0x7FFF)]));
    // Hybrid: four fingers in a frame, two a report - nothing until the
    // second report (count 0) brings the rest.
    assert_eq!(feed([(true, 41, 0, 0), (true, 42, 0, 0)], 4), None);
    let frame = feed([(true, 43, 0, 0), (true, 44, 0, 0)], 0).unwrap();
    assert_eq!(frame.iter().map(|f| f.0).collect::<Vec<_>>(), [1, 0, 2, 3]);
    // All lifted: said once, not again.
    assert_eq!(feed([(false, 41, 0, 0), UP], 1), Some(vec![]));
    assert_eq!(feed([UP, UP], 1), None);
    // A count of 0 with no frame begun: a stray report, not a frame -
    // not "all lifted" while a finger is down.
    assert_eq!(feed([(true, 6, 0, 0), UP], 1), Some(vec![(0, 0, 0)]));
    assert_eq!(feed([UP, UP], 0), None);
    assert_eq!(feed([(false, 6, 0, 0), UP], 1), Some(vec![]));
    // The same ID twice in a frame (a device's mistake): once.
    assert_eq!(feed([(true, 5, 0, 0), (true, 5, 100, 100)], 2), Some(vec![(0, 0, 0)]));
}

#[test]
fn more_fingers_than_a_frame_has_are_left_out() {
    let mut frames = report::Frames::new();
    let mut seen = Vec::new();
    // Twelve fingers down, two a report (count 12, then 0s): one frame,
    // at the sixth report, ten numbered - the last report's fingers are
    // counted off, not taken as a frame of their own (all lifted).
    for n in 0..6 {
        let contact = |k: i32| Some(report::Contact { id: 100 + k, touching: true, x: k, y: k });
        let mut t = report::Touches { count: Some(if n == 0 { 12 } else { 0 }), ..Default::default() };
        t.contacts[0] = contact(2 * n);
        t.contacts[1] = contact(2 * n + 1);
        if let Some(frame) = frames.feed(&t) {
            seen.push(frame);
        }
    }
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].count, report::FRAME_FINGERS);
    let mut numbers: Vec<u8> = seen[0].fingers().iter().map(|f| f.0).collect();
    numbers.sort();
    assert_eq!(numbers, (0..10).collect::<Vec<u8>>());
}

#[test]
fn bad_descriptors_are_refused_and_push_pop_and_long_items_read() {
    assert_eq!(Descriptor::parse(&[0x05, 0x01, 0xA1, 0x01]).err(), Some(Error::Unbalanced));
    assert_eq!(Descriptor::parse(&[0xC0]).err(), Some(Error::Unbalanced));
    assert_eq!(Descriptor::parse(&[0x26, 0xFF]).err(), Some(Error::Truncated));
    assert_eq!(Descriptor::parse(&[0x75, 0x40, 0x95, 0x01, 0x81, 0x02]).err(), Some(Error::FieldTooWide));
    assert_eq!(Descriptor::parse(&[0xB4]).err(), Some(Error::Unbalanced), "Pop with nothing pushed");
    // Push the 8-bit size, change it, pop it back; a long item skipped;
    // a four-byte usage naming its own page.
    let d = Descriptor::parse(&[
        0x75, 0x08, 0x95, 0x01, 0xA4, 0x75, 0x04, 0xB4, 0xFE, 0x02, 0x00, 0xAA, 0xBB, 0x0B, 0x30, 0x00, 0x01, 0x00, 0x81, 0x02,
    ])
    .unwrap();
    let field = d.fields()[0];
    assert_eq!((field.size, field.usage), (8, report::X));
    // A 16-bit signed range: -32768..32767.
    let d = Descriptor::parse(&[0x05, 0x01, 0x09, 0x30, 0x16, 0x00, 0x80, 0x26, 0xFF, 0x7F, 0x75, 0x10, 0x95, 0x01, 0x81, 0x06]).unwrap();
    assert_eq!(d.fields()[0].value(&[0x00, 0x80], false), Some(-32768));
    assert_eq!(d.fields()[0].value(&[0xFF, 0x7F], false), Some(32767));
}

/// QEMU's usb-tablet (hw/usb/dev-hid.c's report descriptor): a mouse
/// application whose X and Y are absolute, 0..0x7FFF, three buttons, a
/// relative wheel - the device the PC's usb64-test boot has plugged in.
pub fn qemu_tablet() -> Vec<u8> {
    std::vec![
        0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x09, 0x01, 0xA1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29, 0x03, 0x15, 0x00, 0x25, 0x01, 0x95, 0x03,
        0x75, 0x01, 0x81, 0x02, 0x95, 0x01, 0x75, 0x05, 0x81, 0x01, 0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x15, 0x00, 0x26, 0xFF, 0x7F, 0x35,
        0x00, 0x46, 0xFF, 0x7F, 0x75, 0x10, 0x95, 0x02, 0x81, 0x02, 0x05, 0x01, 0x09, 0x38, 0x15, 0x81, 0x25, 0x7F, 0x35, 0x00, 0x45, 0x00,
        0x75, 0x08, 0x95, 0x01, 0x81, 0x06, 0xC0, 0xC0,
    ]
}

#[test]
fn a_tablets_absolute_reports_are_scaled_to_the_screen() {
    let d = Descriptor::parse(&qemu_tablet()).unwrap();
    assert_eq!(report::pointing(&d), report::Pointing::Absolute);
    assert_eq!(report::pointer(&d, &[0; 6]), None, "not a relative pointer");
    // Left button, the middle of the surface, the wheel one step down.
    let got = report::absolute(&d, &[0x01, 0x00, 0x40, 0xFF, 0x7F, 0xFF]).unwrap();
    assert_eq!(got, report::Absolute { buttons: 1, x: 0x4000 * 0x7FFF / 0x7FFF, y: report::ABSOLUTE_MAX, wheel: -1 });
    assert_eq!(report::absolute(&d, &[0x04, 0, 0, 0]), None, "a report cut short before Y");
    // The wheel mouse above is relative.
    let mouse = Descriptor::parse(&touchpad_descriptor()).unwrap();
    assert_ne!(report::pointing(&mouse), report::Pointing::Relative, "a touchpad's fingers are absolute");
}

#[test]
fn coordinates_are_clamped_into_the_range_and_an_empty_range_is_refused() {
    use report::{scale, ABSOLUTE_MAX};
    assert_eq!(scale(0, 0, 100), Some(0));
    assert_eq!(scale(100, 0, 100), Some(ABSOLUTE_MAX));
    assert_eq!(scale(50, 0, 100), Some(ABSOLUTE_MAX / 2));
    // More than the device promised: on the edge, never past it.
    assert_eq!(scale(1000, 0, 100), Some(ABSOLUTE_MAX));
    assert_eq!(scale(-5, 0, 100), Some(0));
    // Signed ranges, and the widest one there is.
    assert_eq!(scale(0, -100, 100), Some(ABSOLUTE_MAX / 2));
    assert_eq!(scale(i32::MAX, i32::MIN, i32::MAX), Some(ABSOLUTE_MAX));
    assert_eq!(scale(i32::MIN, i32::MIN, i32::MAX), Some(0));
    // Nothing between min and max: no division by zero.
    assert_eq!(scale(5, 7, 7), None);
    assert_eq!(scale(5, 9, 1), None);
    // A tablet whose X range is empty gives no report at all.
    let mut bytes = qemu_tablet();
    let at = bytes.windows(3).position(|w| w == [0x26, 0xFF, 0x7F]).unwrap();
    bytes[at..at + 3].copy_from_slice(&[0x26, 0x00, 0x00]);
    let d = Descriptor::parse(&bytes).unwrap();
    assert_eq!(report::absolute(&d, &[0, 1, 0, 1, 0, 0]), None);
}

#[test]
fn a_descriptor_past_the_bound_is_refused() {
    // 4 KiB of Usage items is read; one byte more is not.
    let mut bytes = std::vec![0x09u8, 0x01].repeat(report::DESCRIPTOR_MAX / 2);
    assert!(Descriptor::parse(&bytes).is_ok());
    bytes.push(0x00);
    assert_eq!(Descriptor::parse(&bytes).err(), Some(Error::TooBig));
    // Collections nested past DEPTH_MAX, Push past PUSH_MAX.
    assert_eq!(Descriptor::parse(&[0xA1, 0x00].repeat(report::DEPTH_MAX + 1)).err(), Some(Error::TooBig));
    assert_eq!(Descriptor::parse(&[0xA4].repeat(report::PUSH_MAX + 1)).err(), Some(Error::TooBig));
    // A long item that says it runs past the end.
    assert_eq!(Descriptor::parse(&[0xFE, 0x40, 0x00]).err(), Some(Error::Truncated));
    // A usage range at the very top, with many fields: no overflow.
    assert!(Descriptor::parse(&[0x1B, 0xFF, 0xFF, 0xFF, 0xFF, 0x2B, 0xFF, 0xFF, 0xFF, 0xFF, 0x75, 0x01, 0x95, 0x10, 0x81, 0x02]).is_ok());
}

/// The coordinator's rule for untrusted device input: random descriptors
/// and random reports, many of them - nothing panics, and nothing an
/// absolute pointer gives is off the screen. (The libFuzzer target
/// `hid_report` goes further, steered by coverage.)
#[test]
fn random_descriptors_and_reports_never_panic_or_leave_the_screen() {
    let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    // Items more likely than noise: the prefixes a descriptor is made of.
    const PREFIXES: [u8; 24] = [
        0x05, 0x09, 0x19, 0x29, 0x15, 0x25, 0x26, 0x16, 0x75, 0x95, 0x81, 0x91, 0xB1, 0xA1, 0xC0, 0x85, 0xA4, 0xB4, 0x0B, 0x27, 0x17, 0xFE, 0x35, 0x45,
    ];
    let rounds = if cfg!(miri) { 50 } else { 20_000 };
    let mut parsed = 0;
    // One for all the reports: fed anything, it numbers within a frame.
    let mut frames = report::Frames::new();
    for round in 0..rounds {
        let length = (next() % 200) as usize;
        let mut bytes = std::vec::Vec::with_capacity(length);
        if round % 3 == 0 {
            // A real descriptor, a few bytes changed.
            bytes = qemu_tablet();
            for _ in 0..1 + next() % 4 {
                let at = (next() as usize) % bytes.len();
                bytes[at] = next() as u8;
            }
        } else {
            while bytes.len() < length {
                if next() % 4 == 0 {
                    bytes.push(next() as u8);
                } else {
                    bytes.push(PREFIXES[(next() % PREFIXES.len() as u64) as usize]);
                    for _ in 0..(next() % 3) {
                        bytes.push(next() as u8);
                    }
                }
            }
        }
        let Ok(d) = Descriptor::parse(&bytes) else { continue };
        parsed += 1;
        for _ in 0..8 {
            let report: std::vec::Vec<u8> = (0..next() % 40).map(|_| next() as u8).collect();
            let _ = report::pointer(&d, &report);
            let _ = report::touchpad(&d, &report);
            let _ = report::pointing(&d);
            if let Some(t) = report::touchscreen(&d, &report) {
                for c in t.contacts.iter().flatten() {
                    assert!((0..=report::ABSOLUTE_MAX).contains(&c.x) && (0..=report::ABSOLUTE_MAX).contains(&c.y), "{c:?} from {bytes:02x?}");
                }
                if let Some(frame) = frames.feed(&t) {
                    assert!(frame.count <= report::FRAME_FINGERS);
                    assert!(frame.fingers().iter().all(|f| usize::from(f.0) < report::FRAME_FINGERS));
                }
            }
            if let Some(a) = report::absolute(&d, &report) {
                assert!((0..=report::ABSOLUTE_MAX).contains(&a.x) && (0..=report::ABSOLUTE_MAX).contains(&a.y), "{a:?} from {bytes:02x?}");
            }
            for kind in [Kind::Input, Kind::Output, Kind::Feature] {
                let _ = d.report_length(kind, report.first().copied().unwrap_or(0));
            }
        }
    }
    assert!(parsed > rounds / 10, "only {parsed} of {rounds} parsed: the test is not reaching the readers");
}

// HID over I2C through a simulated DesignWare controller.

/// A touchpad on the bus at 0x2C: its registers as a real one's are laid
/// out (the HID descriptor at 0x0020, as ELAN's and Synaptics' are).
struct Touchpad {
    descriptor: [u8; 30],
    report_descriptor: Vec<u8>,
    reports: VecDeque<Vec<u8>>,
    powered: bool,
    reset: bool,
    commands: Vec<Vec<u8>>,
}

const ADDRESS: u16 = 0x2C;
const DESCRIPTOR_REGISTER: u16 = 0x0020;

impl Touchpad {
    fn new() -> Touchpad {
        let report_descriptor = touchpad_descriptor();
        let mut descriptor = [0u8; 30];
        let words: [u16; 13] = [30, 0x0100, report_descriptor.len() as u16, 0x0021, 0x0022, 32, 0x0023, 8, 0x0024, 0x0025, 0x04F3, 0x3057, 0x0002];
        for (n, w) in words.iter().enumerate() {
            descriptor[2 * n..2 * n + 2].copy_from_slice(&w.to_le_bytes());
        }
        Touchpad { descriptor, report_descriptor, reports: VecDeque::new(), powered: false, reset: false, commands: Vec::new() }
    }

    /// What the device answers to a read after `written`.
    fn answer(&mut self, written: &[u8]) -> Vec<u8> {
        match written {
            [0x20, 0x00] => self.descriptor.to_vec(),
            [0x21, 0x00] => self.report_descriptor.clone(),
            [] => {
                // The input register, read plainly.
                if std::mem::take(&mut self.reset) {
                    return vec![0, 0];
                }
                match self.reports.pop_front() {
                    Some(r) => {
                        let mut out = ((r.len() + 2) as u16).to_le_bytes().to_vec();
                        out.extend_from_slice(&r);
                        out.resize(32, 0);
                        out
                    }
                    None => vec![0; 32],
                }
            }
            other => panic!("read after {other:?}"),
        }
    }

    fn written(&mut self, bytes: &[u8]) {
        self.commands.push(bytes.to_vec());
        match bytes {
            [0x24, 0x00, 0x00, 0x08] => self.powered = true,
            [0x24, 0x00, 0x00, 0x01] => {
                assert!(self.powered, "reset before power on");
                self.reset = true;
            }
            // SET_REPORT, a feature (type 3), report 3: the data register
            // (0x25), the length, the ID, the data.
            [0x24, 0x00, 0x33, 0x03, 0x25, 0x00, ..] => assert!(self.powered, "a feature set before the power is on"),
            other => panic!("write of {other:?}"),
        }
    }
}

/// The controller: commands are carried out as they are written; what
/// is read waits in the RX FIFO, whose depth the driver must respect.
struct Sim {
    regs: [u32; 64],
    enabled: bool,
    target: u16,
    device: Touchpad,
    writing: Vec<u8>,
    answer: VecDeque<u8>,
    reading: bool,
    rx: VecDeque<u8>,
    rx_depth: usize,
    aborted: bool,
    time: u64,
}

impl Sim {
    fn new() -> Sim {
        let mut regs = [0u32; 64];
        regs[reg::COMP_TYPE / 4] = reg::DESIGNWARE;
        // 16-entry TX FIFO, 8-entry RX.
        regs[reg::COMP_PARAM_1 / 4] = 15 << 16 | 7 << 8;
        Sim { regs, enabled: false, target: 0, device: Touchpad::new(), writing: Vec::new(), answer: VecDeque::new(), reading: false, rx: VecDeque::new(), rx_depth: 8, aborted: false, time: 0 }
    }

    fn command(&mut self, command: u32) {
        assert!(self.enabled, "a command with the controller off");
        if self.aborted {
            return;
        }
        if self.target != ADDRESS {
            // No ACK for the address: the transfer is aborted.
            self.aborted = true;
            self.regs[reg::RAW_INTR_STAT / 4] |= reg::TX_ABRT;
            self.regs[reg::TX_ABRT_SOURCE / 4] = 1;
            return;
        }
        if command & reg::CMD_READ != 0 {
            if !self.reading {
                assert_eq!(command & reg::CMD_RESTART != 0, !self.writing.is_empty(), "a repeated start exactly between a write and a read");
                let written = std::mem::take(&mut self.writing);
                self.answer = self.device.answer(&written).into();
                self.reading = true;
            }
            let byte = self.answer.pop_front().expect("read past the device's answer");
            self.rx.push_back(byte);
            assert!(self.rx.len() <= self.rx_depth, "the RX FIFO overflowed: the driver queued more reads than it holds");
        } else {
            assert!(!self.reading, "a write after a read in one transfer");
            self.writing.push(command as u8);
        }
        if command & reg::CMD_STOP != 0 {
            if !self.reading {
                let written = std::mem::take(&mut self.writing);
                self.device.written(&written);
            }
            self.reading = false;
            self.regs[reg::RAW_INTR_STAT / 4] |= reg::STOP_DET;
        }
    }
}

impl designware::Registers for Sim {
    fn read(&mut self, register: usize) -> u32 {
        match register {
            reg::DATA_CMD => u32::from(self.rx.pop_front().expect("DATA_CMD read with the RX FIFO empty")),
            reg::RXFLR => self.rx.len() as u32,
            reg::TXFLR => 0,
            reg::ENABLE_STATUS => u32::from(self.enabled),
            reg::CLR_TX_ABRT => {
                self.regs[reg::RAW_INTR_STAT / 4] &= !reg::TX_ABRT;
                0
            }
            reg::CLR_STOP_DET => {
                self.regs[reg::RAW_INTR_STAT / 4] &= !reg::STOP_DET;
                0
            }
            reg::CLR_INTR => {
                self.regs[reg::RAW_INTR_STAT / 4] = 0;
                0
            }
            _ => self.regs[register / 4],
        }
    }
    fn write(&mut self, register: usize, value: u32) {
        match register {
            reg::ENABLE => {
                self.enabled = value & 1 != 0;
                if self.enabled {
                    self.aborted = false;
                    self.writing.clear();
                    self.reading = false;
                }
            }
            reg::TAR => {
                assert!(!self.enabled, "TAR written with the controller on");
                self.target = value as u16;
            }
            reg::DATA_CMD => self.command(value),
            _ => self.regs[register / 4] = value,
        }
    }
    fn pause(&mut self) {
        self.time += 1;
    }
    fn ticks(&mut self) -> u64 {
        self.time
    }
}

#[test]
fn a_touchpad_on_the_designware_bus_starts_and_reports() {
    let controller = Controller::start(Sim::new(), 133_000, Speed::Fast).unwrap();
    assert_eq!(controller.depths(), (16, 8));
    let con = controller.registers.regs[reg::CON / 4];
    assert_eq!(con, reg::CON_MASTER | reg::CON_SPEED_FAST | reg::CON_RESTART | reg::CON_SLAVE_OFF);
    let mut device = Device::start(controller, ADDRESS, DESCRIPTOR_REGISTER).unwrap();
    assert_eq!((device.descriptor.vendor, device.descriptor.product), (0x04F3, 0x3057));
    assert_eq!(device.bus.registers.device.commands, [vec![0x24, 0, 0x00, 0x08], vec![0x24, 0, 0x00, 0x01]]);
    // The report descriptor: longer than the RX FIFO many times over.
    let mut bytes = [0u8; 512];
    let descriptor = device.report_descriptor(&mut bytes).unwrap().to_vec();
    assert_eq!(descriptor, touchpad_descriptor());
    let parsed = Descriptor::parse(&descriptor).unwrap();
    // A report: one finger down.
    let mut r = vec![1u8, 0b11, 7, 0x10, 0x00, 0x20, 0x00];
    r.extend_from_slice(&[0; 6]);
    r.extend_from_slice(&[0, 0, 1, 0]);
    device.bus.registers.device.reports.push_back(r);
    let mut input = [0u8; 32];
    let got = device.input(&mut input).unwrap().to_vec();
    let touches = report::touchpad(&parsed, &got).unwrap();
    assert_eq!(touches.contacts[0], Some(report::Contact { id: 7, touching: true, x: 16, y: 32 }));
    // Nothing more: an empty report.
    assert!(device.input(&mut input).unwrap().is_empty());
}

#[test]
fn nobody_at_the_address_is_said_as_such() {
    let mut controller = Controller::start(Sim::new(), 100_000, Speed::Standard).unwrap();
    let mut read = [0u8; 30];
    assert_eq!(controller.transfer(0x15, &[0x20, 0], &mut read), Err(Failure::NoDevice));
    // The bus works afterwards.
    assert!(controller.transfer(ADDRESS, &[0x20, 0], &mut read).is_ok());
    assert_eq!(HidDescriptor::parse(&read).unwrap().input_register, 0x0022);
    assert!(Controller::start(Sim { regs: [0; 64], ..Sim::new() }, 100_000, Speed::Fast).is_err(), "not a DesignWare controller");
}

#[test]
fn hid_descriptors_and_commands_byte_for_byte() {
    let mut bytes = [0u8; 5];
    let n = i2c::command(0x0005, i2c::opcode::GET_REPORT, 1, 3, &mut bytes);
    assert_eq!(&bytes[..n], [5, 0, 0x13, 2]);
    let n = i2c::command(0x0005, i2c::opcode::GET_REPORT, 3, 20, &mut bytes);
    assert_eq!(&bytes[..n], [5, 0, 0x3F, 2, 20]);
    let mut bad = Touchpad::new().descriptor;
    bad[3] = 0; // version 0x0100 -> 0x0000
    assert_eq!(HidDescriptor::parse(&bad), Err(Failure::BadDescriptor));
    assert_eq!(HidDescriptor::parse(&[30, 0]), Err(Failure::BadDescriptor));
    // SCL counts at 133 MHz: 400 kHz's 0.9 and 1.6 us.
    assert_eq!(designware::scl_counts(133_000, Speed::Fast), (112, 212));
    assert_eq!(designware::scl_counts(100_000, Speed::Standard), (422, 499));
}

/// The HID specification's boot keyboard (Device Class Definition, B.1):
/// eight modifier bits, a reserved byte, five LEDs out, six key slots.
const BOOT_KEYBOARD: &[u8] = &[
    0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02,
    0x95, 0x01, 0x75, 0x08, 0x81, 0x01, 0x95, 0x05, 0x75, 0x01, 0x05, 0x08, 0x19, 0x01, 0x29, 0x05, 0x91, 0x02, 0x95, 0x01, 0x75, 0x03,
    0x91, 0x01, 0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x25, 0x65, 0x05, 0x07, 0x19, 0x00, 0x29, 0x65, 0x81, 0x00, 0xC0,
];

/// The same keyboard as report 1, with media keys as report 3 (the
/// consumer page) and an n-key-rollover bitmap as report 2: what LE
/// keyboards' Report Maps look like.
fn keyboard_with_ids() -> Vec<u8> {
    let mut d = vec![0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x85, 0x01];
    d.extend_from_slice(&BOOT_KEYBOARD[6..BOOT_KEYBOARD.len() - 1]);
    d.push(0xC0);
    // Report 2: modifiers and a bitmap of 0x04..=0x63.
    d.extend_from_slice(&[0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x85, 0x02, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, 0x25, 0x01]);
    d.extend_from_slice(&[0x75, 0x01, 0x95, 0x08, 0x81, 0x02, 0x19, 0x04, 0x29, 0x63, 0x95, 0x60, 0x75, 0x01, 0x81, 0x02, 0xC0]);
    // Report 3: a 16-bit consumer usage.
    d.extend_from_slice(&[0x05, 0x0C, 0x09, 0x01, 0xA1, 0x01, 0x85, 0x03, 0x15, 0x00, 0x26, 0xFF, 0x03, 0x19, 0x00, 0x2A, 0xFF, 0x03]);
    d.extend_from_slice(&[0x75, 0x10, 0x95, 0x01, 0x81, 0x00, 0xC0]);
    d
}

#[test]
fn a_boot_keyboards_report_is_read_as_the_boot_protocol() {
    let d = Descriptor::parse(BOOT_KEYBOARD).unwrap();
    assert!(!d.has_ids);
    // Left Shift and right Alt; A, then Z.
    let report = [0x42, 0, 0x04, 0x1D, 0, 0, 0, 0];
    assert_eq!(report::keyboard(&d, &report), Some(report));
    assert_eq!(report::keyboard(&d, &[0; 8]), Some([0; 8]), "nothing down");
    // Rollover is said as rollover.
    assert_eq!(report::keyboard(&d, &[0, 0, 1, 1, 1, 1, 1, 1]), Some([0, 0, 1, 1, 1, 1, 1, 1]));
    // A slot past the logical range (0x66 > 0x65) is no key.
    assert_eq!(report::keyboard(&d, &[0, 0, 0x66, 0x05, 0, 0, 0, 0]), Some([0, 0, 0x05, 0, 0, 0, 0, 0]));
    // Too short: not read.
    assert_eq!(report::keyboard(&d, &[0, 0, 4]), None);
    // A mouse is no keyboard.
    let mouse = Descriptor::parse(MOUSE).unwrap();
    assert_eq!(report::keyboard(&mouse, &[1, 2, 3, 4]), None);
}

#[test]
fn a_keyboard_with_ids_bitmaps_and_media_keys_is_read() {
    let d = Descriptor::parse(&keyboard_with_ids()).unwrap();
    assert!(d.has_ids);
    // Report 1: as the boot one, after its ID.
    assert_eq!(report::keyboard(&d, &[1, 0x02, 0, 0x0B, 0x0C, 0, 0, 0, 0]), Some([0x02, 0, 0x0B, 0x0C, 0, 0, 0, 0]));
    // Report 2: Ctrl, and keys 0x04 (bit 0) and 0x28 (Enter, bit 36).
    let mut bitmap = [0u8; 1 + 1 + 12];
    bitmap[0] = 2;
    bitmap[1] = 0x01;
    bitmap[2] |= 1;
    bitmap[2 + 36 / 8] |= 1 << (36 % 8);
    assert_eq!(report::keyboard(&d, &bitmap), Some([0x01, 0, 0x04, 0x28, 0, 0, 0, 0]));
    // Seven keys down in the bitmap: rollover, the modifiers kept.
    let mut seven = bitmap;
    seven[2] = 0x7F;
    seven[2 + 36 / 8] = 0;
    assert_eq!(report::keyboard(&d, &seven), Some([0x01, 0, 1, 1, 1, 1, 1, 1]));
    // Report 3, the media keys: not the keyboard's.
    assert_eq!(report::keyboard(&d, &[3, 0xE9, 0x00]), None);
    // An unknown report ID: nothing.
    assert_eq!(report::keyboard(&d, &[9, 0, 0, 4, 0, 0, 0, 0, 0]), None);
}

/// A keyboard of one report: `items` after the application's start, its
/// usage page the keyboard's.
fn keyboard_of(items: &[u8]) -> Descriptor {
    let mut d = vec![0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x05, 0x07];
    d.extend_from_slice(items);
    d.push(0xC0);
    Descriptor::parse(&d).unwrap()
}

#[test]
fn six_keys_fit_and_one_key_twice_is_one_key() {
    let d = Descriptor::parse(BOOT_KEYBOARD).unwrap();
    // The same key in two slots (a keyboard's bug): once.
    assert_eq!(report::keyboard(&d, &[0, 0, 4, 4, 5, 0, 0, 0]), Some([0, 0, 4, 5, 0, 0, 0, 0]));
    // Six keys in a bitmap: all six, no rollover.
    let ids = Descriptor::parse(&keyboard_with_ids()).unwrap();
    let mut six = [0u8; 14];
    six[0] = 2;
    six[2] = 0x3F;
    assert_eq!(report::keyboard(&ids, &six), Some([0, 0, 4, 5, 6, 7, 8, 9]));
}

#[test]
fn an_arrays_value_is_read_within_both_its_ranges() {
    // Logical 0..=0x65, usages 0..=0xFF: a slot of 0x70 is past the
    // logical range.
    let narrow_logical = keyboard_of(&[0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x25, 0x65, 0x19, 0x00, 0x29, 0xFF, 0x81, 0x00]);
    assert_eq!(report::keyboard(&narrow_logical, &[0x70, 0x05, 0, 0, 0, 0]), Some([0, 0, 0x05, 0, 0, 0, 0, 0]));
    // Logical 0..=0xFF, usages 0..=0x65: past the usages.
    let narrow_usages = keyboard_of(&[0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x26, 0xFF, 0x00, 0x19, 0x00, 0x29, 0x65, 0x81, 0x00]);
    assert_eq!(report::keyboard(&narrow_usages, &[0x70, 0x05, 0, 0, 0, 0]), Some([0, 0, 0x05, 0, 0, 0, 0, 0]));
    // Logical 1..=0x62 for usages 4..=0x65: a value is counted from the
    // logical minimum (1 is A, 0 is nothing).
    let from_one = keyboard_of(&[0x95, 0x02, 0x75, 0x08, 0x15, 0x01, 0x25, 0x62, 0x19, 0x04, 0x29, 0x65, 0x81, 0x00]);
    assert_eq!(report::keyboard(&from_one, &[0x01, 0x02]), Some([0, 0, 0x04, 0x05, 0, 0, 0, 0]));
    assert_eq!(report::keyboard(&from_one, &[0x00, 0x00]), Some([0; 8]));
}

#[test]
fn constants_and_other_pages_are_no_keys() {
    // A constant byte with a usage of its own (padding some descriptors
    // label), then one variable key, A.
    let padded = keyboard_of(&[0x19, 0x05, 0x29, 0x05, 0x95, 0x01, 0x75, 0x08, 0x81, 0x03, 0x19, 0x04, 0x29, 0x04, 0x75, 0x01, 0x81, 0x02]);
    assert_eq!(report::keyboard(&padded, &[0xFF, 0x00]), Some([0; 8]), "the constant byte is no B");
    assert_eq!(report::keyboard(&padded, &[0x00, 0x01]), Some([0, 0, 0x04, 0, 0, 0, 0, 0]));
    // An array whose usages run from the keyboard page into the next
    // (four-byte usages 7:0xFE to 8:0x05): not a keyboard's field.
    let across = keyboard_of(&[0x95, 0x01, 0x75, 0x08, 0x15, 0x00, 0x25, 0x10, 0x1B, 0xFE, 0x00, 0x07, 0x00, 0x2B, 0x05, 0x00, 0x08, 0x00, 0x81, 0x00]);
    assert_eq!(report::keyboard(&across, &[0x03]), None);
    // And from the page before into it (6:0xFE to 7:0x05).
    let into = keyboard_of(&[0x95, 0x01, 0x75, 0x08, 0x15, 0x00, 0x25, 0x10, 0x1B, 0xFE, 0x00, 0x06, 0x00, 0x2B, 0x05, 0x00, 0x07, 0x00, 0x81, 0x00]);
    assert_eq!(report::keyboard(&into, &[0x06]), None);
}

/// Microsoft's Device Configuration application: report 3, Input Mode
/// (8 bits), then the surface and button switches and 6 bits of padding.
const CONFIGURATION: &[u8] = &[
    0x05, 0x0D, 0x09, 0x0E, 0xA1, 0x01, 0x85, 0x03, 0x09, 0x22, 0xA1, 0x02, 0x09, 0x52, 0x15, 0x00, 0x25, 0x0A, 0x75, 0x08, 0x95, 0x01,
    0xB1, 0x02, 0xC0, 0x09, 0x22, 0xA1, 0x00, 0x09, 0x57, 0x09, 0x58, 0x75, 0x01, 0x95, 0x02, 0x25, 0x01, 0xB1, 0x02, 0x95, 0x06, 0xB1,
    0x03, 0xC0, 0xC0,
];

fn frame(fingers: &[(u8, i32, i32)]) -> report::Frame {
    let mut f = report::Frame::default();
    for &finger in fingers {
        f.fingers[f.count] = finger;
        f.count += 1;
    }
    f
}

fn events(motion: &mut touchpad::Motion, now: u64, fingers: &[(u8, i32, i32)], button: bool) -> Vec<touchpad::Event> {
    let mut out = Vec::new();
    motion.frame(now, &frame(fingers), button, &mut |e| out.push(e));
    out
}

fn ev(buttons: u8, dx: i32, dy: i32, wheel: i8) -> touchpad::Event {
    touchpad::Event { buttons, dx, dy, wheel }
}

#[test]
fn a_touchpads_range_and_its_input_mode_report() {
    let pad = Descriptor::parse(&touchpad_descriptor()).unwrap();
    assert_eq!(touchpad::x_range(&pad), Some((0, 4095)));
    assert_eq!(touchpad::x_range(&Descriptor::parse(MOUSE).unwrap()), None, "a mouse is no touchpad");
    let mut out = [0u8; 16];
    assert_eq!(touchpad::input_mode_report(&pad, &mut out), None, "no Input Mode feature: none");
    let both = [touchpad_descriptor(), CONFIGURATION.to_vec()].concat();
    let d = Descriptor::parse(&both).unwrap();
    out = [0xAA; 16];
    let (id, n) = touchpad::input_mode_report(&d, &mut out).unwrap();
    assert_eq!((id, &out[..n]), (3, &[3u8, 3, 0b11][..]), "report 3: mode 3, both switches on");
    // The touchpad's range is still found beside the configuration.
    assert_eq!(touchpad::x_range(&d), Some((0, 4095)));
    // A report of Input Mode alone (8 bits after the ID): 2 bytes.
    let alone = [0x05, 0x0D, 0x09, 0x0E, 0xA1, 0x01, 0x85, 0x04, 0x09, 0x52, 0x15, 0x00, 0x25, 0x0A, 0x75, 0x08, 0x95, 0x01, 0xB1, 0x02, 0xC0];
    let d = Descriptor::parse(&[touchpad_descriptor(), alone.to_vec()].concat()).unwrap();
    assert_eq!(touchpad::input_mode_report(&d, &mut out), Some((4, 2)));
    assert_eq!(&out[..2], [4, 3]);
    // An X in the touch pad application but outside any finger: not the
    // fingers' range.
    let mut odd = vec![0x05, 0x0D, 0x09, 0x05, 0xA1, 0x01, 0x85, 0x01, 0x05, 0x01, 0x09, 0x30, 0x15, 0x00, 0x25, 0x64, 0x75, 0x08, 0x95, 0x01, 0x81, 0x02];
    odd.extend_from_slice(&touchpad_descriptor()[8..]);
    assert_eq!(touchpad::x_range(&Descriptor::parse(&odd).unwrap()), Some((0, 4095)));
}

#[test]
fn one_finger_moves_the_pointer_and_keeps_what_is_short_of_a_pixel() {
    // A pad 4000 units wide: 1600 pixels across it, 0.4 pixel a unit.
    let mut m = touchpad::Motion::new(0, 4000);
    assert_eq!(events(&mut m, 0, &[(0, 1000, 1000)], false), [], "a finger put down moves nothing");
    assert_eq!(events(&mut m, 10, &[(0, 1100, 950)], false), [ev(0, 40, -20, 0)]);
    // 1 unit is 0.4 pixel: nothing, nothing, then a pixel from the rest.
    assert_eq!(events(&mut m, 20, &[(0, 1101, 950)], false), []);
    assert_eq!(events(&mut m, 30, &[(0, 1102, 950)], false), []);
    assert_eq!(events(&mut m, 40, &[(0, 1103, 950)], false), [ev(0, 1, 0, 0)]);
    // Backwards too, rounded toward zero and kept.
    assert_eq!(events(&mut m, 50, &[(0, 1000, 1050)], false), [ev(0, -41, 40, 0)]);
    // A leap of more than a quarter of the pad (1000): a new touch, no
    // jump - and not only past half of it.
    assert_eq!(events(&mut m, 60, &[(0, 2500, 1050)], false), []);
    assert_eq!(events(&mut m, 70, &[(0, 2510, 1050)], false), [ev(0, 4, 0, 0)]);
    // A quarter exactly is still a move.
    assert_eq!(events(&mut m, 80, &[(0, 3510, 1050)], false), [ev(0, 400, 0, 0)]);
    // What is short of a pixel is not kept past a change of fingers: 1
    // unit (0.4), lifted, down again, 2 units (0.8) - no pixel.
    let mut m = touchpad::Motion::new(0, 4000);
    events(&mut m, 0, &[(0, 1000, 1000)], false);
    assert_eq!(events(&mut m, 10, &[(0, 1001, 1000)], false), []);
    events(&mut m, 500, &[], false);
    events(&mut m, 600, &[(0, 2000, 1000)], false);
    assert_eq!(events(&mut m, 610, &[(0, 2002, 1000)], false), []);
}

#[test]
fn two_fingers_scroll_and_a_finger_more_is_no_jump() {
    let mut m = touchpad::Motion::new(0, 4000);
    events(&mut m, 0, &[(0, 1000, 2000)], false);
    // The second finger down: nothing moves, though the first did.
    assert_eq!(events(&mut m, 300, &[(0, 1200, 2000), (1, 2000, 2000)], false), []);
    // A step is 200 units (a twentieth); both up 300: one click away
    // from the user, 100 kept.
    assert_eq!(events(&mut m, 310, &[(0, 1200, 1700), (1, 2000, 1700)], false), [ev(0, 0, 0, 1)]);
    assert_eq!(events(&mut m, 320, &[(0, 1200, 1600), (1, 2000, 1600)], false), [ev(0, 0, 0, 1)]);
    // Down 400: two clicks toward the user.
    assert_eq!(events(&mut m, 330, &[(0, 1200, 2000), (1, 2000, 2000)], false), [ev(0, 0, 0, -2)]);
    // A finger lifted: the other moves nothing at once.
    assert_eq!(events(&mut m, 340, &[(1, 2100, 2000)], false), []);
    assert_eq!(events(&mut m, 350, &[(1, 2110, 2000)], false), [ev(0, 4, 0, 0)]);
}

#[test]
fn the_pad_pressed_is_a_button_and_a_tap_a_click() {
    let mut m = touchpad::Motion::new(0, 4000);
    // Pressed with one finger: left, held while it moves, let go.
    events(&mut m, 0, &[(0, 1000, 1000)], false);
    assert_eq!(events(&mut m, 500, &[(0, 1000, 1000)], true), [ev(1, 0, 0, 0)]);
    assert_eq!(events(&mut m, 510, &[(0, 1100, 1000)], true), [ev(1, 40, 0, 0)]);
    assert_eq!(events(&mut m, 520, &[(0, 1100, 1000)], false), [ev(0, 0, 0, 0)]);
    assert_eq!(events(&mut m, 900, &[], false), [], "a touch that clicked is no tap");
    // Pressed with two fingers: right.
    events(&mut m, 1000, &[(0, 1000, 1000), (1, 2000, 1000)], false);
    assert_eq!(events(&mut m, 1100, &[(0, 1000, 1000), (1, 2000, 1000)], true), [ev(2, 0, 0, 0)]);
    // A second finger after the press does not change the button.
    assert_eq!(events(&mut m, 1110, &[(0, 1000, 1000), (1, 2000, 1000), (2, 3000, 1000)], true), []);
    assert_eq!(events(&mut m, 1120, &[], false), [ev(0, 0, 0, 0)]);
    // A tap: down and up within 180 ms, hardly moved - a click.
    events(&mut m, 2000, &[(0, 1000, 1000)], false);
    events(&mut m, 2050, &[(0, 1040, 1000)], false);
    assert_eq!(events(&mut m, 2180, &[], false), [ev(1, 0, 0, 0), ev(0, 0, 0, 0)]);
    // Too long down: no click.
    events(&mut m, 3000, &[(0, 1000, 1000)], false);
    assert_eq!(events(&mut m, 3181, &[], false), []);
    // Moved too far (81 units, past a fiftieth of 4000): no click.
    events(&mut m, 4000, &[(0, 1000, 1000)], false);
    events(&mut m, 4010, &[(0, 1081, 1000)], false);
    assert_eq!(events(&mut m, 4020, &[], false), []);
    // Moved too far in all, a little each time (41 and 41): no click.
    events(&mut m, 4200, &[(0, 1000, 1000)], false);
    events(&mut m, 4210, &[(0, 1041, 1000)], false);
    events(&mut m, 4220, &[(0, 1082, 1000)], false);
    assert_eq!(events(&mut m, 4230, &[], false), []);
    // Moved just a fiftieth (80): still a tap.
    events(&mut m, 4500, &[(0, 1000, 1000)], false);
    events(&mut m, 4510, &[(0, 1080, 1000)], false);
    assert_eq!(events(&mut m, 4520, &[], false), [ev(1, 0, 0, 0), ev(0, 0, 0, 0)]);
    // Two fingers tapped: a right click, even if one lifts first.
    events(&mut m, 5000, &[(0, 1000, 1000)], false);
    events(&mut m, 5010, &[(0, 1000, 1000), (1, 2000, 1000)], false);
    events(&mut m, 5050, &[(1, 2000, 1000)], false);
    assert_eq!(events(&mut m, 5100, &[], false), [ev(2, 0, 0, 0), ev(0, 0, 0, 0)]);
}

#[test]
fn a_pad_with_no_width_or_wild_numbers_does_not_panic() {
    let mut m = touchpad::Motion::new(5, 5);
    events(&mut m, 0, &[(0, 0, 0)], false);
    events(&mut m, 1, &[(0, 0, 0)], false);
    let mut m = touchpad::Motion::new(i32::MIN, i32::MAX);
    events(&mut m, 0, &[(9, i32::MIN, i32::MAX)], true);
    events(&mut m, u64::MAX, &[(9, i32::MAX, i32::MIN)], true);
    events(&mut m, 0, &[], false);
}

#[test]
fn the_input_mode_is_set_with_set_report() {
    let controller = Controller::start(Sim::new(), 133_000, Speed::Fast).unwrap();
    let mut device = Device::start(controller, ADDRESS, DESCRIPTOR_REGISTER).unwrap();
    let both = [touchpad_descriptor(), CONFIGURATION.to_vec()].concat();
    let d = Descriptor::parse(&both).unwrap();
    let mut report = [0u8; 16];
    let (id, n) = touchpad::input_mode_report(&d, &mut report).unwrap();
    device.set_feature(id, &report[..n]).unwrap();
    // The command, the data register, length 5 (2 + the ID + 2 bytes of
    // data), the ID, mode 3, both switches.
    assert_eq!(device.bus.registers.device.commands.last().unwrap(), &vec![0x24, 0x00, 0x33, 0x03, 0x25, 0x00, 5, 0, 3, 3, 0b11]);
    // Too long a feature is refused, not cut.
    assert_eq!(device.set_feature(3, &[0u8; 2 + i2c::FEATURE_MAX]), Err(Failure::TooLong(1 + i2c::FEATURE_MAX as u16)));
    // Without an ID: no ID byte in the command's type.
    let mut bytes = [0u8; 5];
    assert_eq!(i2c::command(0x24, i2c::opcode::SET_REPORT, i2c::REPORT_FEATURE, 0, &mut bytes), 4);
    assert_eq!(&bytes[..4], [0x24, 0, 0x30, 3]);
}

#[test]
fn amds_controllers_are_known_by_acpi_id_with_their_clocks() {
    use designware::{amd, lpss};
    assert!(amd::is_i2c("AMDI0010") && amd::is_i2c("AMD0010") && amd::is_i2c("AMDI0510"));
    assert!(!amd::is_i2c("AMDI0019") && amd::SHARED_WITH_PSP.contains(&"AMDI0019"), "the PSP's bus is not driven");
    assert!(!amd::is_i2c("AMDI0030"), "the GPIO controller");
    assert_eq!(amd::clock_khz("AMDI0010"), 150_000);
    assert_eq!(amd::clock_khz("AMD0010"), 133_000);
    assert_eq!(amd::clock_khz("AMDI0510"), lpss::CLOCK_UNKNOWN_KHZ, "no clock known: the highest");
    // At 150 MHz, 400 kHz: counts from the clock, a bus no faster than asked.
    let (high, low) = designware::scl_counts(amd::clock_khz("AMDI0010"), Speed::Fast);
    assert!(150_000 / (high + 8 + low + 1) <= 400, "{high}/{low}");
}

#[test]
fn lpss_controllers_are_known_by_id_and_given_the_firmwares_counts() {
    use designware::lpss;
    assert!(lpss::is_i2c(0x9d60) && lpss::is_i2c(0xa0e8) && !lpss::is_i2c(0x9d27), "0x9d27 is Sunrise Point's UART");
    assert_eq!(lpss::clock_khz(0x9d61), 120_000);
    assert_eq!(lpss::clock_khz(0x5aac), 133_000);
    assert_eq!(lpss::clock_khz(0x02e8), 216_000);
    assert_eq!(lpss::clock_khz(0x51e8), lpss::CLOCK_UNKNOWN_KHZ, "no clock known: the highest");
    assert_eq!(lpss::clock_khz(0x1234), lpss::CLOCK_UNKNOWN_KHZ);
    for (n, &(id, _)) in lpss::DEVICES.iter().enumerate() {
        assert!(!lpss::DEVICES[n + 1..].iter().any(|&(other, _)| other == id), "{id:#x} twice");
    }
    // The firmware's counts (FMCN, SSCN) go in as they are, the hold too.
    let counts = designware::Counts { standard: (432, 507), fast: (110, 208), sda_hold: Some(62) };
    let c = Controller::start_counted(Sim::new(), counts, Speed::Fast).unwrap();
    let regs = &c.registers.regs;
    assert_eq!((regs[reg::SS_SCL_HCNT / 4], regs[reg::SS_SCL_LCNT / 4]), (432, 507));
    assert_eq!((regs[reg::FS_SCL_HCNT / 4], regs[reg::FS_SCL_LCNT / 4]), (110, 208));
    assert_eq!(regs[reg::SDA_HOLD / 4], 62);
    // A hold of 0, or none: the controller's own left alone.
    for hold in [Some(0), None] {
        let mut sim = Sim::new();
        sim.regs[reg::SDA_HOLD / 4] = 0x55;
        let c = Controller::start_counted(sim, designware::Counts { sda_hold: hold, ..counts }, Speed::Fast).unwrap();
        assert_eq!(c.registers.regs[reg::SDA_HOLD / 4], 0x55);
    }
    // `start` is the clock's counts.
    let c = Controller::start(Sim::new(), 133_000, Speed::Fast).unwrap();
    assert_eq!((c.registers.regs[reg::FS_SCL_HCNT / 4], c.registers.regs[reg::FS_SCL_LCNT / 4]), (112, 212));
    assert_eq!((c.registers.regs[reg::SS_SCL_HCNT / 4], c.registers.regs[reg::SS_SCL_LCNT / 4]), designware::scl_counts(133_000, Speed::Standard));
}
