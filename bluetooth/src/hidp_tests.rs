//! HIDP's host side (bt-classic-hid-1): a device made here answers SDP
//! with a HID record (or not), opens the channels asked for, answers
//! SET_PROTOCOL, and sends reports.

use super::*;
use crate::sdp::pdu;
use std::vec::Vec;

const SDP: u16 = 0x40;
const CONTROL: u16 = 0x41;
const INTERRUPT: u16 = 0x42;
const MTU: u16 = 672;

/// The HID specification's boot keyboard descriptor (HID 1.11, B.1).
const BOOT_DESCRIPTOR: &[u8] = crate::sim::REPORT_MAP;

#[derive(Clone, Debug, PartialEq)]
enum Said {
    Connect(u16),
    Send(u16, Vec<u8>),
    Disconnect(u16),
    NeedsSecurity(Security),
    Ready(Vec<u8>, bool, Option<Fallback>),
    Report(Vec<u8>),
    Unplugged,
    Failed(Why),
}

fn log(said: &mut Vec<Said>) -> impl FnMut(Out) + '_ {
    move |o| {
        said.push(match o {
            Out::Connect(psm) => Said::Connect(psm),
            Out::Send { cid, payload } => {
                assert!(!payload.is_empty());
                Said::Send(cid, payload.to_vec())
            }
            Out::Disconnect(cid) => Said::Disconnect(cid),
            Out::NeedsSecurity(s) => Said::NeedsSecurity(s),
            Out::Ready(k) => Said::Ready(k.descriptor.to_vec(), k.boot, k.fallback),
            Out::Report(r) => Said::Report(r.to_vec()),
            Out::Unplugged => Said::Unplugged,
            Out::Failed(why) => Said::Failed(why),
        })
    }
}

// SDP's data elements (Core, vol 3, part B, 3), big-endian.
fn el(kind: u8, data: &[u8]) -> Vec<u8> {
    let size = match data.len() {
        1 => Some(0),
        2 => Some(1),
        4 => Some(2),
        8 => Some(3),
        16 => Some(4),
        _ => None,
    };
    let mut v = Vec::new();
    match size {
        Some(s) if kind != sdp::kind::TEXT && kind != sdp::kind::SEQUENCE => v.push(kind << 3 | s),
        _ => {
            v.push(kind << 3 | 6);
            v.extend_from_slice(&(data.len() as u16).to_be_bytes());
        }
    }
    v.extend_from_slice(data);
    v
}

fn seq(items: &[Vec<u8>]) -> Vec<u8> {
    el(sdp::kind::SEQUENCE, &items.concat())
}

fn u16e(v: u16) -> Vec<u8> {
    el(sdp::kind::UINT, &v.to_be_bytes())
}

fn u8e(v: u8) -> Vec<u8> {
    el(sdp::kind::UINT, &[v])
}

fn uuid(v: u16) -> Vec<u8> {
    el(sdp::kind::UUID, &v.to_be_bytes())
}

/// A keyboard's HID record: its classes, PSMs, subclass, descriptor.
fn record(descriptor: Option<&[u8]>) -> Vec<u8> {
    let mut items = vec![
        u16e(sdp::attribute::SERVICE_CLASS_ID_LIST),
        seq(&[uuid(sdp::uuid::HUMAN_INTERFACE_DEVICE)]),
        u16e(sdp::attribute::PROTOCOL_DESCRIPTOR_LIST),
        seq(&[seq(&[uuid(sdp::uuid::L2CAP), u16e(PSM_HID_CONTROL)]), seq(&[uuid(sdp::uuid::HIDP)])]),
        u16e(sdp::attribute::ADDITIONAL_PROTOCOL_DESCRIPTOR_LISTS),
        seq(&[seq(&[seq(&[uuid(sdp::uuid::L2CAP), u16e(PSM_HID_INTERRUPT)]), seq(&[uuid(sdp::uuid::HIDP)])])]),
        u16e(sdp::attribute::HID_DEVICE_SUBCLASS),
        u8e(0x40),
    ];
    if let Some(d) = descriptor {
        items.push(u16e(sdp::attribute::HID_DESCRIPTOR_LIST));
        items.push(seq(&[seq(&[u8e(0x22), el(sdp::kind::TEXT, d)])]));
    }
    seq(&items)
}

/// An answer PDU: `lists` with a continuation state `state`.
fn answer(transaction: u16, lists: &[u8], state: &[u8]) -> Vec<u8> {
    let mut parameters = (lists.len() as u16).to_be_bytes().to_vec();
    parameters.extend_from_slice(lists);
    parameters.push(state.len() as u8);
    parameters.extend_from_slice(state);
    let mut v = vec![pdu::SERVICE_SEARCH_ATTRIBUTE_RESPONSE];
    v.extend_from_slice(&transaction.to_be_bytes());
    v.extend_from_slice(&(parameters.len() as u16).to_be_bytes());
    v.extend_from_slice(&parameters);
    v
}

fn transaction_of(request: &[u8]) -> u16 {
    assert_eq!(request[0], pdu::SERVICE_SEARCH_ATTRIBUTE_REQUEST);
    u16::from_be_bytes([request[1], request[2]])
}

/// The client and what it said, the device answering by hand.
struct World {
    client: Client,
    said: Vec<Said>,
    now: u64,
}

impl World {
    fn new(security: Security) -> World {
        let mut world = World { client: Client::new(security), said: Vec::new(), now: 1000 };
        world.client.start(world.now, &mut log(&mut world.said));
        world
    }

    fn take(&mut self) -> Vec<Said> {
        core::mem::take(&mut self.said)
    }

    fn opened(&mut self, cid: u16, psm: u16) {
        self.client.opened(cid, psm, MTU, self.now, &mut log(&mut self.said));
    }

    fn closed(&mut self, cid: u16, psm: u16) {
        self.client.closed(cid, psm, self.now, &mut log(&mut self.said));
    }

    fn data(&mut self, cid: u16, payload: &[u8]) {
        self.client.data(cid, payload, self.now, &mut log(&mut self.said));
    }

    fn tick(&mut self, ms: u64) {
        self.now += ms;
        self.client.tick(self.now, &mut log(&mut self.said));
    }

    /// SDP's channel open: the request it sends, its transaction.
    fn sdp_open(&mut self) -> u16 {
        assert_eq!(self.take(), [Said::Connect(PSM_SDP)]);
        self.opened(SDP, PSM_SDP);
        let said = self.take();
        let [Said::Send(SDP, request)] = &said[..] else { panic!("{said:?}") };
        // A search for HID's records, every attribute.
        assert_eq!(request[5..], [0x35, 3, 0x19, 0x11, 0x24, 0xFF, 0xFF, 0x35, 5, 0x0A, 0, 0, 0xFF, 0xFF, 0]);
        transaction_of(request)
    }

    /// From SDP's answer on: control, then interrupt.
    fn channels(&mut self) {
        let said = self.take();
        assert_eq!(said, [Said::Disconnect(SDP), Said::Connect(PSM_HID_CONTROL)]);
        self.opened(CONTROL, PSM_HID_CONTROL);
        assert_eq!(self.take(), [Said::Connect(PSM_HID_INTERRUPT)]);
        self.opened(INTERRUPT, PSM_HID_INTERRUPT);
    }

    /// A keyboard in the report protocol, ready.
    fn report_protocol(descriptor: &[u8]) -> World {
        let mut world = World::new(Security::Authenticated);
        let t = world.sdp_open();
        world.data(SDP, &answer(t, &seq(&[record(Some(descriptor))]), &[]));
        world.channels();
        assert_eq!(world.take(), [Said::Ready(descriptor.to_vec(), false, None)]);
        assert!(world.client.is_ready());
        world
    }

    /// From the boot protocol's fallback on: control, interrupt,
    /// SET_PROTOCOL, its HANDSHAKE.
    fn boot_protocol(&mut self, sdp_open: bool, why: Fallback) {
        let said = self.take();
        let expected: Vec<Said> = if sdp_open { vec![Said::Disconnect(SDP), Said::Connect(PSM_HID_CONTROL)] } else { vec![Said::Connect(PSM_HID_CONTROL)] };
        assert_eq!(said, expected);
        self.opened(CONTROL, PSM_HID_CONTROL);
        assert_eq!(self.take(), [Said::Connect(PSM_HID_INTERRUPT)]);
        self.opened(INTERRUPT, PSM_HID_INTERRUPT);
        assert_eq!(self.take(), [Said::Send(CONTROL, vec![0x70])]);
        assert!(!self.client.is_ready());
        self.data(CONTROL, &[0x00]);
        assert_eq!(self.take(), [Said::Ready(Vec::new(), true, Some(why))]);
    }
}

fn key(code: u8) -> [u8; 8] {
    [0, 0, code, 0, 0, 0, 0, 0]
}

#[test]
fn a_keyboard_with_a_descriptor_types_in_the_report_protocol() {
    let mut world = World::report_protocol(BOOT_DESCRIPTOR);
    let mut report = vec![DATA_INPUT];
    report.extend_from_slice(&key(0x04));
    world.data(INTERRUPT, &report);
    assert_eq!(world.take(), [Said::Report(key(0x04).to_vec())]);
    // No SET_PROTOCOL was sent: the device is in the report protocol.
    assert_eq!(world.client.counts(), Counts::default());
}

#[test]
fn reports_with_an_id_keep_it() {
    let mut world = World::report_protocol(BOOT_DESCRIPTOR);
    world.data(INTERRUPT, &[DATA_INPUT, 2, 0x10, 0x20]);
    assert_eq!(world.take(), [Said::Report(vec![2, 0x10, 0x20])]);
}

#[test]
fn an_answer_in_pieces_is_asked_for_with_its_continuation() {
    let mut world = World::new(Security::Authenticated);
    let t = world.sdp_open();
    let lists = seq(&[record(Some(BOOT_DESCRIPTOR))]);
    let (first, rest) = lists.split_at(40);
    world.data(SDP, &answer(t, first, &[0xC0, 0xDE]));
    let said = world.take();
    let [Said::Send(SDP, request)] = &said[..] else { panic!("{said:?}") };
    let t2 = transaction_of(request);
    assert_ne!(t2, t, "a new transaction each round");
    // The state echoed, last.
    assert_eq!(request[request.len() - 3..], [2, 0xC0, 0xDE]);
    // An answer to the first transaction again: not this round's.
    world.data(SDP, &answer(t, rest, &[]));
    assert_eq!(world.take(), [Said::Disconnect(SDP), Said::Connect(PSM_HID_CONTROL)]);
    // ... which fell back to the boot protocol.
    world.opened(CONTROL, PSM_HID_CONTROL);
    world.take();
    world.opened(INTERRUPT, PSM_HID_INTERRUPT);
    assert_eq!(world.take(), [Said::Send(CONTROL, vec![SET_PROTOCOL_BOOT])]);

    let mut world = World::new(Security::Authenticated);
    let t = world.sdp_open();
    world.data(SDP, &answer(t, first, &[0xC0, 0xDE]));
    let said = world.take();
    let [Said::Send(SDP, request)] = &said[..] else { panic!("{said:?}") };
    world.data(SDP, &answer(transaction_of(request), rest, &[]));
    world.channels();
    assert_eq!(world.take(), [Said::Ready(BOOT_DESCRIPTOR.to_vec(), false, None)]);
}

#[test]
fn without_a_descriptor_the_boot_protocol_is_set_and_its_reports_read() {
    let mut world = World::new(Security::Authenticated);
    let t = world.sdp_open();
    world.data(SDP, &answer(t, &seq(&[record(None)]), &[]));
    world.boot_protocol(true, Fallback::NoDescriptor);
    let mut report = vec![DATA_INPUT, BOOT_KEYBOARD_ID];
    report.extend_from_slice(&key(0x05));
    world.data(INTERRUPT, &report);
    assert_eq!(world.take(), [Said::Report(key(0x05).to_vec())]);
    // Longer: its eight bytes only.
    report.push(0x99);
    world.data(INTERRUPT, &report);
    assert_eq!(world.take(), [Said::Report(key(0x05).to_vec())]);
    // A mouse's boot report (ID 2), a short one, an output report's
    // header: dropped.
    world.data(INTERRUPT, &[DATA_INPUT, 2, 0, 0, 4, 0, 0, 0, 0, 0]);
    world.data(INTERRUPT, &[DATA_INPUT, BOOT_KEYBOARD_ID, 0, 0, 4]);
    world.data(INTERRUPT, &[0xA2, BOOT_KEYBOARD_ID, 0, 0, 4, 0, 0, 0, 0, 0]);
    world.data(INTERRUPT, &[]);
    assert!(world.take().is_empty());
    assert_eq!(world.client.counts().dropped, 4);
}

#[test]
fn sdp_refused_closed_failed_or_silent_falls_back_to_the_boot_protocol() {
    // Refused before it opened.
    let mut world = World::new(Security::Authenticated);
    assert_eq!(world.take(), [Said::Connect(PSM_SDP)]);
    world.closed(0, PSM_SDP);
    world.boot_protocol(false, Fallback::Closed);
    // Closed by the device while asked.
    let mut world = World::new(Security::Authenticated);
    world.sdp_open();
    world.closed(SDP, PSM_SDP);
    world.boot_protocol(false, Fallback::Closed);
    // Never answered.
    let mut world = World::new(Security::Authenticated);
    world.sdp_open();
    world.tick(STEP_MS - 1);
    assert!(world.take().is_empty());
    world.tick(1);
    world.boot_protocol(true, Fallback::TimedOut);
    // Never opened.
    let mut world = World::new(Security::Authenticated);
    world.take();
    world.tick(STEP_MS);
    world.boot_protocol(false, Fallback::TimedOut);
    // The server's error.
    let mut world = World::new(Security::Authenticated);
    let t = world.sdp_open();
    world.data(SDP, &[pdu::ERROR_RESPONSE, (t >> 8) as u8, t as u8, 0, 2, 0, 3]);
    world.boot_protocol(true, Fallback::Sdp(sdp::Error::Server(3)));
    // Malformed.
    let mut world = World::new(Security::Authenticated);
    let t = world.sdp_open();
    world.data(SDP, &answer(t, &[0x35, 9, 0x35], &[]));
    let said = world.take();
    assert!(matches!(said[..], [Said::Disconnect(SDP), Said::Connect(PSM_HID_CONTROL)]), "{said:?}");
    // An answer whose length is wrong.
    let mut world = World::new(Security::Authenticated);
    let t = world.sdp_open();
    let mut wrong = answer(t, &seq(&[record(Some(BOOT_DESCRIPTOR))]), &[]);
    wrong.push(0);
    world.data(SDP, &wrong);
    world.boot_protocol(true, Fallback::Sdp(sdp::Error::Short));
}

#[test]
fn an_sdp_channel_too_small_for_the_request_falls_back() {
    let mut world = World::new(Security::Authenticated);
    world.take();
    world.client.opened(SDP, PSM_SDP, 10, world.now, &mut log(&mut world.said));
    world.boot_protocol(true, Fallback::Sdp(sdp::Error::TooLong));
}

#[test]
fn a_device_without_a_hid_record_is_not_hid() {
    for security in [Security::Authenticated, Security::Encrypted] {
        let mut world = World::new(security);
        let t = world.sdp_open();
        let other = seq(&[seq(&[u16e(sdp::attribute::SERVICE_CLASS_ID_LIST), seq(&[uuid(0x1101)])])]);
        world.data(SDP, &answer(t, &other, &[]));
        assert_eq!(world.take(), [Said::Disconnect(SDP), Said::Failed(Why::NotHid)]);
        assert!(world.client.is_over());
    }
    // No record at all.
    let mut world = World::new(Security::Authenticated);
    let t = world.sdp_open();
    world.data(SDP, &answer(t, &seq(&[]), &[]));
    assert_eq!(world.take(), [Said::Disconnect(SDP), Said::Failed(Why::NotHid)]);
}

#[test]
fn a_just_works_hid_device_is_asked_for_no_hid_channel() {
    // With a descriptor, without one, SDP failed or silent: SDP is read,
    // then the security asked for, and nothing more.
    for case in 0..4 {
        let mut world = World::new(Security::Encrypted);
        let t = world.sdp_open();
        match case {
            0 => world.data(SDP, &answer(t, &seq(&[record(Some(BOOT_DESCRIPTOR))]), &[])),
            1 => world.data(SDP, &answer(t, &seq(&[record(None)]), &[])),
            2 => world.data(SDP, &[0xFF]),
            _ => world.tick(STEP_MS),
        }
        assert_eq!(world.take(), [Said::Disconnect(SDP), Said::NeedsSecurity(Security::Authenticated)], "{case}");
        assert!(world.client.is_over());
        // Nothing after: no channel taken, no report.
        world.opened(CONTROL, PSM_HID_CONTROL);
        world.opened(INTERRUPT, PSM_HID_INTERRUPT);
        world.data(INTERRUPT, &[DATA_INPUT, 0, 0, 4, 0, 0, 0, 0, 0]);
        world.tick(STEP_MS * 2);
        assert!(world.take().is_empty());
    }
    // Unencrypted, SDP refused.
    let mut world = World::new(Security::None);
    assert_eq!(world.take(), [Said::Connect(PSM_SDP)]);
    world.closed(0, PSM_SDP);
    assert_eq!(world.take(), [Said::NeedsSecurity(Security::Authenticated)]);
}

#[test]
fn started_once() {
    let mut world = World::new(Security::Authenticated);
    world.client.start(world.now, &mut log(&mut world.said));
    assert_eq!(world.take(), [Said::Connect(PSM_SDP)]);
}

#[test]
fn a_handshake_other_than_successful_or_none_ends_it() {
    for result in [result::NOT_READY, result::ERR_UNSUPPORTED_REQUEST, result::ERR_FATAL] {
        let mut world = World::new(Security::Authenticated);
        world.take();
        world.closed(0, PSM_SDP);
        world.take();
        world.opened(CONTROL, PSM_HID_CONTROL);
        world.opened(INTERRUPT, PSM_HID_INTERRUPT);
        world.take();
        world.data(CONTROL, &[result]);
        assert_eq!(world.take(), [Said::Failed(Why::Handshake(result))]);
        assert!(world.client.is_over());
    }
    let mut world = World::new(Security::Authenticated);
    world.take();
    world.closed(0, PSM_SDP);
    world.opened(CONTROL, PSM_HID_CONTROL);
    world.opened(INTERRUPT, PSM_HID_INTERRUPT);
    world.take();
    // Reports before the HANDSHAKE: dropped.
    world.data(INTERRUPT, &[DATA_INPUT, 1, 0, 0, 4, 0, 0, 0, 0, 0]);
    assert!(world.take().is_empty());
    world.tick(STEP_MS - 1);
    assert!(world.take().is_empty());
    world.tick(1);
    assert_eq!(world.take(), [Said::Failed(Why::TimedOut)]);
}

#[test]
fn hid_channels_refused_closed_or_slow_end_it() {
    // The control channel refused.
    let mut world = World::new(Security::Authenticated);
    world.take();
    world.closed(0, PSM_SDP);
    world.take();
    world.closed(0, PSM_HID_CONTROL);
    assert_eq!(world.take(), [Said::Failed(Why::Closed(PSM_HID_CONTROL))]);
    // The interrupt channel refused.
    let mut world = World::new(Security::Authenticated);
    world.take();
    world.closed(0, PSM_SDP);
    world.opened(CONTROL, PSM_HID_CONTROL);
    world.take();
    world.closed(0, PSM_HID_INTERRUPT);
    assert_eq!(world.take(), [Said::Failed(Why::Closed(PSM_HID_INTERRUPT))]);
    // The interrupt channel never opened.
    let mut world = World::new(Security::Authenticated);
    world.take();
    world.closed(0, PSM_SDP);
    world.opened(CONTROL, PSM_HID_CONTROL);
    world.take();
    world.tick(STEP_MS);
    assert_eq!(world.take(), [Said::Failed(Why::TimedOut)]);
    // The control channel never opened.
    let mut world = World::new(Security::Authenticated);
    world.take();
    world.closed(0, PSM_SDP);
    world.take();
    world.tick(STEP_MS);
    assert_eq!(world.take(), [Said::Failed(Why::TimedOut)]);
    // Either closed once ready.
    for (cid, psm) in [(CONTROL, PSM_HID_CONTROL), (INTERRUPT, PSM_HID_INTERRUPT)] {
        let mut world = World::report_protocol(BOOT_DESCRIPTOR);
        // Another channel's closing: nothing.
        world.closed(0x55, psm);
        world.closed(0, PSM_HID_CONTROL);
        assert!(world.take().is_empty());
        world.closed(cid, psm);
        assert_eq!(world.take(), [Said::Failed(Why::Closed(psm))]);
        world.data(INTERRUPT, &[DATA_INPUT, 0, 0, 4, 0, 0, 0, 0, 0]);
        assert!(world.take().is_empty());
    }
    // Ready is never timed out.
    let mut world = World::report_protocol(BOOT_DESCRIPTOR);
    world.tick(STEP_MS * 100);
    assert!(world.take().is_empty());
}

#[test]
fn a_virtual_cable_unplug_ends_it_and_nothing_more_is_said() {
    let mut world = World::report_protocol(BOOT_DESCRIPTOR);
    world.data(CONTROL, &[message::HID_CONTROL << 4 | control::VIRTUAL_CABLE_UNPLUG]);
    assert_eq!(world.take(), [Said::Unplugged]);
    assert!(world.client.is_over());
    world.data(INTERRUPT, &[DATA_INPUT, 0, 0, 4, 0, 0, 0, 0, 0]);
    world.data(CONTROL, &[message::GET_REPORT << 4]);
    world.closed(CONTROL, PSM_HID_CONTROL);
    world.client.security(Security::None, &mut log(&mut world.said));
    assert!(world.take().is_empty());
}

#[test]
fn the_devices_requests_are_answered_unsupported_and_the_rest_dropped() {
    let mut world = World::report_protocol(BOOT_DESCRIPTOR);
    for kind in [message::GET_REPORT, message::SET_REPORT, message::GET_PROTOCOL, message::SET_PROTOCOL, message::GET_IDLE, message::SET_IDLE] {
        world.data(CONTROL, &[kind << 4 | 1, 2, 3]);
        assert_eq!(world.take(), [Said::Send(CONTROL, vec![0x03])], "{kind}");
    }
    assert_eq!(world.client.counts().answered, 6);
    // A HANDSHAKE not asked for, other HID_CONTROLs: counted.
    for header in [0x00, 0x03, 0x10, 0x13, 0x14, 0x11] {
        world.data(CONTROL, &[header]);
    }
    assert_eq!(world.client.counts().unexpected, 6);
    // DATA and DATC on the control channel, reserved types, nothing:
    // dropped. Reports there are not taken.
    for payload in [&[DATA_INPUT, 0, 0, 4][..], &[0xB1, 0], &[0x20], &[0x30], &[0xC0], &[0xF0], &[]] {
        world.data(CONTROL, payload);
    }
    assert!(world.take().is_empty());
    assert_eq!(world.client.counts().dropped, 7);
    // A frame on a channel not the client's.
    world.data(0x77, &[DATA_INPUT, 0, 0, 4]);
    assert_eq!(world.client.counts().dropped, 8);
    assert!(world.take().is_empty());
    // Still ready.
    world.data(INTERRUPT, &[DATA_INPUT, 0, 0, 6, 0, 0, 0, 0, 0]);
    assert_eq!(world.take(), [Said::Report(key(6).to_vec())]);
    // An input report header alone, other DATA headers, other messages
    // on the interrupt channel: nothing.
    world.data(INTERRUPT, &[DATA_INPUT]);
    for header in [0xA0, 0xA2, 0xA3, 0xB1, 0x01, 0x71] {
        world.data(INTERRUPT, &[header, 0, 0, 4, 0, 0, 0, 0, 0]);
    }
    assert!(world.take().is_empty());
    assert_eq!(world.client.counts().dropped, 15);
}

#[test]
fn channels_not_asked_for_are_closed() {
    let mut world = World::new(Security::Authenticated);
    world.take();
    // The interrupt channel, or the control one, before SDP's.
    world.opened(INTERRUPT, PSM_HID_INTERRUPT);
    world.opened(CONTROL, PSM_HID_CONTROL);
    assert_eq!(world.take(), [Said::Disconnect(INTERRUPT), Said::Disconnect(CONTROL)]);
    let t = world.sdp_open_after_take();
    world.data(SDP, &answer(t, &seq(&[record(Some(BOOT_DESCRIPTOR))]), &[]));
    world.take();
    // A second SDP channel, the interrupt channel first.
    world.opened(0x50, PSM_SDP);
    world.opened(INTERRUPT, PSM_HID_INTERRUPT);
    assert_eq!(world.take(), [Said::Disconnect(0x50), Said::Disconnect(INTERRUPT)]);
    assert_eq!(world.client.counts().unexpected, 4);
    // SDP's answer again, once SDP is done: dropped.
    world.data(SDP, &answer(t, &[], &[]));
    assert!(world.take().is_empty());
    // The control channel again while the interrupt one opens.
    world.opened(CONTROL, PSM_HID_CONTROL);
    assert_eq!(world.take(), [Said::Connect(PSM_HID_INTERRUPT)]);
    world.opened(0x51, PSM_HID_CONTROL);
    assert_eq!(world.take(), [Said::Disconnect(0x51)]);
    world.opened(INTERRUPT, PSM_HID_INTERRUPT);
    assert_eq!(world.take(), [Said::Ready(BOOT_DESCRIPTOR.to_vec(), false, None)]);
}

#[test]
fn other_channels_closing_while_sdp_runs_change_nothing() {
    let mut world = World::new(Security::Authenticated);
    world.take();
    // Before SDP's is open: another's.
    world.closed(0x55, PSM_HID_CONTROL);
    world.closed(0x55, PSM_HID_INTERRUPT);
    assert!(world.take().is_empty());
    let t = world.sdp_open_after_take();
    // While it is asked: another SDP channel's, the HID ones'.
    world.closed(0x55, PSM_SDP);
    world.closed(0, PSM_SDP);
    world.closed(0x56, PSM_HID_CONTROL);
    assert!(world.take().is_empty());
    world.data(SDP, &answer(t, &seq(&[record(Some(BOOT_DESCRIPTOR))]), &[]));
    world.channels();
    assert_eq!(world.take(), [Said::Ready(BOOT_DESCRIPTOR.to_vec(), false, None)]);
}

impl World {
    fn sdp_open_after_take(&mut self) -> u16 {
        self.opened(SDP, PSM_SDP);
        let said = self.take();
        let [Said::Send(SDP, request)] = &said[..] else { panic!("{said:?}") };
        transaction_of(request)
    }
}

#[test]
fn sdp_data_while_its_channel_opens_is_dropped() {
    let mut world = World::new(Security::Authenticated);
    world.take();
    world.data(SDP, &answer(1, &seq(&[record(Some(BOOT_DESCRIPTOR))]), &[]));
    assert!(world.take().is_empty());
    assert_eq!(world.client.counts().dropped, 1);
}

#[test]
fn a_link_that_loses_its_security_ends_it() {
    let mut world = World::report_protocol(BOOT_DESCRIPTOR);
    world.client.security(Security::Authenticated, &mut log(&mut world.said));
    assert!(world.take().is_empty());
    world.client.security(Security::Encrypted, &mut log(&mut world.said));
    assert_eq!(world.take(), [Said::Failed(Why::Insecure)]);
    // While SDP runs, too: a loss, not a Just Works bond.
    let mut world = World::new(Security::Authenticated);
    world.take();
    world.client.security(Security::Encrypted, &mut log(&mut world.said));
    assert_eq!(world.take(), [Said::Failed(Why::Insecure)]);
    // More is no loss.
    let mut world = World::new(Security::Encrypted);
    world.take();
    world.client.security(Security::Authenticated, &mut log(&mut world.said));
    assert!(world.take().is_empty());
    world.closed(0, PSM_SDP);
    assert_eq!(world.take(), [Said::Connect(PSM_HID_CONTROL)]);
    // Before it starts: only noted; then short at the HID channels.
    let mut world = World { client: Client::new(Security::Authenticated), said: Vec::new(), now: 0 };
    world.client.security(Security::Encrypted, &mut log(&mut world.said));
    assert!(world.said.is_empty());
    world.client.start(0, &mut log(&mut world.said));
    world.closed(0, PSM_SDP);
    assert_eq!(world.take(), [Said::Connect(PSM_SDP), Said::NeedsSecurity(Security::Authenticated)]);
}

#[test]
fn a_descriptor_as_long_as_the_parser_takes_is_kept_and_a_longer_one_is_not() {
    let long = vec![0x04; DESCRIPTOR_MAX];
    let world = World::report_protocol(&long);
    drop(world);
    let mut world = World::new(Security::Authenticated);
    let t = world.sdp_open();
    let longer = vec![0x04; DESCRIPTOR_MAX + 1];
    world.data(SDP, &answer(t, &seq(&[record(Some(&longer))]), &[]));
    world.boot_protocol(true, Fallback::Sdp(sdp::Error::TooLong));
    // An empty one: none.
    let mut world = World::new(Security::Authenticated);
    let t = world.sdp_open();
    world.data(SDP, &answer(t, &seq(&[record(Some(&[]))]), &[]));
    world.boot_protocol(true, Fallback::NoDescriptor);
}

// A bonded keyboard back, that opens its own channels (bt-classic-again-1).

impl World {
    fn again(security: Security, descriptor: Option<&[u8]>) -> World {
        let mut world = World { client: Client::new(security), said: Vec::new(), now: 1000 };
        world.client.again(descriptor, world.now, &mut log(&mut world.said));
        world
    }
}

#[test]
fn a_keyboard_back_opens_its_own_channels_and_is_ready_with_the_descriptor_kept() {
    let mut world = World::again(Security::Authenticated, Some(BOOT_DESCRIPTOR));
    assert!(world.take().is_empty(), "no SDP, nothing asked");
    world.opened(CONTROL, PSM_HID_CONTROL);
    assert!(world.take().is_empty());
    world.opened(INTERRUPT, PSM_HID_INTERRUPT);
    assert_eq!(world.take(), [Said::Ready(BOOT_DESCRIPTOR.to_vec(), false, None)]);
    world.data(INTERRUPT, &[DATA_INPUT, 0, 0, 4, 0, 0, 0, 0, 0]);
    assert_eq!(world.take(), [Said::Report(key(4).to_vec())]);
    // Nothing more asked, later.
    world.tick(WAIT_MS * 2);
    assert!(world.take().is_empty());
}

#[test]
fn a_keyboard_back_without_a_descriptor_kept_is_set_to_the_boot_protocol() {
    for descriptor in [None, Some(&[][..]), Some(&[0u8; DESCRIPTOR_MAX + 1][..])] {
        let mut world = World::again(Security::Authenticated, descriptor);
        world.opened(CONTROL, PSM_HID_CONTROL);
        world.opened(INTERRUPT, PSM_HID_INTERRUPT);
        assert_eq!(world.take(), [Said::Send(CONTROL, vec![SET_PROTOCOL_BOOT])]);
        world.data(CONTROL, &[0x00]);
        assert_eq!(world.take(), [Said::Ready(Vec::new(), true, Some(Fallback::NotKept))]);
    }
}

#[test]
fn a_keyboard_back_that_opens_nothing_gets_its_channels_asked_for() {
    let mut world = World::again(Security::Authenticated, Some(BOOT_DESCRIPTOR));
    world.tick(WAIT_MS - 1);
    assert!(world.take().is_empty());
    world.tick(1);
    assert_eq!(world.take(), [Said::Connect(PSM_HID_CONTROL)]);
    world.opened(CONTROL, PSM_HID_CONTROL);
    assert_eq!(world.take(), [Said::Connect(PSM_HID_INTERRUPT)]);
    world.opened(INTERRUPT, PSM_HID_INTERRUPT);
    assert_eq!(world.take(), [Said::Ready(BOOT_DESCRIPTOR.to_vec(), false, None)]);
    // Only its control channel opened: the interrupt one asked for.
    let mut world = World::again(Security::Authenticated, Some(BOOT_DESCRIPTOR));
    world.opened(CONTROL, PSM_HID_CONTROL);
    world.tick(WAIT_MS);
    assert_eq!(world.take(), [Said::Connect(PSM_HID_INTERRUPT)]);
    world.opened(INTERRUPT, PSM_HID_INTERRUPT);
    assert_eq!(world.take(), [Said::Ready(BOOT_DESCRIPTOR.to_vec(), false, None)]);
}

#[test]
fn a_keyboard_back_opens_control_first_and_nothing_else_is_taken() {
    let mut world = World::again(Security::Authenticated, Some(BOOT_DESCRIPTOR));
    // Interrupt before control, SDP, another PSM: closed.
    world.opened(INTERRUPT, PSM_HID_INTERRUPT);
    world.opened(SDP, PSM_SDP);
    world.opened(0x55, 0x0019);
    assert_eq!(world.take(), [Said::Disconnect(INTERRUPT), Said::Disconnect(SDP), Said::Disconnect(0x55)]);
    world.opened(CONTROL, PSM_HID_CONTROL);
    // A second control channel: closed.
    world.opened(0x56, PSM_HID_CONTROL);
    assert_eq!(world.take(), [Said::Disconnect(0x56)]);
    assert_eq!(world.client.counts().unexpected, 4);
    world.opened(INTERRUPT, PSM_HID_INTERRUPT);
    assert_eq!(world.take(), [Said::Ready(BOOT_DESCRIPTOR.to_vec(), false, None)]);
    // Its control channel closed while waiting: over.
    let mut world = World::again(Security::Authenticated, Some(BOOT_DESCRIPTOR));
    world.opened(CONTROL, PSM_HID_CONTROL);
    world.closed(0x57, PSM_HID_CONTROL);
    assert!(world.take().is_empty(), "not its");
    world.closed(CONTROL, PSM_HID_CONTROL);
    assert_eq!(world.take(), [Said::Failed(Why::Closed(PSM_HID_CONTROL))]);
}

#[test]
fn a_keyboard_back_on_a_link_short_of_authenticated_is_refused_at_once() {
    for security in [Security::None, Security::Encrypted] {
        let mut world = World::again(security, Some(BOOT_DESCRIPTOR));
        assert_eq!(world.take(), [Said::NeedsSecurity(Security::Authenticated)]);
        world.opened(CONTROL, PSM_HID_CONTROL);
        world.tick(WAIT_MS);
        assert!(world.take().is_empty());
        assert!(world.client.is_over());
    }
    // Started once.
    let mut world = World::again(Security::Authenticated, Some(BOOT_DESCRIPTOR));
    world.client.again(None, world.now, &mut log(&mut world.said));
    world.client.start(world.now, &mut log(&mut world.said));
    assert!(world.take().is_empty());
    world.opened(CONTROL, PSM_HID_CONTROL);
    world.opened(INTERRUPT, PSM_HID_INTERRUPT);
    assert_eq!(world.take(), [Said::Ready(BOOT_DESCRIPTOR.to_vec(), false, None)]);
}
