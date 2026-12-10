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
        [op::RESET, op::READ_LOCAL_VERSION, op::READ_LOCAL_FEATURES, op::READ_BD_ADDR, op::READ_BUFFER_SIZE, op::SET_EVENT_MASK, op::WRITE_LE_HOST_SUPPORTED, op::LE_SET_EVENT_MASK]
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

/// An LE advertising report: one device, its advertising data.
fn advertising(address: [u8; 6], data: &[u8], rssi: i8) -> Vec<u8> {
    let mut parameters = vec![ev::LE_ADVERTISING_REPORT, 1, 0, 0];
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
        sim.events.push_back(advertising(mouse, &[3, ad::APPEARANCE, 0xC2, 0x03, 6, ad::NAME_SHORT, b'M', b'o', b'u', b's', b'e'], -70));
        sim.events.push_back(advertising(keyboard, &[14, ad::NAME_COMPLETE, b'T', b'a', b'a', b'J', b' ', b'K', b'e', b'y', b'b', b'o', b'a', b'r', b'd'], -41));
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
    // goes on; the first two are kept in order, the ACL packet (no
    // connection is open) is not.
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
    use crate::l2cap::{self, code, Reassembler, Signal, Signaller};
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
    fn the_signaller_answers_echo_information_and_refuses_connections() {
        let mut payload = [0u8; 128];
        let mut at = Signal::write(code::ECHO_REQUEST, 1, b"ping", &mut payload);
        at += Signal::write(code::INFORMATION_REQUEST, 2, &[2, 0], &mut payload[at..]);
        at += Signal::write(code::CONNECTION_REQUEST, 3, &l2cap::connection_request(l2cap::PSM_HID_CONTROL, 0x0047), &mut payload[at..]);
        at += Signal::write(code::DISCONNECTION_REQUEST, 4, &[0x40, 0, 0x47, 0], &mut payload[at..]);
        at += Signal::write(0x7F, 5, &[], &mut payload[at..]);
        at += Signal::write(code::ECHO_RESPONSE, 6, &[], &mut payload[at..]);
        let mut signaller = Signaller::default();
        let mut out = [0u8; 256];
        let n = signaller.answer(&payload[..at], &mut out);
        let mut answers = Vec::new();
        Signal::each(&out[..n], |s| answers.push((s.code, s.identifier, s.data.to_vec())));
        assert_eq!(
            answers,
            [
                (code::ECHO_RESPONSE, 1, b"ping".to_vec()),
                (code::INFORMATION_RESPONSE, 2, vec![2, 0, 0, 0, 0, 0, 0, 0]),
                (code::CONNECTION_RESPONSE, 3, vec![0, 0, 0x47, 0, 2, 0, 0, 0]),
                (code::COMMAND_REJECT, 4, vec![2, 0, 0x40, 0, 0x47, 0]),
                (code::COMMAND_REJECT, 5, vec![0, 0]),
            ]
        );
        assert_eq!(signaller.refused, 1);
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
