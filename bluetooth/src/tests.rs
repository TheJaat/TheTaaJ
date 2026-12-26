//! HCI against a simulated controller: commands answered as the Core
//! specification says (Command Complete with the opcode and a status,
//! Command Status for Inquiry), events cut into the interrupt endpoint's
//! 16-byte packets and put together again, devices found by LE scanning
//! and classic inquiry.

use super::*;
use crate::link;
use std::collections::VecDeque;
use std::vec::Vec;

struct Sim {
    /// Every command sent: opcode, parameters.
    sent: Vec<(u16, Vec<u8>)>,
    /// Whole events waiting, in order.
    events: VecDeque<Vec<u8>>,
    le: bool,
    /// A command that fails, with this status.
    failing: Option<(u16, u8)>,
    /// A command never answered.
    silent: Option<u16>,
    time: u64,
}

fn complete(opcode: u16, status: u8, answer: &[u8]) -> Vec<u8> {
    let mut parameters = vec![1]; // the controller takes one more command
    parameters.extend_from_slice(&opcode.to_le_bytes());
    parameters.push(status);
    parameters.extend_from_slice(answer);
    event(ev::COMMAND_COMPLETE, &parameters)
}

fn event(code: u8, parameters: &[u8]) -> Vec<u8> {
    let mut bytes = vec![code, parameters.len() as u8];
    bytes.extend_from_slice(parameters);
    bytes
}

const ADDRESS: [u8; 6] = [0x13, 0x71, 0xDA, 0x7D, 0x1A, 0x00];

impl Sim {
    fn new() -> Sim {
        Sim { sent: Vec::new(), events: VecDeque::new(), le: true, failing: None, silent: None, time: 0 }
    }

    fn opcodes(&self) -> Vec<u16> {
        self.sent.iter().map(|(opcode, _)| *opcode).collect()
    }
}

impl Transport for Sim {
    fn command(&mut self, bytes: &[u8]) -> bool {
        let opcode = u16::from_le_bytes([bytes[0], bytes[1]]);
        assert_eq!(bytes[2] as usize, bytes.len() - 3, "the length byte");
        self.sent.push((opcode, bytes[3..].to_vec()));
        if self.silent == Some(opcode) {
            return true;
        }
        if let Some((failing, status)) = self.failing.filter(|(failing, _)| *failing == opcode) {
            self.events.push_back(complete(failing, status, &[]));
            return true;
        }
        let answer: Vec<u8> = match opcode {
            // Version 5.3 (12), revision 0x1234, LMP 12, Intel (2), subversion.
            op::READ_LOCAL_VERSION => vec![12, 0x34, 0x12, 12, 2, 0, 0x78, 0x56],
            op::READ_LOCAL_FEATURES => vec![0xFF, 0xFF, 0x8F, 0xFE, if self.le { 0xDB } else { 0x9B }, 0xFF, 0x5B, 0x87],
            op::READ_BD_ADDR => ADDRESS.to_vec(),
            // ACL 1021 bytes, SCO 96, 8 ACL packets, 0 SCO.
            op::READ_BUFFER_SIZE => vec![0xFD, 0x03, 96, 8, 0, 0, 0],
            // LE: 251 bytes, 4 packets, buffers of its own.
            op::LE_READ_BUFFER_SIZE => vec![251, 0, 4],
            op::INQUIRY => {
                // Answered with Command Status: the results come later.
                self.events.push_back(event(ev::COMMAND_STATUS, &[0, 1, 0x01, 0x04]));
                return true;
            }
            _ => vec![],
        };
        // Something else first, now and then: a device found while the
        // command was going.
        if opcode == op::LE_SET_SCAN_ENABLE && bytes[3] == 1 {
            self.events.push_back(complete(opcode, 0, &answer));
            return true;
        }
        self.events.push_back(event(ev::NUMBER_OF_COMPLETED_PACKETS, &[0]));
        self.events.push_back(complete(opcode, 0, &answer));
        true
    }

    fn event(&mut self, into: &mut [u8; EVENT_MAX]) -> Option<usize> {
        // Through the interrupt endpoint: 16-byte packets, put together.
        let whole = self.events.pop_front()?;
        let mut assembler = Assembler::new();
        let mut length = None;
        for packet in whole.chunks(16) {
            assert!(length.is_none(), "the event was whole before its last packet");
            length = assembler.push(packet);
        }
        let length = length.expect("the event was not put together");
        let event = assembler.event().unwrap();
        into[0] = event.code;
        into[1] = event.parameters.len() as u8;
        into[2..length].copy_from_slice(event.parameters);
        Some(length)
    }

    fn pause(&mut self) {
        self.time += 1;
    }

    fn ticks(&mut self) -> u64 {
        self.time
    }
}

#[test]
fn a_controller_starts_and_says_what_it_is() {
    let mut controller = Controller::start(Sim::new()).unwrap();
    let info = controller.info;
    assert_eq!(info.address.to_string(), "00:1A:7D:DA:71:13");
    assert_eq!((info.hci_version, info.hci_revision, info.manufacturer), (12, 0x1234, 2));
    assert_eq!((info.acl_length, info.acl_packets), (1021, 8));
    assert!(info.le);
    assert_eq!(
        controller.transport().opcodes(),
        [op::RESET, op::READ_LOCAL_VERSION, op::READ_LOCAL_FEATURES, op::READ_BD_ADDR, op::READ_BUFFER_SIZE, op::SET_EVENT_MASK, op::WRITE_LE_HOST_SUPPORTED, op::LE_SET_EVENT_MASK, op::LE_READ_BUFFER_SIZE]
    );
    // The event mask: LE meta (bit 61), inquiry results, connections.
    let mask = u64::from_le_bytes(controller.transport().sent[5].1.clone().try_into().unwrap());
    assert_ne!(mask & 1 << 61, 0);
    assert_ne!(mask & 1 << (ev::INQUIRY_RESULT - 1), 0);
    assert_ne!(mask & 1 << (ev::EXTENDED_INQUIRY_RESULT - 1), 0);
}

#[test]
fn a_controller_without_le_is_not_asked_for_it() {
    let mut sim = Sim::new();
    sim.le = false;
    let mut controller = Controller::start(sim).unwrap();
    assert!(!controller.info.le);
    assert!(!controller.transport().opcodes().contains(&op::LE_SET_EVENT_MASK));
    controller.scan(0).unwrap();
    assert!(!controller.transport().opcodes().contains(&op::LE_SET_SCAN_ENABLE));
}

#[test]
fn failures_are_said_and_a_silent_controller_times_out() {
    let mut sim = Sim::new();
    sim.failing = Some((op::READ_BD_ADDR, 0x0C));
    assert_eq!(Controller::start(sim).err(), Some(Failure::Status(op::READ_BD_ADDR, 0x0C)));
    let mut sim = Sim::new();
    sim.silent = Some(op::RESET);
    let failure = Controller::start(sim).err().unwrap();
    assert_eq!(failure, Failure::TimedOut(op::RESET));
    assert_eq!(failure.to_string(), "command 0x0c03: no answer");
    let mut sim = Sim::new();
    sim.events.push_back(event(ev::HARDWARE_ERROR, &[7]));
    assert_eq!(Controller::start(sim).err(), Some(Failure::Hardware(7)));
}

/// An LE advertising report: one device, its advertising data (an
/// advertisement, ADV_IND, from a public address).
fn advertising(address: [u8; 6], data: &[u8], rssi: i8) -> Vec<u8> {
    advertising_of(0, 0, address, data, rssi)
}

/// The same, of event type `kind` (4: a scan response) and address
/// type `address_type` (1: random).
fn advertising_of(kind: u8, address_type: u8, address: [u8; 6], data: &[u8], rssi: i8) -> Vec<u8> {
    let mut parameters = vec![ev::LE_ADVERTISING_REPORT, 1, kind, address_type];
    parameters.extend_from_slice(&address);
    parameters.push(data.len() as u8);
    parameters.extend_from_slice(data);
    parameters.push(rssi as u8);
    event(ev::LE_META, &parameters)
}

#[test]
fn le_scanning_finds_a_keyboard_and_its_name_from_the_scan_response() {
    let mut controller = Controller::start(Sim::new()).unwrap();
    controller.scan(0).unwrap();
    let keyboard = [1, 2, 3, 4, 5, 6];
    let mouse = [9, 9, 9, 9, 9, 9];
    {
        let sim = controller.transport();
        // Flags, appearance "keyboard"; then the scan response: the name.
        sim.events.push_back(advertising(keyboard, &[2, ad::FLAGS, 6, 3, ad::APPEARANCE, 0xC1, 0x03], -40));
        sim.events.push_back(advertising(mouse, &[2, ad::FLAGS, 5, 3, ad::APPEARANCE, 0xC2, 0x03, 6, ad::NAME_SHORT, b'M', b'o', b'u', b's', b'e'], -70));
        sim.events.push_back(advertising_of(4, 0, keyboard, &[14, ad::NAME_COMPLETE, b'T', b'a', b'a', b'J', b' ', b'K', b'e', b'y', b'b', b'o', b'a', b'r', b'd'], -41));
        // Not discoverable (no flags; a scan response for a device not
        // listed): not listed.
        sim.events.push_back(advertising([8; 6], &[3, ad::APPEARANCE, 0xC1, 0x03], -30));
        sim.events.push_back(advertising_of(4, 0, [8; 6], &[2, ad::NAME_COMPLETE, b'x'], -30));
        // Padding after the data: a length of 0 ends it.
        sim.events.push_back(advertising([7; 6], &[2, ad::FLAGS, 6, 0, 0, 0], -90));
    }
    let mut found = [None; 8];
    let mut order = Vec::new();
    while let Some(n) = controller.next_found(&mut found) {
        order.push(n);
    }
    assert_eq!(order, [0, 1, 0, 2]);
    let keyboard = found[0].unwrap();
    assert_eq!(keyboard.address.to_string(), "06:05:04:03:02:01");
    assert_eq!(keyboard.name(), b"TaaJ Keyboard");
    assert_eq!(keyboard.appearance, Some(ad::KEYBOARD));
    assert_eq!(keyboard.rssi, Some(-41));
    assert!(keyboard.is_input() && keyboard.le);
    let mouse = found[1].unwrap();
    assert_eq!(mouse.name(), b"Mouse");
    assert!(mouse.is_input());
    let other = found[2].unwrap();
    assert!(!other.is_input() && other.name().is_empty());
    let scan = controller.transport().sent.iter().find(|(opcode, _)| *opcode == op::LE_SET_SCAN_ENABLE).unwrap().1.clone();
    assert_eq!(scan, [1, 1]);
    controller.stop_scan().unwrap();
    assert_eq!(controller.transport().sent.last().unwrap(), &(op::LE_SET_SCAN_ENABLE, vec![0, 0]));
}

#[test]
fn classic_inquiry_finds_devices_by_their_class() {
    let mut sim = Sim::new();
    sim.le = false;
    let mut controller = Controller::start(sim).unwrap();
    controller.scan(8).unwrap();
    let (_, inquiry) = controller.transport().sent.last().unwrap().clone();
    assert_eq!(inquiry, [0x33, 0x8B, 0x9E, 8, 0], "the general inquiry access code, 8 x 1.28 s");
    {
        let sim = controller.transport();
        // Inquiry Result, two devices: addresses, page scan modes (3 bytes
        // each), classes, clock offsets - one array after another.
        let mut parameters = vec![2];
        parameters.extend_from_slice(&[0xA1; 6]);
        parameters.extend_from_slice(&[0xB2; 6]);
        parameters.extend_from_slice(&[1, 0, 0, 1, 0, 0]);
        parameters.extend_from_slice(&[0x40, 0x05, 0x00]); // peripheral, keyboard
        parameters.extend_from_slice(&[0x0C, 0x02, 0x5A]); // a phone
        parameters.extend_from_slice(&[0, 0, 0, 0]);
        sim.events.push_back(event(ev::INQUIRY_RESULT, &parameters));
        // Extended Inquiry Result: one device, its RSSI and its name.
        let mut parameters = vec![1];
        parameters.extend_from_slice(&[0xC3; 6]);
        parameters.extend_from_slice(&[1, 0]);
        parameters.extend_from_slice(&[0x80, 0x05, 0x00]); // peripheral, mouse
        parameters.extend_from_slice(&[0, 0]);
        parameters.push(-55i8 as u8);
        let name = b"Old Mouse";
        parameters.push(name.len() as u8 + 1);
        parameters.push(ad::NAME_COMPLETE);
        parameters.extend_from_slice(name);
        parameters.resize(255, 0);
        sim.events.push_back(event(ev::EXTENDED_INQUIRY_RESULT, &parameters));
        sim.events.push_back(event(ev::INQUIRY_COMPLETE, &[0]));
    }
    let mut found = [None; 4];
    while controller.next_found(&mut found).is_some() {}
    let found: Vec<Found> = found.into_iter().flatten().collect();
    assert_eq!(found.len(), 3);
    assert!(found[0].is_input() && !found[0].le);
    assert_eq!(found[0].class, Some(0x0540));
    assert!(!found[1].is_input(), "a phone");
    assert_eq!(found[2].name(), b"Old Mouse");
    assert_eq!(found[2].rssi, Some(-55));
    assert!(found[2].is_input());
}

#[test]
fn an_event_is_put_together_from_its_packets() {
    let whole = complete(op::READ_BD_ADDR, 0, &[0x55; 40]);
    assert_eq!(whole.len(), 2 + 4 + 40);
    let mut assembler = Assembler::new();
    // Packets of 1 byte: even the header comes in two.
    let mut done = None;
    for (n, byte) in whole.iter().enumerate() {
        done = assembler.push(core::slice::from_ref(byte));
        assert_eq!(done.is_some(), n + 1 == whole.len());
    }
    assert_eq!(done, Some(whole.len()));
    let event = assembler.event().unwrap();
    assert_eq!(event.command_complete(), Some((op::READ_BD_ADDR, 0, &[0x55u8; 40][..])));
    // The next packet starts a new event.
    assert_eq!(assembler.push(&event_bytes()), Some(4));
    assert_eq!(assembler.event().unwrap().code, ev::INQUIRY_COMPLETE);
    // A packet past the event's end: the rest is dropped.
    let mut long = event_bytes().to_vec();
    long.extend_from_slice(&[0xEE; 5]);
    assert_eq!(assembler.push(&long), Some(4));
    assert_eq!(assembler.event().unwrap().parameters, [0, 0]);
}

fn event_bytes() -> [u8; 4] {
    [ev::INQUIRY_COMPLETE, 2, 0, 0]
}

#[test]
fn packets_are_made_and_read_as_the_core_specification_lays_them_out() {
    let command = Command::new(op::LE_SET_SCAN_ENABLE, &[1, 0]);
    assert_eq!(command.bytes(), [0x0C, 0x20, 2, 1, 0]);
    assert_eq!(command.opcode(), 0x200C);
    assert_eq!(op::RESET, 0x0C03);
    assert_eq!(op::INQUIRY, 0x0401);
    assert_eq!(Event::parse(&[0x0E, 3, 1, 2]), None, "a length that disagrees");
    assert_eq!(Event::parse(&[0x0E]), None);
    let status = Event::parse(&[0x0F, 4, 0x0C, 1, 0x01, 0x04]).unwrap();
    assert_eq!(status.command_status(), Some((op::INQUIRY, 0x0C)));
    // ACL: handle 0x02A, first packet (boundary 2), 5 bytes.
    let header = acl_header(0x02A, 2, 5);
    assert_eq!(header, [0x2A, 0x20, 5, 0]);
    let mut packet = header.to_vec();
    packet.extend_from_slice(b"hello");
    assert_eq!(acl_parse(&packet), Some((0x02A, 2, &b"hello"[..])));
    assert_eq!(acl_parse(&packet[..6]), None, "shorter than its length");
    assert!(is_usb_controller(0xE0, 1, 1));
    assert!(!is_usb_controller(0xE0, 1, 2));
}

#[test]
fn advertising_data_with_a_bad_length_ends_there() {
    let data = [3, ad::APPEARANCE, 0xC1, 0x03, 9, ad::NAME_COMPLETE, b'x'];
    assert_eq!(ad::appearance(&data), Some(ad::KEYBOARD));
    assert_eq!(ad::name(&data), None, "a name whose length goes past the end");
    assert_eq!(ad::fields(&[]).count(), 0);
}

/// The host's view of a radio (bt-3): the link to the transport,
/// simulated whole - each command the host sends goes through the link's
/// encoding to the simulated controller; each event it answers is cut
/// into the interrupt endpoint's 16-byte packets, put together again by
/// the transport's side (`usb::Radio`), and comes back through the
/// link's encoding. Messages about other radios can be put in the way.
struct SimLink {
    radio: Sim,
    number: u8,
    transport: crate::usb::Radio,
    incoming: VecDeque<link::Message>,
    /// Inquiry results to give once Inquiry is sent: whole events.
    inquiry: Vec<Vec<u8>>,
    /// Messages for others, put before each event.
    interleaved: VecDeque<link::Message>,
}

fn through_the_wire(message: &link::Message) -> link::Message {
    let mut out = [0u8; link::MESSAGE_MAX];
    let n = message.encode(&mut out);
    link::Message::decode(&out[..n]).expect("the message comes through")
}

impl SimLink {
    fn new(radio: Sim) -> SimLink {
        SimLink { radio, number: 7, transport: crate::usb::Radio::new(), incoming: VecDeque::new(), inquiry: Vec::new(), interleaved: VecDeque::new() }
    }
}

impl link::Channel for SimLink {
    fn send(&mut self, message: &link::Message) -> bool {
        let message = through_the_wire(message);
        let Some((radio, link::Kind::Command, bytes)) = message.bytes() else { panic!("only commands are sent here: {message:?}") };
        assert_eq!(radio, self.number);
        let opcode = u16::from_le_bytes([bytes[0], bytes[1]]);
        let ok = self.radio.command(bytes);
        if opcode == op::INQUIRY {
            self.radio.events.extend(self.inquiry.drain(..));
        }
        while let Some(event) = self.radio.events.pop_front() {
            if let Some(other) = self.interleaved.pop_front() {
                self.incoming.push_back(other);
            }
            for packet in event.chunks(16) {
                if let Some(whole) = self.transport.event_packet(packet) {
                    let message = link::Message::packet(self.number, link::Kind::Event, whole).expect("a well-formed event");
                    self.incoming.push_back(through_the_wire(&message));
                }
            }
        }
        ok
    }
    fn receive(&mut self) -> Option<link::Message> {
        self.incoming.pop_front()
    }
    fn pause(&mut self) {
        self.radio.time += 1;
    }
    fn ticks(&mut self) -> u64 {
        self.radio.time
    }
}

#[test]
fn the_host_starts_a_radio_over_the_link_and_finds_devices() {
    let mut sim = Sim::new();
    sim.le = false;
    let mut parameters = vec![1];
    parameters.extend_from_slice(&[0xC3; 6]);
    parameters.extend_from_slice(&[1, 0, 0x80, 0x05, 0x00, 0, 0, -60i8 as u8]);
    let mut eir = vec![0u8; 240];
    eir[..10].copy_from_slice(&[9, ad::NAME_COMPLETE, b'K', b'e', b'y', b'b', b'o', b'a', b'r', b'd']);
    parameters.extend_from_slice(&eir);
    let mut channel = SimLink::new(sim);
    channel.inquiry = vec![event(ev::EXTENDED_INQUIRY_RESULT, &parameters), event(ev::INQUIRY_COMPLETE, &[0])];
    let mut controller = Controller::start(link::Host::new(channel, 7)).unwrap();
    assert_eq!(controller.info.address.to_string(), "00:1A:7D:DA:71:13");
    let mut found = [None; 4];
    assert_eq!(discover(&mut controller, 4, &mut found), Ok(1));
    let keyboard = found[0].unwrap();
    assert_eq!(keyboard.name(), b"Keyboard");
    assert!(keyboard.is_input());
    assert!(controller.inquiry_complete);
    // Inquiry's own long event (EIR, 257 bytes) came as 17 packets.
    assert_eq!(controller.transport().channel.radio.opcodes().last(), Some(&op::INQUIRY));
}

#[test]
fn discovery_ends_at_its_time_without_inquiry_complete() {
    let mut controller = Controller::start(link::Host::new(SimLink::new(Sim::new()), 7)).unwrap();
    let before = controller.transport().ticks();
    let mut found = [None; 4];
    assert_eq!(discover(&mut controller, 2, &mut found), Ok(0));
    let waited = controller.transport().ticks() - before;
    assert!((256..=400).contains(&waited), "waited {waited} ticks");
    // LE scanning was switched off at the end.
    assert_eq!(controller.transport().channel.radio.sent.last().unwrap(), &(op::LE_SET_SCAN_ENABLE, vec![0, 0]));
}

#[test]
fn what_comes_for_others_while_a_radio_starts_is_kept_for_later() {
    // bt-3: another radio plugged in, another radio's event, and this
    // radio's own ACL packet arrive between the start's events: the start
    // goes on; the first two are kept in order, the ACL packet in its own
    // ring for L2CAP (bt-4; bt-3 dropped it).
    let mut channel = SimLink::new(Sim::new());
    let other_event = link::Message::packet(9, link::Kind::Event, &[0x0E, 4, 1, 0x03, 0x0C, 0]).unwrap();
    let own_acl = link::Message::packet(7, link::Kind::Acl, &[0x40, 0x20, 1, 0, 0xAA]).unwrap();
    channel.interleaved.extend([link::Message::Radio { radio: 9, vendor: 1, product: 2, port: 3, route: 0 }, other_event, own_acl]);
    let mut controller = Controller::start(link::Host::new(channel, 7)).unwrap();
    assert!(controller.info.le);
    let host = controller.transport();
    assert_eq!(host.next_kept(), Some(link::Message::Radio { radio: 9, vendor: 1, product: 2, port: 3, route: 0 }));
    assert_eq!(host.next_kept(), Some(other_event));
    assert_eq!(host.next_kept(), None);
    assert!(!host.gone);
    let mut acl = [0u8; link::ACL_KEPT_MAX];
    assert_eq!(host.next_acl(&mut acl).map(|n| acl[..n].to_vec()), Some(vec![0x40, 0x20, 1, 0, 0xAA]));
    assert_eq!(host.next_acl(&mut acl), None);
}

#[test]
fn a_flood_of_acl_cannot_push_out_a_radio_gone() {
    // bt-4: a peer sending ACL as fast as the radio takes it fills the
    // ACL ring, not the one `Gone` is kept in.
    let mut channel = SimLink::new(Sim::new());
    for n in 0..100u8 {
        channel.incoming.push_back(link::Message::packet(7, link::Kind::Acl, &[0x40, 0x20, 1, 0, n]).unwrap());
    }
    channel.incoming.push_back(link::Message::Gone { radio: 7 });
    let mut host = link::Host::new(channel, 7);
    let mut event = [0u8; EVENT_MAX];
    while Transport::event(&mut host, &mut event).is_some() {}
    assert!(host.gone);
    assert_eq!(host.next_kept(), Some(link::Message::Gone { radio: 7 }));
    assert_eq!(host.acl_dropped, 100 - link::ACL_KEPT as u32);
    let mut acl = [0u8; link::ACL_KEPT_MAX];
    assert_eq!(host.next_acl(&mut acl), Some(5));
    assert_eq!(acl[4], 0, "the oldest kept, the newest dropped");
}

#[test]
fn the_host_stops_talking_to_a_radio_that_is_gone() {
    let mut channel = SimLink::new(Sim::new());
    channel.interleaved.push_back(link::Message::Gone { radio: 7 });
    let mut host = link::Host::new(channel, 7);
    assert!(Transport::command(&mut host, Command::new(op::RESET, &[]).bytes()));
    let mut event = [0u8; EVENT_MAX];
    while Transport::event(&mut host, &mut event).is_some() {}
    assert!(host.gone);
    assert!(!Transport::command(&mut host, Command::new(op::RESET, &[]).bytes()), "nothing more is sent");
    assert_eq!(host.next_kept(), Some(link::Message::Gone { radio: 7 }));
}

mod link_tests {
    use crate::link::{self, Kind, Message};

    fn wire(message: &Message) -> std::vec::Vec<u8> {
        let mut out = [0u8; link::MESSAGE_MAX];
        let n = message.encode(&mut out);
        out[..n].to_vec()
    }

    #[test]
    fn every_message_comes_back_as_it_went() {
        let acl: std::vec::Vec<u8> = [0x40, 0x20, 0x00, 0x04].into_iter().chain((0..1024u32).map(|n| n as u8)).collect();
        let mut command = std::vec![0x01, 0x0C, 255];
        command.resize(3 + 255, 0x5A);
        let mut event = std::vec![0x2F, 255];
        event.resize(2 + 255, 0x11);
        for message in [
            Message::Hello { nonce: 0x0102_0304 },
            Message::Radio { radio: 7, vendor: 0x8087, product: 0x0a2b, port: 3, route: 0x21 },
            Message::Gone { radio: 7 },
            Message::Undelivered { radio: 7, kind: Kind::Acl },
            Message::packet(7, Kind::Acl, &acl).unwrap(),
            Message::packet(7, Kind::Command, &command).unwrap(),
            Message::packet(7, Kind::Event, &event).unwrap(),
            Message::packet(7, Kind::Acl, &[1, 0, 0, 0]).unwrap(),
        ] {
            assert_eq!(Message::decode(&wire(&message)), Some(message));
        }
    }

    #[test]
    fn a_packet_that_is_not_exactly_what_it_says_is_no_message() {
        // A command whose length byte is not its parameters'; one past
        // HCI's 255 bytes of parameters; an event too short for its
        // header; an ACL packet whose header says more or less than it
        // has, or more data than ACL_DATA_MAX.
        assert_eq!(Message::packet(7, Kind::Command, &[0x03, 0x0C, 1]), None);
        assert_eq!(Message::packet(7, Kind::Command, &[0x03, 0x0C]), None);
        let mut long = std::vec![0x01, 0x0C, 255];
        long.resize(3 + 256, 0);
        assert_eq!(Message::packet(7, Kind::Command, &long), None);
        assert_eq!(Message::packet(7, Kind::Event, &[0x0E]), None);
        assert_eq!(Message::packet(7, Kind::Event, &[0x0E, 2, 0]), None);
        assert_eq!(Message::packet(7, Kind::Acl, &[0x40, 0x20, 2, 0, 1]), None);
        assert_eq!(Message::packet(7, Kind::Acl, &[0x40, 0x20, 0, 0, 1]), None);
        let mut big = std::vec![0x40, 0x20, 0x01, 0x04];
        big.resize(4 + 1025, 0);
        assert_eq!(Message::packet(7, Kind::Acl, &big), None);
        // On the wire: a length that is not the message's, a kind that is
        // none of the three, bytes after a whole message, a lying packet.
        let good = wire(&Message::packet(7, Kind::Acl, &[0x40, 0x20, 1, 0, 0xAA]).unwrap());
        assert!(Message::decode(&good).is_some());
        assert_eq!(Message::decode(&good[..good.len() - 1]), None);
        let mut more = good.clone();
        more.push(0);
        assert_eq!(Message::decode(&more), None);
        let mut kind = good.clone();
        kind[2] = 3;
        assert_eq!(Message::decode(&kind), None);
        let mut lying = good.clone();
        lying[7] = 2;
        assert_eq!(Message::decode(&lying), None);
        assert_eq!(Message::decode(&[5, 7, 9]), None);
        assert_eq!(Message::decode(&[2, 7]), None);
        assert_eq!(Message::decode(&[3, 7, 0]), None);
        assert_eq!(Message::decode(&[]), None);
        assert_eq!(Message::decode(&[0]), None);
    }
}

mod acl_stream_tests {
    use crate::usb::{AclStream, Dropped, ACL_PIECE};
    use std::vec::Vec;

    fn acl(handle: u16, data: &[u8]) -> Vec<u8> {
        let mut p = crate::acl_header(handle, 2, data.len() as u16).to_vec();
        p.extend_from_slice(data);
        p
    }

    fn push(stream: &mut AclStream, data: &[u8], lost: bool) -> (Vec<Vec<u8>>, Option<Dropped>) {
        let mut got = Vec::new();
        let dropped = stream.push(data, lost, |p| got.push(p.to_vec()));
        (got, dropped)
    }

    #[test]
    fn packets_are_cut_from_one_transfer_and_joined_across_transfers() {
        let mut stream = AclStream::new();
        // Two in one short transfer.
        let (a, b) = (acl(0x40, &[1, 2, 3]), acl(0x41, &[4]));
        let both: Vec<u8> = a.iter().chain(&b).copied().collect();
        assert_eq!(push(&mut stream, &both, false), (std::vec![a, b], None));
        // One of 1024 bytes of data (1028 in all): a full transfer, then
        // 4 bytes in the next, which ends short.
        let big = acl(0x40, &[7; 1024]);
        assert_eq!(push(&mut stream, &big[..ACL_PIECE], false), (Vec::new(), None));
        assert_eq!(push(&mut stream, &big[ACL_PIECE..], false), (std::vec![big.clone()], None));
        // A packet that ends exactly on a full transfer's edge, then a
        // zero-length packet ends the transfer: nothing is held.
        let edge = acl(0x40, &[9; ACL_PIECE - 4]);
        assert_eq!(push(&mut stream, &edge, false), (std::vec![edge.clone()], None));
        assert_eq!(push(&mut stream, &[], false), (Vec::new(), None));
        assert_eq!((stream.lost, stream.too_long, stream.unfinished), (0, 0, 0));
    }

    #[test]
    fn a_header_that_lies_costs_only_its_transfer() {
        let mut stream = AclStream::new();
        // Claims 2000 bytes: dropped, and the rest of the transfer with
        // it (here a good packet after it is lost too - the stream cannot
        // be trusted past a lie)...
        let mut bad = std::vec![0x40, 0x20, 0xD0, 0x07, 1, 2];
        bad.extend_from_slice(&acl(0x41, &[5]));
        assert_eq!(push(&mut stream, &bad, false), (Vec::new(), Some(Dropped::TooLong)));
        // ... but the next transfer is read again.
        let good = acl(0x41, &[6, 6]);
        assert_eq!(push(&mut stream, &good, false), (std::vec![good.clone()], None));
        // A full transfer that lies, then the rest of it in the next full
        // one: skipped until a transfer ends short.
        let mut lying = std::vec![0x40, 0x20, 0xFF, 0xFF];
        lying.resize(ACL_PIECE, 0);
        assert_eq!(push(&mut stream, &lying, false).1, Some(Dropped::TooLong));
        assert_eq!(push(&mut stream, &[0; ACL_PIECE], false), (Vec::new(), None));
        assert_eq!(push(&mut stream, &good[..3], false), (Vec::new(), None), "the end of the lying transfer");
        assert_eq!(push(&mut stream, &good, false), (std::vec![good.clone()], None));
        assert_eq!(stream.too_long, 2);
    }

    #[test]
    fn a_packet_unfinished_when_its_transfer_ends_or_fails_is_dropped() {
        let mut stream = AclStream::new();
        // Says 10 bytes, has 3, and the transfer ended.
        assert_eq!(push(&mut stream, &[0x40, 0x20, 10, 0, 1, 2, 3], false), (Vec::new(), Some(Dropped::Unfinished)));
        // Half a header, then the transfer ended.
        assert_eq!(push(&mut stream, &[0x40, 0x20], false), (Vec::new(), Some(Dropped::Unfinished)));
        // A full transfer in the middle of a long packet, then a failed one.
        let big = acl(0x40, &[3; 1024]);
        assert_eq!(push(&mut stream, &big[..ACL_PIECE], false), (Vec::new(), None));
        assert_eq!(push(&mut stream, &[], true), (Vec::new(), Some(Dropped::Lost)));
        // A failure with nothing held drops nothing.
        assert_eq!(push(&mut stream, &[], true), (Vec::new(), None));
        let good = acl(0x40, &[1]);
        assert_eq!(push(&mut stream, &good, false), (std::vec![good.clone()], None));
        assert_eq!((stream.lost, stream.too_long, stream.unfinished), (1, 0, 2));
    }

    #[test]
    fn whatever_comes_only_whole_well_formed_packets_go_on() {
        // A deterministic stream of random pieces: every packet given on
        // is one HCI packet whose header is its length, no longer than
        // ACL_MAX - whatever the radio sends.
        let mut stream = AclStream::new();
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..20_000 {
            let length = match next() % 4 {
                0 => ACL_PIECE,
                1 => 0,
                _ => (next() % ACL_PIECE as u64) as usize,
            };
            let mut data: Vec<u8> = (0..length).map(|_| next() as u8).collect();
            // Now and then plausible headers, so packets do get through.
            if length >= 4 && next() % 2 == 0 {
                let n = (next() % (length as u64 - 3)) as u16;
                data[2..4].copy_from_slice(&n.to_le_bytes());
            }
            stream.push(&data, next() % 50 == 0, |p| assert!(crate::link::well_formed(crate::link::Kind::Acl, p), "{p:?}"));
        }
    }
}

mod l2cap_tests {
    use crate::l2cap::{self, code, Reassembler, Signal};
    use std::vec::Vec;

    #[test]
    fn a_frame_goes_in_acl_packets_and_comes_back_whole() {
        let payload: Vec<u8> = (0..700u32).map(|n| n as u8).collect();
        let mut frame = l2cap::header(payload.len() as u16, 0x0041).to_vec();
        frame.extend_from_slice(&payload);
        let mut packets = Vec::new();
        l2cap::fragment(0x00B, &frame, 300, |p| packets.push(p.to_vec()));
        assert_eq!(packets.len(), 3);
        assert_eq!(&packets[0][..2], &[0x0B, 0x20], "the first: boundary 2");
        assert_eq!(&packets[1][..2], &[0x0B, 0x10], "the rest: boundary 1");
        let mut reassembler = Reassembler::new();
        assert_eq!(reassembler.push(&packets[0]), None);
        assert_eq!(reassembler.push(&packets[1]), None);
        let (handle, whole) = reassembler.push(&packets[2]).unwrap();
        assert_eq!(handle, 0x00B);
        assert_eq!(l2cap::parse(whole), Some((0x0041, &payload[..])));
        // A continuation with no start is dropped; a new start drops a
        // frame left half-made.
        assert_eq!(reassembler.push(&packets[1]), None);
        assert_eq!(reassembler.push(&packets[0]), None);
        assert_eq!(reassembler.push(&packets[0]), None);
        assert_eq!(reassembler.dropped, 2);
        // A frame that claims more than fits is dropped.
        let mut huge = l2cap::header(5000, 0x41).to_vec();
        huge.extend_from_slice(&[0; 10]);
        let mut packet = crate::acl_header(1, 2, huge.len() as u16).to_vec();
        packet.extend_from_slice(&huge);
        assert_eq!(reassembler.push(&packet), None);
        assert_eq!(reassembler.dropped, 4);
    }

    #[test]
    fn configuration_carries_the_mtu() {
        let request = l2cap::configure_mtu(0x0047, 1024);
        assert_eq!(request, [0x47, 0, 0, 0, 1, 2, 0x00, 0x04]);
        assert_eq!(l2cap::mtu_of(&request), Some(1024));
        // Another option first (flush timeout, type 2), and a hint bit.
        assert_eq!(l2cap::mtu_of(&[0x47, 0, 0, 0, 2, 2, 0xFF, 0xFF, 0x81, 2, 0x80, 0x02]), Some(640));
        assert_eq!(l2cap::mtu_of(&[0x47, 0, 0, 0]), None);
        // A signalling payload cut short ends the reading.
        let mut count = 0;
        Signal::each(&[code::ECHO_REQUEST, 1, 10, 0, 1, 2], |_| count += 1);
        assert_eq!(count, 0);
    }
}

/// The L2CAP engine (bt-4) against a simulated peer: what it sends is
/// read back as signalling commands, what it says is kept.
mod engine_tests {
    use crate::l2cap::{self, code, le_code, Engine, Out, Policy, Refusal, Security, Signal};
    use std::vec;
    use std::vec::Vec;

    const LINK: u16 = 0x0B;
    const LE_LINK: u16 = 0x0C;

    #[derive(Debug, PartialEq, Eq)]
    enum Said {
        Frame(u16, u16, Vec<u8>),
        Opened(u16, u16, u16),
        Closed(u16, u16),
        Data(u16, Vec<u8>),
        Refused(u16, u16),
        Fixed(u16, u16, Vec<u8>),
    }

    struct Peer {
        engine: Engine,
        said: Vec<Said>,
        now: u64,
    }

    impl Peer {
        fn new(policy: Policy) -> Peer {
            let mut engine = Engine::new(policy);
            assert!(engine.link_up(LINK, false));
            assert!(engine.link_up(LE_LINK, true));
            Peer { engine, said: Vec::new(), now: 0 }
        }

        fn take(&mut self) -> Vec<Said> {
            std::mem::take(&mut self.said)
        }

        fn sink(said: &mut Vec<Said>) -> impl FnMut(Out) + '_ {
            move |o| {
                said.push(match o {
                    Out::Frame { handle, frame } => {
                        let (cid, payload) = l2cap::parse(frame).expect("a whole frame");
                        assert_eq!(frame.len(), 4 + payload.len());
                        Said::Frame(handle, cid, payload.to_vec())
                    }
                    Out::Opened { cid, psm, mtu, .. } => Said::Opened(cid, psm, mtu),
                    Out::Closed { cid, psm, .. } => Said::Closed(cid, psm),
                    Out::Data { cid, payload, .. } => Said::Data(cid, payload.to_vec()),
                    Out::Refused { psm, result, .. } => Said::Refused(psm, result),
                    Out::Fixed { handle, cid, payload } => Said::Fixed(handle, cid, payload.to_vec()),
                })
            }
        }

        /// A frame from the peer on `cid`, as one ACL packet.
        fn send(&mut self, handle: u16, cid: u16, payload: &[u8]) {
            let mut frame = l2cap::header(payload.len() as u16, cid).to_vec();
            frame.extend_from_slice(payload);
            let mut packets = Vec::new();
            l2cap::fragment(handle, &frame, 1021, |p| packets.push(p.to_vec()));
            let now = self.now;
            for p in packets {
                self.engine.receive(&p, now, &mut Self::sink(&mut self.said));
            }
        }

        fn signal(&mut self, code: u8, identifier: u8, data: &[u8]) {
            let mut payload = [0u8; 1100];
            let n = Signal::write(code, identifier, data, &mut payload);
            self.send(LINK, l2cap::CID_SIGNALLING, &payload[..n]);
        }

        fn tick(&mut self, now: u64) {
            self.now = now;
            self.engine.tick(now, &mut Self::sink(&mut self.said));
        }

        fn connect(&mut self, psm: u16) -> Result<u16, Refusal> {
            let now = self.now;
            self.engine.connect(LINK, psm, now, &mut Self::sink(&mut self.said))
        }
    }

    /// The signalling commands in what was said, on `cid`.
    fn signals(said: &[Said], on: u16) -> Vec<(u8, u8, Vec<u8>)> {
        let mut out = Vec::new();
        for s in said {
            if let Said::Frame(_, cid, payload) = s {
                if *cid == on {
                    Signal::each(payload, |s| out.push((s.code, s.identifier, s.data.to_vec())));
                }
            }
        }
        out
    }

    fn le16(values: &[u16]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    fn sdp_policy() -> Policy {
        let mut policy = Policy::none();
        assert!(policy.serve(l2cap::PSM_SDP, Security::None));
        policy
    }

    #[test]
    fn echo_information_and_what_is_not_served_are_answered() {
        let mut peer = Peer::new(Policy::none());
        let mut payload = [0u8; 128];
        let mut at = Signal::write(code::ECHO_REQUEST, 1, b"ping", &mut payload);
        at += Signal::write(code::INFORMATION_REQUEST, 2, &[2, 0], &mut payload[at..]);
        at += Signal::write(code::CONNECTION_REQUEST, 3, &l2cap::connection_request(l2cap::PSM_HID_CONTROL, 0x0047), &mut payload[at..]);
        at += Signal::write(code::DISCONNECTION_REQUEST, 4, &[0x40, 0, 0x47, 0], &mut payload[at..]);
        at += Signal::write(0x7F, 5, &[], &mut payload[at..]);
        at += Signal::write(code::ECHO_RESPONSE, 6, &[], &mut payload[at..]);
        // Identifier 0 is no command's: skipped.
        at += Signal::write(code::ECHO_REQUEST, 0, b"x", &mut payload[at..]);
        peer.send(LINK, l2cap::CID_SIGNALLING, &payload[..at]);
        let said = peer.take();
        assert_eq!(
            signals(&said, l2cap::CID_SIGNALLING),
            [
                (code::ECHO_RESPONSE, 1, b"ping".to_vec()),
                (code::INFORMATION_RESPONSE, 2, vec![2, 0, 0, 0, 0, 0, 0, 0]),
                (code::CONNECTION_RESPONSE, 3, vec![0, 0, 0x47, 0, 2, 0, 0, 0]),
                (code::COMMAND_REJECT, 4, vec![2, 0, 0x40, 0, 0x47, 0]),
                (code::COMMAND_REJECT, 5, vec![0, 0]),
            ]
        );
        assert!(said.contains(&Said::Refused(l2cap::PSM_HID_CONTROL, l2cap::RESULT_PSM_NOT_SUPPORTED)));
        assert_eq!(peer.engine.counts.skipped, 1);
    }

    /// The peer opens a channel to SDP: our answer, our configuration;
    /// theirs taken; open. Returns our CID.
    fn open_from_peer(peer: &mut Peer, their_mtu: u16) -> u16 {
        peer.signal(code::CONNECTION_REQUEST, 7, &l2cap::connection_request(l2cap::PSM_SDP, 0x0050));
        let said = signals(&peer.take(), l2cap::CID_SIGNALLING);
        assert_eq!(said[0], (code::CONNECTION_RESPONSE, 7, le16(&[0x40, 0x50, 0, 0])));
        let (c, our_id, data) = said[1].clone();
        assert_eq!((c, data), (code::CONFIGURATION_REQUEST, l2cap::configure_mtu(0x50, l2cap::MTU_IN).to_vec()));
        peer.signal(code::CONFIGURATION_REQUEST, 8, &l2cap::configure_mtu(0x40, their_mtu));
        assert_eq!(signals(&peer.take(), l2cap::CID_SIGNALLING), [(code::CONFIGURATION_RESPONSE, 8, le16(&[0x50, 0, 0]))]);
        peer.signal(code::CONFIGURATION_RESPONSE, our_id, &le16(&[0x40, 0, 0]));
        assert_eq!(peer.take(), [Said::Opened(0x40, l2cap::PSM_SDP, their_mtu)]);
        0x40
    }

    #[test]
    fn a_channel_the_peer_asks_for_is_configured_both_ways_then_open() {
        let mut peer = Peer::new(sdp_policy());
        let cid = open_from_peer(&mut peer, 100);
        // Data both ways, within each side's MTU.
        peer.send(LINK, cid, b"hello");
        assert_eq!(peer.take(), [Said::Data(cid, b"hello".to_vec())]);
        peer.send(LINK, cid, &[0; l2cap::MTU_IN as usize + 1]);
        assert_eq!(peer.take(), []);
        assert_eq!(peer.engine.counts.over_mtu, 1);
        let mut said = Vec::new();
        assert_eq!(peer.engine.send(LINK, cid, &[1; 101], &mut Peer::sink(&mut said)), Err(Refusal::TooLong));
        assert_eq!(peer.engine.send(LINK, cid, &[1; 100], &mut Peer::sink(&mut said)), Ok(()));
        assert_eq!(said, [Said::Frame(LINK, 0x50, vec![1; 100])]);
        // Data on a CID nobody opened: dropped.
        peer.send(LINK, 0x41, b"x");
        assert_eq!(peer.take(), []);
        // The peer closes it.
        peer.signal(code::DISCONNECTION_REQUEST, 9, &le16(&[0x40, 0x50]));
        let said = peer.take();
        assert_eq!(signals(&said, l2cap::CID_SIGNALLING), [(code::DISCONNECTION_RESPONSE, 9, le16(&[0x40, 0x50]))]);
        assert!(said.contains(&Said::Closed(0x40, l2cap::PSM_SDP)));
        assert_eq!(peer.engine.channels_in_use(), 0);
    }

    #[test]
    fn no_channel_to_hid_without_an_authenticated_link_either_way() {
        let mut policy = Policy::none();
        // Asked to serve HID on any link: its floor is kept.
        assert!(policy.serve(l2cap::PSM_HID_INTERRUPT, Security::None));
        assert_eq!(policy.needs(l2cap::PSM_HID_INTERRUPT), Security::Authenticated);
        let mut peer = Peer::new(policy);
        peer.signal(code::CONNECTION_REQUEST, 3, &l2cap::connection_request(l2cap::PSM_HID_INTERRUPT, 0x0047));
        let said = peer.take();
        assert_eq!(signals(&said, l2cap::CID_SIGNALLING), [(code::CONNECTION_RESPONSE, 3, le16(&[0, 0x47, l2cap::RESULT_SECURITY_BLOCK, 0]))]);
        // Encrypted is not enough either.
        peer.engine.set_security(LINK, Security::Encrypted, 0, &mut Peer::sink(&mut peer.said));
        assert_eq!(peer.connect(l2cap::PSM_HID_CONTROL), Err(Refusal::Insecure));
        peer.signal(code::CONNECTION_REQUEST, 4, &l2cap::connection_request(l2cap::PSM_HID_INTERRUPT, 0x0047));
        assert_eq!(signals(&peer.take(), l2cap::CID_SIGNALLING)[0].2, le16(&[0, 0x47, l2cap::RESULT_SECURITY_BLOCK, 0]));
        // Authenticated: taken. Then the link loses it: the channel closes.
        peer.engine.set_security(LINK, Security::Authenticated, 0, &mut Peer::sink(&mut peer.said));
        peer.signal(code::CONNECTION_REQUEST, 5, &l2cap::connection_request(l2cap::PSM_HID_INTERRUPT, 0x0047));
        assert_eq!(signals(&peer.take(), l2cap::CID_SIGNALLING)[0].2, le16(&[0x40, 0x47, 0, 0]));
        peer.engine.set_security(LINK, Security::Encrypted, 0, &mut Peer::sink(&mut peer.said));
        let said = peer.take();
        assert!(said.contains(&Said::Closed(0x40, l2cap::PSM_HID_INTERRUPT)));
        assert_eq!(signals(&said, l2cap::CID_SIGNALLING)[0].0, code::DISCONNECTION_REQUEST);
    }

    #[test]
    fn requests_of_ours_are_bounded_and_given_up_on() {
        let mut policy = Policy::none();
        policy.serve(l2cap::PSM_SDP, Security::None);
        let mut peer = Peer::new(policy);
        for n in 0..l2cap::PENDING {
            assert_eq!(peer.connect(l2cap::PSM_SDP), Ok(0x40 + n as u16));
        }
        assert_eq!(peer.connect(l2cap::PSM_SDP), Err(Refusal::Busy), "a ninth request waits for none");
        assert_eq!(peer.engine.channels_in_use(), l2cap::PENDING);
        peer.take();
        peer.tick(l2cap::RTX);
        assert_eq!(peer.take(), [], "not yet");
        peer.tick(l2cap::RTX + 1);
        let said = peer.take();
        assert_eq!(said.iter().filter(|s| matches!(s, Said::Closed(_, _))).count(), l2cap::PENDING);
        assert_eq!((peer.engine.counts.timed_out, peer.engine.channels_in_use(), peer.engine.pending_requests()), (8, 0, 0));
    }

    #[test]
    fn a_channel_we_ask_for_opens_after_a_pending_answer() {
        let mut peer = Peer::new(sdp_policy());
        assert_eq!(peer.connect(l2cap::PSM_SDP), Ok(0x40));
        let said = signals(&peer.take(), l2cap::CID_SIGNALLING);
        let (_, id, data) = said[0].clone();
        assert_eq!(data, le16(&[l2cap::PSM_SDP, 0x40]));
        peer.signal(code::CONNECTION_RESPONSE, id, &le16(&[0, 0x40, l2cap::RESULT_PENDING, 0]));
        assert_eq!(peer.take(), []);
        // An answer with another identifier, or for another CID: not ours.
        peer.signal(code::CONNECTION_RESPONSE, id.wrapping_add(1), &le16(&[0x60, 0x40, 0, 0]));
        peer.signal(code::CONNECTION_RESPONSE, id, &le16(&[0x60, 0x41, 0, 0]));
        assert_eq!(peer.take(), []);
        peer.signal(code::CONNECTION_RESPONSE, id, &le16(&[0x60, 0x40, 0, 0]));
        let said = signals(&peer.take(), l2cap::CID_SIGNALLING);
        let (c, config_id, data) = said[0].clone();
        assert_eq!((c, data), (code::CONFIGURATION_REQUEST, l2cap::configure_mtu(0x60, l2cap::MTU_IN).to_vec()));
        // Our MTU refused, 300 proposed: asked again once with it.
        let mut refusal = le16(&[0x40, 0, 1]);
        refusal.extend_from_slice(&[1, 2, 0x2C, 0x01]);
        peer.signal(code::CONFIGURATION_RESPONSE, config_id, &refusal);
        let said = signals(&peer.take(), l2cap::CID_SIGNALLING);
        let (_, config_id, data) = said[0].clone();
        assert_eq!(data, l2cap::configure_mtu(0x60, 300).to_vec());
        peer.signal(code::CONFIGURATION_RESPONSE, config_id, &le16(&[0x40, 0, 0]));
        peer.signal(code::CONFIGURATION_REQUEST, 20, &le16(&[0x40, 0]));
        let said = peer.take();
        assert!(said.contains(&Said::Opened(0x40, l2cap::PSM_SDP, l2cap::MTU_DEFAULT)), "{said:?}");
    }

    #[test]
    fn configuration_options_are_read_strictly() {
        let mut peer = Peer::new(sdp_policy());
        peer.signal(code::CONNECTION_REQUEST, 7, &l2cap::connection_request(l2cap::PSM_SDP, 0x0050));
        peer.take();
        let config = |options: &[u8], flags: u16| {
            let mut d = le16(&[0x40, flags]);
            d.extend_from_slice(options);
            d
        };
        let answer = |peer: &mut Peer| signals(&peer.take(), l2cap::CID_SIGNALLING)[0].2.clone();
        // An MTU below 48: unacceptable, 48 proposed.
        peer.signal(code::CONFIGURATION_REQUEST, 1, &config(&[1, 2, 47, 0], 0));
        assert_eq!(answer(&mut peer), [0x50, 0, 0, 0, 1, 0, 1, 2, 48, 0]);
        // An enhanced mode: unacceptable, the basic mode proposed.
        peer.signal(code::CONFIGURATION_REQUEST, 2, &config(&[4, 9, 3, 0, 0, 0, 0, 0, 0, 0, 0], 0));
        assert_eq!(answer(&mut peer)[4..9], [1, 0, 4, 9, 0]);
        // An option not known (9), and one that is a hint (0x89): the first
        // named, the second passed over.
        peer.signal(code::CONFIGURATION_REQUEST, 3, &config(&[0x89, 1, 0, 9, 1, 0], 0));
        assert_eq!(answer(&mut peer), [0x50, 0, 0, 0, 3, 0, 9]);
        // An option running past the end; an MTU of 3 bytes; the
        // continuation flag: rejected.
        for (options, flags) in [(vec![1, 4, 0, 1], 0), (vec![1, 3, 0, 1, 0], 0), (vec![1, 2, 0, 1], 1)] {
            peer.signal(code::CONFIGURATION_REQUEST, 4, &config(&options, flags));
            assert_eq!(answer(&mut peer), [0x50, 0, 0, 0, 2, 0]);
        }
        // For a channel that is not: rejected as an invalid CID.
        peer.signal(code::CONFIGURATION_REQUEST, 5, &le16(&[0x44, 0]));
        assert_eq!(signals(&peer.take(), l2cap::CID_SIGNALLING), [(code::COMMAND_REJECT, 5, le16(&[2, 0x44, 0]))]);
        assert_eq!(peer.engine.channels_in_use(), 1, "still configuring");
    }

    #[test]
    fn signalling_frames_and_their_commands_are_bounded() {
        let mut peer = Peer::new(Policy::none());
        // A signalling frame past the MTU: rejected, the MTU said.
        let mut big = vec![code::ECHO_REQUEST, 9];
        big.extend_from_slice(&(l2cap::SIGNALLING_MTU as u16 - 3).to_le_bytes());
        big.resize(l2cap::SIGNALLING_MTU + 1, 0);
        peer.send(LINK, l2cap::CID_SIGNALLING, &big);
        assert_eq!(signals(&peer.take(), l2cap::CID_SIGNALLING), [(code::COMMAND_REJECT, 9, le16(&[1, l2cap::SIGNALLING_MTU as u16]))]);
        // Twenty echoes in one frame: sixteen answered, four skipped.
        let mut payload = Vec::new();
        for n in 1..=20u8 {
            let mut c = [0u8; 8];
            let k = Signal::write(code::ECHO_REQUEST, n, &[], &mut c);
            payload.extend_from_slice(&c[..k]);
        }
        peer.send(LINK, l2cap::CID_SIGNALLING, &payload);
        assert_eq!(signals(&peer.take(), l2cap::CID_SIGNALLING).len(), l2cap::COMMANDS_PER_FRAME);
        assert_eq!(peer.engine.counts.skipped, 4);
        // An echo's answer fits the least MTU a peer may have.
        peer.signal(code::ECHO_REQUEST, 1, &[7; 200]);
        assert_eq!(signals(&peer.take(), l2cap::CID_SIGNALLING)[0].2.len(), 44);
        // Commands too short for what they say they are: not understood.
        peer.signal(code::CONNECTION_REQUEST, 2, &[1]);
        assert_eq!(signals(&peer.take(), l2cap::CID_SIGNALLING), [(code::COMMAND_REJECT, 2, vec![0, 0])]);
    }

    #[test]
    fn pairing_and_an_attribute_client_take_their_channels_when_allowed() {
        let mut peer = Peer::new(Policy::none());
        let request = [0x01, 3, 0, 0x2D, 16, 7, 7];
        // Not on a classic link, nor on one that is not up.
        assert!(!peer.engine.allow_pairing(LINK, true));
        assert!(!peer.engine.att_client(LINK, true));
        assert!(!peer.engine.allow_pairing(0x0EEE, true));
        // Nor may the host send on them before.
        let mut said = Vec::new();
        assert!(!peer.engine.send_fixed(LE_LINK, l2cap::CID_SMP, &[0x01, 4, 0, 0x2D, 16, 0, 2], &mut Peer::sink(&mut said)));
        assert!(!peer.engine.send_fixed(LE_LINK, l2cap::CID_ATT, &[0x02, 23, 0], &mut Peer::sink(&mut said)));
        assert!(said.is_empty());
        // Pairing allowed: the PDU goes to the host, not refused.
        assert!(peer.engine.allow_pairing(LE_LINK, true));
        peer.send(LE_LINK, l2cap::CID_SMP, &request);
        assert_eq!(peer.take(), [Said::Fixed(LE_LINK, l2cap::CID_SMP, request.to_vec())]);
        assert_eq!(peer.engine.counts.pairing_refused, 0);
        assert!(peer.engine.send_fixed(LE_LINK, l2cap::CID_SMP, &[0x02, 2, 0, 0x2D, 16, 0, 2], &mut Peer::sink(&mut said)));
        assert_eq!(said, [Said::Frame(LE_LINK, l2cap::CID_SMP, vec![0x02, 2, 0, 0x2D, 16, 0, 2])]);
        said.clear();
        // Still not the attribute channel, nor anything too long or empty.
        assert!(!peer.engine.send_fixed(LE_LINK, l2cap::CID_ATT, &[0x02, 23, 0], &mut Peer::sink(&mut said)));
        assert!(!peer.engine.send_fixed(LE_LINK, l2cap::CID_SMP, &[0; l2cap::FIXED_MAX + 1], &mut Peer::sink(&mut said)));
        assert!(!peer.engine.send_fixed(LE_LINK, l2cap::CID_SMP, &[], &mut Peer::sink(&mut said)));
        assert!(!peer.engine.send_fixed(LE_LINK, l2cap::CID_LE_SIGNALLING, &[1], &mut Peer::sink(&mut said)));
        assert!(said.is_empty());
        // Taken back: refused again.
        assert!(peer.engine.allow_pairing(LE_LINK, false));
        peer.send(LE_LINK, l2cap::CID_SMP, &request);
        assert_eq!(peer.take(), [Said::Frame(LE_LINK, l2cap::CID_SMP, vec![5, 5])]);
        // An attribute client: answers, notifications and indications to
        // the host (which confirms indications itself); requests from the
        // peer still answered here.
        assert!(peer.engine.att_client(LE_LINK, true));
        for pdu in [&[0x03u8, 0x40, 0][..], &[0x01, 0x10, 1, 0, 0x0A], &[0x1B, 3, 0, 1, 2], &[0x1D, 3, 0, 1]] {
            peer.send(LE_LINK, l2cap::CID_ATT, pdu);
            assert_eq!(peer.take(), [Said::Fixed(LE_LINK, l2cap::CID_ATT, pdu.to_vec())], "{pdu:02x?}");
        }
        peer.send(LE_LINK, l2cap::CID_ATT, &[0x0A, 0x03, 0x00]);
        assert_eq!(peer.take(), [Said::Frame(LE_LINK, l2cap::CID_ATT, vec![0x01, 0x0A, 0, 0, 0x06])]);
        peer.send(LE_LINK, l2cap::CID_ATT, &[0x02, 0x00, 0x02]);
        assert_eq!(peer.take(), [Said::Frame(LE_LINK, l2cap::CID_ATT, vec![0x03, 23, 0])]);
        assert!(peer.engine.send_fixed(LE_LINK, l2cap::CID_ATT, &[0x02, 247, 0], &mut Peer::sink(&mut said)));
        assert_eq!(said, [Said::Frame(LE_LINK, l2cap::CID_ATT, vec![0x02, 247, 0])]);
        // A link gone and up again starts with neither.
        let mut sink = Vec::new();
        peer.engine.link_down(LE_LINK, &mut Peer::sink(&mut sink));
        assert!(peer.engine.link_up(LE_LINK, true));
        peer.send(LE_LINK, l2cap::CID_SMP, &request);
        assert_eq!(peer.take(), [Said::Frame(LE_LINK, l2cap::CID_SMP, vec![5, 5])]);
    }

    #[test]
    fn le_links_refuse_pairing_channels_and_attributes() {
        let mut peer = Peer::new(Policy::none());
        // Pairing asked for, or security: "pairing not supported".
        peer.send(LE_LINK, l2cap::CID_SMP, &[0x01, 3, 0, 0x2D, 16, 7, 7]);
        peer.send(LE_LINK, l2cap::CID_SMP, &[0x0B, 0x2D]);
        let said = peer.take();
        assert_eq!(said, [Said::Frame(LE_LINK, l2cap::CID_SMP, vec![5, 5]), Said::Frame(LE_LINK, l2cap::CID_SMP, vec![5, 5])]);
        assert_eq!(peer.engine.counts.pairing_refused, 2);
        // On a classic link, its own SMP channel.
        peer.send(LINK, l2cap::CID_SMP_BREDR, &[0x01, 3, 0, 0x2D, 16, 7, 7]);
        assert_eq!(peer.take(), [Said::Frame(LINK, l2cap::CID_SMP_BREDR, vec![5, 5])]);
        // Attributes: the MTU exchange, a read, an indication.
        peer.send(LE_LINK, l2cap::CID_ATT, &[0x02, 0x00, 0x02]);
        peer.send(LE_LINK, l2cap::CID_ATT, &[0x0A, 0x03, 0x00]);
        peer.send(LE_LINK, l2cap::CID_ATT, &[0x1D, 0x03, 0x00, 1]);
        peer.send(LE_LINK, l2cap::CID_ATT, &[0x1B, 0x03, 0x00, 1]);
        assert_eq!(
            peer.take(),
            [
                Said::Frame(LE_LINK, l2cap::CID_ATT, vec![0x03, 23, 0]),
                Said::Frame(LE_LINK, l2cap::CID_ATT, vec![0x01, 0x0A, 0, 0, 0x06]),
                Said::Frame(LE_LINK, l2cap::CID_ATT, vec![0x1E]),
            ]
        );
        // LE signalling: parameters refused, a credit-based channel
        // refused, a frame past 23 bytes rejected.
        let mut payload = [0u8; 64];
        let n = Signal::write(le_code::CONNECTION_PARAMETER_UPDATE_REQUEST, 1, &[6, 0, 6, 0, 0, 0, 0xC8, 0], &mut payload);
        peer.send(LE_LINK, l2cap::CID_LE_SIGNALLING, &payload[..n]);
        let n = Signal::write(le_code::CREDIT_BASED_CONNECTION_REQUEST, 2, &[0x25, 0, 0x40, 0, 23, 0, 23, 0, 1, 0], &mut payload);
        peer.send(LE_LINK, l2cap::CID_LE_SIGNALLING, &payload[..n]);
        let n = Signal::write(code::ECHO_REQUEST, 3, &[0; 20], &mut payload);
        peer.send(LE_LINK, l2cap::CID_LE_SIGNALLING, &payload[..n]);
        assert_eq!(
            signals(&peer.take(), l2cap::CID_LE_SIGNALLING),
            [
                (le_code::CONNECTION_PARAMETER_UPDATE_RESPONSE, 1, vec![1, 0]),
                (le_code::CREDIT_BASED_CONNECTION_RESPONSE, 2, vec![0, 0, 0, 0, 0, 0, 0, 0, 2, 0]),
                (code::COMMAND_REJECT, 3, le16(&[1, 23])),
            ]
        );
        // Classic signalling on an LE link, and LE's on a classic one: dropped.
        let n = Signal::write(code::ECHO_REQUEST, 4, &[], &mut payload);
        peer.send(LE_LINK, l2cap::CID_SIGNALLING, &payload[..n]);
        peer.send(LINK, l2cap::CID_LE_SIGNALLING, &payload[..n]);
        assert_eq!(peer.take(), []);
        assert_eq!(peer.engine.connect(LE_LINK, l2cap::PSM_SDP, 0, &mut |_| {}), Err(Refusal::NoLink));
    }

    #[test]
    fn a_link_gone_takes_its_channels_and_requests_with_it() {
        let mut peer = Peer::new(sdp_policy());
        let cid = open_from_peer(&mut peer, 200);
        assert_eq!(peer.connect(l2cap::PSM_SDP), Ok(0x41));
        peer.take();
        peer.engine.link_down(LINK, &mut Peer::sink(&mut peer.said));
        let said = peer.take();
        assert!(said.contains(&Said::Closed(cid, l2cap::PSM_SDP)) && said.contains(&Said::Closed(0x41, l2cap::PSM_SDP)));
        assert_eq!((peer.engine.channels_in_use(), peer.engine.pending_requests()), (0, 0));
        // Its packets now: dropped.
        peer.signal(code::ECHO_REQUEST, 1, &[]);
        assert_eq!(peer.take(), []);
        // Links are bounded too.
        let mut engine = Engine::default();
        for h in 0..l2cap::LINKS as u16 {
            assert!(engine.link_up(h, false));
        }
        assert!(!engine.link_up(99, false));
    }
}

/// The defaults before any pairing (bt-4): a radio's start, and every
/// event that asks something of the host refused.
mod policy_tests {
    use super::{event, Sim};
    use crate::policy::{self, Act};
    use crate::{ev, op, Address, Controller, Event};
    use std::vec;

    const PEER: [u8; 6] = [6, 5, 4, 3, 2, 1];

    fn started() -> Controller<Sim> {
        let mut controller = Controller::start(Sim::new()).unwrap();
        policy::start(&mut controller).unwrap();
        controller.transport().sent.clear();
        controller
    }

    fn act(controller: &mut Controller<Sim>, code: u8, parameters: &[u8]) -> Act {
        let bytes = event(code, parameters);
        policy::on_event(controller, &Event::parse(&bytes).unwrap())
    }

    #[test]
    fn a_radio_starts_hidden_with_no_keys_kept_in_it() {
        let mut controller = Controller::start(Sim::new()).unwrap();
        controller.transport().sent.clear();
        policy::start(&mut controller).unwrap();
        assert_eq!(
            controller.transport().sent,
            [
                (op::WRITE_SCAN_ENABLE, vec![0]),
                // Secure Simple Pairing and Secure Connections (bt-classic-1).
                (op::WRITE_SIMPLE_PAIRING_MODE, vec![1]),
                (op::WRITE_SECURE_CONNECTIONS_HOST_SUPPORT, vec![1]),
                (op::DELETE_STORED_LINK_KEY, vec![0, 0, 0, 0, 0, 0, 1])
            ]
        );
        // A radio without Secure Connections is not refused for it.
        let mut sim = Sim::new();
        sim.failing = Some((op::WRITE_SECURE_CONNECTIONS_HOST_SUPPORT, 0x01));
        let mut controller = Controller::start(sim).unwrap();
        assert_eq!(policy::start(&mut controller), Ok(()));
        // A radio without Delete Stored Link Key is not refused for it.
        let mut sim = Sim::new();
        sim.failing = Some((op::DELETE_STORED_LINK_KEY, 0x01));
        let mut controller = Controller::start(sim).unwrap();
        assert_eq!(policy::start(&mut controller), Ok(()));
    }

    #[test]
    fn every_pairing_and_connection_asked_of_the_host_is_refused() {
        let mut controller = started();
        let peer = Address(PEER);
        let mut with_class = PEER.to_vec();
        with_class.extend_from_slice(&[0x40, 0x05, 0x00, 1]);
        for (code, parameters, opcode, reply) in [
            (ev::CONNECTION_REQUEST, with_class.clone(), op::REJECT_CONNECTION_REQUEST, vec![6, 5, 4, 3, 2, 1, 0x0F]),
            (ev::PIN_CODE_REQUEST, PEER.to_vec(), op::PIN_CODE_REQUEST_NEGATIVE_REPLY, PEER.to_vec()),
            (ev::LINK_KEY_REQUEST, PEER.to_vec(), op::LINK_KEY_REQUEST_NEGATIVE_REPLY, PEER.to_vec()),
            (ev::IO_CAPABILITY_REQUEST, PEER.to_vec(), op::IO_CAPABILITY_REQUEST_NEGATIVE_REPLY, vec![6, 5, 4, 3, 2, 1, 0x18]),
            (ev::USER_CONFIRMATION_REQUEST, [&PEER[..], &[1, 2, 3, 0][..]].concat(), op::USER_CONFIRMATION_REQUEST_NEGATIVE_REPLY, PEER.to_vec()),
            (ev::USER_PASSKEY_REQUEST, PEER.to_vec(), op::USER_PASSKEY_REQUEST_NEGATIVE_REPLY, PEER.to_vec()),
        ] {
            let got = act(&mut controller, code, &parameters);
            assert!(matches!(got, Act::Refused { address: Some(a), .. } if a == peer), "{code:#x}: {got:?}");
            assert_eq!(controller.transport().sent.pop(), Some((opcode, reply)), "{code:#x}");
        }
        // LE: the long-term key asked for (handle 0x41).
        let got = act(&mut controller, ev::LE_META, &[ev::LE_LONG_TERM_KEY_REQUEST, 0x41, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 9]);
        assert!(matches!(got, Act::Refused { address: None, .. }));
        assert_eq!(controller.transport().sent.pop(), Some((op::LE_LONG_TERM_KEY_REQUEST_NEGATIVE_REPLY, vec![0x41, 0])));
        // Too short to name an address: nothing sent.
        assert_eq!(act(&mut controller, ev::PIN_CODE_REQUEST, &[1, 2, 3]), Act::Nothing);
        assert!(controller.transport().sent.is_empty());
    }

    #[test]
    fn addresses_are_read_as_written() {
        let address = Address([0x06, 0x05, 0x04, 0x03, 0x02, 0xC1]);
        assert_eq!(format!("{address}"), "C1:02:03:04:05:06");
        assert_eq!(Address::parse("C1:02:03:04:05:06"), Some(address));
        assert_eq!(Address::parse("c1:02:03:04:05:06"), Some(address), "either case");
        for bad in ["", "C1:02:03:04:05", "C1:02:03:04:05:06:07", "C1:02:03:04:05:6", "C1:02:03:04:05:G6", "C1-02-03-04-05-06", "+1:02:03:04:05:06", "C1:02:03:04:05:06:"] {
            assert_eq!(Address::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn links_encryption_and_completed_packets_are_read() {
        let mut controller = started();
        let mut complete = vec![0, 0x0B, 0x00];
        complete.extend_from_slice(&PEER);
        complete.extend_from_slice(&[1, 0]);
        assert_eq!(act(&mut controller, ev::CONNECTION_COMPLETE, &complete), Act::LinkUp { handle: 0x0B, address: Address(PEER), le: false, random: false, central: true });
        // A failed one: said, with its device (bt-classic-1). An SCO
        // link: nothing.
        complete[0] = 4;
        assert_eq!(act(&mut controller, ev::CONNECTION_COMPLETE, &complete), Act::ClassicFailed { address: Address(PEER), status: 4 });
        complete[0] = 0;
        complete[9] = 0;
        assert_eq!(act(&mut controller, ev::CONNECTION_COMPLETE, &complete), Act::Nothing);
        let mut le = vec![ev::LE_CONNECTION_COMPLETE, 0, 0x0C, 0x00, 0, 0];
        le.extend_from_slice(&PEER);
        le.extend_from_slice(&[0x18, 0, 0, 0, 0xC8, 0, 0]);
        assert_eq!(act(&mut controller, ev::LE_META, &le), Act::LinkUp { handle: 0x0C, address: Address(PEER), le: true, random: false, central: true });
        // A random address; this host the peripheral (not asked for).
        le[4] = 1;
        le[5] = 1;
        assert_eq!(act(&mut controller, ev::LE_META, &le), Act::LinkUp { handle: 0x0C, address: Address(PEER), le: true, random: true, central: false });
        // A connection that did not come up: its status.
        assert_eq!(act(&mut controller, ev::LE_META, &[ev::LE_CONNECTION_COMPLETE, 0x02]), Act::ConnectFailed { status: 0x02 });
        assert_eq!(act(&mut controller, ev::LE_META, &[ev::LE_CONNECTION_COMPLETE]), Act::Nothing, "too short");
        // A key refreshed, or not.
        assert_eq!(act(&mut controller, ev::ENCRYPTION_KEY_REFRESH_COMPLETE, &[0, 0x0C, 0]), Act::Encryption { handle: 0x0C, on: true, enabled: policy::REFRESHED });
        assert_eq!(act(&mut controller, ev::ENCRYPTION_KEY_REFRESH_COMPLETE, &[0x06, 0x0C, 0]), Act::Encryption { handle: 0x0C, on: false, enabled: 0 });
        assert_eq!(act(&mut controller, ev::ENCRYPTION_KEY_REFRESH_COMPLETE, &[0, 0x0C]), Act::Nothing, "too short");
        assert_eq!(act(&mut controller, ev::DISCONNECTION_COMPLETE, &[0, 0x0B, 0, 0x13]), Act::LinkDown { handle: 0x0B, reason: 0x13 });
        assert_eq!(act(&mut controller, ev::ENCRYPTION_CHANGE, &[0, 0x0B, 0, 1]), Act::Encryption { handle: 0x0B, on: true, enabled: 1 });
        assert_eq!(act(&mut controller, ev::ENCRYPTION_CHANGE, &[0x05, 0x0B, 0, 1]), Act::Encryption { handle: 0x0B, on: false, enabled: 0 });
        // Two handles' counts; one claiming more entries than it has.
        let mut done = [(0, 0); policy::COMPLETED];
        done[0] = (0x0B, 3);
        done[1] = (0x0C, 2);
        assert_eq!(act(&mut controller, ev::NUMBER_OF_COMPLETED_PACKETS, &[2, 0x0B, 0, 3, 0, 0x0C, 0, 2, 0]), Act::Completed { done, count: 2 });
        done[1] = (0, 0);
        assert_eq!(act(&mut controller, ev::NUMBER_OF_COMPLETED_PACKETS, &[9, 0x0B, 0, 3, 0]), Act::Completed { done, count: 1 });
    }

    #[test]
    fn events_that_come_while_a_command_is_waited_for_are_kept() {
        // bt-2's controller dropped them: a PIN asked for in the middle of
        // a command went unanswered.
        let mut controller = Controller::start(Sim::new()).unwrap();
        controller.transport().events.push_back(event(ev::PIN_CODE_REQUEST, &PEER));
        controller.run(op::WRITE_SCAN_ENABLE, &[0]).unwrap();
        let mut bytes = [0u8; crate::EVENT_MAX];
        let mut codes = vec::Vec::new();
        while let Some(n) = controller.next_event(&mut bytes) {
            codes.push(bytes[0]);
            assert!(n >= 2);
        }
        assert!(codes.contains(&ev::PIN_CODE_REQUEST), "{codes:?}");
    }
}

/// SDP (bt-sdp-1): elements, PDUs, an answer in pieces, a HID record.
mod sdp_tests {
    use crate::sdp::{self, attribute, kind, Budget, Collector, Element, Error, HidRecord, Sequence, Uuid};
    use std::vec;
    use std::vec::Vec;

    // Elements written as SDP writes them.
    fn element(kind: u8, data: &[u8]) -> Vec<u8> {
        let fixed = !matches!(kind, sdp::kind::TEXT | sdp::kind::SEQUENCE | sdp::kind::ALTERNATIVE | sdp::kind::URL);
        let mut out = match data.len() {
            n @ (1 | 2 | 4 | 8 | 16) if fixed => vec![kind << 3 | n.trailing_zeros() as u8],
            n if n < 256 => vec![kind << 3 | 5, n as u8],
            n => {
                let mut v = vec![kind << 3 | 6];
                v.extend_from_slice(&(n as u16).to_be_bytes());
                v
            }
        };
        out.extend_from_slice(data);
        out
    }
    fn seq(items: &[Vec<u8>]) -> Vec<u8> {
        element(kind::SEQUENCE, &items.concat())
    }
    fn u8e(v: u8) -> Vec<u8> {
        element(kind::UINT, &[v])
    }
    fn u16e(v: u16) -> Vec<u8> {
        element(kind::UINT, &v.to_be_bytes())
    }
    fn uuid16(v: u16) -> Vec<u8> {
        element(kind::UUID, &v.to_be_bytes())
    }
    fn text(bytes: &[u8]) -> Vec<u8> {
        element(kind::TEXT, bytes)
    }
    fn boolean(b: bool) -> Vec<u8> {
        vec![kind::BOOL << 3, u8::from(b)]
    }

    const KEYBOARD: &[u8] = &[
        0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02, 0x95, 0x01,
        0x75, 0x08, 0x81, 0x01, 0x95, 0x05, 0x75, 0x01, 0x05, 0x08, 0x19, 0x01, 0x29, 0x05, 0x91, 0x02, 0x95, 0x01, 0x75, 0x03, 0x91, 0x01, 0x95, 0x06,
        0x75, 0x08, 0x15, 0x00, 0x25, 0x65, 0x05, 0x07, 0x19, 0x00, 0x29, 0x65, 0x81, 0x00, 0xC0,
    ];
    const MOUSE: &[u8] = &[
        0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x09, 0x01, 0xA1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29, 0x03, 0x15, 0x00, 0x25, 0x01, 0x95, 0x03, 0x75, 0x01,
        0x81, 0x02, 0x95, 0x01, 0x75, 0x05, 0x81, 0x01, 0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x15, 0x81, 0x25, 0x7F, 0x75, 0x08, 0x95, 0x02, 0x81, 0x06,
        0xC0, 0xC0,
    ];

    /// A HID device's record, as a real one lays it out (a few
    /// attributes this host does not read among them).
    fn hid_record(descriptor: &[u8], subclass: u8) -> Vec<u8> {
        seq(&[
            u16e(0x0000),
            element(kind::UINT, &0x0001_0000u32.to_be_bytes()),
            u16e(attribute::SERVICE_CLASS_ID_LIST),
            seq(&[uuid16(sdp::uuid::HUMAN_INTERFACE_DEVICE)]),
            u16e(attribute::PROTOCOL_DESCRIPTOR_LIST),
            seq(&[seq(&[uuid16(sdp::uuid::L2CAP), u16e(0x0011)]), seq(&[uuid16(sdp::uuid::HIDP)])]),
            u16e(0x0006), // language base: not read, checked
            seq(&[u16e(0x656E), u16e(0x006A), u16e(0x0100)]),
            u16e(attribute::ADDITIONAL_PROTOCOL_DESCRIPTOR_LISTS),
            seq(&[seq(&[seq(&[uuid16(sdp::uuid::L2CAP), u16e(0x0013)]), seq(&[uuid16(sdp::uuid::HIDP)])])]),
            u16e(attribute::SERVICE_NAME),
            text(b"Keyboard K1"),
            u16e(attribute::HID_DEVICE_SUBCLASS),
            u8e(subclass),
            u16e(attribute::HID_VIRTUAL_CABLE),
            boolean(true),
            u16e(attribute::HID_RECONNECT_INITIATE),
            boolean(true),
            u16e(attribute::HID_DESCRIPTOR_LIST),
            seq(&[seq(&[u8e(0x22), text(descriptor)])]),
            u16e(attribute::HID_NORMALLY_CONNECTABLE),
            boolean(false),
            u16e(attribute::HID_BOOT_DEVICE),
            boolean(true),
        ])
    }

    fn answer(records: &[Vec<u8>]) -> Vec<u8> {
        seq(records)
    }

    #[test]
    fn elements_of_every_type_are_read() {
        let mut bytes = Vec::new();
        bytes.push(0); // nil
        bytes.extend(u8e(7));
        bytes.extend(element(kind::UINT, &0x0102_0304_0506_0708u64.to_be_bytes()));
        bytes.extend([kind::INT << 3 | 1, 0xFF, 0xFE]);
        bytes.extend([kind::UINT << 3 | 4]);
        bytes.extend([9; 16]);
        bytes.extend(uuid16(0x1124));
        bytes.extend([kind::UUID << 3 | 2, 0x12, 0x34, 0x56, 0x78]);
        bytes.extend(text(b"hi"));
        bytes.extend(boolean(true));
        bytes.extend([kind::URL << 3 | 5, 1, b'u']);
        bytes.extend([kind::ALTERNATIVE << 3 | 5, 0]);
        let mut all = Vec::new();
        let mut top = Sequence::top(&bytes);
        let budget = &mut Budget::default();
        while let Some(e) = top.next(budget) {
            all.push(e.unwrap());
        }
        assert_eq!(all[0], Element::Nil);
        assert_eq!(all[1], Element::Uint(7));
        assert_eq!(all[2], Element::Uint(0x0102_0304_0506_0708));
        assert_eq!(all[3], Element::Int(-2));
        assert_eq!(all[4], Element::Wide([9; 16]));
        assert_eq!(all[5], Element::Uuid(Uuid::short(0x1124)));
        assert!(matches!(all[5], Element::Uuid(u) if u.is(0x1124) && u.as_short() == Some(0x1124)));
        assert_eq!(all[6], Element::Uuid(Uuid::short(0x1234_5678)));
        assert_eq!(all[7], Element::Text(b"hi"));
        assert_eq!(all[8], Element::Bool(true));
        assert_eq!(all[9], Element::Url(b"u"));
        assert!(matches!(all[10], Element::Alternative(s) if s.is_empty()));
        // Long lengths: a 16-bit and a 32-bit one.
        let mut long = vec![kind::TEXT << 3 | 6, 0x01, 0x00];
        long.extend([b'a'; 256]);
        assert!(matches!(sdp::read(&long, 0), Ok((Element::Text(t), rest)) if t.len() == 256 && rest.is_empty()));
        let mut long = vec![kind::TEXT << 3 | 7, 0, 0, 0, 3];
        long.extend(b"abc");
        assert!(matches!(sdp::read(&long, 0), Ok((Element::Text(b"abc"), _))));
    }

    #[test]
    fn elements_that_break_the_rules_are_refused() {
        for bad in [
            vec![kind::NIL << 3 | 1, 0, 0],       // nil with a size
            vec![kind::BOOL << 3 | 1, 0, 0],      // a two-byte bool
            vec![kind::UUID << 3 | 3, 0, 0, 0, 0, 0, 0, 0, 0], // an 8-byte UUID
            vec![kind::TEXT << 3, b'a'],          // text of a fixed size
            vec![kind::SEQUENCE << 3 | 2, 0, 0, 0, 0], // a sequence of a fixed size
            vec![9 << 3 | 5, 0],                  // a type not known
            vec![kind::UINT << 3 | 5, 1, 1],      // an integer with a length byte
        ] {
            assert_eq!(sdp::read(&bad, 0).map(|_| ()), Err(Error::Malformed), "{bad:?}");
        }
        for short in [vec![], vec![kind::UINT << 3 | 1, 0], vec![kind::TEXT << 3 | 5, 3, b'a'], vec![kind::TEXT << 3 | 6, 0], vec![kind::TEXT << 3 | 7, 0xFF, 0xFF, 0xFF, 0xFF]] {
            assert_eq!(sdp::read(&short, 0).map(|_| ()), Err(Error::Short), "{short:?}");
        }
    }

    #[test]
    fn nesting_and_walks_are_bounded() {
        let nested = |depth: usize| (0..depth).fold(u8e(1), |inner, _| seq(&[inner]));
        assert_eq!(Sequence::top(&nested(8)).check(&mut Budget::default()), Ok(9));
        assert_eq!(Sequence::top(&nested(9)).check(&mut Budget::default()), Err(Error::TooDeep));
        // 2000 elements in one walk: past ELEMENTS_MAX.
        let many: Vec<u8> = (0..2000).flat_map(|_| u8e(0)).collect();
        assert_eq!(Sequence::top(&many).check(&mut Budget::default()), Err(Error::TooMany));
        assert_eq!(Sequence::top(&many[..2 * sdp::ELEMENTS_MAX]).check(&mut Budget::default()), Ok(sdp::ELEMENTS_MAX));
    }

    #[test]
    fn a_search_is_asked_as_the_specification_writes_it() {
        let mut out = [0u8; sdp::REQUEST_MAX];
        let n = sdp::search_attributes(0x0102, 0x1124, 0xFFFF, 0x0000, 0xFFFF, &[], &mut out);
        assert_eq!(
            out[..n],
            [0x06, 0x01, 0x02, 0x00, 0x0F, 0x35, 0x03, 0x19, 0x11, 0x24, 0xFF, 0xFF, 0x35, 0x05, 0x0A, 0x00, 0x00, 0xFF, 0xFF, 0x00]
        );
        let n = sdp::search_attributes(0x0103, 0x1124, 0xFFFF, 0, 0xFFFF, &[0xAA, 0xBB], &mut out);
        assert_eq!(out[n - 3..n], [2, 0xAA, 0xBB]);
        assert_eq!(usize::from(u16::from_be_bytes([out[3], out[4]])), n - 5);
    }

    fn response(transaction: u16, lists: &[u8], state: &[u8]) -> Vec<u8> {
        let mut p = (lists.len() as u16).to_be_bytes().to_vec();
        p.extend_from_slice(lists);
        p.push(state.len() as u8);
        p.extend_from_slice(state);
        let mut out = vec![sdp::pdu::SERVICE_SEARCH_ATTRIBUTE_RESPONSE];
        out.extend(transaction.to_be_bytes());
        out.extend((p.len() as u16).to_be_bytes());
        out.extend(p);
        out
    }

    #[test]
    fn answers_are_read_strictly() {
        let good = response(7, &[1, 2, 3], &[]);
        assert_eq!(sdp::piece(&good, 7), Ok(sdp::Piece { lists: &[1, 2, 3], continuation: &[] }));
        assert_eq!(sdp::piece(&good, 8), Err(Error::Unexpected), "another transaction's");
        assert_eq!(sdp::piece(&good[..good.len() - 1], 7), Err(Error::Short));
        let mut longer = good.clone();
        longer.push(0);
        assert_eq!(sdp::piece(&longer, 7), Err(Error::Short), "the header's length is not the PDU's");
        let mut other = good.clone();
        other[0] = 0x05;
        assert_eq!(sdp::piece(&other, 7), Err(Error::Unexpected));
        assert_eq!(sdp::piece(&response(7, &[1], &[0; 17]), 7), Err(Error::TooLong), "a continuation state of 17 bytes");
        // The byte count past the parameters.
        let mut lying = response(7, &[1, 2, 3], &[]);
        lying[6] = 9;
        assert_eq!(sdp::piece(&lying, 7), Err(Error::Short));
        // The server's error.
        let error = [sdp::pdu::ERROR_RESPONSE, 0, 7, 0, 2, 0, 3];
        assert_eq!(sdp::piece(&error, 7), Err(Error::Server(3)));
    }

    #[test]
    fn an_answer_in_pieces_is_joined_and_its_state_only_echoed() {
        let whole = answer(&[hid_record(KEYBOARD, 0x40)]);
        let cuts = [0, 40, 100, whole.len()];
        let mut collector = Collector::default();
        let mut out = [0u8; sdp::REQUEST_MAX];
        for (n, w) in cuts.windows(2).enumerate() {
            let length = collector.request(n as u16, sdp::uuid::HUMAN_INTERFACE_DEVICE, &mut out).unwrap().unwrap();
            // The state sent back is the last piece's, byte for byte.
            let expected: &[u8] = if n == 0 { &[] } else { &[0xC0, n as u8 - 1, 0x55] };
            assert_eq!(&out[length - 1 - expected.len()..length], [&[expected.len() as u8][..], expected].concat());
            let last = w[1] == whole.len();
            let state: &[u8] = if last { &[] } else { &[0xC0, n as u8, 0x55] };
            assert_eq!(collector.take(&response(n as u16, &whole[w[0]..w[1]], state), n as u16), Ok(last));
        }
        assert_eq!(collector.request(9, 0x1124, &mut out), Ok(None), "whole: nothing more asked");
        assert_eq!(collector.rounds(), 3);
        let record = HidRecord::find(collector.lists().unwrap()).unwrap().unwrap();
        assert_eq!((record.control, record.interrupt), (Some(0x11), Some(0x13)));
        assert_eq!(record.descriptor, Some(KEYBOARD));
        assert_eq!(record.name, Some(&b"Keyboard K1"[..]));
        assert!(record.boot_device && record.reconnect_initiate && record.virtual_cable && !record.normally_connectable);
        assert!(record.offers_keyboard());
        // An answer to a request not sent.
        assert_eq!(collector.take(&response(9, &[], &[]), 9), Err(Error::Unexpected));
    }

    #[test]
    fn a_server_cannot_keep_this_host_asking_or_keeping() {
        // Always "there is more".
        let mut collector = Collector::default();
        let mut out = [0u8; sdp::REQUEST_MAX];
        for n in 0..sdp::ROUNDS_MAX as u16 {
            collector.request(n, 0x1124, &mut out).unwrap().unwrap();
            assert_eq!(collector.take(&response(n, &[0], &[1]), n), Ok(false));
        }
        assert_eq!(collector.request(99, 0x1124, &mut out), Err(Error::TooManyRounds));
        // More than COLLECTED_MAX bytes in all.
        let mut collector = Collector::default();
        let big = vec![0u8; 3000];
        let mut result = Ok(false);
        for n in 0..4u16 {
            collector.request(n, 0x1124, &mut out).unwrap();
            result = collector.take(&response(n, &big, &[1]), n);
            if result.is_err() {
                break;
            }
        }
        assert_eq!(result, Err(Error::TooLong));
        assert_eq!(collector.lists(), None);
    }

    #[test]
    fn a_hid_record_is_read_and_its_descriptor_judged() {
        // A mouse: no keyboard.
        let mouse = answer(&[hid_record(MOUSE, 0x80)]);
        let record = HidRecord::find(&mouse).unwrap().unwrap();
        assert!(matches!(record.report(), Some(Ok(_))));
        assert!(!record.offers_keyboard());
        // A "mouse" whose subclass says keyboard, or whose descriptor
        // cannot be read: counted as a keyboard.
        assert!(HidRecord::find(&answer(&[hid_record(MOUSE, 0xC0)])).unwrap().unwrap().offers_keyboard());
        assert!(HidRecord::find(&answer(&[hid_record(&[0xA1, 0x01], 0x80)])).unwrap().unwrap().offers_keyboard());
        // A descriptor longer than the HID parser takes.
        let huge = vec![0u8; hid::report::DESCRIPTOR_MAX + 1];
        assert_eq!(HidRecord::find(&answer(&[hid_record(&huge, 0x80)])), Err(Error::TooLong));
        // A record that is not HID's, before one that is: the HID one.
        let other = seq(&[u16e(attribute::SERVICE_CLASS_ID_LIST), seq(&[uuid16(0x1101)])]);
        assert_eq!(HidRecord::find(&answer(&[other.clone()])), Ok(None));
        assert_eq!(HidRecord::find(&answer(&[other, hid_record(MOUSE, 0x80)])).unwrap().unwrap().descriptor, Some(MOUSE));
        // Wrong shapes: refused, not skipped.
        for bad in [
            seq(&[u16e(attribute::HID_BOOT_DEVICE), u8e(1)]),
            seq(&[u16e(attribute::PROTOCOL_DESCRIPTOR_LIST), u8e(1)]),
            seq(&[u16e(attribute::HID_DESCRIPTOR_LIST), seq(&[seq(&[u8e(0x22)])])]),
            seq(&[u16e(attribute::HID_DESCRIPTOR_LIST), seq(&[seq(&[u8e(0x22), text(MOUSE), u8e(0)])])]),
            seq(&[u16e(attribute::SERVICE_NAME), u8e(1)]),
            seq(&[u16e(attribute::HID_BOOT_DEVICE)]),
            seq(&[text(b"not an id"), boolean(true)]),
            seq(&[u16e(0x0009), seq(&[vec![0x48, 0]])]), // malformed inside one not read
        ] {
            assert!(HidRecord::find(&answer(&[bad.clone()])).is_err(), "{bad:?}");
        }
        assert_eq!(HidRecord::find(&[]), Ok(None));
        assert_eq!(HidRecord::find(&u8e(1)), Err(Error::Malformed), "not a sequence of records");
        assert_eq!(HidRecord::find(&[answer(&[]), u8e(1)].concat()), Err(Error::Malformed), "something after the answer");
    }
}

/// What a search lists (bt-adv-1): names a terminal may be shown,
/// a list that a flood cannot grow, what a device says it is.
mod found_tests {
    use super::{advertising, advertising_of};
    use crate::{ad, found_in, merge, Event, Found, Printable, FOUND_MAX};
    use std::format;
    use std::string::ToString;
    use std::vec::Vec;

    fn one(bytes: &[u8]) -> Found {
        found_in(&Event::parse(bytes).unwrap())[0].unwrap()
    }

    fn named(name: &[u8]) -> Vec<u8> {
        let mut data = vec![2, ad::FLAGS, 6, name.len() as u8 + 1, ad::NAME_COMPLETE];
        data.extend_from_slice(name);
        advertising([1; 6], &data, -50)
    }

    #[test]
    fn only_undirected_and_directed_advertising_is_connectable() {
        // Types: 0 ADV_IND, 1 ADV_DIRECT_IND, 2 ADV_SCAN_IND, 3
        // ADV_NONCONN_IND, 4 a scan response.
        for (kind, connectable) in [(0, true), (1, true), (2, false), (3, false), (4, false)] {
            let found = one(&advertising_of(kind, 1, [0xC1; 6], &[2, ad::FLAGS, 6], -60));
            assert_eq!(found.connectable, connectable, "type {kind}");
            assert!(found.random);
        }
    }

    #[test]
    fn a_name_is_shown_without_escapes_reordering_or_bad_bytes() {
        // ESC [2J (clear the screen), ESC ]0; (the window's title), a
        // bell, a C1 CSI.
        let name = b"\x1b[2J\x1b]0;pwned\x07Kbd\xc2\x9b";
        let shown = Printable(one(&named(name)).name()).to_string();
        assert_eq!(shown, "?[2J?]0;pwned?Kbd?");
        assert!(!shown.chars().any(|c| c.is_control()));
        // A right-to-left override making "exe.txt" of "txt.exe", and
        // the other reordering marks: each a '?'.
        let bidi = "a\u{202E}txt.exe\u{2066}\u{200F}\u{061C}\u{FEFF}b".as_bytes();
        assert_eq!(Printable(bidi).to_string(), "a?txt.exe????b");
        // Bytes that are not UTF-8, and a character cut at the end.
        assert_eq!(Printable(b"ok\xff\xfe!").to_string(), "ok??!");
        assert_eq!(Printable("é".as_bytes()).to_string(), "é");
        assert_eq!(Printable(&"é".as_bytes()[..1]).to_string(), "?");
        // At most 32 characters shown; the name kept is 32 bytes.
        let long = [b'x'; 40];
        let found = one(&named(&long));
        assert_eq!(found.name().len(), 32);
        assert_eq!(Printable(&[b'y'; 100]).to_string().len(), crate::NAME_SHOWN);
        assert_eq!(Printable("ééééééééééééééééééééééééééééééééé".as_bytes()).to_string().chars().count(), crate::NAME_SHOWN);
    }

    #[test]
    fn a_flood_of_made_up_addresses_grows_nothing_and_cannot_hide_a_near_device() {
        let mut found = [None; FOUND_MAX];
        let near = one(&named(b"Near"));
        // 10 000 advertisements, each from another random address, -90 dBm.
        for n in 0..10_000u32 {
            let mut address = [0xC0; 6];
            address[..4].copy_from_slice(&n.to_le_bytes());
            let report = one(&advertising_of(0, 1, address, &[2, ad::FLAGS, 6], -90));
            merge(&mut found, report);
        }
        assert_eq!(found.iter().flatten().count(), FOUND_MAX);
        // The device at -50 dBm takes a weak one's place.
        assert!(merge(&mut found, near).is_some());
        assert!(found.iter().flatten().any(|f| f.name() == b"Near"));
        // A weaker newcomer does not push it, or anything, out.
        let weak = one(&advertising_of(0, 1, [0xEE; 6], &[2, ad::FLAGS, 6], -100));
        assert_eq!(merge(&mut found, weak), None);
        assert_eq!(found.iter().flatten().count(), FOUND_MAX);
        // Nor does one with no RSSI known (127).
        let unknown = one(&advertising_of(0, 1, [0xEF; 6], &[2, ad::FLAGS, 6], 127));
        assert_eq!(unknown.rssi, None);
        assert_eq!(merge(&mut found, unknown), None);
    }

    #[test]
    fn a_random_address_is_not_the_public_one_with_the_same_bytes() {
        let mut found = [None; 4];
        let public = one(&advertising_of(0, 0, [5; 6], &[2, ad::FLAGS, 6], -40));
        let random = one(&advertising_of(0, 1, [5; 6], &[2, ad::FLAGS, 6], -40));
        assert!(!public.random && random.random);
        assert_eq!(merge(&mut found, public), Some(0));
        assert_eq!(merge(&mut found, random), Some(1));
    }

    #[test]
    fn what_a_device_is_comes_from_its_appearance_class_or_services() {
        let le = |data: &[u8]| one(&advertising([2; 6], data, -40));
        assert_eq!(le(&[3, ad::APPEARANCE, 0xC1, 0x03]).kind(), Some("keyboard"));
        assert_eq!(le(&[3, ad::APPEARANCE, 0xC2, 0x03]).kind(), Some("mouse"));
        assert_eq!(le(&[3, ad::APPEARANCE, 0xC4, 0x03]).kind(), Some("gamepad"));
        assert_eq!(le(&[3, ad::APPEARANCE, 0x41, 0x09]).kind(), Some("headphones"));
        assert_eq!(le(&[3, ad::APPEARANCE, 0x40, 0x00]).kind(), Some("phone"));
        // The HID service in a list of UUIDs, with the TX power.
        let hid = le(&[5, ad::UUID16_ALL, 0x0F, 0x18, 0x12, 0x18, 2, ad::TX_POWER, 0xF8]);
        assert!(hid.hid_service && hid.is_input());
        assert_eq!((hid.kind(), hid.tx_power), (Some("input device"), Some(-8)));
        assert_eq!(le(&[2, ad::FLAGS, 6]).kind(), None);
        // A UUID list of an odd length: its whole pairs read.
        assert!(le(&[4, ad::UUID16_SOME, 0x12, 0x18, 0x00]).hid_service);
        // Classes of device: peripheral keyboard, pointing, combo;
        // audio headset; computer.
        let classic = |class: u32| {
            let mut f = Found { class: Some(class), ..one(&advertising([3; 6], &[], -40)) };
            f.le = false;
            f
        };
        assert_eq!(classic(0x002540).kind(), Some("keyboard"));
        assert_eq!(classic(0x002580).kind(), Some("mouse"));
        assert_eq!(classic(0x0025C0).kind(), Some("keyboard and mouse"));
        assert_eq!(classic(0x002508).kind(), Some("gamepad"));
        assert_eq!(classic(0x240404).kind(), Some("headset"));
        assert_eq!(classic(0x00010C).kind(), Some("computer"));
        assert_eq!(format!("{}", Printable(b"")), "");
    }
}
