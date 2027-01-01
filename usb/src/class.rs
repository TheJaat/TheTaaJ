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
//!   - `Listen` (usbaudio -> bus, usb-mic-1): a microphone's recording
//!     begun (its streaming setting chosen, its rate set, its packets
//!     asked for) or ended, answered with `Done`. `Heard` (bus ->
//!     usbaudio): how long each of up to `audio::HEARD_MAX` packets was
//!     - numbered from the recording's start, each in its place in the
//!     sound buffer (`audio::record_place`), 0 for one not heard (a
//!     missed interval). A packet's length varies: 44 or 45 frames a
//!     millisecond at 44.1 kHz, more or fewer from a microphone of its
//!     own clock - so each is said.
//!   - `Bulk`, `ClearStall`, `Reset` (usbstorage -> bus): a stick's
//!     `storage::Transport`, each answered with `Done`. The bus checks
//!     each against what it handed out: a slot that is one of the
//!     class's sticks, one of its two bulk endpoints, inside the buffer.
//!     The class driver never names a control request of its own: the
//!     two the class needs are asked for by name.
//!   - `Lend`, `BulkLent`, `Unlend` (usbstorage -> bus; usb-dma-1, K80):
//!     a disk request's data moved straight between the stick and the
//!     client's memory, not copied through the buffer. `Lend` carries
//!     the client's memory object: the bus maps it for the controller
//!     through the IOMMU (`DMA_MAP`), keeps only the mapping, and gives
//!     the object back with its `Done` - Ok(1) mapped, Ok(0) never here
//!     (no IOMMU, or a controller whose DMA does not see the caches),
//!     an error for this request only. `BulkLent` is `Bulk` in the
//!     mapped memory, checked as `Bulk` is and against the memory's
//!     length and rights (`lent_bulk_allowed`). `Unlend` closes the
//!     mapping - the kernel flushes the IOMMU then, so the controller
//!     reaches the client's pages no more - before the client is
//!     answered. One stick's memory is lent at a time.
//!   - `NetIn` (bus -> usbnet): what a network adapter's bulk IN brought,
//!     a piece of a frame (at most `net::PIECE` bytes) - or that a
//!     transfer failed, and the frame it was in is lost. The bus asks for
//!     the next piece itself. The adapter's notifications come as
//!     `Report`s (usbnet-1).
//!   - `NetOut` (usbnet -> bus): one whole frame to send, answered with
//!     `Done`. The bus sends it out of the adapter in `slot` only.
//!   - `NetDropped` (bus -> usbnet; usbnet-3): the adapter in `slot` did
//!     what it must not (an RNDIS device halted or reset itself) and is
//!     let go: usbnet starts again, its state for it gone with it. A
//!     `Detached` follows.
//!   - `Command` (usbbt -> bus; K219): an HCI command, sent as the class
//!     request to the radio's interface (Bluetooth Core, volume 4, part
//!     B, 2.2), at most `HCI_COMMAND_MAX` bytes; answered with `Done`.
//!     The radio's events come as `Report`s from its interrupt endpoint.
//!   - `AclIn` (bus -> usbbt; bt-3): what a radio's ACL bulk IN brought,
//!     a piece of the stream of ACL packets (at most `ACL_PIECE` bytes),
//!     or that a transfer failed. usbbt puts the packets together by
//!     their headers and checks them; the bus only bounds the lengths.
//!   - `AclOut` (usbbt -> bus; bt-3): one whole ACL packet to send out
//!     of the radio's bulk OUT, at most `ACL_OUT_MAX` bytes; answered with
//!     `Done`. The bus sends it out of that radio only.

use crate::storage::Pipes;
use crate::xhci::Failure;

/// The most a report carries (`device::REPORT_MAX`).
pub const REPORT_MAX: usize = crate::device::REPORT_MAX;

/// The longest message, in bytes: `NetOut`'s, a frame and its header
/// (well under a channel's abi::MESSAGE_MAX).
pub const MESSAGE_MAX: usize = NET_OUT_HEADER + crate::net::NTB_OUT_MAX;
const NET_OUT_HEADER: usize = 8;
const NET_IN_HEADER: usize = 5;
const COMMAND_HEADER: usize = 8;
const ACL_IN_HEADER: usize = 5;
const ACL_OUT_HEADER: usize = 8;

/// The longest HCI command: its opcode, its length, 255 bytes of
/// parameters (Core, volume 4, part E, 5.4.1).
pub const HCI_COMMAND_MAX: usize = 3 + 255;

/// The most one `AclIn` carries: what the bus asks the radio's bulk IN
/// for at a time (a whole number of every bulk packet size).
pub const ACL_PIECE: usize = 1024;

/// The longest ACL packet sent: its 4-byte header and 1024 bytes of
/// data - more than any radio's buffer takes (1021 at most, as radios
/// say in Read Buffer Size); the host sends no more than its radio's.
pub const ACL_OUT_MAX: usize = 4 + 1024;

/// What a device handed to a class driver is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    /// A boot keyboard: its interrupt endpoint (DCI) and packet size.
    Keyboard { dci: u8, packet: u16 },
    /// A boot mouse, likewise.
    Mouse { dci: u8, packet: u16 },
    /// A stick: its bulk pipes, configured.
    Stick(Pipes),
    /// A serial adapter (`serial`): its bulk pipes, configured and set to
    /// 115200 8N1 by the bus; its kind (FTDI's packets carry status
    /// bytes) and its bulk IN packet size.
    Serial { pipes: Pipes, flavour: crate::serial::Flavour, packet: u16 },
    /// A HID device in the report protocol (a tablet, a touchscreen):
    /// its interrupt endpoint and packet size, and its report
    /// descriptor's length - the descriptor itself comes with the
    /// message, in a page of memory the class driver may only read.
    Report { dci: u8, packet: u16, length: u16 },
    /// A network adapter (`net`, usbnet-1): configured, its address
    /// checked by the bus; its bulk OUT's DCI and packet size (frames
    /// that fill their last packet are ended by a zero-length one), its
    /// bulk IN's and its notification endpoint's DCIs (0: none), and its
    /// control interface (what its notifications must name). How its
    /// frames go: ECM's, NCM's blocks as agreed (usbnet-2), RNDIS's
    /// packets (usbnet-3).
    Network { out_dci: u8, out_packet: u16, in_dci: u8, notify_dci: u8, control: u8, address: [u8; 6], framing: crate::net::Framing },
    /// A Bluetooth radio (K219): its interface (for HCI commands), its
    /// event endpoint, whose packets come as `Report`s, and its ACL bulk
    /// endpoints (bt-3): IN's pieces come as `AclIn`, OUT takes `AclOut`.
    Radio { interface: u8, dci: u8, packet: u16, acl_in_dci: u8, acl_out_dci: u8, acl_out_packet: u16 },
    /// A speaker (K240), set up: its isochronous endpoint (DCI) and
    /// largest packet, the time between packets, its frames (channels,
    /// bytes per sample, bits used) and the rate it was set to.
    Speaker(Sound),
    /// A microphone (usb-mic-1), set up: its isochronous IN endpoint
    /// (DCI) and the bytes asked for in each packet (`packet`:
    /// `audio::record_packet`), the time between packets, its frames
    /// and its rate. A headset is handed over twice, a speaker and a
    /// microphone of the same slot.
    Microphone(Sound),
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
    /// The client's memory object (the message's handle) mapped for the
    /// controller for one disk request of `length` bytes on the stick in
    /// `slot`: `write` a disk write (the controller only reads it).
    Lend { seq: u32, slot: u8, length: u32, write: bool },
    /// As `Bulk`, `length` bytes from `at` in the lent memory.
    BulkLent { seq: u32, slot: u8, dci: u8, at: u32, length: u32 },
    /// The lent memory's mapping closed.
    Unlend { seq: u32, slot: u8 },
    /// `frames` frames of `frame` bytes at `at` in the sound buffer, in
    /// `packets` packets (K240).
    Iso { seq: u32, slot: u8, dci: u8, at: u32, frames: u32, frame: u8, packets: u8 },
    /// The answer to the request `seq`: the bytes moved, or why not.
    Done { seq: u32, result: Result<u32, Failure> },
    /// usbaudio's (k240-feedback-1): the rate the speaker in `slot`
    /// wants, as its feedback endpoint last said, in thousandths of a
    /// frame a second - within an eighth of the rate it plays
    /// (`audio::feedback_rate`; checked again where it is taken).
    Feedback { slot: u8, millihertz: u32 },
    /// usbaudio's (usb-mic-1): the microphone in `slot` (its endpoint
    /// `dci`) to record (`on`) or stop.
    Listen { seq: u32, slot: u8, dci: u8, on: bool },
    /// To usbaudio (usb-mic-1): packets `packet` to `packet + count - 1`
    /// of the microphone in `slot` came, `lengths[n]` bytes each (0: not
    /// heard), each at `audio::record_place`.
    Heard { slot: u8, packet: u32, count: u8, lengths: [u16; crate::audio::HEARD_MAX] },
    /// usbserial's: `length` bytes out of the adapter in `slot` (one bulk
    /// OUT, from the bus driver's own memory - no buffer is shared).
    SerialOut { seq: u32, slot: u8, length: u8, data: [u8; SERIAL_OUT_MAX] },
    /// usbnet's: a piece of a frame from the adapter in `slot`, or (`lost`)
    /// a failed transfer.
    NetIn { slot: u8, lost: bool, length: u16, data: [u8; crate::net::PIECE] },
    /// usbnet's: a frame (ECM) or a block of frames (NCM, usbnet-2) to
    /// send out of the adapter in `slot`.
    NetOut { seq: u32, slot: u8, length: u16, data: [u8; crate::net::NTB_OUT_MAX] },
    /// usbnet's: its adapter in `slot` is dropped (usbnet-3).
    NetDropped { slot: u8 },
    /// An HCI command for a radio (usbbt -> bus): sent as the class
    /// request to its interface, answered with `Done`.
    Command { seq: u32, slot: u8, length: u16, data: [u8; HCI_COMMAND_MAX] },
    /// usbbt's: a piece of a radio's ACL stream, or (`lost`) a failed
    /// transfer (bt-3).
    AclIn { slot: u8, lost: bool, length: u16, data: [u8; ACL_PIECE] },
    /// usbbt's: one ACL packet to send out of the radio in `slot` (bt-3).
    AclOut { seq: u32, slot: u8, length: u16, data: [u8; ACL_OUT_MAX] },
    /// From a keyboard's class driver: Ctrl+Alt+SysRq was pressed - the
    /// bus driver asks the kernel for its state dump (K222) with the
    /// controller's interrupt, which the class driver does not hold.
    Dump,
}

/// The most bytes one `SerialOut` carries: what fits beside its header.
/// (What fitted beside it before usbnet-1 made the messages longer: the
/// length is a byte.)
pub const SERIAL_OUT_MAX: usize = 4 + REPORT_MAX - 7;

const HELLO: u8 = 1;
const WELCOME: u8 = 2;
const ATTACHED: u8 = 3;
const DETACHED: u8 = 4;
const REPORT: u8 = 5;
const BULK: u8 = 6;
const CLEAR_STALL: u8 = 7;
const RESET: u8 = 8;
const DONE: u8 = 9;
const SERIAL_OUT: u8 = 10;
const NET_IN: u8 = 11;
const NET_OUT: u8 = 12;
const NET_DROPPED: u8 = 13;
const COMMAND: u8 = 14;
const ACL_IN: u8 = 15;
const ACL_OUT: u8 = 16;
// 17: Track E's line 13 numbers its messages 10 to 16, and DUMP
// (watchdog-1) is 18 - docs/merge-plans/devices.md, J; drivers.md, U.
const ISO: u8 = 17;
// 18: Track E's line 13 numbers its messages 10 to 16, and ISO
// (usb-iso-1) is 17 - docs/merge-plans/devices.md, J; drivers.md, U.
const DUMP: u8 = 18;
// usb-dma-1 (K80): no branch on origin numbered a message 19 to 21 when
// these were (2026-12-18).
const LEND: u8 = 19;
const BULK_LENT: u8 = 20;
const UNLEND: u8 = 21;
// k240-feedback-1: no branch on origin numbered a message 22 when this
// was (2026-12-23).
const FEEDBACK: u8 = 22;
// usb-mic-1: no branch on origin numbered a message 23 or 24, or a kind
// 10, when these were (2026-12-25).
const LISTEN: u8 = 23;
const HEARD: u8 = 24;

const KEYBOARD: u8 = 1;
const MOUSE: u8 = 2;
const STICK: u8 = 3;
const SERIAL_FTDI: u8 = 4;
const SERIAL_CDC_ACM: u8 = 5;
const REPORT_DEVICE: u8 = 6;
const NETWORK: u8 = 7;
const RADIO: u8 = 8;
// 9: Track E's line 13 numbers its kinds 4 to 8 (SERIAL_FTDI to RADIO);
// a speaker as 4 would be read as an FTDI adapter (devices.md, J).
const SPEAKER: u8 = 9;
const MICROPHONE: u8 = 10;

/// `Done`'s result: the bytes moved, a completion code, or -1 for "no
/// answer in time".
const TIMED_OUT: i32 = -1;

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// Several controllers, a bus driver (`usb`) for each (K76): each counts
/// its slots and ports from 1 and knows nothing of the others. A class
/// driver with a channel to each tells them apart by these: what comes
/// from controller n has its slot and port moved up (`from_controller`),
/// and a request is moved back for the one it goes to (`for_controller`).
pub mod controllers {
    /// Controllers driven at most: the class drivers' arrays and slot
    /// ranges are this big, and the device table's `kind usb` is this
    /// (devices::table::check). A PC has one in its chipset, a second in
    /// its processor (AMD's) or behind Thunderbolt, and a third or fourth
    /// on a card or a dock (K76 step 2; two until then).
    pub const MOST: usize = 4;
    /// Slots set apart for each: more than `xhci::SLOTS`.
    pub const SLOTS: u8 = 32;
    /// Each controller's ports are said after the one before's 50: the
    /// second's from 51 ("port 53"), the third's from 101, the fourth's
    /// from 151. A controller with more than 50 root ports is refused
    /// (xhci::Controller::start): its 51st would be the next one's
    /// first. (100 apart while there were two: the second's from 101.)
    pub const PORTS: u8 = 50;

    /// Which controller a device's slot, as a class driver holds it, is
    /// on (from 0).
    pub const fn of(slot: u8) -> usize {
        let n = (slot.saturating_sub(1) / SLOTS) as usize;
        if n < MOST { n } else { MOST - 1 }
    }

    const _: () = assert!(crate::xhci::SLOTS <= SLOTS);
    const _: () = assert!(MOST * SLOTS as usize <= u8::MAX as usize);
    // Every controller's first ports are its own: a QEMU or PC xHCI has
    // up to 30 root ports, said below the next controller's.
    const _: () = assert!(MOST * PORTS as usize <= u8::MAX as usize && PORTS >= 32);
    // xhci::Controller::start's refusal says the number.
    const _: () = assert!(PORTS == 50);
}

impl Message {
    /// The slot it is about, if it is about one.
    fn slot_mut(&mut self) -> Option<&mut u8> {
        match self {
            Message::Attached(device) => Some(&mut device.slot),
            Message::Detached { slot }
            | Message::Report { slot, .. }
            | Message::Bulk { slot, .. }
            | Message::ClearStall { slot, .. }
            | Message::Reset { slot, .. }
            | Message::Lend { slot, .. }
            | Message::BulkLent { slot, .. }
            | Message::Unlend { slot, .. }
            | Message::Iso { slot, .. }
            | Message::Feedback { slot, .. }
            | Message::Listen { slot, .. }
            | Message::Heard { slot, .. }
            | Message::SerialOut { slot, .. }
            | Message::NetIn { slot, .. }
            | Message::NetOut { slot, .. }
            | Message::NetDropped { slot }
            | Message::Command { slot, .. }
            | Message::AclIn { slot, .. }
            | Message::AclOut { slot, .. } => Some(slot),
            Message::Hello { .. } | Message::Welcome { .. } | Message::Done { .. } | Message::Dump => None,
        }
    }

    /// The message as a class driver holds it, come from controller
    /// `number` (from 0): its slot and its port among all controllers'.
    /// None for a slot no controller gives - it could be taken for
    /// another controller's device.
    pub fn from_controller(mut self, number: usize) -> Option<Message> {
        let number = u8::try_from(number).ok().filter(|&n| usize::from(n) < controllers::MOST)?;
        if let Some(slot) = self.slot_mut() {
            if !(1..=controllers::SLOTS).contains(slot) {
                return None;
            }
            *slot += number * controllers::SLOTS;
        }
        if let Message::Attached(device) = &mut self {
            device.port = device.port.saturating_add(number * controllers::PORTS);
        }
        Some(self)
    }

    /// The message as its controller's bus driver takes it: a request's
    /// slot as that controller counts it.
    pub fn for_controller(mut self) -> Message {
        if let Some(slot) = self.slot_mut() {
            *slot -= controllers::of(*slot) as u8 * controllers::SLOTS;
        }
        self
    }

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
                    What::Report { dci, packet, length } => {
                        put.u8(REPORT_DEVICE);
                        put.u8(dci);
                        put.u16(packet);
                        put.u16(length);
                    }
                    What::Network { out_dci, out_packet, in_dci, notify_dci, control, address, framing } => {
                        put.u8(NETWORK);
                        put.u8(out_dci);
                        put.u16(out_packet);
                        put.u8(in_dci);
                        put.u8(notify_dci);
                        put.u8(control);
                        put.bytes(&address);
                        // ECM 0; NCM 1, then its layout's five numbers;
                        // RNDIS 2.
                        match framing {
                            crate::net::Framing::Ecm => put.u8(0),
                            crate::net::Framing::Ncm(l) => {
                                put.u8(1);
                                for v in [l.in_max, l.out_max, l.divisor, l.remainder, l.alignment] {
                                    put.u16(v);
                                }
                            }
                            crate::net::Framing::Rndis => put.u8(2),
                        }
                    }
                    What::Radio { interface, dci, packet, acl_in_dci, acl_out_dci, acl_out_packet } => {
                        put.u8(RADIO);
                        put.u8(interface);
                        put.u8(dci);
                        put.u16(packet);
                        put.u8(acl_in_dci);
                        put.u8(acl_out_dci);
                        put.u16(acl_out_packet);
                    }
                    What::Stick(p) => {
                        put.u8(STICK);
                        // The slot is the device's: not sent twice.
                        for b in [p.interface, p.out_dci, p.in_dci, p.out_address, p.in_address] {
                            put.u8(b);
                        }
                    }
                    What::Serial { pipes: p, flavour, packet } => {
                        put.u8(match flavour {
                            crate::serial::Flavour::Ftdi => SERIAL_FTDI,
                            crate::serial::Flavour::CdcAcm => SERIAL_CDC_ACM,
                        });
                        for b in [p.interface, p.out_dci, p.in_dci, p.out_address, p.in_address] {
                            put.u8(b);
                        }
                        put.u16(packet);
                    }
                    What::Speaker(s) | What::Microphone(s) => {
                        put.u8(if matches!(d.what, What::Speaker(_)) { SPEAKER } else { MICROPHONE });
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
            Message::NetDropped { slot } => {
                put.u8(NET_DROPPED);
                put.u8(slot);
            }
            Message::Command { seq, slot, length, data } => {
                put.u8(COMMAND);
                put.u32(seq);
                put.u8(slot);
                let n = usize::from(length).min(HCI_COMMAND_MAX);
                put.u16(n as u16);
                put.bytes(&data[..n]);
            }
            Message::AclIn { slot, lost, length, data } => {
                put.u8(ACL_IN);
                put.u8(slot);
                put.u8(u8::from(lost));
                let n = usize::from(length).min(ACL_PIECE);
                put.u16(n as u16);
                put.bytes(&data[..n]);
            }
            Message::AclOut { seq, slot, length, data } => {
                put.u8(ACL_OUT);
                put.u32(seq);
                put.u8(slot);
                let n = usize::from(length).min(ACL_OUT_MAX);
                put.u16(n as u16);
                put.bytes(&data[..n]);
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
            Message::SerialOut { seq, slot, length, data } => {
                put.u8(SERIAL_OUT);
                put.u32(seq);
                put.u8(slot);
                let n = usize::from(length).min(SERIAL_OUT_MAX);
                put.u8(n as u8);
                put.bytes(&data[..n]);
            }
            Message::NetIn { slot, lost, length, data } => {
                put.u8(NET_IN);
                put.u8(slot);
                put.u8(u8::from(lost));
                let n = usize::from(length).min(crate::net::PIECE);
                put.u16(n as u16);
                put.bytes(&data[..n]);
            }
            Message::NetOut { seq, slot, length, data } => {
                put.u8(NET_OUT);
                put.u32(seq);
                put.u8(slot);
                let n = usize::from(length).min(crate::net::NTB_OUT_MAX);
                put.u16(n as u16);
                put.bytes(&data[..n]);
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
            Message::Feedback { slot, millihertz } => {
                put.u8(FEEDBACK);
                put.u8(slot);
                put.u32(millihertz);
            }
            Message::Listen { seq, slot, dci, on } => {
                put.u8(LISTEN);
                put.u32(seq);
                put.u8(slot);
                put.u8(dci);
                put.u8(u8::from(on));
            }
            Message::Heard { slot, packet, count, lengths } => {
                put.u8(HEARD);
                put.u8(slot);
                put.u32(packet);
                put.u8(count);
                for length in lengths {
                    put.u16(length);
                }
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
            Message::Lend { seq, slot, length, write } => {
                put.u8(LEND);
                put.u32(seq);
                put.u8(slot);
                put.u32(length);
                put.u8(u8::from(write));
            }
            Message::BulkLent { seq, slot, dci, at, length } => {
                put.u8(BULK_LENT);
                put.u32(seq);
                put.u8(slot);
                put.u8(dci);
                put.u32(at);
                put.u32(length);
            }
            Message::Unlend { seq, slot } => {
                put.u8(UNLEND);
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
            Message::Dump => put.u8(DUMP),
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
                    REPORT_DEVICE => What::Report { dci: *b.get(13)?, packet: u16_at(b, 14)?, length: u16_at(b, 16)? },
                    RADIO => What::Radio {
                        interface: *b.get(13)?,
                        dci: *b.get(14)?,
                        packet: u16_at(b, 15)?,
                        acl_in_dci: *b.get(17)?,
                        acl_out_dci: *b.get(18)?,
                        acl_out_packet: u16_at(b, 19)?,
                    },
                    NETWORK => What::Network {
                        out_dci: *b.get(13)?,
                        out_packet: u16_at(b, 14)?,
                        in_dci: *b.get(16)?,
                        notify_dci: *b.get(17)?,
                        control: *b.get(18)?,
                        address: b.get(19..25)?.try_into().ok()?,
                        // A layout this driver would not have agreed is
                        // not one: the message is refused.
                        framing: match *b.get(25)? {
                            0 => crate::net::Framing::Ecm,
                            2 => crate::net::Framing::Rndis,
                            1 => crate::net::Framing::Ncm(
                                crate::net::NtbLayout {
                                    in_max: u16_at(b, 26)?,
                                    out_max: u16_at(b, 28)?,
                                    divisor: u16_at(b, 30)?,
                                    remainder: u16_at(b, 32)?,
                                    alignment: u16_at(b, 34)?,
                                }
                                .checked()?,
                            ),
                            _ => return None,
                        },
                    },
                    STICK => What::Stick(Pipes {
                        slot,
                        interface: *b.get(13)?,
                        out_dci: *b.get(14)?,
                        in_dci: *b.get(15)?,
                        out_address: *b.get(16)?,
                        in_address: *b.get(17)?,
                    }),
                    kind @ (SERIAL_FTDI | SERIAL_CDC_ACM) => What::Serial {
                        pipes: Pipes {
                            slot,
                            interface: *b.get(13)?,
                            out_dci: *b.get(14)?,
                            in_dci: *b.get(15)?,
                            out_address: *b.get(16)?,
                            in_address: *b.get(17)?,
                        },
                        flavour: if kind == SERIAL_FTDI { crate::serial::Flavour::Ftdi } else { crate::serial::Flavour::CdcAcm },
                        packet: u16_at(b, 18)?,
                    },
                    kind @ (SPEAKER | MICROPHONE) => {
                        let sound = Sound {
                            dci: *b.get(13)?,
                            packet: u16_at(b, 14)?,
                            interval_us: u32_at(b, 16)?,
                            channels: *b.get(20)?,
                            sample_bytes: *b.get(21)?,
                            bits: *b.get(22)?,
                            rate: u32_at(b, 23)?,
                        };
                        if kind == SPEAKER {
                            What::Speaker(sound)
                        } else {
                            What::Microphone(sound)
                        }
                    }
                    _ => return None,
                };
                Message::Attached(Device { slot, port, route, speed, vendor, product, what })
            }
            DETACHED => Message::Detached { slot: *b.get(1)? },
            NET_DROPPED => Message::NetDropped { slot: *b.get(1)? },
            COMMAND => {
                let (seq, slot, length) = (u32_at(b, 1)?, *b.get(5)?, u16_at(b, 6)?);
                let n = usize::from(length);
                if n > HCI_COMMAND_MAX || b.len() != COMMAND_HEADER + n {
                    return None;
                }
                let mut data = [0u8; HCI_COMMAND_MAX];
                data[..n].copy_from_slice(&b[COMMAND_HEADER..]);
                Message::Command { seq, slot, length, data }
            }
            ACL_IN => {
                let (slot, lost, length) = (*b.get(1)?, *b.get(2)?, u16_at(b, 3)?);
                let n = usize::from(length);
                if lost > 1 || n > ACL_PIECE || b.len() != ACL_IN_HEADER + n {
                    return None;
                }
                let mut data = [0u8; ACL_PIECE];
                data[..n].copy_from_slice(&b[ACL_IN_HEADER..]);
                Message::AclIn { slot, lost: lost == 1, length, data }
            }
            ACL_OUT => {
                let (seq, slot, length) = (u32_at(b, 1)?, *b.get(5)?, u16_at(b, 6)?);
                let n = usize::from(length);
                if n > ACL_OUT_MAX || b.len() != ACL_OUT_HEADER + n {
                    return None;
                }
                let mut data = [0u8; ACL_OUT_MAX];
                data[..n].copy_from_slice(&b[ACL_OUT_HEADER..]);
                Message::AclOut { seq, slot, length, data }
            }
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
            SERIAL_OUT => {
                let (seq, slot, length) = (u32_at(b, 1)?, *b.get(5)?, *b.get(6)?);
                let n = usize::from(length);
                if n > SERIAL_OUT_MAX || b.len() != 7 + n {
                    return None;
                }
                let mut data = [0u8; SERIAL_OUT_MAX];
                data[..n].copy_from_slice(&b[7..]);
                Message::SerialOut { seq, slot, length, data }
            }
            NET_IN => {
                let (slot, lost, length) = (*b.get(1)?, *b.get(2)?, u16_at(b, 3)?);
                let n = usize::from(length);
                if lost > 1 || n > crate::net::PIECE || b.len() != NET_IN_HEADER + n {
                    return None;
                }
                let mut data = [0u8; crate::net::PIECE];
                data[..n].copy_from_slice(&b[NET_IN_HEADER..]);
                Message::NetIn { slot, lost: lost == 1, length, data }
            }
            NET_OUT => {
                let (seq, slot, length) = (u32_at(b, 1)?, *b.get(5)?, u16_at(b, 6)?);
                let n = usize::from(length);
                if n > crate::net::NTB_OUT_MAX || b.len() != NET_OUT_HEADER + n {
                    return None;
                }
                let mut data = [0u8; crate::net::NTB_OUT_MAX];
                data[..n].copy_from_slice(&b[NET_OUT_HEADER..]);
                Message::NetOut { seq, slot, length, data }
            }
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
            FEEDBACK => Message::Feedback { slot: *b.get(1)?, millihertz: u32_at(b, 2)? },
            LISTEN => Message::Listen {
                seq: u32_at(b, 1)?,
                slot: *b.get(5)?,
                dci: *b.get(6)?,
                on: match *b.get(7)? {
                    0 => false,
                    1 => true,
                    _ => return None,
                },
            },
            HEARD => {
                let count = *b.get(6)?;
                if usize::from(count) > crate::audio::HEARD_MAX {
                    return None;
                }
                let mut lengths = [0u16; crate::audio::HEARD_MAX];
                for (n, length) in lengths.iter_mut().enumerate() {
                    *length = u16_at(b, 7 + 2 * n)?;
                }
                Message::Heard { slot: *b.get(1)?, packet: u32_at(b, 2)?, count, lengths }
            }
            RESET => Message::Reset { seq: u32_at(b, 1)?, slot: *b.get(5)? },
            LEND => Message::Lend {
                seq: u32_at(b, 1)?,
                slot: *b.get(5)?,
                length: u32_at(b, 6)?,
                write: match *b.get(10)? {
                    0 => false,
                    1 => true,
                    _ => return None,
                },
            },
            BULK_LENT => Message::BulkLent { seq: u32_at(b, 1)?, slot: *b.get(5)?, dci: *b.get(6)?, at: u32_at(b, 7)?, length: u32_at(b, 11)? },
            UNLEND => Message::Unlend { seq: u32_at(b, 1)?, slot: *b.get(5)? },
            DONE => {
                let (seq, failed, value) = (u32_at(b, 1)?, *b.get(5)?, u32_at(b, 6)?);
                let result = match (failed, value as i32) {
                    (0, _) => Ok(value),
                    (_, TIMED_OUT) => Err(Failure::TimedOut),
                    _ => Err(Failure::Code(u8::try_from(value).ok()?)),
                };
                Message::Done { seq, result }
            }
            DUMP => Message::Dump,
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

/// What the bus holds for a `Lend` (usb-dma-1, K80): the stick it is
/// for, the bytes it may move, and whether the controller may write the
/// memory - a disk read (`write` false) mapped from memory the client
/// lent writable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lent {
    pub slot: u8,
    pub length: u32,
    pub writable: bool,
}

/// Whether a stick's `BulkLent` asks only for what it lent: its own
/// bulk endpoint, inside the lent bytes, and into the memory (an IN
/// endpoint: odd DCI) only if it was lent writable. A disk write's
/// memory is mapped read-only (usb's `lend` maps it through a READ copy
/// if the client lent it with WRITE), so the device could not fill it
/// anyway; refused here, the request fails before the controller faults
/// on it.
pub fn lent_bulk_allowed(pipes: &Pipes, lent: &Lent, slot: u8, dci: u8, at: u32, length: u32) -> bool {
    let inward = dci & 1 == 1;
    slot == lent.slot
        && pipes.has(dci)
        && (!inward || lent.writable)
        && at.checked_add(length).is_some_and(|end| end <= lent.length)
}

/// Whether a speaker's batch asks only for what its class driver was
/// given (K240): the speaker's endpoint, its frame size, 1 to
/// `BATCH_PACKETS_MAX` packets none past its largest, inside the sound
/// buffer's playing part (`audio::PLAY`: not the record area after it,
/// usb-mic-1) and inside one page of it (so no TRB crosses 64 KiB). The bus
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
        && bytes.and_then(|b| at.checked_add(b)).is_some_and(|end| end <= crate::audio::PLAY && (end - 1) / crate::audio::BATCH_SPAN == at / crate::audio::BATCH_SPAN)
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
            Message::Attached(device(What::Report { dci: 3, packet: 8, length: 74 })),
            Message::Attached(device(What::Stick(pipes))),
            Message::Attached(device(What::Serial { pipes, flavour: crate::serial::Flavour::Ftdi, packet: 64 })),
            Message::Attached(device(What::Serial { pipes, flavour: crate::serial::Flavour::CdcAcm, packet: 512 })),
            Message::Attached(device(What::Speaker(sound()))),
            Message::Iso { seq: 77, slot: 7, dci: 2, at: 0x3000, frames: 240, frame: 4, packets: 5 },
            Message::Feedback { slot: 7, millihertz: 48_008_056 },
            Message::Attached(device(What::Microphone(Sound { dci: 5, packet: 196, interval_us: 1000, channels: 1, sample_bytes: 2, bits: 16, rate: 48_000 }))),
            Message::Listen { seq: 78, slot: 7, dci: 5, on: true },
            Message::Listen { seq: 79, slot: 7, dci: 5, on: false },
            Message::Heard { slot: 7, packet: 0xFFFF_FFF0, count: 8, lengths: [96, 98, 0, 96, 94, 96, 1000, 2] },
            Message::Heard { slot: 7, packet: 3, count: 0, lengths: [0; crate::audio::HEARD_MAX] },
            Message::Detached { slot: 7 },
            Message::NetDropped { slot: 7 },
            Message::Report { slot: 7, dci: 3, length: 8, data },
            Message::Report { slot: 1, dci: 3, length: 0, data: [0; REPORT_MAX] },
            Message::Bulk { seq: 0x0102_0304, slot: 7, dci: 4, at: 0x1000, length: 0x2_0000 },
            Message::ClearStall { seq: 9, slot: 7, dci: 3 },
            Message::Reset { seq: 10, slot: 7 },
            Message::Lend { seq: 19, slot: 7, length: 0x2_0000, write: false },
            Message::Lend { seq: 20, slot: 39, length: 512, write: true },
            Message::BulkLent { seq: 0x0102_0305, slot: 7, dci: 3, at: 0x200, length: 0x1_FE00 },
            Message::Unlend { seq: 21, slot: 7 },
            Message::Attached(device(What::Radio { interface: 0, dci: 3, packet: 16, acl_in_dci: 5, acl_out_dci: 4, acl_out_packet: 64 })),
            Message::Command { seq: 14, slot: 7, length: 3, data: { let mut d = [0u8; HCI_COMMAND_MAX]; d[..3].copy_from_slice(&[0x03, 0x0C, 0]); d } },
            Message::Command { seq: 15, slot: 7, length: HCI_COMMAND_MAX as u16, data: [0x5A; HCI_COMMAND_MAX] },
            Message::AclIn { slot: 7, lost: false, length: ACL_PIECE as u16, data: [3; ACL_PIECE] },
            Message::AclIn { slot: 7, lost: true, length: 0, data: [0; ACL_PIECE] },
            Message::AclOut { seq: 18, slot: 7, length: ACL_OUT_MAX as u16, data: [4; ACL_OUT_MAX] },
            Message::Done { seq: 11, result: Ok(13) },
            Message::Done { seq: 12, result: Err(Failure::Code(6)) },
            Message::Done { seq: 13, result: Err(Failure::TimedOut) },
            Message::SerialOut { seq: 14, slot: 7, length: 5, data: {
                let mut d = [0u8; SERIAL_OUT_MAX];
                d[..5].copy_from_slice(b"hello");
                d
            } },
            Message::SerialOut { seq: 15, slot: 1, length: SERIAL_OUT_MAX as u8, data: [b'x'; SERIAL_OUT_MAX] },
            Message::Attached(device(What::Network { out_dci: 4, out_packet: 512, in_dci: 3, notify_dci: 5, control: 0, address: [0x52, 0x54, 0, 0x12, 0x34, 0x57], framing: crate::net::Framing::Ecm })),
            Message::Attached(device(What::Network { out_dci: 4, out_packet: 64, in_dci: 5, notify_dci: 3, control: 0, address: [0x52, 0x54, 0, 0x12, 0x34, 0x58], framing: crate::net::Framing::Rndis })),
            Message::Attached(device(What::Network {
                out_dci: 4,
                out_packet: 512,
                in_dci: 3,
                notify_dci: 5,
                control: 0,
                address: [0x52, 0x54, 0, 0x12, 0x34, 0x57],
                framing: crate::net::Framing::Ncm(crate::net::NtbLayout { in_max: 8192, out_max: 2048, divisor: 4, remainder: 2, alignment: 8 }),
            })),
            Message::NetIn { slot: 7, lost: false, length: 3, data: {
                let mut d = [0u8; crate::net::PIECE];
                d[..3].copy_from_slice(b"abc");
                d
            } },
            Message::NetIn { slot: 7, lost: false, length: crate::net::PIECE as u16, data: [7; crate::net::PIECE] },
            Message::NetIn { slot: 7, lost: true, length: 0, data: [0; crate::net::PIECE] },
            Message::NetOut { seq: 16, slot: 7, length: crate::net::NTB_OUT_MAX as u16, data: [9; crate::net::NTB_OUT_MAX] },
            Message::NetOut { seq: 17, slot: 7, length: 0, data: [0; crate::net::NTB_OUT_MAX] },
            Message::Dump,
        ] {
            round(m);
        }
    }

    #[test]
    fn nonsense_is_not_a_message() {
        assert_eq!(Message::decode(&[]), None);
        assert_eq!(Message::decode(&[0]), None);
        assert_eq!(Message::decode(&[200, 1, 2, 3]), None);
        // A serial write longer than one can be, or cut short.
        assert_eq!(Message::decode(&[SERIAL_OUT, 0, 0, 0, 0, 1, SERIAL_OUT_MAX as u8 + 1]), None);
        assert_eq!(Message::decode(&[SERIAL_OUT, 0, 0, 0, 0, 1, 3, b'a']), None);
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
        // usbnet-1: a piece longer than PIECE, a frame longer than
        // FRAME_MAX, a length that is not the message's, a "lost" that is
        // neither 0 nor 1.
        let mut b = std::vec![NET_IN, 7, 0];
        b.extend_from_slice(&(crate::net::PIECE as u16 + 1).to_le_bytes());
        b.resize(NET_IN_HEADER + crate::net::PIECE + 1, 0);
        assert_eq!(Message::decode(&b), None);
        assert_eq!(Message::decode(&[NET_IN, 7, 2, 0, 0]), None);
        assert_eq!(Message::decode(&[NET_IN, 7, 0, 2, 0, 1]), None);
        let mut b = std::vec![NET_OUT, 1, 0, 0, 0, 7];
        b.extend_from_slice(&(crate::net::NTB_OUT_MAX as u16 + 1).to_le_bytes());
        b.resize(NET_OUT_HEADER + crate::net::NTB_OUT_MAX + 1, 0);
        assert_eq!(Message::decode(&b), None);
        assert_eq!(Message::decode(&[NET_OUT, 1, 0, 0, 0, 7, 3, 0, 1, 2]), None);
        // bt-3: an HCI command longer than any can be, or than the message
        // holds; an ACL piece past ACL_PIECE; an ACL packet past
        // ACL_OUT_MAX; a "lost" that is neither 0 nor 1.
        let mut b = std::vec![COMMAND, 1, 0, 0, 0, 7];
        b.extend_from_slice(&(HCI_COMMAND_MAX as u16 + 1).to_le_bytes());
        b.resize(COMMAND_HEADER + HCI_COMMAND_MAX + 1, 0);
        assert_eq!(Message::decode(&b), None);
        assert_eq!(Message::decode(&[COMMAND, 1, 0, 0, 0, 7, 4, 0, 1, 2, 3]), None);
        let mut b = std::vec![ACL_IN, 7, 0];
        b.extend_from_slice(&(ACL_PIECE as u16 + 1).to_le_bytes());
        b.resize(ACL_IN_HEADER + ACL_PIECE + 1, 0);
        assert_eq!(Message::decode(&b), None);
        assert_eq!(Message::decode(&[ACL_IN, 7, 2, 0, 0]), None);
        let mut b = std::vec![ACL_OUT, 1, 0, 0, 0, 7];
        b.extend_from_slice(&(ACL_OUT_MAX as u16 + 1).to_le_bytes());
        b.resize(ACL_OUT_HEADER + ACL_OUT_MAX + 1, 0);
        assert_eq!(Message::decode(&b), None);
        assert_eq!(Message::decode(&[ACL_OUT, 1, 0, 0, 0, 7, 3, 0, 1, 2]), None);
        // usbnet-2: an NCM layout the bus would not have agreed (a
        // remainder past its divisor), or a framing that is none of the
        // three (usbnet-3: 2 is RNDIS).
        let ncm = What::Network { out_dci: 4, out_packet: 512, in_dci: 3, notify_dci: 5, control: 0, address: [2, 0, 0, 0, 0, 1], framing: crate::net::Framing::Ecm };
        let mut out = [0u8; MESSAGE_MAX];
        let n = Message::Attached(Device { slot: 7, port: 13, route: 0, speed: 3, vendor: 1, product: 2, what: ncm }).encode(&mut out);
        let mut b = out[..n].to_vec();
        b[25] = 3;
        assert_eq!(Message::decode(&b), None);
        b[25] = 1;
        for v in [8192u16, 2048, 4, 4, 4] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        assert_eq!(Message::decode(&b), None);
        b[32] = 3;
        assert!(Message::decode(&b).is_some());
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
        // usb-mic-1: the record area after the playing pages is the
        // microphone's, never a speaker's batch.
        assert!(iso_allowed(&s, 2, (crate::audio::PLAY - 4096) as u32, 240, 4, 5), "the last playing page");
        assert!(!iso_allowed(&s, 2, crate::audio::RECORD_AT as u32, 240, 4, 5), "the record area");
        assert!(!iso_allowed(&s, 2, (crate::audio::BUFFER - 960) as u32, 240, 4, 5), "the record area's end");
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

    #[test]
    fn a_stick_reaches_only_the_memory_it_lent_and_fills_it_only_if_writable() {
        let pipes = Pipes { slot: 7, interface: 0, out_dci: 4, in_dci: 3, out_address: 0x02, in_address: 0x81 };
        let read = Lent { slot: 7, length: 8192, writable: true };
        assert!(lent_bulk_allowed(&pipes, &read, 7, 3, 0, 8192), "a disk read into all of it");
        assert!(lent_bulk_allowed(&pipes, &read, 7, 4, 512, 512), "out of it");
        assert!(!lent_bulk_allowed(&pipes, &read, 8, 3, 0, 512), "another stick's slot");
        assert!(!lent_bulk_allowed(&pipes, &read, 7, 1, 0, 8), "endpoint 0");
        assert!(!lent_bulk_allowed(&pipes, &read, 7, 5, 0, 8), "an endpoint not its own");
        assert!(!lent_bulk_allowed(&pipes, &read, 7, 3, 4096, 4097), "past the lent bytes");
        assert!(!lent_bulk_allowed(&pipes, &read, 7, 3, u32::MAX, 2), "wrapping round");
        let write = Lent { slot: 7, length: 8192, writable: false };
        assert!(lent_bulk_allowed(&pipes, &write, 7, 4, 0, 8192), "a disk write out of read-only memory");
        assert!(!lent_bulk_allowed(&pipes, &write, 7, 3, 0, 512), "into read-only memory");
    }

    #[test]
    fn a_lend_with_a_direction_that_is_not_one_is_not_a_message() {
        let mut b = [0u8; MESSAGE_MAX];
        let n = Message::Lend { seq: 1, slot: 7, length: 512, write: true }.encode(&mut b);
        assert_eq!(n, 11);
        b[10] = 2;
        assert_eq!(Message::decode(&b[..n]), None);
        assert_eq!(Message::decode(&b[..n - 1]), None, "cut short");
    }

    /// usb-mic-1: a Listen that is neither on nor off, and a Heard of
    /// more packets than it holds, are not messages.
    #[test]
    fn a_listen_or_heard_that_is_not_one_is_not_a_message() {
        let mut b = [0u8; MESSAGE_MAX];
        let n = Message::Listen { seq: 1, slot: 7, dci: 5, on: true }.encode(&mut b);
        assert_eq!(n, 8);
        b[7] = 2;
        assert_eq!(Message::decode(&b[..n]), None);
        let n = Message::Heard { slot: 7, packet: 1, count: 8, lengths: [1; crate::audio::HEARD_MAX] }.encode(&mut b);
        assert_eq!(n, 7 + 2 * crate::audio::HEARD_MAX);
        b[6] = crate::audio::HEARD_MAX as u8 + 1;
        assert_eq!(Message::decode(&b[..n]), None);
    }
}
