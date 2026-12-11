//! Bluetooth's search results (bluetooth/src/lib.rs: `found_in`,
//! `merge`, `ad`, `Printable`; bt-adv-1): what any device in radio
//! range may send while this host looks. The input is events, each a
//! piece (`fuzz::pieces`) whose first byte picks its code - an LE
//! advertising report (its subevent made right, so that the reports
//! are what is fuzzed), an Inquiry Result, one with RSSI, an extended
//! one - and the rest its parameters. Every device found is merged into
//! a list of `FOUND_MAX`. Checked: the list never holds more, never the
//! same device twice; every name is at most 32 bytes, and is shown
//! with no control or reordering character and at most `NAME_SHOWN`
//! characters. Nothing may panic.
#![no_main]
use bluetooth::{ev, found_in, is_unshowable, merge, Event, Found, Printable, FOUND_MAX, NAME_SHOWN};

fuzz::fuzz_target!(|data: &[u8]| {
    let mut found: [Option<Found>; FOUND_MAX] = [None; FOUND_MAX];
    for piece in fuzz::pieces(data) {
        let Some((&how, body)) = piece.split_first() else { continue };
        let (code, prefix): (u8, &[u8]) = match how % 4 {
            0 => (ev::LE_META, &[ev::LE_ADVERTISING_REPORT]),
            1 => (ev::INQUIRY_RESULT, &[]),
            2 => (ev::INQUIRY_RESULT_WITH_RSSI, &[]),
            _ => (ev::EXTENDED_INQUIRY_RESULT, &[]),
        };
        let mut bytes = vec![code, 0];
        bytes.extend_from_slice(prefix);
        bytes.extend_from_slice(body);
        bytes.truncate(2 + 255);
        bytes[1] = (bytes.len() - 2) as u8;
        let Some(event) = Event::parse(&bytes) else { continue };
        for report in found_in(&event).into_iter().flatten() {
            assert!(report.name().len() <= 32);
            merge(&mut found, report);
        }
    }
    let list: Vec<&Found> = found.iter().flatten().collect();
    assert!(list.len() <= FOUND_MAX);
    for (n, a) in list.iter().enumerate() {
        assert!(!list[n + 1..].iter().any(|b| b.address == a.address && b.random == a.random), "a device twice");
        let shown = Printable(a.name()).to_string();
        assert!(shown.chars().count() <= NAME_SHOWN);
        assert!(!shown.chars().any(is_unshowable), "{shown:?}");
        let _ = a.kind();
    }
    // Any bytes at all, as a name.
    let shown = Printable(data).to_string();
    assert!(shown.chars().count() <= NAME_SHOWN && !shown.chars().any(is_unshowable));
});
