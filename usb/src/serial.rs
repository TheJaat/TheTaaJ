//! USB serial adapters (K78's classes; `usbserial`): what the bus and the
//! class driver need to know about them, with no controller in sight -
//! so all of it is host-tested.
//!
//! Two kinds, the common ones:
//!
//! - **FTDI** (vendor 0x0403: FT232R, FT2232, FT4232, FT232H, FT230X),
//!   what QEMU's `usb-serial` is. One vendor-specific interface with a
//!   bulk endpoint each way. It is set up with vendor requests (reset,
//!   no flow control, the baud rate as a divisor of its 3 MHz clock, 8
//!   data bits, no parity, one stop bit), and every packet it sends in
//!   begins with two status bytes, which are not data.
//! - **CDC-ACM** (the USB class "communications, abstract control
//!   model": most other adapters and boards): a control interface (class
//!   2, subclass 2) and a data interface (class 0x0A) with the bulk
//!   endpoints. Set up with SET_LINE_CODING and SET_CONTROL_LINE_STATE.
//!
//! **Anyone can plug one in.** So what comes in through it is treated as
//! any other untrusted keyboard: by default an adapter only *shows the
//! system's log* - input is read and dropped - until the boot's command
//! line turns input on (`usbserial=input`, `Gate`). And when it is on,
//! the adapter is a terminal under the same rules as COM1's - never a
//! shell without them. The command line is the boot menu's (K133): whoever
//! can change it already has the machine.
//!
//! **Bounded.** What waits to go out is an `Outbox` of a fixed size; when
//! it is full the oldest bytes give way and the loss is counted, said in
//! the stream once there is room. An adapter pulled out mid-write
//! (`Writer::gone`) ends what was in flight and what was waiting, and
//! every later write is refused at once - nothing waits for it.

use crate::descriptor::{Configuration, Interface};
use crate::xhci::Setup;

/// FTDI's vendor ID, and the products of it driven here (each one
/// interface used: the first of the dual and quad chips).
pub const FTDI: u16 = 0x0403;
pub const FTDI_PRODUCTS: [u16; 5] = [0x6001, 0x6010, 0x6011, 0x6014, 0x6015];

/// CDC: the control interface's class and subclass (ACM), and the data
/// interface's class.
pub const CLASS_CDC: u8 = 0x02;
pub const CDC_ACM: u8 = 0x02;
pub const CLASS_CDC_DATA: u8 = 0x0A;
/// A vendor-specific interface (FTDI's).
pub const CLASS_VENDOR: u8 = 0xFF;

/// The speed every adapter is set to: what COM1 runs at.
pub const BAUD: u32 = 115_200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flavour {
    Ftdi,
    CdcAcm,
}

/// An adapter in a configuration: its kind, the interface with the bulk
/// endpoints, and (CDC) the control interface's number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub flavour: Flavour,
    pub data: Interface,
    pub control: u8,
    /// FTDI: how many ports the chip has (its requests differ by it).
    pub ports: u8,
}

/// The serial adapter in a device, if it is one.
pub fn adapter(vendor: u16, product: u16, config: &Configuration) -> Option<Found> {
    let interfaces = || config.interfaces.iter().flatten();
    let bulk_both = |i: &&Interface| i.bulk_in.is_some() && i.bulk_out.is_some();
    if vendor == FTDI && FTDI_PRODUCTS.contains(&product) {
        let data = interfaces().find(|i| i.class == CLASS_VENDOR && bulk_both(i))?;
        let ports = match product {
            0x6010 => 2,
            0x6011 => 4,
            _ => 1,
        };
        return Some(Found { flavour: Flavour::Ftdi, data: *data, control: data.number, ports });
    }
    let control = interfaces().find(|i| i.class == CLASS_CDC && i.subclass == CDC_ACM)?;
    let data = interfaces().find(|i| i.class == CLASS_CDC_DATA && bulk_both(i))?;
    Some(Found { flavour: Flavour::CdcAcm, data: *data, control: control.number, ports: 1 })
}

/// FTDI's vendor requests (host to device, to the device).
const FTDI_RESET: u8 = 0;
const FTDI_SET_FLOW_CONTROL: u8 = 2;
const FTDI_SET_BAUD_RATE: u8 = 3;
const FTDI_SET_DATA: u8 = 4;
/// Its clock, which the baud rate divides: 3 MHz, in eighths of a step.
const FTDI_CLOCK: u32 = 3_000_000;

/// FTDI's divisor for `baud`, as (value, index): an integer part and a
/// fraction in eighths, the fraction's code in bits 14-15 of the value
/// and bit 0 of the index (FTDI's AN232B-05). 115200 is 26, exactly
/// (3000000 / 115200 = 26.04).
pub fn ftdi_divisor(baud: u32) -> (u16, u16) {
    // In eighths, rounded to the nearest.
    let eighths = (FTDI_CLOCK * 8 + baud / 2) / baud.max(1);
    let (whole, fraction) = (eighths / 8, eighths % 8);
    // The fractions it has: 0, 1/8, 1/4, 3/8, 1/2, 5/8, 3/4, 7/8, coded
    // 0, 3, 2, 4, 1, 5, 6, 7.
    const CODE: [u32; 8] = [0, 3, 2, 4, 1, 5, 6, 7];
    let code = CODE[fraction as usize];
    let value = (whole & 0x3FFF) | ((code & 3) << 14);
    let index = code >> 2;
    (value as u16, index as u16)
}

/// The control requests that set an adapter up: 115200 baud, 8 data
/// bits, no parity, one stop bit, no flow control; CDC with DTR and RTS
/// raised (many boards send nothing until they are). With CDC's one data
/// stage (the line coding's 7 bytes, `line_coding`); FTDI's have none.
pub fn setup(found: &Found) -> [Option<Setup>; 4] {
    match found.flavour {
        Flavour::Ftdi => {
            // FTDI's requests name the port in the index: 0 on the
            // single-port chips, 1 for the first of a dual or quad one -
            // where the baud rate's own index bit moves up a byte (as
            // Linux's ftdi_sio does).
            let multi = found.ports > 1;
            let port = if multi { u16::from(found.data.number) + 1 } else { 0 };
            let (value, index) = ftdi_divisor(BAUD);
            let baud_index = if multi { (index << 8) | port } else { index };
            [
                Some(Setup { request_type: 0x40, request: FTDI_RESET, value: 0, index: port, length: 0 }),
                Some(Setup { request_type: 0x40, request: FTDI_SET_FLOW_CONTROL, value: 0, index: port, length: 0 }),
                Some(Setup { request_type: 0x40, request: FTDI_SET_BAUD_RATE, value, index: baud_index, length: 0 }),
                Some(Setup { request_type: 0x40, request: FTDI_SET_DATA, value: 8, index: port, length: 0 }),
            ]
        }
        Flavour::CdcAcm => {
            let interface = u16::from(found.control);
            [
                Some(Setup { request_type: 0x21, request: 0x20, value: 0, index: interface, length: 7 }),
                Some(Setup { request_type: 0x21, request: 0x22, value: 0x3, index: interface, length: 0 }),
                None,
                None,
            ]
        }
    }
}

/// CDC's SET_LINE_CODING data: the rate (little-endian), one stop bit
/// (0), no parity (0), 8 data bits.
pub fn line_coding() -> [u8; 7] {
    let rate = BAUD.to_le_bytes();
    [rate[0], rate[1], rate[2], rate[3], 0, 0, 8]
}

/// The data in what an adapter sent in: FTDI starts each packet of
/// `packet` bytes with two status bytes, which are taken out (in place;
/// the length of the data left is returned); CDC's is all data.
pub fn received(flavour: Flavour, bytes: &mut [u8], packet: usize) -> usize {
    if flavour == Flavour::CdcAcm {
        return bytes.len();
    }
    let packet = packet.max(3);
    let mut kept = 0;
    let mut at = 0;
    while at < bytes.len() {
        let end = (at + packet).min(bytes.len());
        let data = (at + 2).min(end);
        bytes.copy_within(data..end, kept);
        kept += end - data;
        at = end;
    }
    kept
}

/// Whether what is typed into adapters is read: off unless the boot's
/// command line has the word `usbserial=input`. Off, input is drained
/// and dropped - the adapter only shows the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gate {
    pub input: bool,
}

impl Gate {
    pub fn from_command_line(line: &[u8]) -> Gate {
        Gate { input: line.split(|&b| b == b' ').any(|word| word == b"usbserial=input") }
    }
}

/// What waits to go out of one adapter: at most `OUTBOX` bytes. When a
/// write does not fit, the oldest bytes give way; how many is counted,
/// and said in the stream (`LOST` and the count) when there is room.
pub const OUTBOX: usize = 8 * 1024;

pub struct Outbox {
    bytes: [u8; OUTBOX],
    start: usize,
    length: usize,
    /// Bytes dropped since the last time it was said.
    pub lost: u64,
    /// Bytes dropped in all.
    pub lost_total: u64,
}

impl Default for Outbox {
    fn default() -> Self {
        Self::new()
    }
}

impl Outbox {
    pub const fn new() -> Outbox {
        Outbox { bytes: [0; OUTBOX], start: 0, length: 0, lost: 0, lost_total: 0 }
    }

    pub fn len(&self) -> usize {
        self.length
    }

    pub fn is_empty(&self) -> bool {
        self.length == 0
    }

    /// Adds `data`; the oldest bytes give way if it does not fit, and
    /// only the last `OUTBOX` bytes of a longer one are kept.
    pub fn push(&mut self, data: &[u8]) {
        let data = if data.len() > OUTBOX {
            self.drop_oldest(self.length);
            self.lost += (data.len() - OUTBOX) as u64;
            self.lost_total += (data.len() - OUTBOX) as u64;
            &data[data.len() - OUTBOX..]
        } else {
            data
        };
        let free = OUTBOX - self.length;
        if data.len() > free {
            self.drop_oldest(data.len() - free);
        }
        for &byte in data {
            self.bytes[(self.start + self.length) % OUTBOX] = byte;
            self.length += 1;
        }
    }

    fn drop_oldest(&mut self, count: usize) {
        let count = count.min(self.length);
        self.start = (self.start + count) % OUTBOX;
        self.length -= count;
        self.lost += count as u64;
        self.lost_total += count as u64;
    }

    /// Copies up to `out.len()` of the oldest bytes into `out` without
    /// taking them (they go when `taken` says they were sent).
    pub fn peek(&self, out: &mut [u8]) -> usize {
        let n = out.len().min(self.length);
        for (k, slot) in out[..n].iter_mut().enumerate() {
            *slot = self.bytes[(self.start + k) % OUTBOX];
        }
        n
    }

    /// The oldest `count` bytes were sent.
    pub fn taken(&mut self, count: usize) {
        let count = count.min(self.length);
        self.start = (self.start + count) % OUTBOX;
        self.length -= count;
    }

    /// Empties it (the adapter is gone).
    pub fn clear(&mut self) {
        self.start = 0;
        self.length = 0;
        self.lost = 0;
    }
}

/// The note put in the stream where bytes were lost: "\r\n[lost N
/// bytes]\r\n", in `out`; its length.
pub fn lost_note(count: u64, out: &mut [u8; 40]) -> usize {
    let mut digits = [0u8; 20];
    let mut n = 0;
    let mut left = count;
    loop {
        digits[n] = b'0' + (left % 10) as u8;
        n += 1;
        left /= 10;
        if left == 0 {
            break;
        }
    }
    let mut at = 0;
    for &b in b"\r\n[lost " {
        out[at] = b;
        at += 1;
    }
    for k in (0..n).rev() {
        out[at] = digits[k];
        at += 1;
    }
    for &b in b" bytes]\r\n" {
        out[at] = b;
        at += 1;
    }
    at
}

/// One adapter's writing, as a state: what the driver may do next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Writing {
    /// Nothing in flight: the next piece may be sent.
    Idle,
    /// `n` bytes in flight (a bulk OUT asked for, not yet answered).
    InFlight(usize),
    /// The adapter is gone: nothing more is sent, everything is refused.
    Gone,
}

/// What a write to an adapter came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Written {
    /// Queued, to go out.
    Queued,
    /// The adapter is gone: refused at once.
    Gone,
}

/// One adapter's output: the `Outbox`, and what is in flight.
pub struct Writer {
    pub outbox: Outbox,
    pub state: Writing,
}

impl Default for Writer {
    fn default() -> Self {
        Self::new()
    }
}

impl Writer {
    pub const fn new() -> Writer {
        Writer { outbox: Outbox::new(), state: Writing::Idle }
    }

    /// Text to send: queued, or refused if the adapter is gone.
    pub fn write(&mut self, data: &[u8]) -> Written {
        if self.state == Writing::Gone {
            return Written::Gone;
        }
        self.outbox.push(data);
        Written::Queued
    }

    /// The next piece to send, into `out` (at most its length), if
    /// nothing is in flight: a loss note first if bytes were dropped.
    /// The piece is then in flight until `sent`.
    pub fn next(&mut self, out: &mut [u8]) -> Option<usize> {
        if self.state != Writing::Idle {
            return None;
        }
        if self.outbox.lost > 0 {
            let mut note = [0u8; 40];
            let n = lost_note(self.outbox.lost, &mut note);
            if out.len() >= n {
                out[..n].copy_from_slice(&note[..n]);
                self.outbox.lost = 0;
                // The note is not in the outbox: nothing to take when sent.
                self.state = Writing::InFlight(0);
                return Some(n);
            }
        }
        let n = self.outbox.peek(out);
        if n == 0 {
            return None;
        }
        self.state = Writing::InFlight(n);
        Some(n)
    }

    /// The piece in flight was answered: `Ok(count)` bytes went out (the
    /// rest is sent again), or it failed - the piece is dropped, counted
    /// as lost, so one bad transfer cannot stop the stream for ever.
    pub fn sent(&mut self, result: Result<usize, ()>) {
        let Writing::InFlight(n) = self.state else { return };
        match result {
            Ok(count) => self.outbox.taken(count.min(n)),
            Err(()) => {
                self.outbox.taken(n);
                self.outbox.lost += n as u64;
                self.outbox.lost_total += n as u64;
            }
        }
        self.state = Writing::Idle;
    }

    /// How many more bytes it takes before the oldest give way. The
    /// writer of a backlog - usbserial reading the log's ring - takes no
    /// more than this, so that the start of the stream (its first line)
    /// is never what gives way while the line is merely slower than the
    /// backlog; the ring then counts what it loses, newest kept. 0 for
    /// an adapter that is gone.
    pub fn room(&self) -> usize {
        if self.state == Writing::Gone {
            return 0;
        }
        OUTBOX - self.outbox.len()
    }

    /// The adapter was pulled out: what was in flight and waiting is
    /// dropped (counted), and from now every write is refused at once.
    /// Returns how many bytes were dropped.
    pub fn gone(&mut self) -> usize {
        let dropped = self.outbox.len();
        self.outbox.lost_total += dropped as u64;
        self.outbox.clear();
        self.state = Writing::Gone;
        dropped
    }
}
