//! usbserial - USB serial adapters (FTDI, CDC-ACM): the class driver.
//!
//! usb, the bus driver, configures an adapter and sets its line (115200
//! 8N1) as it attaches it, then hands it here (`usb::class`). What goes
//! out of it is the system log - the kernel's ring, read as logd reads
//! it - so a cable to another computer shows what this one is doing
//! with no screen and no COM1.
//!
//! An adapter is a keyboard anyone can plug in. Nothing it sends is
//! read: its bulk IN endpoint is never asked for, so typed bytes are
//! dropped by the adapter. Input comes only with the console's login
//! rules (K108) - the same as COM1's, never a shell without them - and
//! then only with `usbserial=input` on the command line
//! (`usb::serial::Gate`).
//!
//! Each adapter has a bounded outbox (`usb::serial::Writer`, 8 KiB).
//! The log's ring is read only as fast as an outbox has room, so the
//! stream's start is kept; when the log comes faster than the line takes
//! it, the ring loses its oldest and the stream says how many (as an
//! outbox does for an adapter that stops taking). Pulled out mid-write, the
//! piece in flight and everything waiting are dropped, and nothing more
//! is sent to it (host-tested in `usb`).
//!
//! Startup handles, from init:
//!   0  the channel to usb (send and receive)
//!   1  pings from init (abi::PING)
//!   2  the kernel's log ring (read only)
//!   3  the channels to the other USB controllers' usb (K76), as 0 is:
//!      one per place after the first, up to controllers::MOST (K76
//!      step 2: as many as the device table drives, `each usb 2` in
//!      usbserial.service); closed at their other end where there is none

#![no_std]
#![no_main]

use abi::log::{kind, Next, Reader, Ring};
use taaj::{println, Handle};
use usb::class::{controllers, Message, Place, What, MESSAGE_MAX, SERIAL_OUT_MAX};
use usb::serial::{Flavour, Writer, Written};

taaj::program!(main);

/// The most adapters driven at once.
const ADAPTERS: usize = 4;

/// The room a record of the log may take in an outbox: its text, each
/// `\n` made `\r\n` (twice its length at most), or a loss note.
const ROOM: usize = 2 * abi::log::TEXT_MAX + 40;
const _: () = assert!(ROOM <= usb::serial::OUTBOX, "an empty outbox takes any record");

struct Adapter {
    slot: u8,
    place: Place,
    writer: Writer,
    /// The request in flight, answered by `Done`.
    seq: u32,
}

struct Driver {
    /// The channel to each controller's usb (K76); None: no such one.
    links: [Option<Handle>; controllers::MOST],
    adapters: [Option<Adapter>; ADAPTERS],
    seq: u32,
}

impl Driver {
    /// `from`: which controller's usb it came from.
    fn message(&mut self, from: usize, message: Message) {
        match message {
            // That controller's adapters only: the other's go on.
            Message::Welcome { .. } => {
                for entry in &mut self.adapters {
                    if entry.as_ref().is_some_and(|a| controllers::of(a.slot) == from) {
                        *entry = None;
                    }
                }
            }
            Message::Attached(device) => {
                let What::Serial { flavour, .. } = device.what else { return };
                let place = Place(device.port, device.route);
                let Some(free) = self.adapters.iter().position(Option::is_none) else {
                    println!("[usbserial] port {place}: more adapters than {ADAPTERS} - not driven");
                    return;
                };
                let kind = match flavour {
                    Flavour::Ftdi => "FTDI",
                    Flavour::CdcAcm => "CDC-ACM",
                };
                println!("[usbserial] port {place}: {kind} adapter ({:04x}:{:04x}) - the system log, 115200 8N1, output only", device.vendor, device.product);
                let mut writer = Writer::new();
                writer.write(b"\r\n[usbserial] TheTaaJ's system log follows; nothing typed here is read\r\n");
                self.adapters[free] = Some(Adapter { slot: device.slot, place, writer, seq: 0 });
            }
            Message::Detached { slot } => {
                for entry in self.adapters.iter_mut() {
                    if let Some(adapter) = entry.as_mut().filter(|a| a.slot == slot) {
                        let dropped = adapter.writer.gone();
                        println!("[usbserial] port {}: pulled out - {dropped} bytes not sent", adapter.place);
                        *entry = None;
                    }
                }
            }
            Message::Done { seq, result } => {
                if let Some(adapter) = self.adapters.iter_mut().flatten().find(|a| a.seq == seq && seq != 0) {
                    adapter.writer.sent(result.map(|n| n as usize).map_err(|_| ()));
                    adapter.seq = 0;
                }
            }
            _ => {}
        }
    }

    /// The log's new text, to every adapter: `\n` as `\r\n`, as a
    /// terminal on the other end wants.
    fn write(&mut self, text: &[u8]) {
        for adapter in self.adapters.iter_mut().flatten() {
            for piece in text.split_inclusive(|&b| b == b'\n') {
                let written = match piece.split_last() {
                    Some((b'\n', line)) => {
                        let _ = adapter.writer.write(line);
                        adapter.writer.write(b"\r\n")
                    }
                    _ => adapter.writer.write(piece),
                };
                if written == Written::Gone {
                    break;
                }
            }
        }
    }

    /// Each adapter with nothing in flight: its next piece, to usb.
    fn send(&mut self) {
        let mut out = [0u8; MESSAGE_MAX];
        for adapter in self.adapters.iter_mut().flatten() {
            let mut data = [0u8; SERIAL_OUT_MAX];
            let Some(n) = adapter.writer.next(&mut data) else { continue };
            self.seq = self.seq.wrapping_add(1).max(1);
            adapter.seq = self.seq;
            let length = Message::SerialOut { seq: self.seq, slot: adapter.slot, length: n as u8, data }.for_controller().encode(&mut out);
            let link = self.links[controllers::of(adapter.slot)];
            if link.is_none_or(|link| taaj::send(link, &out[..length], &[]).is_err()) {
                // usb is not taking it: the piece is dropped and counted.
                adapter.writer.sent(Err(()));
                adapter.seq = 0;
            }
        }
    }

    fn any(&self) -> bool {
        self.adapters.iter().any(Option::is_some)
    }

    /// Whether the log's next record may be read: some adapter takes it
    /// all without its oldest bytes giving way. Any, not every: one
    /// adapter that stops taking (in flight for ever) does not hold the
    /// others; its own outbox drops its oldest, counted, as before.
    fn room(&self) -> bool {
        self.adapters.iter().flatten().any(|adapter| adapter.writer.room() >= ROOM)
    }
}

fn main() -> i64 {
    let (Some(link), pings, Some(memory)) = (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2)) else {
        println!("[usbserial] started without its channel to usb or the log");
        return 1;
    };
    let mut pings = pings;
    let ring = match (taaj::memory_size(memory), taaj::memory_map(memory, false)) {
        // SAFETY: the kernel's ring, mapped for as long as this runs.
        (Ok(size), Ok(base)) => unsafe { Ring::open(base, size as usize) },
        _ => None,
    };
    let Some(ring) = ring else {
        println!("[usbserial] no system log ring - nothing to send");
        return 1;
    };
    let mut reader = Reader::new(ring);

    let mut out = [0u8; MESSAGE_MAX];
    // A number of this life's own: the Welcome that answers it ends
    // what was meant for the last one.
    let nonce = (taaj::ticks() as u32) | 1;
    let n = Message::Hello { nonce }.encode(&mut out);
    if taaj::send(link, &out[..n], &[]).is_err() {
        println!("[usbserial] usb is not there");
        return 2;
    }
    // The other controllers', where there are (K76; from handle 3, one
    // per place after the first - K76 step 2): init closed the other end
    // where there is none.
    let links: [Option<Handle>; controllers::MOST] = core::array::from_fn(|number| {
        if number == 0 {
            Some(link)
        } else {
            taaj::startup_handle(2 + number as u64).filter(|&link| taaj::send(link, &out[..n], &[]).is_ok())
        }
    });
    let mut driver = Driver { links, adapters: [const { None }; ADAPTERS], seq: 0 };
    let mut welcomed = [false; controllers::MOST];

    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    loop {
        // The log is read only while an adapter is there: the first one
        // gets what the ring still holds, later ones what comes after
        // them. A record is read only while an adapter has room for it
        // (`ROOM`): the ring's backlog is more than an outbox, and read
        // all at once it pushed the stream's first line out (usb64-test,
        // "[lost 6917 bytes]": TheJat-WSL's mailbox 29). If the line is
        // slower than the log, the ring loses its oldest and the reader
        // says so (`Next::Lost`), as logd's does.
        if driver.any() {
            while driver.room() {
                match reader.next() {
                    Next::Record(record) => match record.kind {
                        kind::KERNEL | kind::PROGRAM | kind::CRASH => driver.write(record.text),
                        _ => {}
                    },
                    Next::Lost(bytes) => {
                        let mut note = [0u8; 40];
                        let n = usb::serial::lost_note(bytes as u64, &mut note);
                        driver.write(&note[..n]);
                    }
                    Next::Empty => break,
                }
            }
            driver.send();
        }

        // The controllers' channels, then init's pings.
        let mut waiting = [0; controllers::MOST + 1];
        let mut whose = [0; controllers::MOST];
        let mut length = 0;
        for (number, link) in driver.links.iter().enumerate() {
            if let Some(link) = *link {
                (waiting[length], whose[length]) = (link, number);
                length += 1;
            }
        }
        let buses = length;
        if let Some(channel) = pings {
            waiting[length] = channel;
            length += 1;
        }
        // The ring has nothing to wait on: looked at every 50 ms while
        // an adapter is there.
        let ready = if driver.any() {
            taaj::object_wait_until(&waiting[..length], taaj::ticks() + 5)
        } else {
            taaj::object_wait(&waiting[..length]).map(Some)
        };
        match ready {
            Ok(Some(which)) if which < buses => match taaj::receive(waiting[which], &mut message, &mut handles) {
                Ok((n, given)) => {
                    for &handle in &handles[..given] {
                        let _ = taaj::close(handle);
                    }
                    let from = whose[which];
                    if let Some(m) = Message::decode(&message[..n]).and_then(|m| m.from_controller(from)) {
                        welcomed[from] |= m == Message::Welcome { nonce };
                        if welcomed[from] {
                            driver.message(from, m);
                        }
                    }
                }
                Err(_) => return 3,
            },
            Ok(Some(_)) => {
                if let Some(channel) = pings {
                    if !taaj::answer_pings(channel) {
                        pings = None;
                    }
                }
            }
            Ok(None) => {}
            Err(_) => return 3,
        }
    }
}
