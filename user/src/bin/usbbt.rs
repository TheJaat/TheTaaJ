//! usbbt - the class driver for USB Bluetooth radios (K219).
//!
//! `usb`, the bus driver, enumerates what is plugged in; a device whose
//! interface is wireless / RF / Bluetooth (E0/01/01) it configures and
//! hands here (`usb::class`), with every packet its event endpoint sends.
//! This program speaks HCI to it through that: each command a `Command`
//! message, which `usb` sends as the class request to the radio's
//! interface and answers with `Done`. What it does is in the `bluetooth`
//! crate - starting the controller, looking for devices - tested there
//! against a simulated radio and a simulated pipe; this program is the
//! pipe's real end.
//!
//! Today it starts the radio and says what it is, then looks for devices
//! for about five seconds (classic inquiry and LE scanning) and says what
//! it found. Pairing and HID over Bluetooth are not yet.
//!
//! A bug here costs this program a restart, not the bus: started again
//! it says `Hello`, and `usb` hands it every radio once more.
//!
//! Startup handles, from init:
//!   0  the channel to usb (send and receive)
//!   1  pings from init (abi::PING)

#![no_std]
#![no_main]

use bluetooth::usb::{Hci, Pipe, PACKET_MAX};
use bluetooth::{discover, Controller, Found};
use taaj::{println, Error, Handle};
use usb::class::{Message, Place, What, MESSAGE_MAX, REPORT_MAX};

taaj::program!(main);

/// Event packets kept while a command's `Done` is waited for.
const KEPT: usize = 32;

/// The radio, as this program reaches it through `usb`.
struct Radio {
    link: Handle,
    pings: Option<Handle>,
    slot: u8,
    dci: u8,
    seq: u32,
    /// Packets that came while waiting for a `Done`: a ring.
    kept: [([u8; PACKET_MAX], usize); KEPT],
    first: usize,
    count: usize,
    /// The radio was unplugged, or `usb` started again.
    gone: bool,
}

impl Radio {
    /// The next message from `usb`, waiting until `until` (a tick).
    fn receive(&mut self, until: u64) -> Option<Message> {
        if !matches!(taaj::object_wait_until(&[self.link], until), Ok(Some(_))) {
            return None;
        }
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        match taaj::receive(self.link, &mut message, &mut handles) {
            Ok((n, given)) => {
                for &handle in &handles[..given] {
                    let _ = taaj::close(handle);
                }
                let m = Message::decode(&message[..n])?;
                match m {
                    Message::Detached { slot } if slot == self.slot => self.gone = true,
                    Message::Welcome { .. } => self.gone = true,
                    _ => {}
                }
                Some(m)
            }
            Err(Error::PeerClosed) => {
                self.gone = true;
                None
            }
            Err(_) => None,
        }
    }

    /// Keeps a packet from the radio's event endpoint; the oldest is lost
    /// when the ring is full.
    fn keep(&mut self, data: &[u8]) {
        let at = (self.first + self.count) % KEPT;
        let n = data.len().min(PACKET_MAX);
        self.kept[at].0[..n].copy_from_slice(&data[..n]);
        self.kept[at].1 = n;
        if self.count == KEPT {
            self.first = (self.first + 1) % KEPT;
        } else {
            self.count += 1;
        }
    }
}

impl Pipe for Radio {
    fn command(&mut self, bytes: &[u8]) -> bool {
        if self.gone || bytes.len() > REPORT_MAX {
            return false;
        }
        self.seq = self.seq.wrapping_add(1);
        let seq = self.seq;
        let mut data = [0u8; REPORT_MAX];
        data[..bytes.len()].copy_from_slice(bytes);
        let mut out = [0u8; MESSAGE_MAX];
        let n = Message::Command { seq, slot: self.slot, length: bytes.len() as u8, data }.encode(&mut out);
        if taaj::send(self.link, &out[..n], &[]).is_err() {
            return false;
        }
        // usb does the control transfer at once; a second is plenty.
        let until = taaj::ticks() + 100;
        while !self.gone && taaj::ticks() < until {
            match self.receive(until) {
                Some(Message::Done { seq: done, result }) if done == seq => return result.is_ok(),
                Some(Message::Report { slot, dci, length, data }) if slot == self.slot && dci == self.dci => {
                    self.keep(&data[..usize::from(length)]);
                }
                _ => {}
            }
        }
        false
    }

    fn packet(&mut self, into: &mut [u8; PACKET_MAX]) -> Option<usize> {
        if self.count == 0 {
            // Whatever has come, without waiting.
            while let Some(m) = self.receive(taaj::ticks()) {
                if let Message::Report { slot, dci, length, data } = m {
                    if slot == self.slot && dci == self.dci {
                        self.keep(&data[..usize::from(length)]);
                        break;
                    }
                }
            }
        }
        if self.count == 0 {
            return None;
        }
        let (packet, n) = self.kept[self.first];
        into[..n].copy_from_slice(&packet[..n]);
        self.first = (self.first + 1) % KEPT;
        self.count -= 1;
        Some(n)
    }

    /// A tick, answering init's pings meanwhile: a radio's start and a
    /// search take seconds.
    fn pause(&mut self) {
        if let Some(channel) = self.pings {
            if !taaj::answer_pings(channel) {
                self.pings = None;
            }
        }
        let waiting = self.pings.map_or([self.link, self.link], |p| [self.link, p]);
        let _ = taaj::object_wait_until(&waiting, taaj::ticks() + 1);
    }

    fn ticks(&mut self) -> u64 {
        taaj::ticks()
    }
}

/// Starts a radio, says what it is, looks for devices and says what it
/// found. Returns the pings' channel (it may have been found closed).
fn drive(link: Handle, pings: Option<Handle>, slot: u8, dci: u8, place: Place) -> Option<Handle> {
    let radio = Radio { link, pings, slot, dci, seq: 0, kept: [([0; PACKET_MAX], 0); KEPT], first: 0, count: 0, gone: false };
    let mut controller = match Controller::start(Hci::new(radio)) {
        Ok(controller) => controller,
        Err(why) => {
            println!("[usbbt] port {place}: the radio would not start: {why}");
            return pings;
        }
    };
    let info = controller.info;
    println!(
        "[usbbt] port {place}: Bluetooth radio {}, HCI version {} (revision {:#06x}), maker {:#06x}, {}ACL {} x {} bytes",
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
            println!("[usbbt] port {place}: {count} devices found");
            for device in found.iter().flatten() {
                println!(
                    "[usbbt]   {} {} \"{}\"{}{}",
                    device.address,
                    if device.le { "LE" } else { "classic" },
                    core::str::from_utf8(device.name()).unwrap_or("?"),
                    match device.rssi {
                        Some(rssi) => Rssi(rssi),
                        None => Rssi(i8::MIN),
                    },
                    if device.is_input() { ", a keyboard or mouse" } else { "" }
                );
            }
        }
        Err(why) => println!("[usbbt] port {place}: looking for devices failed: {why}"),
    }
    controller.transport().pipe.pings
}

/// ", -60 dBm", or nothing.
struct Rssi(i8);

impl core::fmt::Display for Rssi {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        if self.0 == i8::MIN {
            return Ok(());
        }
        write!(f, ", {} dBm", self.0)
    }
}

fn main() -> i64 {
    let Some(link) = taaj::startup_handle(0) else {
        println!("[usbbt] started without its channel");
        return 1;
    };
    let mut pings = taaj::startup_handle(1);
    let mut out = [0u8; MESSAGE_MAX];
    // A number of this life's own: the Welcome that answers it ends what
    // was meant for the last one.
    let nonce = (taaj::ticks() as u32) | 1;
    let n = Message::Hello { nonce }.encode(&mut out);
    if taaj::send(link, &out[..n], &[]).is_err() {
        println!("[usbbt] usb is not there");
        return 2;
    }
    let mut welcomed = false;
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    loop {
        let mut waiting = [link, 0];
        let length = match pings {
            Some(channel) => {
                waiting[1] = channel;
                2
            }
            None => 1,
        };
        match taaj::object_wait(&waiting[..length]) {
            Ok(0) => match taaj::receive(link, &mut message, &mut handles) {
                Ok((n, given)) => {
                    for &handle in &handles[..given] {
                        let _ = taaj::close(handle);
                    }
                    let Some(m) = Message::decode(&message[..n]) else { continue };
                    welcomed |= m == Message::Welcome { nonce };
                    if let (true, Message::Attached(device)) = (welcomed, m) {
                        if let What::Radio { dci, .. } = device.what {
                            pings = drive(link, pings, device.slot, dci, Place(device.port, device.route));
                        }
                    }
                    // Reports of a radio already driven: nothing reads
                    // them yet.
                }
                Err(Error::PeerClosed) => return 0,
                Err(_) => return 3,
            },
            Ok(_) => {
                if let Some(channel) = pings {
                    if !taaj::answer_pings(channel) {
                        pings = None;
                    }
                }
            }
            Err(Error::PeerClosed) => return 0,
            Err(_) => return 3,
        }
    }
}
