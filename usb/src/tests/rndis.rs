//! RNDIS (usbnet-3): found among the classes it comes in, last after ECM
//! and NCM; set up with three messages, each answer checked; its limits
//! clamped and absurd ones refused; what it says afterwards - a halt or a
//! reset drops it; its packets checked whole; and all of it fuzzed.

use super::net::Random;
use super::sim::make::{self, rndis_config};
use super::sim::rndis_wire::{self, init_cmplt, query_cmplt, words};
use super::sim::Sim;
use super::start;
use crate::device;
use crate::net::{self, Framing, Protocol, Refusal, FRAME_MAX, FRAME_MIN, NTB_OUT_MAX};
use crate::rndis::*;
use std::vec::Vec;

fn frame(length: usize, seed: u8) -> Vec<u8> {
    (0..length).map(|n| (n as u8).wrapping_mul(37).wrapping_add(seed)).collect()
}

#[test]
fn rndis_is_found_in_each_of_its_classes_and_not_in_a_modem() {
    for control in CONTROL {
        let found = net::ecm(&rndis_config(2, 64, control)).unwrap().unwrap();
        assert_eq!(found.protocol, Protocol::Rndis);
        assert_eq!((found.control, found.data, found.alternate), (0, 1, 0), "its endpoints in setting 0");
        assert_eq!((found.bulk_in, found.bulk_out, found.notify), ((0x82, 64), (0x02, 64), Some((0x81, 8, 8))));
    }
    // CDC-ACM with AT commands (protocol 1) is a modem: not RNDIS.
    assert_eq!(net::ecm(&rndis_config(2, 64, (0x02, 0x02, 0x01))), None);
    // RNDIS without its union: refused, so the log says why.
    let mut c = rndis_config(2, 64, (0xE0, 1, 3));
    let at = c.windows(3).position(|w| w == [5, 0x24, 0x06]).unwrap();
    c[at + 2] = 0x07;
    assert_eq!(net::ecm(&c), Some(Err(Refusal::NoUnion)));
}

#[test]
fn the_initialize_answer_is_checked_and_its_limits_clamped() {
    let ok = |m: Vec<u8>| initialized(&m);
    let why = |m: Vec<u8>| match initialized(&m) {
        Err(Refusal::Rndis(why)) => why,
        other => panic!("{other:?}"),
    };
    // QEMU's: one packet a transfer, 1580 bytes, no alignment.
    assert_eq!(ok(init_cmplt(1, 0, 1, 0, 1, 1580, 0)), Ok(Limits { max_transfer: OUT_MAX as u32, packets_per_transfer: 1, alignment: 0 }));
    // A phone's: 10 packets, 16 KiB, 8-byte alignment - clamped to one
    // packet of at most OUT_MAX.
    assert_eq!(ok(init_cmplt(1, 0, 1, 0, 10, 16384, 3)), Ok(Limits { max_transfer: OUT_MAX as u32, packets_per_transfer: 1, alignment: 3 }));
    // Exactly a full frame's message.
    assert!(ok(init_cmplt(1, 0, 1, 0, 1, 1558, 7)).is_ok());
    assert!(why(init_cmplt(1, 0, 1, 0, 1, 1557, 0)).contains("full frame"));
    assert!(why(init_cmplt(1, 0, 1, 0, 1, (1 << 20) + 1, 0)).contains("absurd"));
    assert!(why(init_cmplt(1, 0, 1, 0, 0, 1580, 0)).contains("none"));
    assert!(why(init_cmplt(1, 0, 1, 0, 1025, 1580, 0)).contains("absurd"));
    assert!(why(init_cmplt(1, 0, 1, 0, 1, 1580, 8)).contains("alignment"));
    assert!(why(init_cmplt(1, 0xC000_0001, 1, 0, 1, 1580, 0)).contains("initialize"));
    assert!(why(init_cmplt(1, 0, 2, 0, 1, 1580, 0)).contains("version"));
    assert!(why(init_cmplt(1, 0, 1, 1, 1, 1580, 0)).contains("Ethernet"));
    let mut short = init_cmplt(1, 0, 1, 0, 1, 1580, 0);
    short[4] = 48;
    assert!(why(short).contains("cut short"));
    assert!(why(init_cmplt(1, 0, 1, 0, 1, 1580, 0)[..40].to_vec()).contains("cut short"));
    // `answer` takes only the completion waited for, whole.
    let m = init_cmplt(7, 0, 1, 0, 1, 1580, 0);
    assert!(matches!(initialize_answer(&m, 7), Answer::Completion(c) if c.len() == 52));
    assert_eq!(initialize_answer(&m, 8), Answer::Again, "another request's");
    assert_eq!(initialize_answer(&m[..51], 7), Answer::Again, "cut short");
    assert_eq!(initialize_answer(&[0], 7), Answer::Again, "none yet");
    assert_eq!(query_answer(&m, 7), Answer::Again, "another kind");
    assert_eq!(initialize_answer(&words(&[0x3, 12, 0]), 7), Answer::Halted);
    assert_eq!(initialize_answer(&words(&[0x8000_0006, 16, 0, 0]), 7), Answer::Halted);
}

#[test]
fn the_address_answer_is_six_bytes_inside_it_and_an_address() {
    let mac = [0x02, 1, 2, 3, 4, 5];
    assert_eq!(queried_address(&query_cmplt(2, 0, 6, 16, &mac)), Ok(mac));
    // Further on in the message is as good.
    let mut info = std::vec![0u8; 10];
    info.extend_from_slice(&mac);
    assert_eq!(queried_address(&query_cmplt(2, 0, 6, 26, &info)), Ok(mac));
    let refused = |m: Vec<u8>| queried_address(&m).unwrap_err();
    assert!(refused(query_cmplt(2, 1, 6, 16, &mac)).contains("would not"));
    assert!(refused(query_cmplt(2, 0, 5, 16, &mac)).contains("6 bytes"));
    assert!(refused(query_cmplt(2, 0, 8, 16, &[2, 1, 2, 3, 4, 5, 6, 7])).contains("6 bytes"));
    assert!(refused(query_cmplt(2, 0, 6, 8, &mac)).contains("outside"), "in its header");
    assert!(refused(query_cmplt(2, 0, 6, 17, &mac)).contains("outside"), "past its end");
    assert!(refused(query_cmplt(2, 0, 6, 0xFFFF_FFF8, &mac)).contains("outside"), "wrapping round");
    assert!(refused(query_cmplt(2, 0, 6, u32::MAX, &mac)).contains("outside"));
    assert!(refused(query_cmplt(2, 0, 6, 16, &[1, 2, 3, 4, 5, 6])).contains("multicast"));
    assert!(refused(query_cmplt(2, 0, 6, 16, &[0; 6])).contains("zeros"));
    assert!(refused(query_cmplt(2, 0, 6, 16, &mac)[..20].to_vec()).contains("cut short"));
}

#[test]
fn what_it_says_later_halt_and_reset_drop_it() {
    assert_eq!(said(&[0]), Said::Nothing);
    assert_eq!(said(&rndis_wire::indicate(0x4001_000B)), Said::Link(true));
    assert_eq!(said(&rndis_wire::indicate(0x4001_000C)), Said::Link(false));
    assert_eq!(said(&rndis_wire::indicate(0x4001_0012)), Said::Nothing, "other statuses: ignored");
    assert_eq!(said(&words(&[0x8, 12, 99])), Said::KeepAlive(99));
    assert_eq!(said(&words(&[0x8, 16, 99, 0])), Said::Nothing, "a keepalive of the wrong length");
    assert!(matches!(said(&words(&[0x3, 12, 0])), Said::Drop(_)));
    assert!(matches!(said(&words(&[0x6, 12, 0])), Said::Drop(_)));
    assert!(matches!(said(&words(&[0x8000_0006, 16, 0, 0])), Said::Drop(_)));
    // Lengths that do not fit: nothing read.
    assert_eq!(said(&words(&[0x7, 40, 0x4001_000B])), Said::Nothing);
    assert_eq!(said(&words(&[0x3, 4, 0])), Said::Nothing);
    assert_eq!(said(&words(&[0x8000_0002, 52])), Said::Nothing, "a completion nobody waits for");
    assert!(response_available(&[1, 0, 0, 0, 0, 0, 0, 0]));
    assert!(!response_available(&[2, 0, 0, 0, 0, 0, 0, 0]));
    assert!(!response_available(&[1, 0, 0, 0]));
}

#[test]
fn packets_are_checked_whole_and_a_bad_transfer_dropped() {
    let frames = [frame(60, 1), frame(FRAME_MAX, 2), frame(FRAME_MIN, 3)];
    let transfer: Vec<u8> = frames.iter().flat_map(|f| rndis_wire::packet(f)).collect();
    let p = packets(&transfer).unwrap();
    assert_eq!(p.len(), 3);
    for (n, f) in frames.iter().enumerate() {
        assert_eq!(p.frame(&transfer, n), Some(&f[..]));
    }
    // A device's padding instead of a zero-length packet: a few zeros.
    let mut padded = transfer.clone();
    padded.push(0);
    assert_eq!(packets(&padded).unwrap().len(), 3);
    assert!(packets(&[]).unwrap().is_empty());

    let one = rndis_wire::packet(&frame(100, 4));
    let wrong = |at: usize, v: u32| {
        let mut m = one.clone();
        m[at..at + 4].copy_from_slice(&v.to_le_bytes());
        packets(&m).unwrap_err()
    };
    assert_eq!(wrong(0, 2), Malformed::NotPacket);
    assert_eq!(wrong(4, 43), Malformed::Length);
    assert_eq!(wrong(4, 145), Malformed::Length, "past what came");
    assert_eq!(wrong(8, 35), Malformed::Outside, "the frame in the header");
    assert_eq!(wrong(8, 37), Malformed::Outside, "the frame past its message");
    assert_eq!(wrong(8, u32::MAX - 4), Malformed::Outside, "wrapping round");
    assert_eq!(wrong(12, 13), Malformed::FrameLength);
    assert_eq!(wrong(12, 1515), Malformed::FrameLength);
    assert_eq!(wrong(12, u32::MAX), Malformed::FrameLength);
    for field in [16, 20, 24, 28, 32] {
        assert_eq!(wrong(field, 1), Malformed::Extra, "out-of-band data or per-packet information at {field}");
    }
    // A good packet then a bad one: the whole transfer dropped.
    let mut two = one.clone();
    two.extend_from_slice(&one);
    two[144] = 9;
    assert_eq!(packets(&two), Err(Malformed::NotPacket));
    // Trailing bytes that are not a few zeros.
    let mut t = one.clone();
    t.push(1);
    assert_eq!(packets(&t), Err(Malformed::Trailing));
    let mut t = one.clone();
    t.extend_from_slice(&[0; 8]);
    assert_eq!(packets(&t), Err(Malformed::Length));
    // More than PACKETS_MAX.
    let many: Vec<u8> = (0..=PACKETS_MAX).flat_map(|_| rndis_wire::packet(&frame(FRAME_MIN, 5))).collect();
    assert_eq!(packets(&many), Err(Malformed::TooMany));
    // Longer than IN_MAX.
    assert_eq!(packets(&std::vec![0; IN_MAX + 1]), Err(Malformed::Length));
}

#[test]
fn packets_sent_never_fill_their_last_packet_and_read_back() {
    for packet in [64u16, 512, 1024] {
        for length in FRAME_MIN..=FRAME_MAX {
            let f = frame(length, length as u8);
            let mut out = [0u8; NTB_OUT_MAX];
            let n = packet_out(&f, packet, &mut out).unwrap();
            assert!(n <= OUT_MAX);
            assert!(!net::zero_length_after(n, packet), "{length} in packets of {packet}: {n}");
            let p = packets(&out[..n]).unwrap();
            assert_eq!((p.len(), p.frame(&out[..n], 0)), (1, Some(&f[..])));
        }
    }
    let mut out = [0u8; NTB_OUT_MAX];
    assert_eq!(packet_out(&frame(13, 0), 64, &mut out), None);
    assert_eq!(packet_out(&frame(1515, 0), 64, &mut out), None);
}

/// QEMU's usb-net offers RNDIS first and ECM second: ECM is taken; a
/// phone with only RNDIS is set up with RNDIS - three messages, the
/// answers fetched past "none yet" and past an indication, its packet
/// filter set, its address its own.
#[test]
fn rndis_is_the_last_choice_and_set_up_with_three_messages() {
    let sim = Sim::new(2, 2);
    let n = sim.plug(1, make::usb_net(1, 64));
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).unwrap();
    assert_eq!(attached.network.unwrap().framing, Framing::Ecm);
    assert!(sim.0.borrow().devices[n].network.as_ref().unwrap().rndis.as_ref().unwrap().messages.is_empty(), "RNDIS never spoken to");

    let sim = Sim::new(2, 2);
    let mut phone = make::rndis_phone();
    {
        let r = phone.network.as_mut().unwrap().rndis.as_mut().unwrap();
        r.not_ready = 3;
        r.chatter = true;
    }
    let n = sim.plug(1, phone);
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).unwrap();
    let network = attached.network.unwrap_or_else(|| panic!("{:?}", attached.storage_problem));
    assert_eq!((network.framing, network.address), (Framing::Rndis, [0x02, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE]));
    assert_eq!(network.out_max(), OUT_MAX);
    let s = sim.0.borrow();
    let d = &s.devices[n];
    let r = d.network.as_ref().unwrap().rndis.as_ref().unwrap();
    assert_eq!(r.messages, [0x2, 0x4, 0x5]);
    assert_eq!(r.filter, Some(0xD));
    assert!(d.settings.is_empty(), "no SET_INTERFACE: one setting");
}

/// An RNDIS adapter whose answers are not taken is not driven.
#[test]
fn an_rndis_adapter_whose_answers_are_not_taken_is_not_driven() {
    type Change = fn(&mut super::sim::Rndis);
    let cases: [(Change, &str); 5] = [
        (|r| r.init_reply = Some(init_cmplt(1, 0, 1, 0, 1, 1000, 0)), "full frame"),
        (|r| r.init_reply = Some(words(&[0x3, 12, 0])), "halted"),
        (|r| r.query_reply = Some(query_cmplt(2, 0, 6, 16, &[0xFF; 6])), "multicast"),
        (|r| r.set_status = 0xC000_0001, "packet filter"),
        (|r| r.init_reply = Some(init_cmplt(9, 0, 1, 0, 1, 1580, 0)), "did not answer"),
    ];
    for (change, why) in cases {
        let sim = Sim::new(2, 2);
        let mut phone = make::rndis_phone();
        change(phone.network.as_mut().unwrap().rndis.as_mut().unwrap());
        sim.plug(1, phone);
        let mut controller = start(&sim).unwrap();
        let attached = device::attach(&mut controller, 1).unwrap();
        assert!(attached.network.is_none());
        let problem = attached.storage_problem.unwrap();
        assert!(problem.contains(why), "{problem} - not {why}");
    }
}

/// After set-up: waiting messages fetched - a keepalive answered, the
/// link said - and a halt or a reset says the adapter must be dropped.
#[test]
fn messages_after_set_up_keepalives_links_and_drops() {
    let sim = Sim::new(2, 2);
    let n = sim.plug(1, make::rndis_phone());
    let mut controller = start(&sim).unwrap();
    let network = device::attach(&mut controller, 1).unwrap().network.unwrap();
    let queue = |messages: &[Vec<u8>]| {
        let mut s = sim.0.borrow_mut();
        let r = s.devices[n].network.as_mut().unwrap().rndis.as_mut().unwrap();
        r.responses.extend(messages.iter().cloned());
    };
    queue(&[words(&[0x8, 12, 41]), rndis_wire::indicate(0x4001_000C)]);
    assert_eq!(device::rndis_responses(&mut controller, &network), device::RndisNews { link: Some(false), drop: None });
    assert_eq!(sim.0.borrow().devices[n].network.as_ref().unwrap().rndis.as_ref().unwrap().keepalive_answers, [41]);
    assert_eq!(device::rndis_responses(&mut controller, &network), device::RndisNews::default(), "nothing waiting");
    queue(&[rndis_wire::indicate(0x4001_000B), words(&[0x3, 12, 0]), rndis_wire::indicate(0x4001_000C)]);
    let news = device::rndis_responses(&mut controller, &network);
    assert_eq!(news.link, Some(true));
    assert!(news.drop.is_some(), "a halt drops it; what came after is not read");
    queue(&[words(&[0x8000_0006, 16, 0, 0])]);
    assert!(device::rndis_responses(&mut controller, &network).drop.is_some());
    // A device that keeps saying it has more: at most a few a time.
    queue(&std::vec![rndis_wire::indicate(0x4001_0012); 10]);
    let _ = device::rndis_responses(&mut controller, &network);
    assert_eq!(sim.0.borrow().devices[n].network.as_ref().unwrap().rndis.as_ref().unwrap().responses.len(), 6);
    // The link, told to usbnet as ECM's notification.
    assert_eq!(net::notification(&net::connection_notice(0, false), 0), Some(net::Notice::Link(false)));
    assert_eq!(net::notification(&net::connection_notice(0, true), 0), Some(net::Notice::Link(true)));
}

/// Packets both ways through the simulated phone.
#[test]
fn packets_go_both_ways() {
    let sim = Sim::new(2, 2);
    let n = sim.plug(1, make::rndis_phone());
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).unwrap();
    let network = attached.network.unwrap();
    let mut sent = Vec::new();
    for length in [60, 512 - 44, FRAME_MAX, 1024 - 44] {
        let mut out = [0u8; NTB_OUT_MAX];
        let n = packet_out(&frame(length, 1), network.ecm.bulk_out.1, &mut out).unwrap();
        assert!(!network.zero_length_after(n));
        assert_eq!(controller.bulk_out_frame(attached.slot, network.out_dci, &out[..n], false), Ok(n));
        sent.push(out[..n].to_vec());
    }
    assert_eq!(sim.0.borrow().devices[n].network.as_ref().unwrap().sent, sent);

    let mut gatherer = net::Gatherer::new(IN_MAX as u16);
    let two: Vec<u8> = [frame(100, 7), frame(FRAME_MAX, 8)].iter().flat_map(|f| rndis_wire::packet(f)).collect();
    sim.frame(n, &two);
    let mut got = Vec::new();
    while let Some(event) = controller.next_event() {
        let crate::xhci::Event::Transfer { endpoint, remaining, .. } = event else { continue };
        if endpoint != network.in_dci {
            continue;
        }
        let moved = net::PIECE - (remaining as usize).min(net::PIECE);
        let data = controller.endpoint_data(attached.slot, endpoint, moved).to_vec();
        if let net::Gathered::Block(t) = gatherer.piece(&data) {
            let p = packets(t).unwrap();
            got.extend((0..p.len()).map(|i| p.frame(t, i).unwrap().to_vec()));
        }
        controller.queue_in(attached.slot, endpoint, net::PIECE).unwrap();
    }
    assert_eq!(got, std::vec![frame(100, 7), frame(FRAME_MAX, 8)]);
}

/// Fuzzing: answers, messages and transfers mutated from good ones and
/// made of noise - nothing panics; limits taken are clamped; an address
/// taken is one; packets taken are inside the transfer and of a frame's
/// length.
#[test]
fn everything_an_rndis_adapter_says_is_fuzzed() {
    let mut r = Random(0xD1B5_4A32_D192_ED03);
    let goods = [
        init_cmplt(1, 0, 1, 0, 1, 1580, 0),
        query_cmplt(2, 0, 6, 16, &[2, 1, 2, 3, 4, 5]),
        rndis_wire::indicate(0x4001_000B),
        words(&[0x8, 12, 5]),
        [frame(60, 1), frame(200, 2)].iter().flat_map(|f| rndis_wire::packet(f)).collect(),
    ];
    let mut taken = 0;
    let rounds = if cfg!(miri) { 100 } else { 50_000 };
    for round in 0..rounds {
        let mut m = if round % 4 == 3 {
            (0..r.below(120)).map(|_| r.next() as u8).collect()
        } else {
            goods[r.below(goods.len())].clone()
        };
        if !m.is_empty() {
            for _ in 0..1 + r.below(3) {
                let at = r.below(m.len());
                m[at] = if r.below(2) == 0 { r.next() as u8 } else { [0, 1, 0xFF, 6, 16, 44][r.below(6)] };
            }
            if r.below(5) == 0 {
                m.truncate(r.below(m.len() + 1));
            }
        }
        if let Ok(l) = initialized(&m) {
            assert!(l.max_transfer as usize <= OUT_MAX && l.packets_per_transfer == 1 && l.alignment <= 7);
        }
        if let Ok(a) = queried_address(&m) {
            assert!(a[0] & 1 == 0 && a != [0; 6]);
        }
        let _ = said(&m);
        let _ = initialize_answer(&m, 1);
        if let Ok(p) = packets(&m) {
            taken += usize::from(!p.is_empty());
            for i in 0..p.len() {
                let f = p.frame(&m, i).expect("inside the transfer");
                assert!((FRAME_MIN..=FRAME_MAX).contains(&f.len()));
            }
        }
    }
    assert!(taken > rounds / 100, "only {taken} transfers taken");
}
