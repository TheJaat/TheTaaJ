//! btd - the Bluetooth host (K219, bt-3, bt-4).
//!
//! The host's half of Bluetooth: it speaks HCI to a radio over the link
//! from `usbbt`, the transport (`bluetooth::link`), and is where
//! everything that reads what a remote device says lives - L2CAP
//! (`bluetooth::l2cap::Engine`, bt-4), pairing with Secure Connections
//! only and the bonds sealed in the keyring (bt-5, bt-6), the HID
//! profiles. It holds no hardware: a bug in a parser here costs this
//! program a restart, not a USB device.
//!
//! One radio is driven at a time (the first announced); others are
//! listed as not used until it is gone. Driving it:
//!   - its start, then the defaults before any pairing
//!     (`bluetooth::policy`): not discoverable, not connectable, no link
//!     key kept in it; every pairing, PIN, key or connection asked of it
//!     refused;
//!   - every event read in one loop (none waited for but a command's
//!     answer): links up and down and their encryption given to L2CAP;
//!     its ACL packets to L2CAP, and L2CAP's answers back as ACL packets,
//!     no more in flight than the radio has buffers for (its Number of
//!     Completed Packets gives them back), and no more queued than 16;
//!   - requests on "bluetooth" (idl/bluetooth.idl): the radios, a search
//!     for devices of 1 to 30 s (answered when it ends), what it found.
//!
//! Started again, it says `Hello` and `usbbt` announces each radio again;
//! when `usbbt` starts again, its `Hello` makes this forget every radio.
//!
//! Startup handles, from init:
//!   0  the link to usbbt (send and receive)
//!   1  pings from init (abi::PING)
//!   2  requests on "bluetooth"

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use bluetooth::l2cap::{self, Engine, Out, Policy, Security};
use bluetooth::link::{self, Channel, Host, ACL_KEPT_MAX};
use bluetooth::policy::{self, Act};
use bluetooth::{ev, found_in, merge, op, Controller, Event, Found, Info, Printable, EVENT_MAX};
use core::fmt::Write;
use protocols::bluetooth as proto;
use taaj::{println, Error, Handle};
use usb::class::Place;

taaj::program!(main);

/// Statuses (idl/bluetooth.idl).
const OK: u8 = 0;
const NO_RADIO: u8 = 1;
const BUSY: u8 = 2;
const FAILED: u8 = 3;
const REFUSED: u8 = 4;

/// The link, as the host's `Channel`: init's pings answered while it
/// waits, as a radio's start takes a while.
#[derive(Clone, Copy)]
struct Link {
    channel: Handle,
    pings: Option<Handle>,
    /// usbbt closed its end: the system is going down.
    closed: bool,
}

impl Channel for Link {
    fn send(&mut self, message: &link::Message) -> bool {
        let mut out = [0u8; link::MESSAGE_MAX];
        let n = message.encode(&mut out);
        taaj::send(self.channel, &out[..n], &[]).is_ok()
    }

    fn receive(&mut self) -> Option<link::Message> {
        let mut message = [0u8; link::MESSAGE_MAX];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        loop {
            if self.closed || !matches!(taaj::poll(&[self.channel]), Ok(Some(_))) {
                return None;
            }
            match taaj::receive(self.channel, &mut message, &mut handles) {
                Ok((n, given)) => {
                    for &handle in &handles[..given] {
                        let _ = taaj::close(handle);
                    }
                    // A message that is not exactly one of the link's is
                    // the transport's mistake: skipped.
                    if let Some(m) = link::Message::decode(&message[..n]) {
                        return Some(m);
                    }
                }
                Err(Error::PeerClosed) => {
                    self.closed = true;
                    return None;
                }
                // Longer than any of the link's: dropped, the next read.
                Err(_) => {}
            }
        }
    }

    fn pause(&mut self) {
        self.answer_pings();
        let waiting = self.pings.map_or([self.channel, self.channel], |p| [self.channel, p]);
        let _ = taaj::object_wait_until(&waiting, taaj::ticks() + 1);
    }

    fn ticks(&mut self) -> u64 {
        taaj::ticks()
    }
}

impl Link {
    fn answer_pings(&mut self) {
        if let Some(channel) = self.pings {
            if !taaj::answer_pings(channel) {
                self.pings = None;
            }
        }
    }

    /// What to wait on: the link, pings, requests; and where pings are.
    fn waiting(&self, requests: Option<Handle>) -> ([Handle; 3], usize, Option<usize>) {
        let mut waiting = [self.channel; 3];
        let mut length = 1;
        let mut pings_at = None;
        if let Some(pings) = self.pings {
            pings_at = Some(length);
            waiting[length] = pings;
            length += 1;
        }
        if let Some(requests) = requests {
            waiting[length] = requests;
            length += 1;
        }
        (waiting, length, pings_at)
    }
}

/// What became of a radio.
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    /// Announced, not driven: another one is.
    Waiting,
    Driven,
    /// It would not start, or failed: not tried again until it is
    /// plugged in again.
    Failed,
}

#[derive(Clone, Copy)]
struct Radio {
    radio: u8,
    vendor: u16,
    product: u16,
    place: Place,
    state: State,
    info: Option<Info>,
}

/// The radios usbbt announced, at most.
const RADIOS: usize = 4;

struct Radios([Option<Radio>; RADIOS]);

impl Radios {
    fn add(&mut self, radio: u8, vendor: u16, product: u16, place: Place) {
        self.remove(radio);
        let Some(slot) = self.0.iter().position(Option::is_none) else {
            println!("[btd] radio {radio}: more radios than {RADIOS}: not used");
            return;
        };
        if self.0.iter().flatten().any(|r| r.state == State::Driven) {
            println!("[btd] radio {radio} (port {place}, {vendor:04x}:{product:04x}): not used - one radio at a time");
        }
        self.0[slot] = Some(Radio { radio, vendor, product, place, state: State::Waiting, info: None });
    }

    fn remove(&mut self, radio: u8) {
        for slot in self.0.iter_mut() {
            if slot.is_some_and(|r| r.radio == radio) {
                *slot = None;
            }
        }
    }

    fn get(&mut self, radio: u8) -> Option<&mut Radio> {
        self.0.iter_mut().flatten().find(|r| r.radio == radio)
    }

    fn next_waiting(&self) -> Option<Radio> {
        self.0.iter().flatten().find(|r| r.state == State::Waiting).copied()
    }

    /// What usbbt said, past what drive() read.
    fn note(&mut self, message: link::Message) {
        match message {
            link::Message::Radio { radio, vendor, product, port, route } => self.add(radio, vendor, product, Place(port, route)),
            link::Message::Gone { radio } => {
                println!("[btd] radio {radio}: gone");
                self.remove(radio);
            }
            link::Message::Hello { .. } => {
                println!("[btd] usbbt started again");
                self.0 = [None; RADIOS];
            }
            _ => {} // other radios' packets: not driven
        }
    }

    /// A line each, for Radios.
    fn text(&self) -> String {
        let mut text = String::new();
        for r in self.0.iter().flatten() {
            let _ = write!(text, "radio {}: port {}, {:04x}:{:04x}, ", r.radio, r.place, r.vendor, r.product);
            match (r.state, r.info) {
                (State::Driven, Some(info)) => {
                    let _ = write!(
                        text,
                        "{}, HCI version {}, maker {:#06x}{}",
                        info.address,
                        info.hci_version,
                        info.manufacturer,
                        if info.le { ", LE" } else { "" }
                    );
                }
                (State::Driven, None) => text.push_str("starting"),
                (State::Waiting, _) => text.push_str("not used (one radio at a time)"),
                (State::Failed, _) => text.push_str("failed (plug it in again)"),
            }
            text.push('\n');
        }
        text
    }
}

/// Devices kept from the last search: the library's bound (a flood of
/// made-up addresses gives way to stronger signals, bt-adv-1).
const FOUND: usize = bluetooth::FOUND_MAX;

fn devices_text(found: &[Option<Found>]) -> String {
    let mut text = String::new();
    for device in found.iter().flatten() {
        let _ = write!(text, "{} {}", device.address, match (device.le, device.random) {
            (false, _) => "classic",
            (true, false) => "LE",
            (true, true) => "LE random",
        });
        if let Some(rssi) = device.rssi {
            let _ = write!(text, " {rssi} dBm");
        }
        if !device.name().is_empty() {
            // A name is the device's to say: shown without control
            // characters, reordering marks or bad bytes, 32 at most
            // (bluetooth::Printable).
            let _ = write!(text, " \"{}\"", Printable(device.name()));
        }
        if let Some(kind) = device.kind() {
            let _ = write!(text, " ({kind})");
        }
        text.push('\n');
    }
    if text.is_empty() {
        text.push_str("no devices found\n");
    }
    text
}

/// Answers a request on its `answer` channel, and closes it.
fn reply(answer: Option<Handle>, status: u8, text: &str) {
    let Some(answer) = answer else { return };
    // Cut at a line, to fit one message.
    let mut text = text;
    let room = abi::MESSAGE_MAX as usize - 8;
    if text.len() > room {
        let end = text[..room].rfind('\n').map_or(0, |n| n + 1);
        text = &text[..end];
    }
    let mut out = alloc::vec![0u8; text.len() + 8];
    if let Some(n) = (proto::Answer { status, text }).encode(&mut out) {
        let _ = taaj::send(answer, &out[..n], &[]);
    }
    let _ = taaj::close(answer);
}

/// A request read from "bluetooth", with its answer channel; None when
/// none is waiting.
fn next_request(requests: Option<Handle>) -> Option<(Option<proto::Request>, Option<Handle>)> {
    let requests = requests?;
    if !matches!(taaj::poll(&[requests]), Ok(Some(_))) {
        return None;
    }
    let mut message = [0u8; 16];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    match taaj::receive(requests, &mut message, &mut handles) {
        Ok((n, given)) => {
            for &extra in handles.iter().take(given).skip(1) {
                let _ = taaj::close(extra);
            }
            Some((proto::Request::decode(&message[..n]), (given >= 1).then_some(handles[0])))
        }
        // Longer than any request: dropped.
        Err(_) => Some((None, None)),
    }
}

/// What does not need a radio: answered the same, driven or not.
fn answer_common(request: Option<proto::Request>, answer: Option<Handle>, radios: &Radios, found: &[Option<Found>]) {
    match request {
        Some(proto::Request::Ping(_)) => reply(answer, OK, ""),
        Some(proto::Request::Version(_)) => {
            if let Some(answer) = answer {
                let mut out = [0u8; 3];
                out[1..].copy_from_slice(&proto::VERSION.to_le_bytes());
                let _ = taaj::send(answer, &out, &[]);
                let _ = taaj::close(answer);
            }
        }
        Some(proto::Request::Radios(_)) if radios.0.iter().any(Option::is_some) => reply(answer, OK, &radios.text()),
        Some(proto::Request::Radios(_)) | Some(proto::Request::Scan(_)) => reply(answer, NO_RADIO, ""),
        Some(proto::Request::Devices(_)) => reply(answer, OK, &devices_text(found)),
        None => reply(answer, REFUSED, ""),
    }
}

/// A search running: its answer, and when it ends.
struct Search {
    answer: Option<Handle>,
    end: u64,
}

/// ACL packets waiting for the radio's buffers: L2CAP's answers. Past
/// this many, more are dropped (and counted) - a peer cannot make this
/// host keep an unbounded queue by not taking what it is sent.
const QUEUE: usize = 16;

struct Queue {
    packets: [([u8; ACL_KEPT_MAX], u16); QUEUE],
    first: usize,
    count: usize,
    dropped: u32,
}

impl Queue {
    fn push(&mut self, packet: &[u8]) {
        if self.count == QUEUE || packet.len() > ACL_KEPT_MAX {
            self.dropped += 1;
            return;
        }
        let at = (self.first + self.count) % QUEUE;
        self.packets[at].0[..packet.len()].copy_from_slice(packet);
        self.packets[at].1 = packet.len() as u16;
        self.count += 1;
    }

    fn front(&self) -> Option<&[u8]> {
        (self.count > 0).then(|| {
            let (bytes, n) = &self.packets[self.first];
            &bytes[..usize::from(*n)]
        })
    }

    fn pop(&mut self) {
        self.first = (self.first + 1) % QUEUE;
        self.count -= 1;
    }
}

/// A link's ACL packets in the radio's buffers.
#[derive(Clone, Copy)]
struct Flight {
    handle: u16,
    le: bool,
    in_flight: u16,
}

/// The radio's ACL buffers free: classic's, and LE's if it has its own.
struct Credits {
    classic: u16,
    le: Option<u16>,
    links: [Option<Flight>; l2cap::LINKS],
}

impl Credits {
    fn pool(&mut self, le: bool) -> &mut u16 {
        match (&mut self.le, le) {
            (Some(le), true) => le,
            _ => &mut self.classic,
        }
    }

    fn link(&mut self, handle: u16) -> Option<&mut Flight> {
        self.links.iter_mut().flatten().find(|f| f.handle == handle)
    }

    fn is_le(&self, handle: u16) -> bool {
        self.links.iter().flatten().any(|f| f.handle == handle && f.le)
    }

    /// A link gone: what it had in flight is the radio's again (Core,
    /// volume 4, part E, 4.3).
    fn gone(&mut self, handle: u16) {
        if let Some(slot) = self.links.iter_mut().find(|f| f.is_some_and(|f| f.handle == handle)) {
            let flight = slot.take().unwrap();
            *self.pool(flight.le) += flight.in_flight;
        }
    }

    fn completed(&mut self, handle: u16, count: u16) {
        let Some(flight) = self.link(handle) else { return };
        // Never more than was sent: a radio's miscount is no credit.
        let count = count.min(flight.in_flight);
        flight.in_flight -= count;
        let le = flight.le;
        *self.pool(le) += count;
    }
}

/// Why a radio stopped being driven.
enum Ending {
    /// It would not start, or failed.
    Failed,
    /// Gone, or usbbt started again, or the link closed.
    Gone,
}

/// What L2CAP says, put where it goes: frames cut to the radio's ACL
/// size into the queue; the rest said on the log (no profile uses a
/// channel yet: bt-5).
fn put(out: Out, info: &Info, le: bool, queue: &mut Queue) {
    match out {
        Out::Frame { handle, frame } => {
            let size = if le && info.le_acl_length > 0 { info.le_acl_length } else { info.acl_length };
            l2cap::fragment(handle, frame, usize::from(size.max(1)), |packet| queue.push(packet));
        }
        Out::Opened { handle, cid, psm, mtu } => println!("[btd] link {handle:#x}: channel {cid:#x} open (PSM {psm:#x}, MTU {mtu})"),
        Out::Closed { handle, cid, psm } => println!("[btd] link {handle:#x}: channel {cid:#x} closed (PSM {psm:#x})"),
        Out::Data { .. } => {}
        Out::Refused { handle, psm, result } => println!("[btd] link {handle:#x}: a channel to PSM {psm:#x} refused ({result})"),
    }
}

fn failure_text(why: impl core::fmt::Display) -> String {
    let mut text = String::new();
    let _ = writeln!(text, "{why}");
    text
}

/// Drives the radio `host` talks to until it is gone or fails.
fn drive(host: &mut Host<Link>, radios: &mut Radios, found: &mut [Option<Found>; FOUND], mut requests: Option<Handle>) -> Ending {
    let radio = host.radio;
    let mut controller = match Controller::start(&mut *host) {
        Ok(controller) => controller,
        Err(why) => {
            println!("[btd] radio {radio}: it would not start: {why}");
            return Ending::Failed;
        }
    };
    if let Err(why) = policy::start(&mut controller) {
        println!("[btd] radio {radio}: its defaults were refused: {why}");
        return Ending::Failed;
    }
    let info = controller.info;
    if let Some(r) = radios.get(radio) {
        r.info = Some(info);
    }
    println!(
        "[btd] radio {radio}: Bluetooth radio {}, HCI version {} (revision {:#06x}), maker {:#06x}, {}ACL {} x {} bytes; not discoverable, not pairable",
        info.address,
        info.hci_version,
        info.hci_revision,
        info.manufacturer,
        if info.le { "LE, " } else { "" },
        info.acl_packets,
        info.acl_length
    );
    // Nothing served yet: every channel a peer asks for is refused (SDP
    // and the HID profiles come with pairing, bt-5).
    let mut engine = Engine::new(Policy::none());
    let mut credits = Credits {
        classic: info.acl_packets,
        le: (info.le_acl_packets > 0 && info.le_acl_length > 0).then_some(u16::from(info.le_acl_packets)),
        links: [None; l2cap::LINKS],
    };
    let mut queue = Queue { packets: [([0; ACL_KEPT_MAX], 0); QUEUE], first: 0, count: 0, dropped: 0 };
    let mut search: Option<Search> = None;
    let mut next_tick = taaj::ticks() + 50;
    let mut event_bytes = [0u8; EVENT_MAX];
    let mut acl = [0u8; ACL_KEPT_MAX];
    let ending = 'drive: loop {
        let now = taaj::ticks();
        let mut busy = false;
        // Events: devices found, links, what the defaults answer.
        while let Some(n) = controller.next_event(&mut event_bytes) {
            busy = true;
            let Some(event) = Event::parse(&event_bytes[..n]) else { continue };
            if event.code == ev::HARDWARE_ERROR {
                println!("[btd] radio {radio}: hardware error {:#x}", event.parameters.first().copied().unwrap_or(0));
                break 'drive Ending::Failed;
            }
            if search.is_some() {
                for report in found_in(&event).into_iter().flatten() {
                    merge(found, report);
                }
            }
            if event.code == ev::INQUIRY_COMPLETE {
                controller.inquiry_complete = true;
            }
            match policy::on_event(&mut controller, &event) {
                Act::LinkUp { handle, address, le } => {
                    let free = credits.links.iter().position(Option::is_none);
                    match free.filter(|_| engine.link_up(handle, le)) {
                        Some(slot) => {
                            credits.links[slot] = Some(Flight { handle, le, in_flight: 0 });
                            println!("[btd] link {handle:#x} to {address} up");
                        }
                        None => {
                            println!("[btd] link {handle:#x} to {address}: too many links, closed");
                            // "Remote user terminated" (0x13): one of the
                            // reasons Disconnect may give.
                            let mut parameters = [0x13u8; 3];
                            parameters[..2].copy_from_slice(&handle.to_le_bytes());
                            let _ = controller.send(op::DISCONNECT, &parameters);
                        }
                    }
                }
                Act::LinkDown { handle, reason } => {
                    let le = credits.is_le(handle);
                    engine.link_down(handle, &mut |o| put(o, &info, le, &mut queue));
                    credits.gone(handle);
                    println!("[btd] link {handle:#x} down ({reason:#x})");
                }
                // Encrypted, never more until pairing says with what key
                // (bt-5).
                Act::Encryption { handle, on } => {
                    let security = if on { Security::Encrypted } else { Security::None };
                    let le = credits.is_le(handle);
                    engine.set_security(handle, security, now, &mut |o| put(o, &info, le, &mut queue));
                }
                Act::Completed { done, count } => {
                    for &(handle, packets) in &done[..count] {
                        credits.completed(handle, packets);
                    }
                }
                Act::Refused { what, address: Some(address) } => println!("[btd] radio {radio}: refused {what} from {address}"),
                Act::Refused { what, address: None } => println!("[btd] radio {radio}: refused {what}"),
                Act::Nothing => {}
            }
        }
        // Its ACL packets, to L2CAP.
        while let Some(n) = controller.transport().next_acl(&mut acl) {
            busy = true;
            let handle = u16::from_le_bytes([acl[0], acl[1]]) & 0x0FFF;
            let le = credits.is_le(handle);
            engine.receive(&acl[..n], now, &mut |o| put(o, &info, le, &mut queue));
        }
        if now >= next_tick {
            engine.tick(now, &mut |o| {
                let le = match &o {
                    Out::Frame { handle, .. } => credits.is_le(*handle),
                    _ => false,
                };
                put(o, &info, le, &mut queue)
            });
            next_tick = now + 50;
        }
        // L2CAP's packets, as the radio's buffers allow.
        while let Some(packet) = queue.front() {
            let handle = u16::from_le_bytes([packet[0], packet[1]]) & 0x0FFF;
            let Some(flight) = credits.link(handle).copied() else {
                queue.pop(); // its link is gone
                continue;
            };
            if *credits.pool(flight.le) == 0 {
                break;
            }
            let sent = controller.transport().acl(packet);
            queue.pop();
            if sent {
                *credits.pool(flight.le) -= 1;
                if let Some(flight) = credits.link(handle) {
                    flight.in_flight += 1;
                }
            }
        }
        if queue.dropped > 0 {
            println!("[btd] radio {radio}: {} ACL packets dropped (the radio took none)", queue.dropped);
            queue.dropped = 0;
        }
        // What came for the main loop: radios come and gone.
        while let Some(message) = controller.transport().next_kept() {
            let ends = match message {
                link::Message::Gone { radio: r } => r == radio,
                link::Message::Hello { .. } => true,
                _ => false,
            };
            radios.note(message);
            if ends {
                break 'drive Ending::Gone;
            }
        }
        if controller.transport().gone || controller.transport().channel.closed {
            break Ending::Gone;
        }
        // Requests.
        while let Some((request, answer)) = next_request(requests) {
            busy = true;
            match request {
                Some(proto::Request::Scan(_)) if search.is_some() => reply(answer, BUSY, ""),
                Some(proto::Request::Scan(proto::Scan { seconds })) => {
                    let seconds = if (1..=30).contains(&seconds) { seconds } else { 10 };
                    *found = [None; FOUND];
                    // Inquiry in units of 1.28 s, within the search; what
                    // is left of it at the end is cancelled.
                    let units = (u16::from(seconds) * 100 / 128).max(1) as u8;
                    match controller.scan(units) {
                        Ok(()) => search = Some(Search { answer, end: taaj::ticks() + u64::from(seconds) * 100 }),
                        Err(why) => reply(answer, FAILED, &failure_text(why)),
                    }
                }
                other => answer_common(other, answer, radios, found),
            }
        }
        // A search's end.
        if search.as_ref().is_some_and(|s| taaj::ticks() >= s.end) {
            let running = search.take().unwrap();
            match controller.stop_scan() {
                Ok(()) => reply(running.answer, OK, &devices_text(found)),
                Err(why) => reply(running.answer, FAILED, &failure_text(why)),
            }
            println!("[btd] radio {radio}: a search found {} devices", found.iter().flatten().count());
            busy = true;
        }
        if busy {
            continue;
        }
        // Nothing to do: wait for the link, a ping, a request, or the
        // next deadline.
        let (waiting, length, pings_at) = controller.transport().channel.waiting(requests);
        let deadline = search.as_ref().map_or(next_tick, |s| s.end.min(next_tick));
        match taaj::object_wait_until(&waiting[..length], deadline) {
            Ok(Some(n)) if Some(n) == pings_at => controller.transport().channel.answer_pings(),
            Ok(_) => {}
            // One of them closed: init's pings or requests (the system
            // going down), or the link - which the next look at it finds.
            // Only the link is waited on from then on.
            Err(_) if controller.transport().channel.pings.is_some() || requests.is_some() => {
                controller.transport().channel.pings = None;
                requests = None;
            }
            Err(_) => break Ending::Gone,
        }
    };
    if let Some(running) = search.take() {
        reply(running.answer, FAILED, "the radio is gone\n");
    }
    let (acl_dropped, dropped, events_dropped) = (controller.transport().acl_dropped, controller.transport().dropped, controller.events_dropped);
    if acl_dropped > 0 || dropped > 0 || events_dropped > 0 {
        println!("[btd] radio {radio}: dropped {acl_dropped} ACL packets, {dropped} messages for others, {events_dropped} events");
    }
    let counts = engine.counts;
    if counts != Default::default() {
        println!("[btd] radio {radio}: L2CAP {counts:?}");
    }
    ending
}

fn main() -> i64 {
    let Some(channel) = taaj::startup_handle(0) else {
        println!("[btd] started without its link to usbbt");
        return 1;
    };
    let mut link = Link { channel, pings: taaj::startup_handle(1), closed: false };
    let requests = taaj::startup_handle(2);
    if requests.is_none() {
        println!("[btd] started without \"bluetooth\": no requests are taken");
    }
    // Whatever usbbt knows, it announces again.
    let nonce = (taaj::ticks() as u32) | 1;
    if !link.send(&link::Message::Hello { nonce }) {
        println!("[btd] usbbt is not there");
        return 2;
    }
    let mut radios = Radios([None; RADIOS]);
    let mut found: [Option<Found>; FOUND] = [None; FOUND];
    loop {
        if let Some(next) = radios.next_waiting() {
            println!("[btd] radio {} (port {}, {:04x}:{:04x}): starting it", next.radio, next.place, next.vendor, next.product);
            if let Some(r) = radios.get(next.radio) {
                r.state = State::Driven;
            }
            let mut host = Host::new(link, next.radio);
            let ending = drive(&mut host, &mut radios, &mut found, requests);
            if let (Ending::Failed, Some(r)) = (ending, radios.get(next.radio)) {
                r.state = State::Failed;
            }
            // What came meanwhile that the drive did not read.
            while let Some(message) = host.next_kept() {
                radios.note(message);
            }
            link = host.channel;
            continue;
        }
        if link.closed {
            return 0;
        }
        // No radio driven: the link's messages, and requests.
        let mut busy = false;
        while let Some(message) = link.receive() {
            busy = true;
            radios.note(message);
        }
        while let Some((request, answer)) = next_request(requests) {
            busy = true;
            answer_common(request, answer, &radios, &found);
        }
        if busy {
            continue;
        }
        let (waiting, length, pings_at) = link.waiting(requests);
        match taaj::object_wait(&waiting[..length]) {
            Ok(n) if Some(n) == pings_at => link.answer_pings(),
            Ok(_) => {}
            Err(Error::PeerClosed) => return 0,
            Err(_) => return 3,
        }
    }
}
