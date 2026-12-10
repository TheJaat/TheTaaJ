//! usbnet - USB network adapters (CDC-ECM, usbnet-1; CDC-NCM, usbnet-2):
//! the class driver.
//!
//! usb, the bus driver, finds an adapter, checks its address and sets it
//! up as it attaches it, then hands it here (`usb::class`). This program
//! serves it as a network card, with the same protocol as nic, e1000 and
//! rtl8168 (`taaj::nic_service`): the network stack cannot tell them
//! apart. Its service name is "nic.usb".
//!
//! Everything the adapter sends is untrusted, and checked in the `usb`
//! crate (`usb::net`, host-tested and fuzzed there): the pieces of each
//! frame are put back together with a bound - a frame longer than
//! Ethernet's, or shorter than its header, is dropped and counted - and
//! its notifications are read only when well-formed and for its own
//! control interface. Its address was checked by usb before it was
//! configured; an adapter with a bad one never gets here.
//!
//! An NCM adapter (phones tethering, newer adapters) sends its frames
//! packed into blocks (NTBs), and takes them so: each block is gathered
//! with a bound (the largest agreed, at most `usb::net::NTB_IN_MAX`), then
//! checked whole - every table and frame offset and length in it - before
//! any frame of it is passed on (`usb::net::ntb16`); a block with anything
//! wrong is dropped whole and counted, and the first such one said in the
//! log with why. Each frame sent goes in a block of its own, laid out as
//! the adapter asked when usb set it up.
//!
//! Frames are copied through messages both ways: no memory is shared
//! with usb, and usb sends a frame out of this program's adapter only.
//!
//! One adapter is served at a time: the first one handed over. Until
//! then the request channel is not read at all - INFO is answered only
//! with an address that passed the checks. Pulled out, the adapter's link
//! is down and frames to send are refused; the same adapter plugged in
//! again is served again. A different one (another address) ends this
//! program, and init starts it again for the new one: a card's address
//! does not change under the network stack while it is served.
//!
//! The service has no interrupt to wait on (usb's channel is not one),
//! so it looks at usb's messages each time round its loop, and at least
//! once a tick: a frame can wait up to a tick (10 ms) before the network
//! stack sees it. Its throughput is not bounded by that - every piece
//! waiting is taken each time.
//!
//! Startup handles, from init:
//!   0  the channel to usb (send and receive)
//!   1  pings from init (abi::PING)
//!   2  the request channel (abi::nic)

#![no_std]
#![no_main]

extern crate alloc;

use alloc::boxed::Box;
use abi::nic;
use taaj::nic_service::{self, Address};
use taaj::{println, Handle};
use usb::class::{Message, Place, What, MESSAGE_MAX};
use usb::net::{Assembled, Assembler, Gathered, Gatherer, Malformed, Notice, NtbLayout, Thrown};

taaj::program!(main);

// The crate's Ethernet limits are the card protocol's.
const _: () = assert!(usb::net::FRAME_MAX == nic::FRAME_MAX && usb::net::FRAME_MIN == nic::FRAME_MIN);

/// Frames sent to usb and not yet answered: past this, the card is full.
const IN_FLIGHT_MAX: u32 = 8;

/// The adapter served.
#[derive(Clone, Copy)]
struct Adapter {
    slot: u8,
    place: Place,
    control: u8,
    notify_dci: u8,
    /// NCM's blocks, as agreed; None: ECM.
    ntb: Option<NtbLayout>,
}

/// What was dropped of what the adapter sent, by why.
#[derive(Default)]
struct Dropped {
    too_long: u64,
    too_short: u64,
    broken: u64,
    /// NCM: blocks dropped whole, and blocks missed (gaps in their
    /// sequence numbers - counted, not a reason to drop anything).
    malformed: u64,
    missed: u64,
}

struct Usb {
    link: Handle,
    pings: Option<Handle>,
    address: [u8; nic::ADDRESS],
    /// None while it is pulled out.
    adapter: Option<Adapter>,
    link_up: bool,
    assembler: Assembler,
    /// NCM's: blocks gathered (made at the adapter's adoption, its
    /// largest block agreed), the next sequence number expected and the
    /// next to send.
    gatherer: Option<Box<Gatherer>>,
    expected: Option<u16>,
    ntb_sequence: u16,
    seq: u32,
    in_flight: u32,
    send_failures: u64,
    dropped: Dropped,
    message: [u8; MESSAGE_MAX],
}

impl Usb {
    fn tell(&mut self, message: Message) -> bool {
        let mut out = [0u8; MESSAGE_MAX];
        let n = message.encode(&mut out);
        taaj::send(self.link, &out[..n], &[]).is_ok()
    }

    /// The next message from usb, if one is waiting.
    fn next(&mut self) -> Option<Message> {
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        loop {
            if !matches!(taaj::poll(&[self.link]), Ok(Some(_))) {
                return None;
            }
            match taaj::receive(self.link, &mut self.message, &mut handles) {
                Ok((n, given)) => {
                    for &handle in &handles[..given] {
                        let _ = taaj::close(handle);
                    }
                    if let Some(m) = Message::decode(&self.message[..n]) {
                        return Some(m);
                    }
                }
                // usb's channel is init's: closed only as the system ends.
                Err(_) => taaj::exit(3),
            }
        }
    }

    /// One message from usb, while serving.
    fn handle(&mut self, message: Message, pass: &mut dyn FnMut(Option<&[u8]>, bool)) {
        let current = self.adapter.map(|a| a.slot);
        let ours = |slot| current == Some(slot);
        match message {
            Message::NetIn { slot, lost, length, data } if ours(slot) && self.gatherer.is_some() => {
                let data = &data[..usize::from(length).min(data.len())];
                let gatherer = self.gatherer.as_mut().expect("checked");
                let made = if lost { gatherer.lost() } else { gatherer.piece(data) };
                match made {
                    Gathered::Block(block) => match usb::net::ntb16(block) {
                        Ok(ntb) => {
                            if self.expected.is_some_and(|e| e != ntb.sequence) {
                                self.dropped.missed += 1;
                            }
                            self.expected = Some(ntb.sequence.wrapping_add(1));
                            for n in 0..ntb.len() {
                                if let Some(frame) = ntb.frame(block, n) {
                                    pass(Some(frame), false);
                                }
                            }
                        }
                        Err(why) => {
                            self.dropped.malformed += 1;
                            if self.dropped.malformed == 1 {
                                let place = self.adapter.map_or(Place(0, 0), |a| a.place);
                                println!("[usbnet] port {place}: a malformed block dropped whole ({}) - more are only counted", malformed(why));
                            }
                            pass(None, false);
                        }
                    },
                    Gathered::Dropped(why) => {
                        match why {
                            Thrown::TooLong => self.dropped.too_long += 1,
                            Thrown::TooShort => self.dropped.too_short += 1,
                            Thrown::Broken => self.dropped.broken += 1,
                        }
                        pass(None, false);
                    }
                    Gathered::More => {}
                }
            }
            Message::NetIn { slot, lost, length, data } if ours(slot) => {
                let made = if lost { self.assembler.lost() } else { self.assembler.piece(&data[..usize::from(length).min(data.len())]) };
                match made {
                    Assembled::Frame(frame) => pass(Some(frame), false),
                    Assembled::Dropped(why) => {
                        match why {
                            Thrown::TooLong => self.dropped.too_long += 1,
                            Thrown::TooShort => self.dropped.too_short += 1,
                            Thrown::Broken => self.dropped.broken += 1,
                        }
                        pass(None, false);
                    }
                    Assembled::More => {}
                }
            }
            Message::Report { slot, dci, length, data } if ours(slot) => {
                let Some(adapter) = self.adapter.filter(|a| a.notify_dci == dci) else { return };
                match usb::net::notification(&data[..usize::from(length).min(data.len())], adapter.control) {
                    Some(Notice::Link(up)) if up != self.link_up => {
                        self.link_up = up;
                        println!("[usbnet] port {}: link {}", adapter.place, if up { "up" } else { "down" });
                    }
                    Some(Notice::Speed { down, up }) => {
                        println!("[usbnet] port {}: {} Mb/s down, {} Mb/s up", adapter.place, down / 1_000_000, up / 1_000_000);
                    }
                    _ => {}
                }
            }
            Message::Done { seq, result } => {
                // Every answer is for a frame of this life's: a Done from
                // before the Welcome was thrown away with it.
                let _ = seq;
                self.in_flight = self.in_flight.saturating_sub(1);
                if result.is_err() {
                    self.send_failures += 1;
                }
            }
            Message::Detached { slot } if ours(slot) => {
                let adapter = self.adapter.take().expect("ours");
                self.link_up = false;
                self.in_flight = 0;
                self.forget_pieces();
                let d = &self.dropped;
                if adapter.ntb.is_some() {
                    println!(
                        "[usbnet] port {}: pulled out ({} malformed, {} too long, {} broken blocks dropped; {} missed; {} sends failed)",
                        adapter.place, d.malformed, d.too_long, d.broken, d.missed, self.send_failures
                    );
                } else {
                    println!(
                        "[usbnet] port {}: pulled out ({} too long, {} too short, {} broken frames dropped; {} sends failed)",
                        adapter.place, d.too_long, d.too_short, d.broken, self.send_failures
                    );
                }
            }
            Message::Attached(device) => {
                let What::Network { address, .. } = device.what else { return };
                if self.adapter.is_some() {
                    println!("[usbnet] port {}: another adapter - not driven (one at a time)", Place(device.port, device.route));
                } else if address == self.address {
                    println!("[usbnet] port {}: the same adapter, back", Place(device.port, device.route));
                    self.adopt(&device);
                } else {
                    // Its address is not the one served: a new life serves
                    // it under its own (init starts this program again).
                    println!("[usbnet] port {}: a different adapter ({}) - starting again for it", Place(device.port, device.route), Address(address));
                    taaj::exit(0);
                }
            }
            // usb started again: everything handed over is gone, and is
            // handed over again (`Attached`) if it is still there.
            Message::Welcome { .. } => {
                if let Some(adapter) = self.adapter.take() {
                    println!("[usbnet] port {}: usb started again", adapter.place);
                }
                self.link_up = false;
                self.in_flight = 0;
                self.forget_pieces();
            }
            _ => {}
        }
    }

    /// What was half put together is lost: the next piece starts anew.
    fn forget_pieces(&mut self) {
        let _ = self.assembler.lost();
        if let Some(gatherer) = self.gatherer.as_mut() {
            let _ = gatherer.lost();
        }
        self.expected = None;
    }

    fn adopt(&mut self, device: &usb::class::Device) {
        let What::Network { control, notify_dci, address, ntb, .. } = device.what else { return };
        self.address = address;
        self.adapter = Some(Adapter { slot: device.slot, place: Place(device.port, device.route), control, notify_dci, ntb });
        // A gatherer of its largest block (made again: the same adapter
        // back may have agreed another), or none for ECM.
        self.gatherer = ntb.map(|l| Box::new(Gatherer::new(l.in_max)));
        self.expected = None;
        // ECM says nothing of the link until it changes; an adapter
        // without a notification endpoint never does. Up until told.
        self.link_up = true;
    }
}

impl nic_service::Card for Usb {
    fn address(&self) -> [u8; nic::ADDRESS] {
        self.address
    }

    fn link_up(&mut self) -> bool {
        self.link_up && self.adapter.is_some()
    }

    /// Everything usb has said since the last look - frames put together
    /// and passed on - and init's pings answered.
    fn receive(&mut self, pass: &mut dyn FnMut(Option<&[u8]>, bool)) {
        // Bounded: a flood from usb must not keep the service from its
        // clients. What is left is taken next time round.
        for _ in 0..256 {
            let Some(message) = self.next() else { break };
            self.handle(message, pass);
        }
        if let Some(pings) = self.pings {
            if !taaj::answer_pings(pings) {
                self.pings = None;
            }
        }
    }

    fn send(&mut self, frame: &[u8]) -> bool {
        let Some(adapter) = self.adapter else { return false };
        if frame.len() > nic::FRAME_MAX || self.in_flight >= IN_FLIGHT_MAX {
            return false;
        }
        let mut data = [0u8; usb::net::NTB_OUT_MAX];
        let length = match adapter.ntb {
            // NCM: the frame in a block of its own, as the adapter asked.
            Some(layout) => {
                let Some(n) = usb::net::ntb16_out(frame, &layout, self.ntb_sequence, &mut data) else { return false };
                self.ntb_sequence = self.ntb_sequence.wrapping_add(1);
                n
            }
            None => {
                data[..frame.len()].copy_from_slice(frame);
                frame.len()
            }
        };
        self.seq = self.seq.wrapping_add(1).max(1);
        let sent = self.tell(Message::NetOut { seq: self.seq, slot: adapter.slot, length: length as u16, data });
        if sent {
            self.in_flight += 1;
        }
        sent
    }

    fn take_sent(&mut self) {}

    /// Full while IN_FLIGHT_MAX frames wait for usb's answer. With no
    /// interrupt the service looks again each tick, and `receive` takes
    /// the answers.
    fn transmit_full(&mut self) -> bool {
        self.adapter.is_some() && self.in_flight >= IN_FLIGHT_MAX
    }

    fn interrupt_seen(&mut self) {}
}

/// Why a block was dropped, for the log.
fn malformed(why: Malformed) -> &'static str {
    match why {
        Malformed::Short => "shorter than it says",
        Malformed::Header => "not a 16-bit block header",
        Malformed::BlockLength => "its length is under its header's",
        Malformed::TableIndex => "a table where none can be",
        Malformed::TableSignature => "a table that is not NCM0",
        Malformed::TableLength => "a table of a wrong length",
        Malformed::Tables => "tables repeated, overlapping or too many",
        Malformed::NoEnd => "a table with no end",
        Malformed::HalfEntry => "an entry half zero",
        Malformed::FrameOutside => "a frame outside the block or in its header or a table",
        Malformed::FrameLength => "a frame of a length Ethernet has not",
        Malformed::TooManyFrames => "more frames than taken from one block",
    }
}

fn main() -> i64 {
    let (Some(link), pings, Some(requests)) = (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2)) else {
        println!("[usbnet] started without its channels");
        return 1;
    };
    let mut usb = Usb {
        link,
        pings,
        address: [0; nic::ADDRESS],
        adapter: None,
        link_up: false,
        assembler: Assembler::new(),
        gatherer: None,
        expected: None,
        ntb_sequence: 0,
        seq: 0,
        in_flight: 0,
        send_failures: 0,
        dropped: Dropped::default(),
        message: [0; MESSAGE_MAX],
    };
    // A number of this life's own: the Welcome that answers it ends what
    // was meant for the last one.
    let nonce = (taaj::ticks() as u32) | 1;
    if !usb.tell(Message::Hello { nonce }) {
        println!("[usbnet] usb is not there");
        return 2;
    }

    // Until an adapter comes: usb's messages and init's pings only. The
    // request channel is not read - the network stack is not answered
    // until there is an address to give it.
    let mut welcomed = false;
    loop {
        while let Some(message) = usb.next() {
            welcomed |= message == Message::Welcome { nonce };
            if !welcomed {
                continue;
            }
            if let Message::Attached(device) = message {
                if let What::Network { address, ntb, .. } = device.what {
                    let kind = if ntb.is_some() { "CDC-NCM" } else { "CDC-ECM" };
                    println!("[usbnet] port {}: {kind} adapter ({:04x}:{:04x}), address {} - served as nic.usb", Place(device.port, device.route), device.vendor, device.product, Address(address));
                    usb.adopt(&device);
                }
            }
        }
        if usb.adapter.is_some() {
            break;
        }
        let mut waiting = [link, 0];
        let length = match usb.pings {
            Some(channel) => {
                waiting[1] = channel;
                2
            }
            None => 1,
        };
        match taaj::object_wait(&waiting[..length]) {
            Ok(1) => {
                if let Some(channel) = usb.pings {
                    if !taaj::answer_pings(channel) {
                        usb.pings = None;
                    }
                }
            }
            Ok(_) => {}
            Err(_) => return 3,
        }
    }
    nic_service::serve(&mut usb, "usbnet", requests, None)
}
