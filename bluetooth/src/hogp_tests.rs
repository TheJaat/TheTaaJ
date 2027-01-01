//! HOGP's tests (bt-att-1): a simulated keyboard - a small GATT server
//! answering ATT requests from a table of attributes, as a peripheral's
//! stack does - and the client against it: whole discoveries, then
//! notifications in and reports out; and each way a peripheral can be
//! wrong or hostile.

use super::*;
use crate::att::{error, op, property, uuid};
use std::collections::VecDeque;

/// A keyboard (report ID 1: modifiers, a reserved byte, six keys; its
/// LEDs as output report 1) and consumer control (ID 2: one 16-bit
/// usage). 90 bytes: five pieces at a 23-byte MTU.
const MAP: &[u8] = &[
    0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x85, 0x01, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, //
    0x25, 0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02, 0x95, 0x01, 0x75, 0x08, 0x81, 0x01, 0x95, 0x05, //
    0x75, 0x01, 0x05, 0x08, 0x19, 0x01, 0x29, 0x05, 0x91, 0x02, 0x95, 0x01, 0x75, 0x03, 0x91, 0x01, //
    0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x25, 0x65, 0x05, 0x07, 0x19, 0x00, 0x29, 0x65, 0x81, 0x00, //
    0xC0, 0x05, 0x0C, 0x09, 0x01, 0xA1, 0x01, 0x85, 0x02, 0x15, 0x00, 0x26, 0xFF, 0x03, 0x19, 0x00, //
    0x2A, 0xFF, 0x03, 0x75, 0x10, 0x95, 0x01, 0x81, 0x00, 0xC0,
];

/// The same keyboard without report IDs or consumer control.
const MAP_NO_IDS: &[u8] = &[
    0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, 0x25, 0x01, //
    0x75, 0x01, 0x95, 0x08, 0x81, 0x02, 0x95, 0x01, 0x75, 0x08, 0x81, 0x01, 0x95, 0x06, 0x75, 0x08, //
    0x15, 0x00, 0x25, 0x65, 0x05, 0x07, 0x19, 0x00, 0x29, 0x65, 0x81, 0x00, 0xC0,
];

#[derive(Clone)]
struct Attribute {
    handle: u16,
    kind: Uuid,
    value: Vec<u8>,
    /// Read or written only on a link this secure.
    secure: bool,
}

/// What the server answers a PDU with: a hook may take a request first
/// (a hostile server's own answer), else the table answers.
type Hook = Box<dyn FnMut(&[u8], &Server) -> Option<Vec<u8>>>;

struct Server {
    table: Vec<Attribute>,
    /// Its own MTU, and the one agreed (23 until exchanged).
    mtu: u16,
    agreed: u16,
    /// The link's security, and what `secure` attributes need.
    link: Security,
    needs: Security,
    /// Exchange MTU answered "not supported", as some old stacks do.
    no_mtu: bool,
    /// A Read Blob at the value's end answered "not long" rather than
    /// with nothing.
    not_long: bool,
    requests: Vec<Vec<u8>>,
    commands: Vec<Vec<u8>>,
    confirmations: u32,
}

fn short(value: u16) -> Uuid {
    Uuid::short(value)
}

fn le(v: u16) -> [u8; 2] {
    v.to_le_bytes()
}

impl Server {
    fn new(table: Vec<Attribute>) -> Server {
        Server {
            table,
            mtu: 23,
            agreed: 23,
            link: Security::None,
            needs: Security::Encrypted,
            no_mtu: false,
            not_long: false,
            requests: Vec::new(),
            commands: Vec::new(),
            confirmations: 0,
        }
    }

    fn get(&self, handle: u16) -> &Attribute {
        self.table.iter().find(|a| a.handle == handle).unwrap()
    }

    fn set(&mut self, handle: u16, value: &[u8]) {
        self.table.iter_mut().find(|a| a.handle == handle).unwrap().value = value.to_vec();
    }

    fn error(request: u8, handle: u16, code: u8) -> Vec<u8> {
        let [a, b] = le(handle);
        vec![op::ERROR_RESPONSE, request, a, b, code]
    }

    /// Whether the link may reach `a`; else the error to answer with.
    fn denied(&self, a: &Attribute) -> Option<u8> {
        if !a.secure || self.link >= self.needs {
            return None;
        }
        Some(if self.needs == Security::Authenticated && self.link >= Security::Encrypted {
            error::INSUFFICIENT_AUTHENTICATION
        } else {
            error::INSUFFICIENT_ENCRYPTION
        })
    }

    fn answer(&mut self, pdu: &[u8]) -> Option<Vec<u8>> {
        let mtu = usize::from(self.agreed);
        let opcode = pdu[0];
        let h = |at: usize| u16::from_le_bytes([pdu[at], pdu[at + 1]]);
        match opcode {
            op::EXCHANGE_MTU_REQUEST => {
                self.requests.push(pdu.to_vec());
                if self.no_mtu {
                    return Some(Server::error(opcode, 0, error::REQUEST_NOT_SUPPORTED));
                }
                self.agreed = h(1).min(self.mtu).max(23);
                let [a, b] = le(self.mtu);
                Some(vec![op::EXCHANGE_MTU_RESPONSE, a, b])
            }
            op::READ_BY_GROUP_TYPE_REQUEST | op::READ_BY_TYPE_REQUEST | op::FIND_INFORMATION_REQUEST => {
                self.requests.push(pdu.to_vec());
                let (start, end) = (h(1), h(3));
                let kind = if opcode == op::FIND_INFORMATION_REQUEST { None } else { Some(short(h(5))) };
                let found: Vec<&Attribute> =
                    self.table.iter().filter(|a| a.handle >= start && a.handle <= end && kind.map_or(true, |k| a.kind == k)).collect();
                let Some(first) = found.first() else { return Some(Server::error(opcode, start, error::ATTRIBUTE_NOT_FOUND)) };
                if let Some(code) = (opcode == op::READ_BY_TYPE_REQUEST).then(|| self.denied(first)).flatten() {
                    return Some(Server::error(opcode, first.handle, code));
                }
                let entry = |a: &Attribute| -> Vec<u8> {
                    let mut e = le(a.handle).to_vec();
                    match opcode {
                        op::READ_BY_GROUP_TYPE_REQUEST => {
                            // The group ends before the next service.
                            let next = self.table.iter().find(|b| b.handle > a.handle && b.kind == a.kind);
                            e.extend_from_slice(&le(next.map_or(0xFFFF, |b| b.handle - 1)));
                            e.extend_from_slice(&a.value);
                        }
                        op::READ_BY_TYPE_REQUEST => {
                            e.extend_from_slice(&a.value[..a.value.len().min(mtu - 4)]);
                        }
                        _ => match a.kind.as_short() {
                            Some(s) => e.extend_from_slice(&le(s)),
                            None => e.extend_from_slice(&a.kind.0),
                        },
                    }
                    e
                };
                let first = entry(first);
                let width = first.len();
                let mut rsp = vec![opcode + 1];
                rsp.push(if opcode == op::FIND_INFORMATION_REQUEST { if width == 4 { 1 } else { 2 } } else { width as u8 });
                for a in found {
                    let e = entry(a);
                    if e.len() != width || rsp.len() + width > mtu {
                        break;
                    }
                    rsp.extend_from_slice(&e);
                }
                Some(rsp)
            }
            op::READ_REQUEST | op::READ_BLOB_REQUEST => {
                self.requests.push(pdu.to_vec());
                let handle = h(1);
                let Some(a) = self.table.iter().find(|a| a.handle == handle) else {
                    return Some(Server::error(opcode, handle, error::INVALID_HANDLE));
                };
                if let Some(code) = self.denied(a) {
                    return Some(Server::error(opcode, handle, code));
                }
                let offset = if opcode == op::READ_BLOB_REQUEST { usize::from(h(3)) } else { 0 };
                if offset > a.value.len() {
                    return Some(Server::error(opcode, handle, error::INVALID_OFFSET));
                }
                if offset == a.value.len() && offset > 0 && self.not_long {
                    return Some(Server::error(opcode, handle, error::ATTRIBUTE_NOT_LONG));
                }
                let mut rsp = vec![opcode + 1];
                rsp.extend_from_slice(&a.value[offset..a.value.len().min(offset + mtu - 1)]);
                Some(rsp)
            }
            op::WRITE_REQUEST | op::WRITE_COMMAND => {
                let handle = h(1);
                if opcode == op::WRITE_COMMAND {
                    self.commands.push(pdu.to_vec());
                } else {
                    self.requests.push(pdu.to_vec());
                }
                let Some(a) = self.table.iter().find(|a| a.handle == handle) else {
                    return (opcode == op::WRITE_REQUEST).then(|| Server::error(opcode, handle, error::INVALID_HANDLE));
                };
                if let Some(code) = self.denied(a) {
                    return (opcode == op::WRITE_REQUEST).then(|| Server::error(opcode, handle, code));
                }
                self.set(handle, &pdu[3..]);
                (opcode == op::WRITE_REQUEST).then(|| vec![op::WRITE_RESPONSE])
            }
            op::HANDLE_VALUE_CONFIRMATION => {
                self.confirmations += 1;
                None
            }
            _ => Some(Server::error(opcode, 0, error::REQUEST_NOT_SUPPORTED)),
        }
    }
}

/// A table's builder: handles one after another.
struct Table {
    attributes: Vec<Attribute>,
}

impl Table {
    fn new() -> Table {
        Table { attributes: Vec::new() }
    }
    fn next(&self) -> u16 {
        self.attributes.len() as u16 + 1
    }
    fn add(&mut self, kind: Uuid, value: &[u8], secure: bool) -> u16 {
        let handle = self.next();
        self.attributes.push(Attribute { handle, kind, value: value.to_vec(), secure });
        handle
    }
    fn service(&mut self, kind: u16) -> u16 {
        self.add(short(uuid::PRIMARY_SERVICE), &le(kind), false)
    }
    /// A characteristic: its declaration, its value; the value's handle.
    fn characteristic(&mut self, kind: u16, properties: u8, value: &[u8], secure: bool) -> u16 {
        let handle = self.next();
        let mut declaration = vec![properties];
        declaration.extend_from_slice(&le(handle + 1));
        declaration.extend_from_slice(&le(kind));
        self.add(short(uuid::CHARACTERISTIC), &declaration, false);
        self.add(short(kind), value, secure)
    }
    fn descriptor(&mut self, kind: u16, value: &[u8], secure: bool) -> u16 {
        self.add(short(kind), value, secure)
    }
}

/// The keyboard's handles, as `keyboard` lays them out.
struct Handles {
    battery: u16,
    map: u16,
    protocol: u16,
    input1: u16,
    cccd1: u16,
    input2: u16,
    cccd2: u16,
    output: u16,
    boot_input: u16,
    boot_cccd: u16,
    boot_output: u16,
}

#[derive(Clone, Copy)]
struct Shape {
    map: Option<&'static [u8]>,
    ids: (u8, u8),
    /// The HID service's attributes read and written only encrypted.
    secure: bool,
    output_properties: u8,
    information: &'static [u8],
}

const KEYBOARD: Shape = Shape {
    map: Some(MAP),
    ids: (1, 2),
    secure: true,
    output_properties: property::READ | property::WRITE | property::WRITE_WITHOUT_RESPONSE,
    information: &[0x11, 0x01, 0x00, 0x02],
};

/// A keyboard's GATT table: GAP, Battery, a 128-bit vendor service,
/// HID (its information, map, protocol mode, two input reports and an
/// output report, the boot keyboard's input and output), Device
/// Information.
fn keyboard(shape: Shape) -> (Server, Handles) {
    let s = shape.secure;
    let mut t = Table::new();
    t.service(0x1800);
    t.characteristic(0x2A00, property::READ, b"Keyboard", false);
    t.service(uuid::BATTERY);
    let battery = t.characteristic(0x2A19, property::READ | property::NOTIFY, &[100], false);
    t.descriptor(uuid::CLIENT_CHARACTERISTIC_CONFIGURATION, &[0, 0], false);
    // A vendor's service and characteristic, with 128-bit UUIDs.
    let vendor = [0x9E, 0xCA, 0xDC, 0x24, 0x0E, 0xE5, 0xA9, 0xE0, 0x93, 0xF3, 0xA3, 0xB5, 0x01, 0x00, 0x40, 0x6E];
    t.add(short(uuid::PRIMARY_SERVICE), &vendor, false);
    let handle = t.next();
    let mut declaration = vec![property::READ];
    declaration.extend_from_slice(&le(handle + 1));
    declaration.extend_from_slice(&vendor);
    t.add(short(uuid::CHARACTERISTIC), &declaration, false);
    t.add(Uuid(vendor), &[1, 2, 3], false);
    t.service(uuid::HUMAN_INTERFACE_DEVICE);
    t.characteristic(uuid::HID_INFORMATION, property::READ, shape.information, false);
    let map = match shape.map {
        Some(map) => t.characteristic(uuid::REPORT_MAP, property::READ, map, s),
        None => 0,
    };
    let protocol = t.characteristic(uuid::PROTOCOL_MODE, property::READ | property::WRITE_WITHOUT_RESPONSE, &[1], false);
    let notify = property::READ | property::NOTIFY;
    let input1 = t.characteristic(uuid::REPORT, notify, &[0; 8], s);
    let cccd1 = t.descriptor(uuid::CLIENT_CHARACTERISTIC_CONFIGURATION, &[0, 0], s);
    t.descriptor(uuid::REPORT_REFERENCE, &[shape.ids.0, 1], s);
    let input2 = t.characteristic(uuid::REPORT, notify, &[0; 2], s);
    t.descriptor(uuid::REPORT_REFERENCE, &[shape.ids.1, 1], s);
    let cccd2 = t.descriptor(uuid::CLIENT_CHARACTERISTIC_CONFIGURATION, &[0, 0], s);
    let output = t.characteristic(uuid::REPORT, shape.output_properties, &[0], s);
    t.descriptor(uuid::REPORT_REFERENCE, &[shape.ids.0, 2], s);
    let boot_input = t.characteristic(uuid::BOOT_KEYBOARD_INPUT, notify, &[0; 8], s);
    let boot_cccd = t.descriptor(uuid::CLIENT_CHARACTERISTIC_CONFIGURATION, &[0, 0], s);
    let boot_output = t.characteristic(uuid::BOOT_KEYBOARD_OUTPUT, property::READ | property::WRITE | property::WRITE_WITHOUT_RESPONSE, &[0], s);
    t.service(uuid::DEVICE_INFORMATION);
    t.characteristic(0x2A50, property::READ, &[2, 0x6D, 0x04, 0x01, 0x00, 0x01, 0x00], false);
    let handles = Handles { battery, map, protocol, input1, cccd1, input2, cccd2, output, boot_input, boot_cccd, boot_output };
    (Server::new(t.attributes), handles)
}

#[derive(Debug, PartialEq, Eq, Clone)]
enum Event {
    Needs(Security),
    Ready { map: Vec<u8>, has_ids: bool, boot: bool, information: Option<Information> },
    Report(Vec<u8>),
    Failed(Failure),
}

/// A client and a server, the PDUs passed between them.
struct Run {
    client: Client,
    server: Server,
    hook: Option<Hook>,
    now: u64,
    to_server: VecDeque<Vec<u8>>,
    sent: Vec<Vec<u8>>,
    events: Vec<Event>,
}

fn record<'a>(to: &'a mut VecDeque<Vec<u8>>, sent: &'a mut Vec<Vec<u8>>, events: &'a mut Vec<Event>) -> impl FnMut(Out) + 'a {
    move |out| match out {
        Out::Send(pdu) => {
            assert!(!pdu.is_empty());
            to.push_back(pdu.to_vec());
            sent.push(pdu.to_vec());
        }
        Out::NeedsSecurity(s) => events.push(Event::Needs(s)),
        Out::Ready(k) => {
            events.push(Event::Ready { map: k.report_map.to_vec(), has_ids: k.has_ids, boot: k.boot, information: k.information })
        }
        Out::Report(r) => events.push(Event::Report(r.to_vec())),
        Out::Failed(f) => events.push(Event::Failed(f)),
    }
}

impl Run {
    fn new(server: Server, mtu: u16, needs: Security, security: Security) -> Run {
        let mut server = server;
        server.link = security;
        let client = Client::new(Config { mtu, needs }, security);
        Run { client, server, hook: None, now: 0, to_server: VecDeque::new(), sent: Vec::new(), events: Vec::new() }
    }

    /// Calls the client with an `out` that records what it says.
    fn call<R>(&mut self, f: impl FnOnce(&mut Client, u64, &mut dyn FnMut(Out)) -> R) -> R {
        let Run { client, to_server, sent, events, now, .. } = self;
        let mut out = record(to_server, sent, events);
        f(client, *now, &mut out)
    }

    fn start(&mut self) {
        self.call(|c, now, out| c.start(now, out));
        self.pump();
    }

    fn deliver(&mut self, pdu: &[u8]) {
        self.call(|c, now, out| c.receive(pdu, now, out));
    }

    /// Passes the PDUs until neither side has more (bounded).
    fn pump(&mut self) {
        for _ in 0..100_000 {
            let Some(pdu) = self.to_server.pop_front() else { return };
            self.now += 1;
            let answer = match self.hook.as_mut().and_then(|hook| hook(&pdu, &self.server)) {
                Some(a) => Some(a),
                None => self.server.answer(&pdu),
            };
            if let Some(answer) = answer {
                self.deliver(&answer);
            }
        }
        panic!("the PDUs never stopped");
    }

    fn security(&mut self, s: Security) {
        self.server.link = s;
        self.call(|c, now, out| c.security(s, now, out));
        self.pump();
    }

    fn notify(&mut self, handle: u16, value: &[u8]) {
        let mut pdu = vec![op::HANDLE_VALUE_NOTIFICATION];
        pdu.extend_from_slice(&le(handle));
        pdu.extend_from_slice(value);
        self.deliver(&pdu);
    }

    fn output(&mut self, id: u8, data: &[u8]) -> bool {
        let sent = self.call(|c, now, out| c.output(id, data, now, out));
        self.pump();
        sent
    }

    fn take(&mut self) -> Vec<Event> {
        core::mem::take(&mut self.events)
    }

    fn sent_with(&self, opcode: u8) -> usize {
        self.sent.iter().filter(|p| p[0] == opcode).count()
    }
}

fn ready(map: &[u8], has_ids: bool) -> Event {
    Event::Ready { map: map.to_vec(), has_ids, boot: false, information: Some(Information { version: 0x0111, country: 0, flags: 2 }) }
}

#[test]
fn a_keyboard_is_discovered_and_types() {
    let (server, h) = keyboard(KEYBOARD);
    let mut run = Run::new(server, 23, Security::Authenticated, Security::Authenticated);
    run.start();
    assert_eq!(run.take(), vec![ready(MAP, true)]);
    assert!(run.client.is_ready());
    assert_eq!(run.client.mtu(), 23);
    // The map took a Read and four Read Blobs (90 bytes, 22 at a time).
    assert_eq!(run.sent_with(op::READ_BLOB_REQUEST), 4);
    assert_eq!(run.client.report_map(), MAP);
    // Both input reports' notifications on; the boot keyboard's not.
    assert_eq!(run.server.get(h.cccd1).value, [1, 0]);
    assert_eq!(run.server.get(h.cccd2).value, [1, 0]);
    assert_eq!(run.server.get(h.boot_cccd).value, [0, 0]);
    // Report protocol, written without response.
    let [a, b] = le(h.protocol);
    assert_eq!(run.server.commands, vec![vec![op::WRITE_COMMAND, a, b, 1]]);
    // A key: 'a' pressed with Left Shift; then a volume key.
    run.notify(h.input1, &[0x02, 0, 0x04, 0, 0, 0, 0, 0]);
    run.notify(h.input2, &[0xE9, 0x00]);
    assert_eq!(run.take(), vec![Event::Report(vec![1, 0x02, 0, 0x04, 0, 0, 0, 0, 0]), Event::Report(vec![2, 0xE9, 0x00])]);
    // The report out is what the map describes: Left Shift and 'a'.
    let d = hid::report::Descriptor::parse(MAP).unwrap();
    let shift = d.fields().iter().find(|f| f.usage == hid::report::usage(0x07, 0xE1)).unwrap();
    assert_eq!(shift.value(&[1, 0x02, 0, 0x04, 0, 0, 0, 0, 0], d.has_ids), Some(1));
    assert_eq!(run.client.counts(), Counts::default());
}

#[test]
fn a_large_mtu_reads_the_map_whole() {
    let (mut server, _) = keyboard(KEYBOARD);
    server.mtu = 185;
    let mut run = Run::new(server, 247, Security::Authenticated, Security::Authenticated);
    run.start();
    assert_eq!(run.take(), vec![ready(MAP, true)]);
    assert_eq!(run.client.mtu(), 185);
    assert_eq!(run.sent[0], [op::EXCHANGE_MTU_REQUEST, 247, 0]);
    assert_eq!(run.sent_with(op::READ_BLOB_REQUEST), 0);
}

#[test]
fn the_mtu_at_its_edges() {
    // A peer that says less than 23 gets 23; one that says the most, ours.
    for (theirs, ours, agreed) in [(10, 247, 23), (0xFFFF, 247, 247), (517, 2000, 247), (517, 0, 23)] {
        let (mut server, _) = keyboard(KEYBOARD);
        server.mtu = theirs;
        let mut run = Run::new(server, ours, Security::Authenticated, Security::Authenticated);
        run.start();
        assert_eq!(run.client.mtu(), agreed, "{theirs} {ours}");
        // (The fake agrees at least 23 too, and the client sends within it.)
        assert!(run.client.is_ready(), "{theirs} {ours}: {:?}", run.events);
    }
    // A server without Exchange MTU: 23, and on.
    let (mut server, _) = keyboard(KEYBOARD);
    server.no_mtu = true;
    let mut run = Run::new(server, 247, Security::Authenticated, Security::Authenticated);
    run.start();
    assert_eq!(run.take(), vec![ready(MAP, true)]);
    assert_eq!(run.client.mtu(), 23);
}

#[test]
fn a_map_of_whole_pieces_ends_on_an_empty_one_or_not_long() {
    // 88 bytes: four whole pieces of 22, then nothing is left.
    // The keyboard's collection, then a consumer collection of 23 bytes.
    let mut whole = MAP[..65].to_vec();
    whole.extend_from_slice(&[0x05, 0x0C, 0x09, 0x01, 0xA1, 0x01, 0x85, 0x02, 0x15, 0x00, 0x25, 0x01, 0x75, 0x08, 0x95, 0x02, 0x81, 0x00, 0x09, 0x02, 0x81, 0x00, 0xC0]);
    assert_eq!(whole.len(), 88);
    hid::report::Descriptor::parse(&whole).unwrap();
    let whole: &'static [u8] = Box::leak(whole.into_boxed_slice());
    for not_long in [false, true] {
        let (mut server, _) = keyboard(Shape { map: Some(whole), ..KEYBOARD });
        server.not_long = not_long;
        let mut run = Run::new(server, 23, Security::Authenticated, Security::Authenticated);
        run.start();
        assert_eq!(run.take(), vec![ready(whole, true)], "not long: {not_long}");
        assert_eq!(run.sent_with(op::READ_BLOB_REQUEST), 4);
    }
}

#[test]
fn encryption_wanted_then_given() {
    let (server, h) = keyboard(KEYBOARD);
    let mut run = Run::new(server, 23, Security::Encrypted, Security::None);
    run.start();
    // The map's Read is refused: pairing is asked for, nothing more sent.
    assert_eq!(run.take(), vec![Event::Needs(Security::Encrypted)]);
    let asked = run.sent.len();
    assert_eq!(run.sent.last().unwrap()[0], op::READ_REQUEST);
    assert_eq!(run.sent_with(op::WRITE_REQUEST), 0);
    // A security short of it: still waiting.
    run.notify(h.input1, &[0; 8]);
    assert_eq!(run.sent.len(), asked);
    run.security(Security::Encrypted);
    // The same Read asked again, and on.
    assert_eq!(run.sent[asked], run.sent[asked - 1]);
    assert_eq!(run.take(), vec![ready(MAP, true)]);
    run.notify(h.input1, &[0, 0, 0x05, 0, 0, 0, 0, 0]);
    assert_eq!(run.take(), vec![Event::Report(vec![1, 0, 0, 0x05, 0, 0, 0, 0, 0])]);
}

#[test]
fn no_notification_is_enabled_on_a_link_short_of_its_needs() {
    // A careless keyboard that lets anything be read and written.
    let (server, h) = keyboard(Shape { secure: false, ..KEYBOARD });
    let mut run = Run::new(server, 23, Security::Authenticated, Security::None);
    run.start();
    assert_eq!(run.take(), vec![Event::Needs(Security::Authenticated)]);
    assert_eq!(run.sent_with(op::WRITE_REQUEST), 0, "no CCCD written");
    assert!(run.server.commands.is_empty(), "nor the protocol mode");
    assert_eq!(run.server.get(h.cccd1).value, [0, 0]);
    // Encrypted without authentication is not enough for it.
    run.security(Security::Encrypted);
    assert_eq!(run.sent_with(op::WRITE_REQUEST), 0);
    assert!(run.take().is_empty());
    run.notify(h.input1, &[0; 8]);
    assert!(run.take().is_empty());
    assert_eq!(run.client.counts().unknown, 1);
    run.security(Security::Authenticated);
    assert_eq!(run.take(), vec![ready(MAP, true)]);
    // The link's security lost: reports are dropped till it is back.
    run.security(Security::Encrypted);
    run.notify(h.input1, &[0; 8]);
    assert!(run.take().is_empty());
    assert_eq!(run.client.counts().insecure, 1);
    assert!(!run.output(1, &[1]), "nor are LEDs written");
    run.security(Security::Authenticated);
    run.notify(h.input1, &[0; 8]);
    assert_eq!(run.take().len(), 1);
}

#[test]
fn a_peer_still_refusing_at_the_most_is_failed() {
    // A server that wants authentication of a link that has it: a liar,
    // or a link the host thinks better than it is. Not asked forever.
    let (mut server, _) = keyboard(KEYBOARD);
    server.needs = Security::Authenticated;
    let mut run = Run::new(server, 23, Security::Encrypted, Security::Encrypted);
    run.start();
    assert_eq!(run.take(), vec![Event::Needs(Security::Authenticated)]);
    run.hook = Some(Box::new(|pdu, _| (pdu[0] == op::READ_REQUEST).then(|| Server::error(pdu[0], 1, error::INSUFFICIENT_AUTHENTICATION))));
    run.security(Security::Authenticated);
    assert_eq!(run.take(), vec![Event::Failed(Failure::Insecure)]);
    assert!(run.client.is_over());
    // Encryption wanted where it is: an authenticated key is asked for.
    let (server, _) = keyboard(KEYBOARD);
    let mut run = Run::new(server, 23, Security::Encrypted, Security::Encrypted);
    run.hook = Some(Box::new(|pdu, _| (pdu[0] == op::READ_REQUEST).then(|| Server::error(pdu[0], 1, error::INSUFFICIENT_ENCRYPTION))));
    run.start();
    assert_eq!(run.take(), vec![Event::Needs(Security::Authenticated)]);
}

#[test]
fn notifications_of_handles_not_discovered_are_dropped() {
    let (server, h) = keyboard(KEYBOARD);
    let mut run = Run::new(server, 23, Security::Authenticated, Security::Authenticated);
    // Before discovery: nothing is known.
    run.notify(h.input1, &[0; 8]);
    run.start();
    run.take();
    for handle in [h.battery, 0x0500, 0, h.output, h.boot_input, h.cccd1, h.map] {
        run.notify(handle, &[0; 8]);
    }
    assert!(run.take().is_empty());
    assert_eq!(run.client.counts().unknown, 8);
    assert!(!run.client.is_over(), "only dropped");
}

#[test]
fn an_indication_is_confirmed() {
    let (server, h) = keyboard(KEYBOARD);
    let mut run = Run::new(server, 23, Security::Authenticated, Security::Authenticated);
    run.start();
    run.take();
    let [a, b] = le(h.input2);
    run.deliver(&[op::HANDLE_VALUE_INDICATION, a, b, 0xCD, 0x00]);
    let [x, y] = le(h.battery);
    run.deliver(&[op::HANDLE_VALUE_INDICATION, x, y, 50]);
    run.pump();
    assert_eq!(run.server.confirmations, 2, "the battery's too, though it is dropped");
    assert_eq!(run.take(), vec![Event::Report(vec![2, 0xCD, 0])]);
}

#[test]
fn a_map_without_ids_gives_reports_without_them() {
    let (server, h) = keyboard(Shape { map: Some(MAP_NO_IDS), ids: (0, 0), ..KEYBOARD });
    let mut run = Run::new(server, 23, Security::Authenticated, Security::Authenticated);
    run.start();
    assert_eq!(run.take(), vec![ready(MAP_NO_IDS, false)]);
    run.notify(h.input1, &[0, 0, 0x04, 0, 0, 0, 0, 0]);
    assert_eq!(run.take(), vec![Event::Report(vec![0, 0, 0x04, 0, 0, 0, 0, 0])]);
    // ID 0 in a map that uses IDs is no report it describes.
    let (server, h) = keyboard(Shape { ids: (0, 2), ..KEYBOARD });
    let mut run = Run::new(server, 23, Security::Authenticated, Security::Authenticated);
    run.start();
    assert_eq!(run.take(), vec![ready(MAP, true)]);
    assert_eq!(run.server.get(h.cccd1).value, [0, 0]);
    assert_eq!(run.server.get(h.cccd2).value, [1, 0]);
}

#[test]
fn without_a_report_map_the_boot_keyboard() {
    let (server, h) = keyboard(Shape { map: None, ..KEYBOARD });
    let mut run = Run::new(server, 23, Security::Authenticated, Security::Authenticated);
    run.start();
    assert_eq!(run.take(), vec![Event::Ready { map: vec![], has_ids: false, boot: true, information: Some(Information { version: 0x0111, country: 0, flags: 2 }) }]);
    assert_eq!(run.server.get(h.boot_cccd).value, [1, 0]);
    assert_eq!(run.server.get(h.cccd1).value, [0, 0]);
    let [a, b] = le(h.protocol);
    assert_eq!(run.server.commands, vec![vec![op::WRITE_COMMAND, a, b, 0]], "boot protocol");
    run.notify(h.boot_input, &[0, 0, 0x04, 0, 0, 0, 0, 0]);
    run.notify(h.input1, &[0; 8]);
    assert_eq!(run.take(), vec![Event::Report(vec![0, 0, 0x04, 0, 0, 0, 0, 0])]);
    assert!(run.output(7, &[0x02]));
    let [a, b] = le(h.boot_output);
    assert_eq!(run.server.commands.last().unwrap(), &vec![op::WRITE_COMMAND, a, b, 0x02]);
    // A map that cannot be read at all (not for security): boot too.
    let (server, h) = keyboard(KEYBOARD);
    let mut run = Run::new(server, 23, Security::Authenticated, Security::Authenticated);
    let map = h.map;
    run.hook = Some(Box::new(move |pdu, _| {
        (pdu[0] == op::READ_REQUEST && pdu[1..3] == le(map)).then(|| Server::error(pdu[0], map, error::READ_NOT_PERMITTED))
    }));
    run.start();
    assert!(matches!(run.take()[..], [Event::Ready { boot: true, .. }]));
}

#[test]
fn leds_are_written_to_the_output_report() {
    let (server, h) = keyboard(KEYBOARD);
    let mut run = Run::new(server, 23, Security::Authenticated, Security::Authenticated);
    assert!(!run.output(1, &[0x02]), "not before ready");
    run.start();
    assert!(run.output(1, &[0x02]));
    let [a, b] = le(h.output);
    assert_eq!(run.server.commands.last().unwrap(), &vec![op::WRITE_COMMAND, a, b, 0x02]);
    assert!(!run.output(2, &[0x02]), "2 is an input report");
    assert!(!run.output(9, &[0x02]), "no such report");
    assert!(!run.output(1, &[0; 21]), "past the MTU");
    assert!(run.output(1, &[0; 20]));

    // Only Write Request: one at a time, the latest kept.
    let (server, h) = keyboard(Shape { output_properties: property::READ | property::WRITE, ..KEYBOARD });
    let mut run = Run::new(server, 23, Security::Authenticated, Security::Authenticated);
    run.start();
    assert!(run.call(|c, _, out| c.output(1, &[1], 0, out)));
    assert!(run.call(|c, _, out| c.output(1, &[2], 0, out)));
    assert!(run.call(|c, _, out| c.output(1, &[3], 0, out)));
    run.pump();
    let [a, b] = le(h.output);
    let writes: Vec<_> = run.server.requests.iter().filter(|p| p[0] == op::WRITE_REQUEST && p[1..3] == [a, b]).cloned().collect();
    assert_eq!(writes, vec![vec![op::WRITE_REQUEST, a, b, 1], vec![op::WRITE_REQUEST, a, b, 3]]);
    assert_eq!(run.server.get(h.output).value, [3]);
    // Refused: counted, not fatal.
    run.server.link = Security::None;
    assert!(run.output(1, &[4]));
    assert_eq!(run.client.counts().refused, 1);
    assert!(!run.client.is_over());
}

#[test]
fn error_responses_that_end_discovery() {
    let refuse = |request: u8, code: u8| -> Hook { Box::new(move |pdu, _| (pdu[0] == request).then(|| Server::error(request, 1, code))) };
    for (request, code, failure) in [
        (op::READ_BY_GROUP_TYPE_REQUEST, error::REQUEST_NOT_SUPPORTED, Failure::Refused { request: 0x10, code: 6 }),
        (op::READ_BY_TYPE_REQUEST, error::UNLIKELY, Failure::Refused { request: 0x08, code: 0x0E }),
        (op::FIND_INFORMATION_REQUEST, error::INVALID_HANDLE, Failure::Refused { request: 0x04, code: 1 }),
        (op::WRITE_REQUEST, error::WRITE_NOT_PERMITTED, Failure::Refused { request: 0x12, code: 3 }),
        (op::READ_BLOB_REQUEST, error::READ_NOT_PERMITTED, Failure::Refused { request: 0x0C, code: 2 }),
        // Characteristics not found at all: no Report Map, no boot input.
        (op::READ_BY_TYPE_REQUEST, error::ATTRIBUTE_NOT_FOUND, Failure::NotHid),
    ] {
        let (server, _) = keyboard(KEYBOARD);
        let mut run = Run::new(server, 23, Security::Authenticated, Security::Authenticated);
        run.hook = Some(refuse(request, code));
        run.start();
        assert_eq!(run.take(), vec![Event::Failed(failure)], "{request:02x} {code:02x}");
        let sent = run.sent.len();
        run.notify(4, &[0]);
        run.deliver(&[op::ERROR_RESPONSE, 0x0A, 1, 0, 1]);
        assert_eq!(run.sent.len(), sent, "over: nothing more");
        assert!(run.take().is_empty());
    }
    // References and HID Information that cannot be read: skipped.
    let (server, _) = keyboard(KEYBOARD);
    let mut run = Run::new(server, 23, Security::Authenticated, Security::Authenticated);
    run.hook = Some(Box::new(|pdu, s| {
        let handle = u16::from_le_bytes([pdu[1], pdu[2]]);
        let skip = pdu[0] == op::READ_REQUEST
            && matches!(s.get(handle).kind.as_short(), Some(uuid::HID_INFORMATION) | Some(uuid::REPORT_REFERENCE))
            && s.get(handle).value != [2, 1];
        skip.then(|| Server::error(pdu[0], handle, error::READ_NOT_PERMITTED))
    }));
    run.start();
    assert_eq!(run.take(), vec![Event::Ready { map: MAP.to_vec(), has_ids: true, boot: false, information: None }]);
    assert_eq!(run.client.counts().skipped, 2, "input 1 and the output report");
}

#[test]
fn no_hid_service_or_no_input() {
    let mut t = Table::new();
    t.service(0x1800);
    t.characteristic(0x2A00, property::READ, b"Mouse?", false);
    t.service(uuid::BATTERY);
    let mut run = Run::new(Server::new(t.attributes), 23, Security::Authenticated, Security::Authenticated);
    run.start();
    assert_eq!(run.take(), vec![Event::Failed(Failure::NotHid)]);
    // A HID service whose reports are all output: nothing to enable.
    let mut t = Table::new();
    t.service(uuid::HUMAN_INTERFACE_DEVICE);
    t.characteristic(uuid::REPORT_MAP, property::READ, MAP, false);
    t.characteristic(uuid::REPORT, property::READ | property::WRITE, &[0], false);
    t.descriptor(uuid::REPORT_REFERENCE, &[1, 2], false);
    let mut run = Run::new(Server::new(t.attributes), 23, Security::Authenticated, Security::Authenticated);
    run.start();
    assert_eq!(run.take(), vec![Event::Failed(Failure::NoInput)]);
}

#[test]
fn a_report_map_too_long_or_unreadable_fails() {
    let long: &'static [u8] = Box::leak(vec![0x0A; REPORT_MAP_MAX + 1].into_boxed_slice());
    let (mut server, _) = keyboard(Shape { map: Some(long), ..KEYBOARD });
    server.mtu = 247;
    let mut run = Run::new(server, 247, Security::Authenticated, Security::Authenticated);
    run.start();
    assert_eq!(run.take(), vec![Event::Failed(Failure::TooLong)]);
    // Exactly the bound is taken (and then read by the parser).
    let most: &'static [u8] = Box::leak(vec![0x0A; REPORT_MAP_MAX].into_boxed_slice());
    let (mut server, _) = keyboard(Shape { map: Some(most), ..KEYBOARD });
    server.mtu = 247;
    let mut run = Run::new(server, 247, Security::Authenticated, Security::Authenticated);
    run.start();
    assert_eq!(run.take(), vec![Event::Failed(Failure::ReportMap)], "4096 bytes read; three-byte items, the last cut short");
    assert_eq!(run.client.report_map().len(), REPORT_MAP_MAX);
    // A map the HID parser refuses.
    let (server, _) = keyboard(Shape { map: Some(&[0xC0]), ..KEYBOARD });
    let mut run = Run::new(server, 23, Security::Authenticated, Security::Authenticated);
    run.start();
    assert_eq!(run.take(), vec![Event::Failed(Failure::ReportMap)]);
}

#[test]
fn wrong_lengths_end_it() {
    let start = || {
        let (server, _) = keyboard(KEYBOARD);
        let mut run = Run::new(server, 23, Security::Authenticated, Security::Authenticated);
        run.call(|c, _, out| c.start(0, out));
        run.to_server.clear();
        run
    };
    for pdu in [&[0x03, 0x17][..], &[0x03, 0x17, 0, 0], &[0x01, 0x02, 0, 0], &[0x01], &[]] {
        let mut run = start();
        run.deliver(pdu);
        assert_eq!(run.take(), vec![Event::Failed(Failure::Malformed)], "{pdu:02x?}");
    }
    // A primary service of 5 bytes (no UUID is 1 byte).
    let mut run = start();
    run.deliver(&[0x03, 23, 0]);
    run.deliver(&[0x11, 5, 1, 0, 5, 0, 0x00]);
    assert_eq!(run.take(), vec![Event::Failed(Failure::Malformed)]);
    // A characteristic declaration of a width neither 7 nor 21.
    let (server, _) = keyboard(KEYBOARD);
    let mut run = Run::new(server, 23, Security::Authenticated, Security::Authenticated);
    run.hook = Some(Box::new(|pdu, _| (pdu[0] == op::READ_BY_TYPE_REQUEST).then(|| vec![0x09, 6, 0x11, 0, 0x02, 0x12, 0, 0x4A])));
    run.start();
    assert_eq!(run.take(), vec![Event::Failed(Failure::Malformed)]);
    // HID Information not four bytes; a Report Reference not two.
    let (server, _) = keyboard(Shape { information: &[1, 1, 0], ..KEYBOARD });
    let mut run = Run::new(server, 23, Security::Authenticated, Security::Authenticated);
    run.start();
    assert_eq!(run.take(), vec![Event::Failed(Failure::Malformed)]);
    let (mut server, h) = keyboard(KEYBOARD);
    server.set(h.cccd1 + 1, &[1, 1, 0]);
    let mut run = Run::new(server, 23, Security::Authenticated, Security::Authenticated);
    run.start();
    assert_eq!(run.take(), vec![Event::Failed(Failure::Malformed)]);
}

#[test]
fn answers_out_of_order_end_it() {
    let (server, _) = keyboard(KEYBOARD);
    let mut run = Run::new(server, 23, Security::Authenticated, Security::Authenticated);
    run.call(|c, _, out| c.start(0, out));
    run.deliver(&[op::READ_RESPONSE, 1]);
    assert_eq!(run.take(), vec![Event::Failed(Failure::Unexpected)]);
    // A second answer to one request.
    let (server, _) = keyboard(KEYBOARD);
    let mut run = Run::new(server, 23, Security::Authenticated, Security::Authenticated);
    run.hook = Some(Box::new(|pdu, _| (pdu[0] == op::EXCHANGE_MTU_REQUEST).then(|| vec![0x03, 23, 0])));
    run.start();
    assert!(run.client.is_ready());
    run.deliver(&[0x03, 23, 0]);
    assert_eq!(run.take().last(), Some(&Event::Failed(Failure::Unexpected)));
    // An error for a request not asked.
    let (server, _) = keyboard(KEYBOARD);
    let mut run = Run::new(server, 23, Security::Authenticated, Security::Authenticated);
    run.hook = Some(Box::new(|pdu, _| (pdu[0] == op::READ_BY_TYPE_REQUEST).then(|| Server::error(op::READ_REQUEST, 1, error::ATTRIBUTE_NOT_FOUND))));
    run.start();
    assert_eq!(run.take(), vec![Event::Failed(Failure::Unexpected)]);
}

#[test]
fn thirty_seconds_without_an_answer() {
    let (server, _) = keyboard(KEYBOARD);
    let mut run = Run::new(server, 23, Security::Authenticated, Security::Authenticated);
    run.call(|c, _, out| c.start(1000, out));
    run.call(|c, _, out| c.tick(1000 + att::TIMEOUT_MS - 1, out));
    assert!(run.events.is_empty());
    run.call(|c, _, out| c.tick(1000 + att::TIMEOUT_MS, out));
    assert_eq!(run.events, vec![Event::Failed(Failure::Timeout)]);
    run.events.clear();
    let sent = run.sent.len();
    // The late answer: nothing taken, nothing sent.
    run.now = 1000 + att::TIMEOUT_MS + 1;
    run.deliver(&[0x03, 23, 0]);
    run.call(|c, _, out| c.tick(u64::MAX, out));
    assert!(run.events.is_empty());
    assert_eq!(run.sent.len(), sent);
    // Waiting for pairing is not a request waiting: no timeout.
    let (server, _) = keyboard(KEYBOARD);
    let mut run = Run::new(server, 23, Security::Encrypted, Security::None);
    run.start();
    assert_eq!(run.take(), vec![Event::Needs(Security::Encrypted)]);
    run.call(|c, _, out| c.tick(10 * att::TIMEOUT_MS, out));
    assert!(run.events.is_empty());
}

#[test]
fn handles_that_go_back_end_it() {
    let cases: Vec<Hook> = vec![
        // A service before the range asked.
        Box::new(|pdu, _| (pdu[0] == op::READ_BY_GROUP_TYPE_REQUEST && pdu[1] > 1).then(|| vec![0x11, 6, 1, 0, 3, 0, 0x00, 0x18])),
        // A service that ends before it begins.
        Box::new(|pdu, _| (pdu[0] == op::READ_BY_GROUP_TYPE_REQUEST).then(|| vec![0x11, 6, 5, 0, 3, 0, 0x12, 0x18])),
        // Two services in one answer, the second before the first's end.
        Box::new(|pdu, _| (pdu[0] == op::READ_BY_GROUP_TYPE_REQUEST).then(|| vec![0x11, 6, 1, 0, 9, 0, 0x12, 0x18, 5, 0, 7, 0, 0x0F, 0x18])),
        // A characteristic whose value is not after its declaration.
        Box::new(|pdu, s| {
            (pdu[0] == op::READ_BY_TYPE_REQUEST).then(|| {
                let start = u16::from_le_bytes([pdu[1], pdu[2]]) + 1;
                let _ = s;
                let [a, b] = le(start);
                let [c, d] = le(start + 2);
                vec![0x09, 7, a, b, 0x12, c, d, 0x4D, 0x2A]
            })
        }),
        // Characteristics going back within one answer.
        Box::new(|pdu, _| {
            (pdu[0] == op::READ_BY_TYPE_REQUEST).then(|| {
                let start = u16::from_le_bytes([pdu[1], pdu[2]]) + 4;
                let (x, y) = (le(start), le(start - 2));
                let (v, w) = (le(start + 1), le(start - 1));
                vec![0x09, 7, x[0], x[1], 0x12, v[0], v[1], 0x4D, 0x2A, y[0], y[1], 0x12, w[0], w[1], 0x4D, 0x2A]
            })
        }),
        // A descriptor outside its characteristic.
        Box::new(|pdu, _| (pdu[0] == op::FIND_INFORMATION_REQUEST).then(|| vec![0x05, 1, 0xF0, 0xFF, 0x02, 0x29])),
        // A descriptor before the range asked.
        Box::new(|pdu, _| {
            (pdu[0] == op::FIND_INFORMATION_REQUEST).then(|| {
                let [a, b] = le(u16::from_le_bytes([pdu[1], pdu[2]]) - 1);
                vec![0x05, 1, a, b, 0x02, 0x29]
            })
        }),
    ];
    for (n, hook) in cases.into_iter().enumerate() {
        let (server, _) = keyboard(KEYBOARD);
        let mut run = Run::new(server, 23, Security::Authenticated, Security::Authenticated);
        run.hook = Some(hook);
        run.start();
        assert_eq!(run.take(), vec![Event::Failed(Failure::Handles)], "case {n}");
    }
}

#[test]
fn endless_characteristics_are_bounded() {
    // A HID service over every handle, and characteristics without end:
    // three Reports in each answer, each answer just past the last.
    let mut t = Table::new();
    t.service(uuid::HUMAN_INTERFACE_DEVICE);
    let mut run = Run::new(Server::new(t.attributes), 23, Security::Authenticated, Security::Authenticated);
    run.hook = Some(Box::new(|pdu, _| {
        (pdu[0] == op::READ_BY_TYPE_REQUEST).then(|| {
            let start = u16::from_le_bytes([pdu[1], pdu[2]]);
            let mut rsp = vec![0x09, 7];
            for k in 0..3u16 {
                let d = start.saturating_add(2 * k);
                rsp.extend_from_slice(&le(d));
                rsp.push(property::READ | property::NOTIFY);
                rsp.extend_from_slice(&le(d + 1));
                rsp.extend_from_slice(&le(uuid::REPORT));
            }
            rsp
        })
    }));
    run.start();
    assert_eq!(run.take(), vec![Event::Failed(Failure::TooMany)]);
    assert!(run.sent.len() as u32 <= STEPS_MAX + 1);
    assert!(run.client.counts().skipped > 1000, "past the table: skipped, not kept");
    // Endless services, likewise: the steps run out (each answer moves
    // on by one handle only).
    let mut run = Run::new(Server::new(Vec::new()), 23, Security::Authenticated, Security::Authenticated);
    run.hook = Some(Box::new(|pdu, _| {
        (pdu[0] == op::READ_BY_GROUP_TYPE_REQUEST).then(|| {
            let [a, b] = [pdu[1], pdu[2]];
            vec![0x11, 6, a, b, a, b, 0x0F, 0x18]
        })
    }));
    run.start();
    assert_eq!(run.take(), vec![Event::Failed(Failure::TooMany)]);
}

#[test]
fn a_second_hid_service_is_skipped_and_the_last_handle_ends_discovery() {
    let mut t = Table::new();
    t.service(uuid::HUMAN_INTERFACE_DEVICE);
    t.characteristic(uuid::REPORT_MAP, property::READ, MAP_NO_IDS, false);
    let input = t.characteristic(uuid::REPORT, property::READ | property::NOTIFY, &[0; 8], false);
    t.descriptor(uuid::CLIENT_CHARACTERISTIC_CONFIGURATION, &[0, 0], false);
    t.descriptor(uuid::REPORT_REFERENCE, &[0, 1], false);
    t.service(uuid::HUMAN_INTERFACE_DEVICE);
    t.characteristic(uuid::REPORT_MAP, property::READ, MAP, false);
    let mut run = Run::new(Server::new(t.attributes), 23, Security::Encrypted, Security::Encrypted);
    run.start();
    assert_eq!(run.take(), vec![Event::Ready { map: MAP_NO_IDS.to_vec(), has_ids: false, boot: false, information: None }]);
    assert_eq!(run.client.counts().skipped, 1);
    run.notify(input, &[0; 8]);
    assert_eq!(run.take().len(), 1);
    // A service that ends at 0xFFFF: no request past it.
    let mut run = Run::new(Server::new(Vec::new()), 23, Security::Authenticated, Security::Authenticated);
    run.hook = Some(Box::new(|pdu, _| match pdu[0] {
        op::READ_BY_GROUP_TYPE_REQUEST => Some(vec![0x11, 6, 0xF0, 0xFF, 0xFF, 0xFF, 0x12, 0x18]),
        op::READ_BY_TYPE_REQUEST => Some(vec![0x09, 7, 0xFE, 0xFF, 0x12, 0xFF, 0xFF, 0x4D, 0x2A]),
        op::FIND_INFORMATION_REQUEST => Some(vec![0x05, 1, 0xFF, 0xFF, 0x02, 0x29]),
        _ => None,
    }));
    run.start();
    assert_eq!(run.take(), vec![Event::Failed(Failure::NotHid)], "no map, no boot input: but no overflow on the way");
    assert_eq!(run.sent_with(op::READ_BY_GROUP_TYPE_REQUEST), 1);
    assert_eq!(run.sent_with(op::READ_BY_TYPE_REQUEST), 1);
    assert_eq!(run.sent_with(op::FIND_INFORMATION_REQUEST), 0, "no descriptor past a value at 0xFFFF (nor a search from handle 0)");
}

#[test]
fn a_piece_one_short_of_whole_is_the_last() {
    // 109 bytes: four whole pieces, then 21 - one short of whole.
    let mut map = MAP.to_vec();
    map.extend_from_slice(&[0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x85, 0x03, 0x15, 0x00, 0x75, 0x08, 0x95, 0x01, 0x09, 0x01, 0x81, 0x03, 0xC0]);
    assert_eq!(map.len(), 4 * 22 + 21);
    hid::report::Descriptor::parse(&map).unwrap();
    let map: &'static [u8] = Box::leak(map.into_boxed_slice());
    let (server, _) = keyboard(Shape { map: Some(map), ..KEYBOARD });
    let mut run = Run::new(server, 23, Security::Authenticated, Security::Authenticated);
    run.start();
    assert_eq!(run.take(), vec![ready(map, true)]);
    assert_eq!(run.sent_with(op::READ_BLOB_REQUEST), 4, "no fifth, empty, piece asked for");
}

#[test]
fn reports_past_the_table_are_skipped() {
    let mut t = Table::new();
    t.service(uuid::HUMAN_INTERFACE_DEVICE);
    t.characteristic(uuid::REPORT_MAP, property::READ, MAP_NO_IDS, false);
    let mut cccds = Vec::new();
    for _ in 0..REPORTS_MAX + 4 {
        t.characteristic(uuid::REPORT, property::READ | property::NOTIFY, &[0; 8], false);
        cccds.push(t.descriptor(uuid::CLIENT_CHARACTERISTIC_CONFIGURATION, &[0, 0], false));
        t.descriptor(uuid::REPORT_REFERENCE, &[0, 1], false);
    }
    let mut run = Run::new(Server::new(t.attributes), 23, Security::Authenticated, Security::Authenticated);
    run.start();
    assert!(run.client.is_ready());
    assert_eq!(run.client.counts().skipped, 4);
    let enabled: Vec<bool> = cccds.iter().map(|&c| run.server.get(c).value == [1, 0]).collect();
    assert_eq!(enabled, [[true; REPORTS_MAX].as_slice(), &[false; 4]].concat(), "the first eight");
}
