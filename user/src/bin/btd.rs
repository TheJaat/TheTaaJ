//! btd - the Bluetooth host (K219, bt-3).
//!
//! The host's half of Bluetooth: it speaks HCI to each radio over the
//! link from `usbbt`, the transport (`bluetooth::link`), and is where
//! everything that reads what a remote device says will live -
//! connections and L2CAP (bt-4), pairing with Secure Connections only and
//! the bonds sealed in the keyring (bt-5, bt-6), the HID profiles. It
//! holds no hardware: a bug in a parser here costs this program a
//! restart, not a USB device, and no key ever leaves it but the one HCI
//! command that gives a bonded device's link key to its radio.
//!
//! Today, for each radio the transport announces, it starts the
//! controller and says what it is, then looks for devices for about five
//! seconds (classic inquiry and LE scanning) and says what it found - as
//! `usbbt` did before bt-3. Nothing is connected to yet.
//!
//! Started again, it says `Hello` and `usbbt` announces each radio again;
//! when `usbbt` starts again, its `Hello` makes this forget every radio.
//!
//! Startup handles, from init:
//!   0  the link to usbbt (send and receive)
//!   1  pings from init (abi::PING)

#![no_std]
#![no_main]

use bluetooth::link::{self, Channel, Host};
use bluetooth::{discover, Controller, Found};
use taaj::{println, Error, Handle};
use usb::class::Place;

taaj::program!(main);

/// The link, as the host's `Channel`: init's pings answered while it
/// waits, as a radio's start and a search take seconds.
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
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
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
                Err(_) => return None,
            }
        }
    }

    fn pause(&mut self) {
        if let Some(channel) = self.pings {
            if !taaj::answer_pings(channel) {
                self.pings = None;
            }
        }
        let waiting = self.pings.map_or([self.channel, self.channel], |p| [self.channel, p]);
        let _ = taaj::object_wait_until(&waiting, taaj::ticks() + 1);
    }

    fn ticks(&mut self) -> u64 {
        taaj::ticks()
    }
}

/// What the main loop still has to look at, kept while a radio was being
/// started: radios come and gone, a transport started again. (Other
/// radios' events from then are of no use: each is started afresh.)
#[derive(Clone, Copy)]
enum Note {
    Radio { radio: u8, vendor: u16, product: u16, place: Place },
    Gone(u8),
    Hello,
}

const NOTES: usize = 16;

struct Notes {
    notes: [Option<Note>; NOTES],
    count: usize,
}

impl Notes {
    fn add(&mut self, message: link::Message) {
        let note = match message {
            link::Message::Radio { radio, vendor, product, port, route } => Note::Radio { radio, vendor, product, place: Place(port, route) },
            link::Message::Gone { radio } => Note::Gone(radio),
            link::Message::Hello { .. } => Note::Hello,
            _ => return,
        };
        if self.count == NOTES {
            println!("[btd] too much at once: a note about radios dropped");
            return;
        }
        self.notes[self.count] = Some(note);
        self.count += 1;
    }

    fn take(&mut self) -> Option<Note> {
        if self.count == 0 {
            return None;
        }
        let note = self.notes[0].take();
        self.notes.rotate_left(1);
        self.count -= 1;
        note
    }
}

/// Starts a radio, says what it is, looks for devices and says what it
/// found. What came meanwhile for the main loop goes to `notes`; the
/// link is given back (its pings' channel may have been found closed).
fn drive(link: Link, radio: u8, vendor: u16, product: u16, place: Place, notes: &mut Notes) -> Link {
    println!("[btd] radio {radio} (port {place}, {vendor:04x}:{product:04x}): starting it");
    let mut host = Host::new(link, radio);
    let mut controller = match Controller::start(&mut host) {
        Ok(controller) => controller,
        Err(why) => {
            println!("[btd] radio {radio}: it would not start: {why}");
            return keep_notes(host, notes);
        }
    };
    let info = controller.info;
    println!(
        "[btd] radio {radio}: Bluetooth radio {}, HCI version {} (revision {:#06x}), maker {:#06x}, {}ACL {} x {} bytes",
        info.address,
        info.hci_version,
        info.hci_revision,
        info.manufacturer,
        if info.le { "LE, " } else { "" },
        info.acl_packets,
        info.acl_length
    );
    let mut found: [Option<Found>; 16] = [None; 16];
    // Four inquiry units: 5.12 s.
    match discover(&mut controller, 4, &mut found) {
        Ok(count) => {
            println!("[btd] radio {radio}: {count} devices found");
            for device in found.iter().flatten() {
                println!(
                    "[btd]   {} {} \"{}\"{}{}",
                    device.address,
                    if device.le { "LE" } else { "classic" },
                    core::str::from_utf8(device.name()).unwrap_or("?"),
                    Rssi(device.rssi),
                    if device.is_input() { ", a keyboard or mouse" } else { "" }
                );
            }
        }
        Err(why) => println!("[btd] radio {radio}: looking for devices failed: {why}"),
    }
    drop(controller);
    keep_notes(host, notes)
}

fn keep_notes(mut host: Host<Link>, notes: &mut Notes) -> Link {
    while let Some(message) = host.next_kept() {
        notes.add(message);
    }
    if host.dropped > 0 {
        println!("[btd] radio {}: {} messages for others dropped while it started", host.radio, host.dropped);
    }
    host.channel
}

/// ", -60 dBm", or nothing.
struct Rssi(Option<i8>);

impl core::fmt::Display for Rssi {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        match self.0 {
            Some(rssi) => write!(f, ", {rssi} dBm"),
            None => Ok(()),
        }
    }
}

fn main() -> i64 {
    let Some(channel) = taaj::startup_handle(0) else {
        println!("[btd] started without its link to usbbt");
        return 1;
    };
    let mut link = Link { channel, pings: taaj::startup_handle(1), closed: false };
    // Whatever usbbt knows, it announces again.
    let nonce = (taaj::ticks() as u32) | 1;
    if !link.send(&link::Message::Hello { nonce }) {
        println!("[btd] usbbt is not there");
        return 2;
    }
    let mut notes = Notes { notes: [None; NOTES], count: 0 };
    loop {
        while let Some(note) = notes.take() {
            match note {
                Note::Radio { radio, vendor, product, place } => link = drive(link, radio, vendor, product, place, &mut notes),
                Note::Gone(radio) => println!("[btd] radio {radio}: gone"),
                // usbbt started again: what it had is announced again.
                Note::Hello => println!("[btd] usbbt started again"),
            }
        }
        if link.closed {
            return 0;
        }
        match link.receive() {
            Some(message) => notes.add(message),
            None => {
                let mut waiting = [link.channel, 0];
                let length = match link.pings {
                    Some(pings) => {
                        waiting[1] = pings;
                        2
                    }
                    None => 1,
                };
                match taaj::object_wait(&waiting[..length]) {
                    Ok(1) => {
                        if let Some(pings) = link.pings {
                            if !taaj::answer_pings(pings) {
                                link.pings = None;
                            }
                        }
                    }
                    Ok(_) => {}
                    Err(Error::PeerClosed) => return 0,
                    Err(_) => return 3,
                }
            }
        }
    }
}
