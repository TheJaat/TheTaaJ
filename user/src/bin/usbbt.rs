//! usbbt - the transport for USB Bluetooth radios (K219; a transport
//! only since bt-3).
//!
//! `usb`, the bus driver, enumerates what is plugged in; a device whose
//! interface is wireless / RF / Bluetooth (E0/01/01) it configures and
//! hands here (`usb::class`): the packets of its event endpoint come as
//! `Report`s, the pieces of its ACL bulk IN as `AclIn`. This program puts
//! each event and each ACL packet together and checks it
//! (`bluetooth::usb`: lengths by the packets' own headers, a header that
//! lies dropped with its transfer), and passes it whole to `btd`, the
//! Bluetooth host, over the link (`bluetooth::link`). What `btd` sends -
//! commands, ACL packets - goes to `usb` as `Command` and `AclOut`, for
//! that radio only; one `usb` could not send is said back
//! (`Undelivered`).
//!
//! An Intel radio in its bootloader (k219-firmware-1) is driven as
//! Linux's btusb does (`bluetooth::firmware::IntelBoot`): Secure Send
//! goes to its bulk OUT endpoint, what comes on its bulk IN is events, and
//! Intel Reset, which it never completes, is completed to btd here.
//!
//! Nothing here reads what a remote device says, holds a key or decides
//! anything: that is `btd`'s (K219's design: the transport small and
//! restartable, every parser of the air in a program with no hardware).
//! Restarted, it says `Hello` both ways: `usb` hands it every radio
//! again, and `btd` forgets the radios and hears of each again.
//!
//! Startup handles, from init:
//!   0  the channel to usb (send and receive)
//!   1  pings from init (abi::PING)
//!   2  the link to btd (send and receive) - without it radios are not
//!      driven

#![no_std]
#![no_main]

use bluetooth::firmware::{IntelBoot, Route};
use bluetooth::link::{self, Kind};
use bluetooth::usb::{Dropped, Radio as Stream};
use taaj::{println, Error, Handle};
use usb::class::{self, Message, Place, What, MESSAGE_MAX};

taaj::program!(main);

// The bus asks for what this program puts together: the two must agree.
const _: () = assert!(class::ACL_PIECE == bluetooth::usb::ACL_PIECE);
const _: () = assert!(class::ACL_OUT_MAX == link::ACL_MAX);
const _: () = assert!(class::HCI_COMMAND_MAX == bluetooth::COMMAND_MAX);

/// Radios driven at once.
const RADIOS: usize = 8;

/// Requests to `usb` whose `Done` is still to come, remembered so a
/// failure can be said to `btd`. Past this many the oldest is forgotten
/// (its failure, if it fails, is then not said: btd's command times out).
const PENDING: usize = 32;

struct Radio {
    slot: u8,
    events_dci: u8,
    place: Place,
    vendor: u16,
    product: u16,
    stream: Stream,
    /// An Intel bootloader's state, and its events from the bulk IN.
    boot: IntelBoot,
    boot_events: bluetooth::Assembler,
}

/// The link to btd, and how many messages it would not take (its
/// channel full): those are dropped, and said now and then.
struct Btd {
    link: Handle,
    unsent: u32,
}

impl Btd {
    fn send(&mut self, message: &link::Message) {
        let mut out = [0u8; link::MESSAGE_MAX];
        let n = message.encode(&mut out);
        if taaj::send(self.link, &out[..n], &[]).is_err() {
            self.unsent += 1;
            if self.unsent.is_power_of_two() {
                println!("[usbbt] btd is not taking packets: {} dropped so far", self.unsent);
            }
        }
    }
}

struct Transport {
    usb: Handle,
    btd: Btd,
    radios: [Option<Radio>; RADIOS],
    seq: u32,
    pending: [Option<(u32, u8, Kind)>; PENDING],
    next_pending: usize,
}

impl Transport {
    fn radio(&mut self, slot: u8) -> Option<&mut Radio> {
        self.radios.iter_mut().flatten().find(|r| r.slot == slot)
    }

    fn to_usb(&mut self, message: Message, radio: u8, kind: Kind) {
        let mut out = [0u8; MESSAGE_MAX];
        let n = message.encode(&mut out);
        if taaj::send(self.usb, &out[..n], &[]).is_err() {
            self.btd.send(&link::Message::Undelivered { radio, kind });
            return;
        }
        let seq = match message {
            Message::Command { seq, .. } | Message::AclOut { seq, .. } => seq,
            _ => return,
        };
        self.pending[self.next_pending] = Some((seq, radio, kind));
        self.next_pending = (self.next_pending + 1) % PENDING;
    }

    fn announce(&mut self, at: usize) {
        if let Some(r) = &self.radios[at] {
            let message = link::Message::Radio { radio: r.slot, vendor: r.vendor, product: r.product, port: r.place.0, route: r.place.1 };
            self.btd.send(&message);
        }
    }

    fn forget(&mut self, slot: u8) {
        if let Some(at) = self.radios.iter().position(|r| r.as_ref().is_some_and(|r| r.slot == slot)) {
            self.radios[at] = None;
            self.btd.send(&link::Message::Gone { radio: slot });
        }
    }

    /// A message from `usb`.
    fn from_usb(&mut self, m: Message) {
        match m {
            // usb started again (nonce 0) or answered this life's Hello:
            // whatever was handed before is gone; it hands everything again.
            Message::Welcome { .. } => {
                for at in 0..RADIOS {
                    if let Some(slot) = self.radios[at].as_ref().map(|r| r.slot) {
                        self.forget(slot);
                    }
                }
            }
            Message::Attached(device) => {
                let What::Radio { dci, .. } = device.what else { return };
                let place = Place(device.port, device.route);
                self.forget(device.slot);
                let Some(at) = self.radios.iter().position(Option::is_none) else {
                    println!("[usbbt] port {place}: a Bluetooth radio - not driven: {RADIOS} radios already");
                    return;
                };
                self.radios[at] = Some(Radio { slot: device.slot, events_dci: dci, place, vendor: device.vendor, product: device.product, stream: Stream::new(), boot: IntelBoot::default(), boot_events: bluetooth::Assembler::new() });
                println!("[usbbt] port {place}: Bluetooth radio {:04x}:{:04x} - to btd", device.vendor, device.product);
                self.announce(at);
            }
            Message::Detached { slot } => self.forget(slot),
            Message::Report { slot, dci, length, data } => {
                let Some(radio) = self.radio(slot).filter(|r| r.events_dci == dci) else { return };
                let n = usize::from(length).min(data.len());
                let event = radio.stream.event_packet(&data[..n]).and_then(|whole| link::Message::packet(slot, Kind::Event, whole));
                if let Some(event) = event {
                    self.btd.send(&event);
                }
            }
            Message::AclIn { slot, lost, length, data } => {
                let Transport { radios, btd, .. } = self;
                let Some(radio) = radios.iter_mut().flatten().find(|r| r.slot == slot) else { return };
                let n = usize::from(length).min(data.len());
                // An Intel bootloader's events come this way.
                if radio.boot.on {
                    if radio.boot_events.push(&data[..n]).is_some() {
                        if let Some(event) = radio.boot_events.bytes().and_then(|whole| link::Message::packet(slot, Kind::Event, whole)) {
                            btd.send(&event);
                        }
                    }
                    return;
                }
                // Each whole packet straight on: well-formed, as the stream
                // gives only those (Message::packet checks it again).
                let dropped = radio.stream.acl.push(&data[..n], lost, |p| {
                    if let Some(message) = link::Message::packet(slot, Kind::Acl, p) {
                        btd.send(&message);
                    }
                });
                if let Some(why) = dropped {
                    let acl = &radio.stream.acl;
                    let (total, what) = match why {
                        Dropped::Lost => (acl.lost, "a transfer failed"),
                        Dropped::TooLong => (acl.too_long, "a packet's header claimed more than 1024 bytes"),
                        Dropped::Unfinished => (acl.unfinished, "a transfer ended in the middle of a packet"),
                    };
                    // Said the first time, then at 2, 4, 8, ... - a radio
                    // that only sends nonsense does not fill the log.
                    if total.is_power_of_two() {
                        println!("[usbbt] port {}: ACL data dropped: {what} ({total} so far)", radio.place);
                    }
                }
            }
            Message::Done { seq, result } => {
                let Some(at) = self.pending.iter().position(|p| p.is_some_and(|(s, _, _)| s == seq)) else { return };
                if let Some((_, radio, kind)) = self.pending[at].take() {
                    if result.is_err() {
                        self.btd.send(&link::Message::Undelivered { radio, kind });
                    }
                }
            }
            _ => {}
        }
    }

    /// A message from `btd`.
    fn from_btd(&mut self, m: link::Message) {
        match m {
            link::Message::Hello { .. } => {
                for at in 0..RADIOS {
                    self.announce(at);
                }
            }
            link::Message::Packet { radio, kind, length, data } => {
                // Well-formed (decode checked it), so no longer than its
                // kind allows - what the class messages hold.
                let n = usize::from(length);
                let Some(r) = self.radio(radio) else {
                    self.btd.send(&link::Message::Undelivered { radio, kind });
                    return;
                };
                let route = if kind == Kind::Command { r.boot.route(r.vendor, &data[..n]) } else { Route::Control };
                self.seq = self.seq.wrapping_add(1);
                let seq = self.seq;
                let message = match kind {
                    // Secure Send to an Intel bootloader: its bulk OUT.
                    Kind::Command if route == Route::Bulk => {
                        let mut bytes = [0u8; class::ACL_OUT_MAX];
                        bytes[..n].copy_from_slice(&data[..n]);
                        Message::AclOut { seq, slot: radio, length, data: bytes }
                    }
                    Kind::Command => {
                        let mut bytes = [0u8; class::HCI_COMMAND_MAX];
                        bytes[..n].copy_from_slice(&data[..n]);
                        Message::Command { seq, slot: radio, length, data: bytes }
                    }
                    Kind::Acl => {
                        let mut bytes = [0u8; class::ACL_OUT_MAX];
                        bytes[..n].copy_from_slice(&data[..n]);
                        Message::AclOut { seq, slot: radio, length, data: bytes }
                    }
                    // A radio's own kind: the host sends none.
                    Kind::Event => return,
                };
                self.to_usb(message, radio, kind);
                if route == Route::ControlCompleted {
                    if let Some(done) = link::Message::packet(radio, Kind::Event, &IntelBoot::completed()) {
                        self.btd.send(&done);
                    }
                }
            }
            _ => {}
        }
    }
}

fn main() -> i64 {
    let Some(usb_link) = taaj::startup_handle(0) else {
        println!("[usbbt] started without its channel");
        return 1;
    };
    let mut pings = taaj::startup_handle(1);
    let Some(btd) = taaj::startup_handle(2) else {
        // An init from before bt-3: nothing to hand radios to. Pings are
        // still answered, so init does not restart this for nothing.
        println!("[usbbt] no link to btd: radios are not driven");
        while let Some(channel) = pings {
            if taaj::object_wait(&[channel]).is_err() || !taaj::answer_pings(channel) {
                pings = None;
            }
        }
        return 0;
    };
    let mut transport = Transport {
        usb: usb_link,
        btd: Btd { link: btd, unsent: 0 },
        radios: [const { None }; RADIOS],
        seq: 0,
        pending: [None; PENDING],
        next_pending: 0,
    };
    // A number of this life's own: the Welcome that answers it ends what
    // was meant for the last one.
    let nonce = (taaj::ticks() as u32) | 1;
    let mut out = [0u8; MESSAGE_MAX];
    let n = Message::Hello { nonce }.encode(&mut out);
    if taaj::send(usb_link, &out[..n], &[]).is_err() {
        println!("[usbbt] usb is not there");
        return 2;
    }
    transport.btd.send(&link::Message::Hello { nonce });
    let mut welcomed = false;
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    loop {
        let mut waiting = [usb_link, btd, 0];
        let length = match pings {
            Some(channel) => {
                waiting[2] = channel;
                3
            }
            None => 2,
        };
        let ready = match taaj::object_wait(&waiting[..length]) {
            Ok(n) => n,
            Err(Error::PeerClosed) => return 0,
            Err(_) => return 3,
        };
        if ready == 2 {
            if let Some(channel) = pings {
                if !taaj::answer_pings(channel) {
                    pings = None;
                }
            }
            continue;
        }
        match taaj::receive(waiting[ready], &mut message, &mut handles) {
            Ok((got, given)) => {
                for &handle in &handles[..given] {
                    let _ = taaj::close(handle);
                }
                if ready == 0 {
                    let Some(m) = Message::decode(&message[..got]) else { continue };
                    welcomed |= m == Message::Welcome { nonce };
                    // Until this life's Hello is answered, what comes was
                    // meant for the last one - except a Welcome, which
                    // ends it all.
                    if welcomed || matches!(m, Message::Welcome { .. }) {
                        transport.from_usb(m);
                    }
                } else if let Some(m) = link::Message::decode(&message[..got]) {
                    transport.from_btd(m);
                }
            }
            // init keeps both ends of each: closed only as the system
            // goes down.
            Err(Error::PeerClosed) => return 0,
            Err(_) => return 3,
        }
    }
}
