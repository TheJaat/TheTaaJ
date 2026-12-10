//! USB network adapters (usbnet-1, CDC-ECM): finding one among several
//! configurations, its set-up, its address checked, its notifications,
//! its frames both ways - and everything it says, fuzzed.

use super::sim::{make, Sim};
use super::start;
use crate::device;
use crate::net::*;
use crate::xhci::{self, Controller, Event};
use std::vec::Vec;

/// The frames that came in from the adapter, put back together as
/// usbnet does - each piece's endpoint asked again, as usb does.
fn received(controller: &mut Controller<Sim>, network: &device::Network, slot: u8, assembler: &mut Assembler) -> Vec<Result<Vec<u8>, Thrown>> {
    let mut out = Vec::new();
    while let Some(event) = controller.next_event() {
        let Event::Transfer { slot: from, endpoint, code, remaining, .. } = event else { continue };
        assert_eq!(from, slot);
        if endpoint != network.in_dci {
            continue;
        }
        let made = if code == xhci::code::SUCCESS || code == xhci::code::SHORT_PACKET {
            let moved = PIECE - (remaining as usize).min(PIECE);
            let data = controller.endpoint_data(slot, endpoint, moved).to_vec();
            assert_eq!(data.len(), moved, "the endpoint's buffer holds a whole piece");
            assembler.piece(&data)
        } else {
            assembler.lost()
        };
        match made {
            Assembled::Frame(frame) => out.push(Ok(frame.to_vec())),
            Assembled::Dropped(why) => out.push(Err(why)),
            Assembled::More => {}
        }
        controller.queue_in(slot, endpoint, PIECE).unwrap();
    }
    out
}

fn frame(length: usize, seed: u8) -> Vec<u8> {
    (0..length).map(|n| (n as u8).wrapping_mul(31).wrapping_add(seed)).collect()
}

/// QEMU's usb-net: its ECM configuration is its second (after RNDIS's).
/// It is found there, chosen, its data interface put in setting 1, its
/// packet filter set, its address read - and nothing in the boot
/// protocol or of a stick is tried on it.
#[test]
fn qemus_usb_net_is_found_in_its_second_configuration_and_set_up() {
    for (speed, packet) in [(1u8, 64u16), (3, 512), (4, 1024)] {
        let sim = Sim::new(4, 2);
        let port = if speed == 4 { 3 } else { 1 };
        let n = sim.plug(port, make::usb_net(speed, packet));
        let mut controller = start(&sim).unwrap();
        let attached = device::attach(&mut controller, port).expect("it attaches");
        let network = attached.network.expect("a network adapter");
        assert_eq!(network.address, [0x52, 0x54, 0x00, 0x12, 0x34, 0x57]);
        assert_eq!((network.ecm.configuration, network.ecm.control, network.ecm.data, network.ecm.alternate), (1, 0, 1, 1));
        assert_eq!((network.ecm.bulk_in, network.ecm.bulk_out, network.ecm.notify), ((0x82, packet), (0x02, packet), Some((0x81, 16, 9))));
        assert_eq!((network.in_dci, network.out_dci, network.notify_dci), (5, 4, 3));
        assert_eq!(attached.class, CLASS_CDC);
        assert!(attached.functions.iter().all(Option::is_none) && attached.storage.is_none() && attached.serial.is_none());
        let s = sim.0.borrow();
        let d = &s.devices[n];
        assert_eq!(d.configured, Some(1), "ECM's configuration, not RNDIS's");
        assert_eq!(d.settings.get(&1), Some(&1), "the data interface in its setting with the bulk endpoints");
        assert_eq!(d.network.as_ref().unwrap().filter, Some(FILTER));
    }
}

/// An adapter whose packet filter request stalls is driven all the same
/// (ECM's default filter passes what is sent to it, and broadcasts).
#[test]
fn a_refused_packet_filter_is_not_a_failure() {
    let sim = Sim::new(2, 2);
    let mut adapter = make::usb_net(3, 512);
    adapter.network = None; // the simulator stalls the filter of a device without one
    let n = sim.plug(1, adapter);
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).unwrap();
    assert!(attached.network.is_some(), "{:?}", attached.storage_problem);
    assert_eq!(sim.0.borrow().devices[n].settings.get(&1), Some(&1));
}

/// Frames in: a short one, one of exactly a piece (a zero-length packet
/// after it), one filling a packet inside a piece, Ethernet's longest -
/// each comes out whole, in order; one longer than Ethernet's, or
/// shorter than a header, is dropped and the next is not harmed.
#[test]
fn frames_come_in_whole_and_bad_ones_are_dropped() {
    for (speed, packet) in [(1u8, 64u16), (3, 512), (4, 1024)] {
        let sim = Sim::new(4, 2);
        let port = if speed == 4 { 3 } else { 1 };
        let n = sim.plug(port, make::usb_net(speed, packet));
        let mut controller = start(&sim).unwrap();
        let attached = device::attach(&mut controller, port).unwrap();
        let network = attached.network.unwrap();
        let mut assembler = Assembler::new();
        let good = [frame(60, 1), frame(PIECE, 2), frame(usize::from(packet), 3), frame(FRAME_MAX, 4), frame(14, 5), frame(PIECE + 1, 6)];
        for f in &good {
            sim.frame(n, f);
        }
        let got = received(&mut controller, &network, attached.slot, &mut assembler);
        assert_eq!(got, good.iter().map(|f| Ok(f.clone())).collect::<Vec<_>>(), "packet {packet}");

        for f in [frame(FRAME_MAX + 1, 7), frame(3 * PIECE, 8), frame(13, 9), frame(61, 10)] {
            sim.frame(n, &f);
        }
        let got = received(&mut controller, &network, attached.slot, &mut assembler);
        assert_eq!(got, std::vec![Err(Thrown::TooLong), Err(Thrown::TooLong), Err(Thrown::TooShort), Ok(frame(61, 10))], "packet {packet}");
    }
}

/// Frames out: each ends where the adapter can tell - a short packet,
/// or a zero-length one after a frame that fills its last packet.
#[test]
fn frames_go_out_whole_with_a_zero_length_packet_when_needed() {
    for (speed, packet) in [(1u8, 64u16), (3, 512), (4, 1024)] {
        let sim = Sim::new(4, 2);
        let port = if speed == 4 { 3 } else { 1 };
        let n = sim.plug(port, make::usb_net(speed, packet));
        let mut controller = start(&sim).unwrap();
        let attached = device::attach(&mut controller, port).unwrap();
        let network = attached.network.unwrap();
        let frames = [frame(60, 1), frame(FRAME_MAX, 2), frame(PIECE, 3), frame(usize::from(packet), 4), frame(128, 5)];
        let mut zeros = 0;
        for f in &frames {
            assert_eq!(controller.bulk_out_frame(attached.slot, network.out_dci, f, network.zero_length_after(f.len())), Ok(f.len()));
            zeros += u32::from(zero_length_after(f.len(), packet));
        }
        let s = sim.0.borrow();
        let wire = s.devices[n].network.as_ref().unwrap();
        assert_eq!(wire.sent, frames.to_vec(), "packet {packet}");
        assert_eq!(wire.zero_length_packets, zeros);
        assert!(zeros >= 2);
    }
}

/// The address string: only 12 hexadecimal digits, not multicast, not
/// all zeros - else the adapter is not driven, and not even configured.
#[test]
fn an_adapter_with_a_bad_address_is_not_driven() {
    for (text, why) in [
        ("535400123457", BadAddress::Multicast),
        ("FFFFFFFFFFFF", BadAddress::Multicast),
        ("000000000000", BadAddress::Zero),
        ("52540012345", BadAddress::NotTwelve),
        ("5254001234570", BadAddress::NotTwelve),
        ("52540012345G", BadAddress::NotHex),
        ("52:54:00:12:", BadAddress::NotHex),
        ("", BadAddress::NotTwelve),
    ] {
        let sim = Sim::new(2, 2);
        let mut adapter = make::usb_net(3, 512);
        adapter.strings.insert(7, make::string(text));
        let n = sim.plug(1, adapter);
        let mut controller = start(&sim).unwrap();
        let attached = device::attach(&mut controller, 1).unwrap();
        assert!(attached.network.is_none(), "{text}");
        assert_eq!(attached.storage_problem, Some(why.describe()), "{text}");
        assert_eq!(sim.0.borrow().devices[n].configured, None, "{text}: never configured");
    }
    // No string at all.
    let sim = Sim::new(2, 2);
    let mut adapter = make::usb_net(3, 512);
    adapter.strings.clear();
    sim.plug(1, adapter);
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).unwrap();
    assert_eq!(attached.storage_problem, Some("the adapter would not give its address"));
}

#[test]
fn addresses_are_read_as_ecm_says() {
    assert_eq!(address(&make::string("525400123457")), Ok([0x52, 0x54, 0, 0x12, 0x34, 0x57]));
    assert_eq!(address(&make::string("02aBcDeF0109")), Ok([0x02, 0xAB, 0xCD, 0xEF, 0x01, 0x09]));
    // Not a string descriptor; a length byte that is not the length; a
    // character with a high byte (UTF-16 beyond ASCII).
    let mut s = make::string("525400123457");
    s[1] = 2;
    assert_eq!(address(&s), Err(BadAddress::NotTwelve));
    let mut s = make::string("525400123457");
    s[0] = 24;
    assert_eq!(address(&s), Err(BadAddress::NotTwelve));
    let mut s = make::string("525400123457");
    s[3] = 0x06;
    assert_eq!(address(&s), Err(BadAddress::NotHex));
    assert_eq!(address(&[]), Err(BadAddress::NotTwelve));
}

/// ECM descriptors that are not usable: refused, each with its reason.
#[test]
fn unusable_ecm_descriptors_are_refused() {
    let good = make::ecm_config(1, 512);
    assert!(matches!(ecm(&good), Some(Ok(_))));
    let edit = |at: usize, value: u8| {
        let mut c = good.clone();
        c[at] = value;
        ecm(&c)
    };
    // Offsets in make::ecm_config: the union's control interface at 26,
    // its data interface at 27; the Ethernet descriptor's string at 31,
    // its segment size at 36..38; the data interface's setting 1 at 60,
    // its bulk IN's attributes at 69.
    assert_eq!(edit(27, 0), Some(Err(Refusal::NoUnion)), "the union names the control interface as its data");
    assert_eq!(edit(26, 5), Some(Err(Refusal::NoUnion)), "the union is another interface's");
    assert_eq!(edit(27, 4), Some(Err(Refusal::NoBulkEndpoints)), "the union names an interface that is not there");
    assert_eq!(edit(31, 0), Some(Err(Refusal::NoEthernetDescriptor)));
    assert_eq!(edit(36, 0xDC), Some(Err(Refusal::SegmentTooSmall(0x05DC))));
    assert_eq!(edit(69, 3), Some(Err(Refusal::NoBulkEndpoints)), "bulk IN is an interrupt endpoint");
    assert_eq!(edit(60, 0), Some(Err(Refusal::NoBulkEndpoints)), "the bulk setting is setting 0, CDC's 'off'");
    // Not ECM: an ACM control interface; a configuration cut short.
    assert_eq!(edit(15, 0x02), None);
    assert_eq!(ecm(&good[..8]), None);
    // A total longer than the bytes: what is there is read.
    let mut long = good.clone();
    long[2] = 0xFF;
    assert!(matches!(ecm(&long), Some(Ok(_))));
}

/// The notification endpoint at the bulk IN's DCI: refused by the
/// controller's set-up, the adapter not driven.
#[test]
fn a_notification_endpoint_on_the_bulk_in_one_is_refused() {
    let sim = Sim::new(2, 2);
    let mut adapter = make::usb_net(3, 512);
    // The interrupt endpoint 0x81 renamed 0x82.
    let at = adapter.configs[0].windows(3).position(|w| w == [7, 5, 0x81]).unwrap();
    adapter.configs[0][at + 2] = 0x82;
    sim.plug(1, adapter);
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).unwrap();
    assert!(attached.network.is_none());
    assert_eq!(attached.storage_problem, Some("the notification endpoint is numbered 0, or is the bulk IN one"));
}

/// Notifications: the cable and the speed; anything else, or for
/// another interface, or cut short, ignored. And through the simulated
/// controller, as usb hands them over.
#[test]
fn notifications_are_read_and_checked() {
    let link = |up: u16, index: u16| {
        let mut n = std::vec![0xA1, 0x00];
        n.extend_from_slice(&up.to_le_bytes());
        n.extend_from_slice(&index.to_le_bytes());
        n.extend_from_slice(&[0, 0]);
        n
    };
    assert_eq!(notification(&link(1, 0), 0), Some(Notice::Link(true)));
    assert_eq!(notification(&link(0, 0), 0), Some(Notice::Link(false)));
    assert_eq!(notification(&link(2, 0), 0), None);
    assert_eq!(notification(&link(1, 1), 0), None, "another interface's");
    assert_eq!(notification(&link(1, 0)[..7], 0), None);
    let mut speed = std::vec![0xA1, 0x2A, 0, 0, 0, 0, 8, 0];
    speed.extend_from_slice(&100_000_000u32.to_le_bytes());
    speed.extend_from_slice(&10_000_000u32.to_le_bytes());
    assert_eq!(notification(&speed, 0), Some(Notice::Speed { down: 100_000_000, up: 10_000_000 }));
    assert_eq!(notification(&speed[..15], 0), None);
    let mut wrong = link(1, 0);
    wrong[0] = 0x21;
    assert_eq!(notification(&wrong, 0), None);

    let sim = Sim::new(2, 2);
    let n = sim.plug(1, make::usb_net(3, 512));
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).unwrap();
    let network = attached.network.unwrap();
    sim.report(n, 0x81, &link(0, 0));
    let mut seen = Vec::new();
    while let Some(event) = controller.next_event() {
        if let Event::Transfer { endpoint, remaining, .. } = event {
            assert_eq!(endpoint, network.notify_dci);
            let data = controller.endpoint_data(attached.slot, endpoint, 16 - remaining as usize).to_vec();
            seen.push(notification(&data, network.ecm.control));
        }
    }
    assert_eq!(seen, [Some(Notice::Link(false))]);
}

#[test]
fn the_assembler_never_makes_a_frame_it_was_not_given() {
    let mut a = Assembler::new();
    // A failed transfer mid-frame: dropped; then a whole one.
    assert_eq!(a.piece(&[1; PIECE]), Assembled::More);
    assert_eq!(a.lost(), Assembled::Dropped(Thrown::Broken));
    assert_eq!(a.lost(), Assembled::More, "nothing was being put together");
    assert_eq!(a.piece(&[2; 60]), Assembled::Frame(&[2; 60]));
    // A piece longer than asked for: the frame is broken.
    assert_eq!(a.piece(&[3; PIECE + 1]), Assembled::Dropped(Thrown::Broken));
    assert_eq!(a.piece(&[]), Assembled::More, "a lone zero-length packet");
    assert_eq!(a.piece(&[4; 20]), Assembled::Frame(&[4; 20]));
}

/// A small, fixed random source: the same run every time.
pub(super) struct Random(pub(super) u64);

impl Random {
    pub(super) fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    pub(super) fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// Fuzzing: ECM descriptors mutated from a good one and made of noise,
/// address strings, notifications, and pieces of every length - nothing
/// panics, and nothing the parsers accept breaks what they promise.
#[test]
fn everything_an_adapter_says_is_fuzzed() {
    let mut r = Random(0x2545_F491_4F6C_DD1D);
    let good = make::ecm_config(1, 512);
    for _ in 0..20_000 {
        let mut c = if r.below(4) == 0 { (0..r.below(200)).map(|_| r.next() as u8).collect::<Vec<u8>>() } else { good.clone() };
        for _ in 0..r.below(6) {
            if !c.is_empty() {
                let at = r.below(c.len());
                c[at] = r.next() as u8;
            }
        }
        if r.below(8) == 0 && !c.is_empty() {
            c.truncate(r.below(c.len()));
        }
        if let Some(Ok(found)) = ecm(&c) {
            assert!(usize::from(found.max_segment) >= FRAME_MAX);
            assert!(found.data != found.control && found.alternate != 0 && found.address_string != 0);
            assert!(found.bulk_in.0 & 0x80 != 0 && found.bulk_out.0 & 0x80 == 0);
        }

        let s: Vec<u8> = (0..r.below(40)).map(|_| if r.below(3) == 0 { r.next() as u8 } else { b"0123456789abcdefABCDEF\0\x1a\x03"[r.below(25)] }).collect();
        if let Ok(a) = address(&s) {
            assert!(a[0] & 1 == 0 && a != [0; 6]);
        }
        let n: Vec<u8> = (0..r.below(20)).map(|_| r.next() as u8).collect();
        let _ = notification(&n, r.next() as u8);
    }

    // Pieces: whatever comes, a frame is FRAME_MIN to FRAME_MAX bytes and
    // is exactly the pieces since the last end.
    let mut a = Assembler::new();
    let mut since: Vec<u8> = Vec::new();
    let mut broken = false;
    for _ in 0..50_000 {
        if r.below(50) == 0 {
            let _ = a.lost();
            since.clear();
            broken = false;
            continue;
        }
        let length = match r.below(4) {
            0 => PIECE,
            1 => r.below(PIECE + 2),
            2 => r.below(64),
            _ => 0,
        };
        let piece: Vec<u8> = (0..length).map(|_| r.next() as u8).collect();
        broken |= length > PIECE;
        since.extend_from_slice(&piece);
        match a.piece(&piece) {
            Assembled::Frame(frame) => {
                assert!((FRAME_MIN..=FRAME_MAX).contains(&frame.len()));
                assert!(!broken);
                assert_eq!(frame, &since[..]);
                since.clear();
            }
            Assembled::Dropped(_) | Assembled::More if length != PIECE => {
                since.clear();
                broken = false;
            }
            _ => {}
        }
    }
}

/// The whole set-up, fuzzed: adapters whose ECM configuration is mutated
/// are attached through the simulated controller. Each is driven or
/// refused with a reason - nothing panics, and a driven one has an
/// address that passed the checks.
#[test]
fn adapters_with_mutated_descriptors_are_driven_or_refused() {
    let mut r = Random(0x9E37_79B9_7F4A_7C15);
    let mut driven = 0;
    for _ in 0..400 {
        let mut adapter = make::usb_net(3, 512);
        // Not the configuration's own header (its value, its length):
        // the simulator holds the driver to them.
        let length = adapter.configs[0].len();
        for _ in 0..1 + r.below(3) {
            let at = 9 + r.below(length - 9);
            adapter.configs[0][at] = r.next() as u8;
        }
        let sim = Sim::new(2, 2);
        sim.plug(1, adapter);
        let mut controller = start(&sim).unwrap();
        // A mutation may make it no adapter at all, or one refused: both
        // are fine; a panic is not.
        if let Some(network) = device::attach(&mut controller, 1).ok().and_then(|a| a.network) {
            driven += 1;
            assert!(network.address[0] & 1 == 0 && network.address != [0; 6]);
        }
    }
    assert!(driven > 0, "some mutations leave it usable");
}
