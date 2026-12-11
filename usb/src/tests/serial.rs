//! USB serial adapters (K78's classes, `usbserial`): finding them, their
//! set-up, what they send in, the gate on input, and the bounded output -
//! a write cut off by pulling the adapter out included.

use super::sim::{make, Sim};
use super::start;
use crate::descriptor::{Configuration, Interface};
use crate::device;
use crate::serial::*;

fn interface(number: u8, class: u8, subclass: u8, bulk: bool) -> Interface {
    Interface {
        number,
        class,
        subclass,
        protocol: 0,
        interrupt_in: None,
        bulk_in: bulk.then_some((0x81, 64)),
        bulk_out: bulk.then_some((0x02, 64)),
        report_length: 0,
    }
}

fn config(interfaces: &[Interface]) -> Configuration {
    let mut c = Configuration { value: 1, total: 0, interfaces: [None; 8] };
    for (n, i) in interfaces.iter().enumerate() {
        c.interfaces[n] = Some(*i);
    }
    c
}

#[test]
fn adapters_are_found_by_what_they_are() {
    // QEMU's usb-serial: FTDI's FT232R, one vendor-specific interface.
    let ftdi = config(&[interface(0, CLASS_VENDOR, 0xFF, true)]);
    let found = adapter(FTDI, 0x6001, &ftdi).expect("an FTDI adapter");
    assert_eq!((found.flavour, found.data.number, found.ports), (Flavour::Ftdi, 0, 1));
    // The same interface from another vendor, or an FTDI product not
    // known here: not an adapter (a vendor-specific interface means
    // nothing by itself).
    assert_eq!(adapter(0x1234, 0x6001, &ftdi), None);
    assert_eq!(adapter(FTDI, 0x0001, &ftdi), None);
    // FTDI without bulk endpoints: none.
    assert_eq!(adapter(FTDI, 0x6001, &config(&[interface(0, CLASS_VENDOR, 0xFF, false)])), None);
    // A quad chip: four ports, the first used.
    assert_eq!(adapter(FTDI, 0x6011, &ftdi).map(|f| f.ports), Some(4));

    // CDC-ACM: a control interface and a data interface.
    let acm = config(&[interface(0, CLASS_CDC, CDC_ACM, false), interface(1, CLASS_CDC_DATA, 0, true)]);
    let found = adapter(0x2E8A, 0x000A, &acm).expect("a CDC-ACM adapter");
    assert_eq!((found.flavour, found.control, found.data.number), (Flavour::CdcAcm, 0, 1));
    // A modem's CDC without ACM, or ACM without a data interface: none.
    assert_eq!(adapter(1, 1, &config(&[interface(0, CLASS_CDC, 6, false), interface(1, CLASS_CDC_DATA, 0, true)])), None);
    assert_eq!(adapter(1, 1, &config(&[interface(0, CLASS_CDC, CDC_ACM, false)])), None);
    // A stick is not an adapter.
    assert_eq!(adapter(0x46F4, 1, &config(&[interface(0, 8, 6, true)])), None);
}

#[test]
fn adapters_are_set_to_115200_8n1() {
    // FTDI's divisor: 3 MHz / 115200 = 26.04 - 26, no fraction.
    assert_eq!(ftdi_divisor(115_200), (26, 0));
    // 9600: 312.5 - 312 and a half (code 1, in bits 14-15).
    assert_eq!(ftdi_divisor(9600), (312 | (1 << 14), 0));
    // 38400: 78.125 - 78 and an eighth (code 3).
    assert_eq!(ftdi_divisor(38_400), (78 | (3 << 14), 0));
    // 3/8 (code 4): the index's bit.
    let (value, index) = ftdi_divisor(3_000_000 * 8 / 83); // 10 and 3/8
    assert_eq!((value, index), (10, 1));

    let single = Found { flavour: Flavour::Ftdi, data: interface(0, CLASS_VENDOR, 0xFF, true), control: 0, ports: 1 };
    let steps = setup(&single);
    let requests: std::vec::Vec<(u8, u8, u16, u16)> = steps.iter().flatten().map(|s| (s.request_type, s.request, s.value, s.index)).collect();
    // Reset, no flow control, 115200, 8N1; the port index 0 on a one-port chip.
    assert_eq!(requests, [(0x40, 0, 0, 0), (0x40, 2, 0, 0), (0x40, 3, 26, 0), (0x40, 4, 8, 0)]);
    // A dual chip's first port: index 1, the baud index bit a byte up.
    let dual = Found { ports: 2, ..single };
    assert_eq!(setup(&dual)[0].map(|s| s.index), Some(1));
    assert_eq!(setup(&dual)[2].map(|s| s.index), Some(1));

    let acm = Found { flavour: Flavour::CdcAcm, data: interface(1, CLASS_CDC_DATA, 0, true), control: 0, ports: 1 };
    let steps = setup(&acm);
    assert_eq!(steps[0].map(|s| (s.request_type, s.request, s.index, s.length)), Some((0x21, 0x20, 0, 7)));
    assert_eq!(steps[1].map(|s| (s.request, s.value)), Some((0x22, 3)), "DTR and RTS raised");
    assert!(steps[2].is_none() && steps[3].is_none());
    assert_eq!(line_coding(), [0x00, 0xC2, 0x01, 0x00, 0, 0, 8]);
}

#[test]
fn ftdis_status_bytes_are_not_data() {
    // Two packets of 8: each begins with two status bytes.
    let mut bytes = *b"\x01\x60abcdef\x01\x60ghij";
    let n = received(Flavour::Ftdi, &mut bytes, 8);
    assert_eq!(&bytes[..n], b"abcdefghij");
    // A packet of status alone (nothing typed): nothing.
    let mut quiet = *b"\x01\x60";
    assert_eq!(received(Flavour::Ftdi, &mut quiet, 64), 0);
    // CDC: all of it is data.
    let mut acm = *b"\x01\x60ab";
    assert_eq!(received(Flavour::CdcAcm, &mut acm, 64), 4);
    // A broken packet size cannot make it loop or read past the end.
    let mut odd = *b"\x01\x60a\x01\x60b";
    assert_eq!(received(Flavour::Ftdi, &mut odd, 0), 2);
    assert_eq!(&odd[..2], b"ab");
}

#[test]
fn input_is_off_unless_the_command_line_turns_it_on() {
    assert!(!Gate::from_command_line(b"").input, "off by default: anyone can plug one in");
    assert!(!Gate::from_command_line(b"recovery slot=a").input);
    assert!(!Gate::from_command_line(b"usbserial=inputs").input, "the word, not a prefix of another");
    assert!(!Gate::from_command_line(b"xusbserial=input").input);
    assert!(Gate::from_command_line(b"usbserial=input").input);
    assert!(Gate::from_command_line(b"slot=b usbserial=input recovery").input);
}

#[test]
fn the_outbox_is_bounded_and_says_what_it_lost() {
    let mut outbox = Outbox::new();
    outbox.push(b"hello");
    let mut out = [0u8; 16];
    assert_eq!(outbox.peek(&mut out), 5);
    assert_eq!(&out[..5], b"hello");
    outbox.taken(5);
    assert!(outbox.is_empty());

    // Filled past its size: the oldest give way, counted.
    let block = [b'x'; 1000];
    for _ in 0..10 {
        outbox.push(&block);
    }
    assert_eq!(outbox.len(), OUTBOX);
    assert_eq!(outbox.lost, 10_000 - OUTBOX as u64);
    // One write bigger than all of it: its last OUTBOX bytes kept.
    let mut big = std::vec![b'a'; OUTBOX + 100];
    *big.last_mut().unwrap() = b'z';
    outbox.push(&big);
    assert_eq!(outbox.len(), OUTBOX);
    let mut last = std::vec![0u8; OUTBOX];
    outbox.peek(&mut last);
    assert_eq!(last[OUTBOX - 1], b'z');

    let mut note = [0u8; 40];
    let n = lost_note(1234, &mut note);
    assert_eq!(&note[..n], b"\r\n[lost 1234 bytes]\r\n");
    let n = lost_note(0, &mut note);
    assert_eq!(&note[..n], b"\r\n[lost 0 bytes]\r\n");
    let n = lost_note(u64::MAX, &mut note);
    assert!(n <= 40);
}

#[test]
fn a_writer_sends_in_pieces_and_says_its_losses_first() {
    let mut writer = Writer::new();
    assert_eq!(writer.write(b"one two three"), Written::Queued);
    let mut piece = [0u8; 4];
    assert_eq!(writer.next(&mut piece), Some(4));
    assert_eq!(&piece, b"one ");
    // Nothing more while one is in flight.
    assert_eq!(writer.next(&mut piece), None);
    // Half of it went: the rest is sent again.
    writer.sent(Ok(2));
    assert_eq!(writer.next(&mut piece), Some(4));
    assert_eq!(&piece, b"e tw");
    // A failed transfer: the piece is dropped and counted, and the
    // stream goes on - with the loss said first.
    writer.sent(Err(()));
    let mut out = [0u8; 64];
    let n = writer.next(&mut out).unwrap();
    assert_eq!(&out[..n], b"\r\n[lost 4 bytes]\r\n");
    writer.sent(Ok(n));
    let n = writer.next(&mut out).unwrap();
    assert_eq!(&out[..n], b"o three");
    writer.sent(Ok(n));
    assert_eq!(writer.next(&mut out), None);
}

/// The coordinator's case: the adapter pulled out while a write is in
/// flight and more waits. Everything is dropped and counted, the answer
/// that comes late changes nothing, and every later write is refused at
/// once - nothing waits for the adapter, and nothing grows.
#[test]
fn an_adapter_pulled_out_mid_write_refuses_everything_after() {
    let mut writer = Writer::new();
    writer.write(&[b'a'; 3000]);
    let mut piece = [0u8; 512];
    assert_eq!(writer.next(&mut piece), Some(512));
    writer.write(&[b'b'; 100]);
    assert_eq!(writer.gone(), 3100, "what was in flight and what waited");
    assert_eq!(writer.state, Writing::Gone);
    assert!(writer.outbox.is_empty());
    assert_eq!(writer.outbox.lost_total, 3100);
    // The transfer's late answer (an error, as the bus gives for a slot
    // that is gone) changes nothing.
    writer.sent(Err(()));
    assert_eq!(writer.state, Writing::Gone);
    assert_eq!(writer.next(&mut piece), None);
    // Every later write is refused, and nothing is kept.
    for _ in 0..100 {
        assert_eq!(writer.write(&[b'c'; 1000]), Written::Gone);
    }
    assert!(writer.outbox.is_empty());
    assert_eq!(writer.next(&mut piece), None);
}

/// The bus sets an adapter up as it attaches it: configured, its bulk
/// endpoints, and 115200 8N1 - then it is handed on, with nothing for
/// the class driver to ask of endpoint 0.
#[test]
fn the_bus_sets_adapters_up_as_it_attaches_them() {
    for (adapter, flavour, packet, wanted) in [
        (make::ftdi(), Flavour::Ftdi, 64, std::vec![(0x40, 0), (0x40, 2), (0x40, 3), (0x40, 4)]),
        (make::acm(), Flavour::CdcAcm, 512, std::vec![(0x21, 0x20), (0x21, 0x22)]),
    ] {
        let sim = Sim::new(4, 2);
        sim.plug(1, adapter);
        let mut controller = start(&sim).expect("it starts");
        let attached = device::attach(&mut controller, 1).expect("it attaches");
        let (pipes, got, got_packet) = attached.serial.expect("an adapter");
        assert_eq!((got, got_packet), (flavour, packet));
        assert!(pipes.out_dci != 0 && pipes.in_dci != 0);
        assert!(attached.storage.is_none() && attached.functions.iter().all(Option::is_none));
        let s = sim.0.borrow();
        let set_up: std::vec::Vec<(u8, u8)> =
            s.devices[0].requests.iter().filter(|r| r.request_type & 0x60 != 0).map(|r| (r.request_type, r.request)).collect();
        assert_eq!(set_up, wanted, "{flavour:?}'s set-up, in order");
    }
}

/// An adapter that refuses its line settings is not driven, and says why.
#[test]
fn an_adapter_that_refuses_its_settings_is_not_driven() {
    let sim = Sim::new(4, 2);
    sim.plug(1, super::sim::Device { serial_refuses: Some(3), ..make::ftdi() });
    let mut controller = start(&sim).expect("it starts");
    let attached = device::attach(&mut controller, 1).expect("it attaches");
    assert_eq!(attached.serial, None);
    assert_eq!(attached.storage_problem, Some("the adapter would not take its line settings"));
}

/// usbserial's output goes out of the adapter's bulk OUT endpoint from
/// the bus driver's own memory, a piece at a time - and nothing goes
/// out of an IN endpoint, or past the endpoint's buffer.
#[test]
fn output_goes_out_on_the_adapters_line() {
    let sim = Sim::new(4, 2);
    sim.plug(1, make::ftdi());
    let mut controller = start(&sim).expect("it starts");
    let attached = device::attach(&mut controller, 1).expect("it attaches");
    let (pipes, _, _) = attached.serial.expect("an adapter");
    assert_eq!(controller.bulk_out_bytes(attached.slot, pipes.out_dci, b"[kernel] hello\r\n"), Ok(16));
    assert_eq!(controller.bulk_out_bytes(attached.slot, pipes.out_dci, b"again"), Ok(5));
    assert!(controller.bulk_out_bytes(attached.slot, pipes.in_dci, b"x").is_err(), "an IN endpoint");
    assert!(controller.bulk_out_bytes(attached.slot, pipes.out_dci, &[0; 2048]).is_err(), "past the buffer");
    assert!(controller.bulk_out_bytes(attached.slot, 30, b"x").is_err(), "no such endpoint");
    assert_eq!(sim.0.borrow().devices[0].line, b"[kernel] hello\r\nagain");
}

/// usbserial's first adapter is handed the whole log ring at once (more
/// than an outbox). Read only while the writer has room for a record,
/// as usbserial does, the stream's first line is kept and nothing is
/// lost; read all at once, as before, the first line gave way (usb64-test,
/// "[lost 6917 bytes]" in place of the line it checks: TheJat-WSL's
/// mailbox 29).
#[test]
fn a_backlog_read_as_room_allows_keeps_the_streams_start() {
    const ROOM: usize = 2 * 1024 + 40; // usbserial's: a record, doubled by \r\n, and a loss note
    let first = b"\r\n[usbserial] the first line\r\n";
    let records: std::vec::Vec<std::vec::Vec<u8>> =
        (0..400).map(|n| std::format!("[kernel] record {n} of the backlog, as long as a line is\r\n").into_bytes()).collect();
    let backlog: usize = records.iter().map(std::vec::Vec::len).sum();
    assert!(backlog > 2 * OUTBOX, "more than an outbox: {backlog}");

    let mut writer = Writer::new();
    assert_eq!(writer.write(first), Written::Queued);
    let mut sent = std::vec::Vec::new();
    let mut next = 0;
    while next < records.len() || writer.outbox.len() > 0 {
        while next < records.len() && writer.room() >= ROOM {
            writer.write(&records[next]);
            next += 1;
        }
        // One piece out, as one SerialOut and its Done.
        let mut piece = [0u8; 64];
        if let Some(n) = writer.next(&mut piece) {
            sent.extend_from_slice(&piece[..n]);
            writer.sent(Ok(n));
        }
    }
    assert!(sent.starts_with(first), "the first line went first");
    assert_eq!(sent.len(), first.len() + backlog, "all of it");
    assert_eq!(writer.outbox.lost_total, 0);
    let mut expected = first.to_vec();
    records.iter().for_each(|record| expected.extend_from_slice(record));
    assert_eq!(sent, expected);

    // A writer whose adapter is gone has no room: the reader is not
    // held for it.
    writer.gone();
    assert_eq!(writer.room(), 0);
}
