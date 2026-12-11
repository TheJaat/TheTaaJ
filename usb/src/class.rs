//! What the bus driver and the class drivers say to each other (K78).
//!
//! `usb`, the bus driver, has the controller: it enumerates what is
//! plugged in (hubs too), and hands each device it does not keep to the
//! program for its class - keyboards and mice to `usbhid`, sticks to
//! `usbstorage` - over a channel each. A bug in a class driver then
//! costs that driver a restart, not the controller and every other
//! device with it (before K78 one program did it all: a stick that
//! confused its code took the keyboard down too).
//!
//! Each message is a few bytes, little-endian, its first byte saying
//! what it is:
//!
//!   - `Hello` (class -> bus): the class driver has (re)started, with a
//!     number of its own. The bus answers `Welcome` with that number,
//!     then an `Attached` for each of its devices there are. A class
//!     driver throws away everything before that `Welcome`: what its
//!     last life was told and asked for.
//!   - `Welcome` (bus -> class): from here on, what is so now - every
//!     device handed over before is gone. The bus also sends one, with
//!     number 0, when it starts: a class driver that outlived the bus
//!     hears so, and takes the devices of the new one. To
//!     `usbstorage` it carries a handle: the buffer its commands use, DMA
//!     memory of `storage::BUFFER` bytes laid out as `storage` says.
//!   - `Attached`, `Detached` (bus -> class): a device of its class came,
//!     or went (its slot; a slot is used again only after `Detached`).
//!   - `Report` (bus -> usbhid): what a keyboard's or a mouse's interrupt
//!     endpoint said - the bus asks for the next one itself.
//!   - `Iso` (usbaudio -> bus, K240): a batch of a speaker's packets -
//!     so many frames from the sound buffer, cut into so many packets
//!     (`audio::split`) - queued on its isochronous endpoint, answered
//!     with `Done` once the last has been sent. The bus checks it as it
//!     checks a stick's: the speaker's endpoint, its frame size, no
//!     packet past its largest, inside the buffer and inside one page.
//!     To `usbaudio` the `Welcome` carries the sound buffer.
//!   - `Bulk`, `ClearStall`, `Reset` (usbstorage -> bus): a stick's
//!     `storage::Transport`, each answered with `Done`. The bus checks
//!     each against what it handed out: a slot that is one of the
//!     class's sticks, one of its two bulk endpoints, inside the buffer.
//!     The class driver never names a control request of its own: the
//!     two the class needs are asked for by name.

use crate::storage::Pipes;
use crate::xhci::Failure;

/// The most a report carries (`device::REPORT_MAX`).
pub const REPORT_MAX: usize = crate::device::REPORT_MAX;

/// The longest message, in bytes.
pub const MESSAGE_MAX: usize = 4 + REPORT_MAX;

/// What a device handed to a class driver is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    /// A boot keyboard: its interrupt endpoint (DCI) and packet size.
    Keyboard { dci: u8, packet: u16 },
    /// A boot mouse, likewise.
    Mouse { dci: u8, packet: u16 },
    /// A stick: its bulk pipes, configured.
    Stick(Pipes),
    /// A speaker (K240), set up: its isochronous endpoint (DCI) and
    /// largest packet, the time between packets, its frames (channels,
    /// bytes per sample, bits used) and the rate it was set to.
    Speaker(Sound),
}

/// What a speaker's class driver needs to play to it (K240).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sound {
    pub dci: u8,
    pub packet: u16,
    pub interval_us: u32,
    pub channels: u8,
    pub sample_bytes: u8,
    pub bits: u8,
    pub rate: u32,
}

impl Sound {
    pub const fn frame_bytes(&self) -> usize {
        self.channels as usize * self.sample_bytes as usize
    }

    /// Frames in an interval, at most (rounded up).
    pub fn frames_per_packet(&self) -> usize {
        (u64::from(self.rate) * u64::from(self.interval_us)).div_ceil(1_000_000) as usize
    }
}

/// A device, as the bus hands it over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Device {
    pub slot: u8,
    /// Where it is, for the log: its root port and its route below it.
    pub port: u8,
    pub route: u32,
    /// The port speed ID (`xhci::Speed::id`).
    pub speed: u8,
    pub vendor: u16,
    pub product: u16,
    pub what: What,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    Hello { nonce: u32 },
    Welcome { nonce: u32 },
    Attached(Device),
    Detached { slot: u8 },
    Report { slot: u8, dci: u8, length: u8, data: [u8; REPORT_MAX] },
    Bulk { seq: u32, slot: u8, dci: u8, at: u32, length: u32 },
    ClearStall { seq: u32, slot: u8, dci: u8 },
    Reset { seq: u32, slot: u8 },
    /// `frames` frames of `frame` bytes at `at` in the sound buffer, in
    /// `packets` packets (K240).
    Iso { seq: u32, slot: u8, dci: u8, at: u32, frames: u32, frame: u8, packets: u8 },
    /// The answer to the request `seq`: the bytes moved, or why not.
    Done { seq: u32, result: Result<u32, Failure> },
}

const HELLO: u8 = 1;
const WELCOME: u8 = 2;
const ATTACHED: u8 = 3;
const DETACHED: u8 = 4;
const REPORT: u8 = 5;
const BULK: u8 = 6;
const CLEAR_STALL: u8 = 7;
const RESET: u8 = 8;
const DONE: u8 = 9;
// 17: Track E's line 13 numbers its messages 10 to 16, and DUMP
// (watchdog-1) is 18 - docs/merge-plans/devices.md, J; drivers.md, U.
const ISO: u8 = 17;

const KEYBOARD: u8 = 1;
const MOUSE: u8 = 2;
const STICK: u8 = 3;
// 9: Track E's line 13 numbers its kinds 4 to 8 (SERIAL_FTDI to RADIO);
// a speaker as 4 would be read as an FTDI adapter (devices.md, J).
const SPEAKER: u8 = 9;

/// `Done`'s result: the bytes moved, a completion code, or -1 for "no
/// answer in time".
const TIMED_OUT: i32 = -1;

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

impl Message {
    /// Writes the message into `out`; returns its length.
    pub fn encode(&self, out: &mut [u8; MESSAGE_MAX]) -> usize {
        let mut put = Put { out, at: 0 };
        match *self {
            Message::Hello { nonce } => {
                put.u8(HELLO);
                put.u32(nonce);
            }
            Message::Welcome { nonce } => {
                put.u8(WELCOME);
                put.u32(nonce);
            }
            Message::Attached(d) => {
                put.u8(ATTACHED);
                put.u8(d.slot);
                put.u8(d.port);
                put.u8(d.speed);
                put.u32(d.route);
                put.u16(d.vendor);
                put.u16(d.product);
                match d.what {
                    What::Keyboard { dci, packet } | What::Mouse { dci, packet } => {
                        put.u8(if matches!(d.what, What::Keyboard { .. }) { KEYBOARD } else { MOUSE });
                        put.u8(dci);
                        put.u16(packet);
                    }
                    What::Stick(p) => {
                        put.u8(STICK);
                        // The slot is the device's: not sent twice.
                        for b in [p.interface, p.out_dci, p.in_dci, p.out_address, p.in_address] {
                            put.u8(b);
                        }
                    }
                    What::Speaker(s) => {
                        put.u8(SPEAKER);
                        put.u8(s.dci);
                        put.u16(s.packet);
                        put.u32(s.interval_us);
                        put.u8(s.channels);
                        put.u8(s.sample_bytes);
                        put.u8(s.bits);
                        put.u32(s.rate);
                    }
                }
            }
            Message::Detached { slot } => {
                put.u8(DETACHED);
                put.u8(slot);
            }
            Message::Report { slot, dci, length, data } => {
                put.u8(REPORT);
                put.u8(slot);
                put.u8(dci);
                let n = usize::from(length).min(REPORT_MAX);
                put.u8(n as u8);
                put.bytes(&data[..n]);
            }
            Message::Bulk { seq, slot, dci, at, length } => {
                put.u8(BULK);
                put.u32(seq);
                put.u8(slot);
                put.u8(dci);
                put.u32(at);
                put.u32(length);
            }
            Message::Iso { seq, slot, dci, at, frames, frame, packets } => {
                put.u8(ISO);
                put.u32(seq);
                put.u8(slot);
                put.u8(dci);
                put.u32(at);
                put.u32(frames);
                put.u8(frame);
                put.u8(packets);
            }
            Message::ClearStall { seq, slot, dci } => {
                put.u8(CLEAR_STALL);
                put.u32(seq);
                put.u8(slot);
                put.u8(dci);
            }
            Message::Reset { seq, slot } => {
                put.u8(RESET);
                put.u32(seq);
                put.u8(slot);
            }
            Message::Done { seq, result } => {
                put.u8(DONE);
                put.u32(seq);
                let value = match result {
                    Ok(moved) => {
                        put.u8(0);
                        moved
                    }
                    Err(Failure::Code(code)) => {
                        put.u8(1);
                        u32::from(code)
                    }
                    Err(Failure::TimedOut) => {
                        put.u8(1);
                        TIMED_OUT as u32
                    }
                };
                put.u32(value);
            }
        }
        put.at
    }

    /// The message in `b`, if it is one.
    pub fn decode(b: &[u8]) -> Option<Message> {
        let message = match *b.first()? {
            HELLO => Message::Hello { nonce: u32_at(b, 1)? },
            WELCOME => Message::Welcome { nonce: u32_at(b, 1)? },
            ATTACHED => {
                let (slot, port, speed) = (*b.get(1)?, *b.get(2)?, *b.get(3)?);
                let (route, vendor, product) = (u32_at(b, 4)?, u16_at(b, 8)?, u16_at(b, 10)?);
                let what = match *b.get(12)? {
                    KEYBOARD => What::Keyboard { dci: *b.get(13)?, packet: u16_at(b, 14)? },
                    MOUSE => What::Mouse { dci: *b.get(13)?, packet: u16_at(b, 14)? },
                    STICK => What::Stick(Pipes {
                        slot,
                        interface: *b.get(13)?,
                        out_dci: *b.get(14)?,
                        in_dci: *b.get(15)?,
                        out_address: *b.get(16)?,
                        in_address: *b.get(17)?,
                    }),
                    SPEAKER => What::Speaker(Sound {
                        dci: *b.get(13)?,
                        packet: u16_at(b, 14)?,
                        interval_us: u32_at(b, 16)?,
                        channels: *b.get(20)?,
                        sample_bytes: *b.get(21)?,
                        bits: *b.get(22)?,
                        rate: u32_at(b, 23)?,
                    }),
                    _ => return None,
                };
                Message::Attached(Device { slot, port, route, speed, vendor, product, what })
            }
            DETACHED => Message::Detached { slot: *b.get(1)? },
            REPORT => {
                let (slot, dci, length) = (*b.get(1)?, *b.get(2)?, *b.get(3)?);
                let n = usize::from(length);
                if n > REPORT_MAX {
                    return None;
                }
                let mut data = [0u8; REPORT_MAX];
                data[..n].copy_from_slice(b.get(4..4 + n)?);
                Message::Report { slot, dci, length, data }
            }
            BULK => Message::Bulk { seq: u32_at(b, 1)?, slot: *b.get(5)?, dci: *b.get(6)?, at: u32_at(b, 7)?, length: u32_at(b, 11)? },
            ISO => Message::Iso {
                seq: u32_at(b, 1)?,
                slot: *b.get(5)?,
                dci: *b.get(6)?,
                at: u32_at(b, 7)?,
                frames: u32_at(b, 11)?,
                frame: *b.get(15)?,
                packets: *b.get(16)?,
            },
            CLEAR_STALL => Message::ClearStall { seq: u32_at(b, 1)?, slot: *b.get(5)?, dci: *b.get(6)? },
            RESET => Message::Reset { seq: u32_at(b, 1)?, slot: *b.get(5)? },
            DONE => {
                let (seq, failed, value) = (u32_at(b, 1)?, *b.get(5)?, u32_at(b, 6)?);
                let result = match (failed, value as i32) {
                    (0, _) => Ok(value),
                    (_, TIMED_OUT) => Err(Failure::TimedOut),
                    _ => Err(Failure::Code(u8::try_from(value).ok()?)),
                };
                Message::Done { seq, result }
            }
            _ => return None,
        };
        Some(message)
    }
}

struct Put<'a> {
    out: &'a mut [u8; MESSAGE_MAX],
    at: usize,
}

impl Put<'_> {
    fn bytes(&mut self, b: &[u8]) {
        self.out[self.at..self.at + b.len()].copy_from_slice(b);
        self.at += b.len();
    }
    fn u8(&mut self, v: u8) {
        self.bytes(&[v]);
    }
    fn u16(&mut self, v: u16) {
        self.bytes(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.bytes(&v.to_le_bytes());
    }
}

/// Where a device is, for the log: its root port, then the hub port at
/// each tier below it - "13" on the root port, "13.2" behind a hub.
#[derive(Clone, Copy)]
pub struct Place(pub u8, pub u32);

impl core::fmt::Display for Place {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        write!(f, "{}", self.0)?;
        let mut route = self.1;
        while route & 0xF != 0 {
            write!(f, ".{}", route & 0xF)?;
            route >>= 4;
        }
        Ok(())
    }
}

/// Whether a stick's request asks only for what its class driver was
/// given: one of its bulk endpoints, inside its buffer. The bus checks
/// every `Bulk` with this before it moves a byte.
pub fn bulk_allowed(pipes: &Pipes, dci: u8, at: u32, length: u32) -> bool {
    pipes.has(dci) && (at as usize).checked_add(length as usize).is_some_and(|end| end <= crate::storage::BUFFER)
}

/// Whether a speaker's batch asks only for what its class driver was
/// given (K240): the speaker's endpoint, its frame size, 1 to
/// `BATCH_PACKETS_MAX` packets none past its largest, inside the sound
/// buffer and inside one page of it (so no TRB crosses 64 KiB). The bus
/// checks every `Iso` with this before it queues a packet; the packets'
/// lengths are `audio::split`'s.
pub fn iso_allowed(sound: &Sound, dci: u8, at: u32, frames: u32, frame: u8, packets: u8) -> bool {
    let (packets, frames) = (usize::from(packets), frames as usize);
    let bytes = frames.checked_mul(usize::from(frame));
    let at = at as usize;
    let largest = frames.div_ceil(packets.max(1)) * usize::from(frame);
    dci == sound.dci
        && usize::from(frame) == sound.frame_bytes()
        && (1..=crate::audio::BATCH_PACKETS_MAX).contains(&packets)
        && frames > 0
        && largest <= usize::from(sound.packet)
        && bytes.and_then(|b| at.checked_add(b)).is_some_and(|end| end <= crate::audio::BUFFER && (end - 1) / crate::audio::BATCH_SPAN == at / crate::audio::BATCH_SPAN)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round(m: Message) {
        let mut out = [0u8; MESSAGE_MAX];
        let n = m.encode(&mut out);
        assert_eq!(Message::decode(&out[..n]), Some(m), "{m:?}");
        // Cut short anywhere, it is not a message.
        for short in 0..n {
            if let Some(got) = Message::decode(&out[..short]) {
                panic!("{m:?} cut to {short} bytes decoded as {got:?}");
            }
        }
    }

    #[test]
    fn every_message_comes_back_as_it_went() {
        let pipes = Pipes { slot: 7, interface: 0, out_dci: 4, in_dci: 3, out_address: 0x02, in_address: 0x81 };
        let device = |what| Device { slot: 7, port: 13, route: 0x21, speed: 3, vendor: 0x46F4, product: 1, what };
        let mut data = [0u8; REPORT_MAX];
        data[..8].copy_from_slice(&[2, 0, 4, 0, 0, 0, 0, 0]);
        for m in [
            Message::Hello { nonce: 0x1234_5678 },
            Message::Welcome { nonce: 0x1234_5678 },
            Message::Welcome { nonce: 0 },
            Message::Attached(device(What::Keyboard { dci: 3, packet: 8 })),
            Message::Attached(device(What::Mouse { dci: 5, packet: 4 })),
            Message::Attached(device(What::Stick(pipes))),
            Message::Attached(device(What::Speaker(sound()))),
            Message::Iso { seq: 77, slot: 7, dci: 2, at: 0x3000, frames: 240, frame: 4, packets: 5 },
            Message::Detached { slot: 7 },
            Message::Report { slot: 7, dci: 3, length: 8, data },
            Message::Report { slot: 1, dci: 3, length: 0, data: [0; REPORT_MAX] },
            Message::Bulk { seq: 0x0102_0304, slot: 7, dci: 4, at: 0x1000, length: 0x2_0000 },
            Message::ClearStall { seq: 9, slot: 7, dci: 3 },
            Message::Reset { seq: 10, slot: 7 },
            Message::Done { seq: 11, result: Ok(13) },
            Message::Done { seq: 12, result: Err(Failure::Code(6)) },
            Message::Done { seq: 13, result: Err(Failure::TimedOut) },
        ] {
            round(m);
        }
    }

    #[test]
    fn nonsense_is_not_a_message() {
        assert_eq!(Message::decode(&[]), None);
        assert_eq!(Message::decode(&[0]), None);
        assert_eq!(Message::decode(&[200, 1, 2, 3]), None);
        // A report longer than a report can be.
        assert_eq!(Message::decode(&[REPORT, 1, 3, REPORT_MAX as u8 + 1]), None);
        // A device of no kind.
        let mut b = [0u8; 18];
        b[0] = ATTACHED;
        b[12] = 9;
        assert_eq!(Message::decode(&b), None);
        // A completion code that does not fit a byte.
        let mut b = [0u8; 10];
        b[0] = DONE;
        b[5] = 1;
        b[6..10].copy_from_slice(&300u32.to_le_bytes());
        assert_eq!(Message::decode(&b), None);
    }

    fn sound() -> Sound {
        Sound { dci: 2, packet: 192, interval_us: 1000, channels: 2, sample_bytes: 2, bits: 16, rate: 48_000 }
    }

    #[test]
    fn a_speaker_reaches_only_its_own_endpoint_and_buffer() {
        let s = sound();
        assert_eq!((s.frame_bytes(), s.frames_per_packet()), (4, 48));
        assert!(iso_allowed(&s, 2, 0, 240, 4, 5));
        assert!(iso_allowed(&s, 2, 15 * 4096, 240, 4, 5), "the last page");
        assert!(iso_allowed(&s, 2, 4096 - 960, 240, 4, 5), "to a page's end");
        assert!(!iso_allowed(&s, 4, 0, 240, 4, 5), "an endpoint not its own");
        assert!(!iso_allowed(&s, 2, 0, 240, 2, 5), "another frame size");
        assert!(!iso_allowed(&s, 2, 0, 241, 4, 5), "a packet of 49 frames: 196 bytes");
        assert!(!iso_allowed(&s, 2, 0, 0, 4, 1), "nothing");
        assert!(!iso_allowed(&s, 2, 0, 8, 4, 0), "no packets");
        assert!(!iso_allowed(&s, 2, 0, 9 * 48, 4, 9), "more packets than a batch");
        assert!(!iso_allowed(&s, 2, 4096 - 959, 240, 4, 5), "across a page");
        assert!(!iso_allowed(&s, 2, 16 * 4096 - 4, 2, 4, 1), "past the buffer");
        assert!(!iso_allowed(&s, 2, u32::MAX, 1, 4, 1), "wrapping round");
        assert!(!iso_allowed(&s, 2, 0, u32::MAX, 4, 1), "a length that overflows");
    }

    #[test]
    fn a_stick_reaches_only_its_own_endpoints_and_buffer() {
        let pipes = Pipes { slot: 7, interface: 0, out_dci: 4, in_dci: 3, out_address: 0x02, in_address: 0x81 };
        let buffer = crate::storage::BUFFER as u32;
        assert!(bulk_allowed(&pipes, 4, 0, 31));
        assert!(bulk_allowed(&pipes, 3, crate::storage::DATA as u32, buffer - crate::storage::DATA as u32));
        assert!(!bulk_allowed(&pipes, 1, 0, 8), "endpoint 0");
        assert!(!bulk_allowed(&pipes, 5, 0, 8), "an endpoint not its own");
        assert!(!bulk_allowed(&pipes, 3, buffer - 4, 8), "past the buffer");
        assert!(!bulk_allowed(&pipes, 3, u32::MAX, 2), "wrapping round");
    }
}
