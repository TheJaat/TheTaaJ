//! AVDTP (k219-a2dp-1): headers, SEP lists, capabilities and SBC's
//! element read strictly; the sink's acceptor through its states; media
//! packets.

use super::*;
use crate::sbc::{Allocation, Config, Mode};
use std::vec::Vec;

fn command(label: u8, signal: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = [0u8; 64];
    let n = write(Header { label, kind: Kind::Command, signal }, payload, &mut out);
    out[..n].to_vec()
}

fn ask(acceptor: &mut Acceptor, label: u8, signal: u8, payload: &[u8]) -> (Option<Event>, Vec<Vec<u8>>) {
    let mut answers = Vec::new();
    let event = acceptor.message(&command(label, signal, payload), &mut |a| answers.push(a.to_vec()));
    (event, answers)
}

/// What a typical headset says it takes.
const HEADSET: Sbc = Sbc { rates: 0b0011, modes: 0b1111, blocks: 0b1111, subbands: 0b11, allocations: 0b11, min_bitpool: 2, max_bitpool: 53 };

fn configuration(acp: u8, int: u8, sbc: &Sbc) -> Vec<u8> {
    let mut p = std::vec![acp << 2, int << 2];
    let mut caps = [0u8; 10];
    let n = write_sbc_capabilities(sbc, &mut caps);
    p.extend_from_slice(&caps[..n]);
    p
}

#[test]
fn headers_round_trip_and_fragments_are_refused() {
    for kind in [Kind::Command, Kind::GeneralReject, Kind::Accept, Kind::Reject] {
        let mut out = [0u8; 8];
        let n = write(Header { label: 9, kind, signal: signal::START }, &[4], &mut out);
        assert_eq!(parse(&out[..n]), Ok((Header { label: 9, kind, signal: signal::START }, &[4u8][..])));
    }
    assert_eq!(command(3, signal::DISCOVER, &[]), [0x30, 0x01]);
    assert_eq!(parse(&[0x34, 0x02, 0x01]), Err(Unread::Fragment), "a start packet");
    assert_eq!(parse(&[0x3C, 0x01]), Err(Unread::Fragment), "an end packet");
    assert_eq!(parse(&[0x30]), Err(Unread::Short));
    assert_eq!(parse(&[]), Err(Unread::Short));
    // The signal's two upper bits are reserved: not part of it.
    assert_eq!(parse(&[0x00, 0xC1]).unwrap().0.signal, signal::DISCOVER);
}

#[test]
fn sep_lists_are_read_strictly() {
    let (seps, n) = parse_seps(&[1 << 2, 0x08, 2 << 2 | 2, 0x00]).unwrap();
    assert_eq!(n, 2);
    assert_eq!(seps[0], Some(Sep { seid: 1, in_use: false, media: MEDIA_AUDIO, sink: true }));
    assert_eq!(seps[1], Some(Sep { seid: 2, in_use: true, media: MEDIA_AUDIO, sink: false }));
    assert_eq!(parse_seps(&[]), None, "none");
    assert_eq!(parse_seps(&[4, 8, 4]), None, "half a pair");
    assert_eq!(parse_seps(&[0, 8]), None, "SEID 0");
    assert_eq!(parse_seps(&[63 << 2, 8]), None, "SEID 63");
    let many: Vec<u8> = (1..=20u8).flat_map(|s| [s << 2, 8]).collect();
    assert_eq!(parse_seps(&many).unwrap().1, SEPS_MAX, "past the most: not kept");
    assert_eq!(Sep { seid: 5, in_use: true, media: 1, sink: true }.to_bytes(), [5 << 2 | 2, 0x18]);
}

#[test]
fn capabilities_are_read_strictly() {
    let mut caps = [0u8; 10];
    let n = write_sbc_capabilities(&HEADSET, &mut caps);
    assert_eq!(&caps[..n], &[1, 0, 7, 6, 0, 0, 0x3F, 0xFF, 2, 53]);
    let c = Capabilities::parse(&caps[..n]).unwrap();
    assert_eq!(c, Capabilities { transport: true, codec: Some((0, 0)), sbc: Some(HEADSET), delay_reporting: false, other: None });
    // Delay reporting and content protection (which this host never
    // asks for) are read past.
    let c = Capabilities::parse(&[1, 0, 8, 0, 4, 2, 2, 0, 7, 6, 0, 0, 0x3F, 0xFF, 2, 53]).unwrap();
    assert!(c.delay_reporting && c.other == Some(4) && c.sbc == Some(HEADSET));
    // Another codec (AAC: 2): no SBC element.
    let c = Capabilities::parse(&[1, 0, 7, 8, 0, 2, 0x80, 1, 2, 3, 4, 5]).unwrap();
    assert_eq!((c.codec, c.sbc), (Some((0, 2)), None));
    let bad = |bytes: &[u8]| Capabilities::parse(bytes).unwrap_err();
    assert_eq!(bad(&[1, 1, 0]), BadCapability { category: 1, error: error::BAD_LENGTH }, "transport with a value");
    assert_eq!(bad(&[1, 0, 1, 0]), BadCapability { category: 1, error: error::BAD_PAYLOAD_FORMAT }, "twice");
    assert_eq!(bad(&[7, 6, 0, 0, 0x3F]), BadCapability { category: 7, error: error::BAD_LENGTH }, "past the end");
    assert_eq!(bad(&[7, 5, 0, 0, 0x3F, 0xFF, 2]), BadCapability { category: 7, error: error::BAD_LENGTH }, "SBC's element short");
    assert_eq!(bad(&[7, 7, 0, 0, 0x3F, 0xFF, 2, 53, 0]), BadCapability { category: 7, error: error::BAD_LENGTH }, "SBC's element long");
    assert_eq!(bad(&[7, 1, 0]), BadCapability { category: 7, error: error::BAD_LENGTH }, "no codec type");
    assert_eq!(bad(&[0, 0]), BadCapability { category: 0, error: error::BAD_SERV_CATEGORY });
    assert_eq!(bad(&[40, 0]), BadCapability { category: 40, error: error::BAD_SERV_CATEGORY });
    assert_eq!(bad(&[1]), BadCapability { category: 1, error: error::BAD_LENGTH }, "no LOSC");
    assert_eq!(bad(&[8, 1, 0]), BadCapability { category: 8, error: error::BAD_LENGTH }, "delay reporting with a value");
    // Any bytes: read or refused, never a panic.
    let mut seed = 5u32;
    for n in 0..20000usize {
        let bytes: Vec<u8> = (0..n % 40).map(|_| { seed = seed.wrapping_mul(1103515245).wrapping_add(12345); (seed >> 16) as u8 % 12 }).collect();
        let _ = Capabilities::parse(&bytes);
        let _ = parse_seps(&bytes);
        let _ = media::parse(&bytes);
    }
}

#[test]
fn the_configuration_chosen() {
    assert_eq!(HEADSET.choose(), Some(Config::high_quality(48_000)));
    // 44.1 kHz only, a lower most bitpool, stereo not joint, SNR only.
    let s = Sbc { rates: 0b0010, modes: 0b0010, allocations: 0b10, max_bitpool: 35, ..HEADSET };
    assert_eq!(s.choose(), Some(Config { rate: 44_100, mode: Mode::Stereo, allocation: Allocation::Snr, bitpool: 35, ..Config::high_quality(44_100) }));
    // A least bitpool over 53: that least.
    assert_eq!(Sbc { min_bitpool: 60, max_bitpool: 80, ..HEADSET }.choose().map(|c| c.bitpool), Some(60));
    // Mono only, 4 subbands, 8 blocks: what it has; the bitpool within mono's most.
    let s = Sbc { modes: 0b1000, subbands: 0b10, blocks: 0b0100, max_bitpool: 250, ..HEADSET };
    let c = s.choose().unwrap();
    assert_eq!((c.mode, c.subbands, c.blocks, c.bitpool), (Mode::Mono, 4, 8, 53.min(c.bitpool_max())));
    assert!(c.valid());
    // Nothing of a field: none.
    for s in [Sbc { rates: 0, ..HEADSET }, Sbc { modes: 0, ..HEADSET }, Sbc { blocks: 0, ..HEADSET }, Sbc { subbands: 0, ..HEADSET }, Sbc { allocations: 0, ..HEADSET }, Sbc { min_bitpool: 60, max_bitpool: 50, ..HEADSET }] {
        assert_eq!(s.choose(), None, "{s:?}");
    }
    // A configuration's element says one of each, and reads back.
    let c = Config::high_quality(48_000);
    let e = Sbc::of(&c, (2, 53));
    assert_eq!(e.to_bytes(), [0x11, 0x15, 2, 53]);
    assert_eq!(e.configuration(), Ok(c));
    assert_eq!(Sbc::from_bytes(e.to_bytes()), e);
    assert_eq!(Sbc { rates: 3, ..e }.configuration(), Err(error::INVALID_SAMPLING_FREQUENCY));
    assert_eq!(Sbc { modes: 0, ..e }.configuration(), Err(error::INVALID_CHANNEL_MODE));
    assert_eq!(Sbc { blocks: 5, ..e }.configuration(), Err(error::INVALID_BLOCK_LENGTH));
    assert_eq!(Sbc { subbands: 3, ..e }.configuration(), Err(error::INVALID_SUBBANDS));
    assert_eq!(Sbc { allocations: 3, ..e }.configuration(), Err(error::INVALID_ALLOCATION_METHOD));
    assert_eq!(Sbc { min_bitpool: 1, ..e }.configuration(), Err(error::INVALID_MINIMUM_BITPOOL));
    assert_eq!(Sbc { min_bitpool: 54, ..e }.configuration(), Err(error::INVALID_MINIMUM_BITPOOL));
    assert_eq!(Sbc { max_bitpool: 251, ..e }.configuration(), Err(error::INVALID_MAXIMUM_BITPOOL));
    assert!(HEADSET.allows(&c));
    // Bitpools out of its range: not allowed.
    assert!(!Sbc { min_bitpool: 54, max_bitpool: 60, ..HEADSET }.allows(&c));
    assert!(!Sbc { max_bitpool: 52, ..HEADSET }.allows(&c));
    assert!(!HEADSET.allows(&Config { bitpool: 54, ..c }));
    assert!(!HEADSET.allows(&Config { rate: 32_000, ..c }));
}

#[test]
fn the_acceptor_goes_through_its_states() {
    let mut a = Acceptor::new(1, HEADSET);
    let (e, answers) = ask(&mut a, 1, signal::DISCOVER, &[]);
    assert_eq!((e, answers), (None, std::vec![std::vec![0x12, 0x01, 1 << 2, 0x08]]));
    let (_, answers) = ask(&mut a, 2, signal::GET_CAPABILITIES, &[1 << 2]);
    assert_eq!(answers, [std::vec![0x22, 0x02, 1, 0, 7, 6, 0, 0, 0x3F, 0xFF, 2, 53]]);
    // START before it is open: a bad state, the SEID said.
    let (e, answers) = ask(&mut a, 3, signal::START, &[1 << 2]);
    assert_eq!(e, Some(Event::Refused { signal: signal::START, error: error::BAD_STATE }));
    assert_eq!(answers, [std::vec![0x33, 0x07, 1 << 2, error::BAD_STATE]]);
    let config = Config::high_quality(48_000);
    let (e, answers) = ask(&mut a, 4, signal::SET_CONFIGURATION, &configuration(1, 1, &Sbc::of(&config, (2, 53))));
    assert_eq!((e, answers), (Some(Event::Configured(config)), std::vec![std::vec![0x42, 0x03]]));
    assert!(a.sep.in_use);
    // Configured again: in use.
    let (_, answers) = ask(&mut a, 5, signal::SET_CONFIGURATION, &configuration(1, 1, &Sbc::of(&config, (2, 53))));
    assert_eq!(answers, [std::vec![0x53, 0x03, 0, error::SEP_IN_USE]]);
    assert_eq!(ask(&mut a, 6, signal::OPEN, &[1 << 2]).0, Some(Event::Opened));
    assert_eq!(ask(&mut a, 7, signal::OPEN, &[1 << 2]).1, [std::vec![0x73, 0x06, error::BAD_STATE]]);
    assert_eq!(ask(&mut a, 8, signal::START, &[1 << 2]).0, Some(Event::Started));
    assert_eq!(a.state, StreamState::Streaming);
    assert_eq!(ask(&mut a, 9, signal::SUSPEND, &[1 << 2]).0, Some(Event::Suspended));
    assert_eq!(ask(&mut a, 10, signal::START, &[1 << 2]).0, Some(Event::Started));
    assert_eq!(ask(&mut a, 11, signal::CLOSE, &[1 << 2]).0, Some(Event::Closed));
    assert_eq!(a.state, StreamState::Closing);
    a.reset();
    assert_eq!((a.state, a.sep.in_use), (StreamState::Idle, false));
    // ABORT from anywhere; a bad one is not answered.
    assert_eq!(ask(&mut a, 12, signal::ABORT, &[1 << 2]).0, Some(Event::Aborted));
    assert_eq!(ask(&mut a, 13, signal::ABORT, &[2 << 2]).1, Vec::<Vec<u8>>::new());
}

#[test]
fn the_acceptor_refuses_what_it_does_not_take() {
    let mut a = Acceptor::new(1, HEADSET);
    let config = Config::high_quality(48_000);
    let refused = |a: &mut Acceptor, payload: &[u8]| ask(a, 1, signal::SET_CONFIGURATION, payload).1.pop().unwrap()[2..].to_vec();
    assert_eq!(refused(&mut a, &configuration(2, 1, &Sbc::of(&config, (2, 53)))), [0, error::BAD_ACP_SEID]);
    assert_eq!(refused(&mut a, &[1 << 2]), [0, error::BAD_LENGTH]);
    // More than one of a field.
    assert_eq!(refused(&mut a, &configuration(1, 1, &HEADSET)), [7, error::INVALID_SAMPLING_FREQUENCY]);
    // A bitpool past its most; 32 kHz, which it does not take.
    assert_eq!(refused(&mut a, &configuration(1, 1, &Sbc::of(&config, (2, 60)))), [7, error::INVALID_CAPABILITIES]);
    assert_eq!(refused(&mut a, &configuration(1, 1, &Sbc::of(&Config::high_quality(32_000), (2, 53)))), [7, error::INVALID_CAPABILITIES]);
    // No transport; another codec; a category it does not take.
    assert_eq!(refused(&mut a, &[1 << 2, 1 << 2, 7, 6, 0, 0, 0x11, 0x15, 2, 53]), [1, error::INVALID_CAPABILITIES]);
    assert_eq!(refused(&mut a, &[1 << 2, 1 << 2, 1, 0, 7, 8, 0, 2, 0x80, 1, 2, 3, 4, 5]), [7, error::NOT_SUPPORTED_CODEC_TYPE]);
    assert_eq!(refused(&mut a, &[1 << 2, 1 << 2, 1, 0, 4, 2, 2, 0, 7, 6, 0, 0, 0x11, 0x15, 2, 53]), [4, error::BAD_SERV_CATEGORY]);
    assert_eq!(a.state, StreamState::Idle, "nothing configured");
    // Not known: a general reject. Not supported: said so.
    assert_eq!(ask(&mut a, 2, 0x2F, &[]).1, [std::vec![0x21, 0x2F]]);
    assert_eq!(ask(&mut a, 3, signal::RECONFIGURE, &[4]).1, [std::vec![0x33, 0x05, error::NOT_SUPPORTED_COMMAND]]);
    // Answers and fragments: dropped.
    let mut said = 0;
    assert_eq!(a.message(&[0x12, 0x01, 4, 8], &mut |_| said += 1), None);
    assert_eq!(a.message(&[0x14, 0x02, 0x01], &mut |_| said += 1), None);
    assert_eq!(said, 0);
}

#[test]
fn media_packets_round_trip() {
    let h = media::header(0x1234, 0xDEADBEEF, 7, 5);
    assert_eq!(h, [0x80, 96, 0x12, 0x34, 0xDE, 0xAD, 0xBE, 0xEF, 0, 0, 0, 7, 5]);
    let mut packet = h.to_vec();
    packet.extend_from_slice(&[0x9C, 1, 2, 3]);
    assert_eq!(media::parse(&packet), Some((0x1234, 0xDEADBEEF, 5, &[0x9C, 1, 2, 3][..])));
    // A CSRC, an extension and padding stepped over.
    let mut p = std::vec![0x80 | 0x20 | 0x10 | 1, 96, 0, 1, 0, 0, 0, 9, 0, 0, 0, 7];
    p.extend_from_slice(&[1, 2, 3, 4]); // a CSRC
    p.extend_from_slice(&[0xBE, 0xDE, 0, 1, 5, 6, 7, 8]); // an extension of one word
    p.extend_from_slice(&[2, 0x9C, 0xAA]); // the payload
    p.extend_from_slice(&[0, 0, 3]); // padding of 3
    assert_eq!(media::parse(&p), Some((1, 9, 2, &[0x9C, 0xAA][..])));
    assert_eq!(media::parse(&[0x40, 96, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]), None, "RTP version 1");
    let mut fragmented = h.to_vec();
    fragmented[12] = 0x80 | 1;
    assert_eq!(media::parse(&fragmented), None, "a fragmented frame");
    assert_eq!(media::parse(&h[..12]), None, "no payload header");
    let mut too_padded = h.to_vec();
    too_padded[0] |= 0x20;
    too_padded.push(200);
    assert_eq!(media::parse(&too_padded), None, "more padding than packet");
}
