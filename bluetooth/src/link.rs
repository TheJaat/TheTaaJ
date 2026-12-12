//! The link between `usbbt`, the transport, and `btd`, the host (bt-3).
//!
//! `usbbt` drives a radio's USB side and nothing else: it puts the
//! radio's events and ACL packets together from what `usb` hands it
//! (`crate::usb`), and passes each whole, checked HCI packet here; what
//! the host sends - commands and ACL packets - it passes to `usb`. All of
//! Bluetooth that reads what a remote device says (L2CAP, pairing, the
//! profiles) is the host's, in `btd`: a program that holds no hardware,
//! so a parser's bug there costs no USB device, and a key never reaches
//! the transport (K219's design, `docs/journal/NNN-bt-3.md`).
//!
//! Messages, either way on one channel:
//!
//!   - `Hello` (either side): "I started again - tell me everything".
//!     The transport answers by announcing each radio again; the host by
//!     forgetting every radio, which the transport then announces.
//!   - `Radio` (transport -> host): a radio is there - its number (`usb`'s
//!     slot), its maker and product, where it is plugged in.
//!   - `Gone` (transport -> host): that radio was unplugged or let go.
//!   - `Packet` (both): one HCI packet - a command or an ACL packet to the
//!     radio, an event or an ACL packet from it. The packet is checked on
//!     decoding: its own length fields must be what the message carries,
//!     a command no longer than HCI allows, an ACL packet's data no longer
//!     than `ACL_DATA_MAX`. A message that is not exactly right is no
//!     message (`decode` gives None).
//!   - `Undelivered` (transport -> host): a command or ACL packet that
//!     `usb` could not send (the radio refused it, or is gone).

use crate::{COMMAND_MAX, EVENT_MAX, PARAMETERS_MAX};

/// The most data one ACL packet carries, here: more than any radio's
/// buffer (1021 at most, as radios say in Read Buffer Size), and what
/// `usb` takes in one `AclOut`.
pub const ACL_DATA_MAX: usize = 1024;

/// The longest ACL packet: its 4-byte header and its data.
pub const ACL_MAX: usize = 4 + ACL_DATA_MAX;

/// The longest packet a message carries: an ACL packet (the longest of
/// the three).
pub const PACKET_MAX: usize = ACL_MAX;

/// The longest message: a `Packet`'s five bytes of header and the packet.
pub const MESSAGE_MAX: usize = 5 + PACKET_MAX;

/// What an HCI packet is, numbered as HCI's UART transport numbers them
/// (Core, volume 4, part A, 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Host to radio.
    Command,
    /// Either way.
    Acl,
    /// Radio to host.
    Event,
}

impl Kind {
    fn number(self) -> u8 {
        match self {
            Kind::Command => 1,
            Kind::Acl => 2,
            Kind::Event => 4,
        }
    }

    fn from_number(n: u8) -> Option<Kind> {
        match n {
            1 => Some(Kind::Command),
            2 => Some(Kind::Acl),
            4 => Some(Kind::Event),
            _ => None,
        }
    }
}

/// Whether `bytes` is one whole HCI packet of `kind`, as HCI lays it
/// out: its own length field says exactly the bytes there are, and it is
/// no longer than HCI (or, for ACL, `ACL_DATA_MAX`) allows.
pub fn well_formed(kind: Kind, bytes: &[u8]) -> bool {
    match kind {
        // Opcode (2), length (1), parameters.
        Kind::Command => bytes.len() >= 3 && bytes.len() <= COMMAND_MAX && usize::from(bytes[2]) == bytes.len() - 3,
        // Code (1), length (1), parameters.
        Kind::Event => bytes.len() >= 2 && bytes.len() <= EVENT_MAX && usize::from(bytes[1]) == bytes.len() - 2 && bytes.len() - 2 <= PARAMETERS_MAX,
        // Handle and flags (2), length (2), data.
        Kind::Acl => {
            bytes.len() >= 4 && bytes.len() <= ACL_MAX && usize::from(u16::from_le_bytes([bytes[2], bytes[3]])) == bytes.len() - 4
        }
    }
}

/// One message on the link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    Hello { nonce: u32 },
    Radio { radio: u8, vendor: u16, product: u16, port: u8, route: u32 },
    Gone { radio: u8 },
    Packet { radio: u8, kind: Kind, length: u16, data: [u8; PACKET_MAX] },
    Undelivered { radio: u8, kind: Kind },
}

const HELLO: u8 = 1;
const RADIO: u8 = 2;
const GONE: u8 = 3;
const PACKET: u8 = 4;
const UNDELIVERED: u8 = 5;

impl Message {
    /// A `Packet` of `bytes`, if they are one well-formed packet of `kind`.
    pub fn packet(radio: u8, kind: Kind, bytes: &[u8]) -> Option<Message> {
        if !well_formed(kind, bytes) {
            return None;
        }
        let mut data = [0u8; PACKET_MAX];
        data[..bytes.len()].copy_from_slice(bytes);
        Some(Message::Packet { radio, kind, length: bytes.len() as u16, data })
    }

    /// Into `out`: the length used.
    pub fn encode(&self, out: &mut [u8; MESSAGE_MAX]) -> usize {
        match *self {
            Message::Hello { nonce } => {
                out[0] = HELLO;
                out[1..5].copy_from_slice(&nonce.to_le_bytes());
                5
            }
            Message::Radio { radio, vendor, product, port, route } => {
                out[0] = RADIO;
                out[1] = radio;
                out[2..4].copy_from_slice(&vendor.to_le_bytes());
                out[4..6].copy_from_slice(&product.to_le_bytes());
                out[6] = port;
                out[7..11].copy_from_slice(&route.to_le_bytes());
                11
            }
            Message::Gone { radio } => {
                out[0] = GONE;
                out[1] = radio;
                2
            }
            Message::Packet { radio, kind, length, data } => {
                let n = usize::from(length).min(PACKET_MAX);
                out[0] = PACKET;
                out[1] = radio;
                out[2] = kind.number();
                out[3..5].copy_from_slice(&(n as u16).to_le_bytes());
                out[5..5 + n].copy_from_slice(&data[..n]);
                5 + n
            }
            Message::Undelivered { radio, kind } => {
                out[0] = UNDELIVERED;
                out[1] = radio;
                out[2] = kind.number();
                3
            }
        }
    }

    /// A message read: None unless it is exactly one of the above, its
    /// packet well-formed.
    pub fn decode(b: &[u8]) -> Option<Message> {
        let u16_at = |at: usize| Some(u16::from_le_bytes([*b.get(at)?, *b.get(at + 1)?]));
        let u32_at = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?));
        let (message, length) = match *b.first()? {
            HELLO => (Message::Hello { nonce: u32_at(1)? }, 5),
            RADIO => (Message::Radio { radio: *b.get(1)?, vendor: u16_at(2)?, product: u16_at(4)?, port: *b.get(6)?, route: u32_at(7)? }, 11),
            GONE => (Message::Gone { radio: *b.get(1)? }, 2),
            PACKET => {
                let (radio, kind, n) = (*b.get(1)?, Kind::from_number(*b.get(2)?)?, usize::from(u16_at(3)?));
                if b.len() != 5 + n {
                    return None;
                }
                (Message::packet(radio, kind, &b[5..])?, 5 + n)
            }
            UNDELIVERED => (Message::Undelivered { radio: *b.get(1)?, kind: Kind::from_number(*b.get(2)?)? }, 3),
            _ => return None,
        };
        (b.len() == length).then_some(message)
    }

    /// A packet's bytes.
    pub fn bytes(&self) -> Option<(u8, Kind, &[u8])> {
        match self {
            Message::Packet { radio, kind, length, data } => Some((*radio, *kind, &data[..usize::from(*length).min(PACKET_MAX)])),
            _ => None,
        }
    }
}

/// The host's end of the link, as `Host` uses it: the real one is the
/// channel to `usbbt` (in `btd`); tests have a simulated one.
pub trait Channel {
    /// Sends a message: false if it could not go.
    fn send(&mut self, message: &Message) -> bool;
    /// The next message that has come, without waiting.
    fn receive(&mut self) -> Option<Message>;
    /// Waits a little: until a message comes, or a tick.
    fn pause(&mut self);
    /// The time, in ticks (100 a second).
    fn ticks(&mut self) -> u64;
}

/// Messages kept for later while one radio's command is waited for: the
/// other radios' packets, radios come and gone. Past this many, the
/// oldest is dropped (and counted).
pub const KEPT: usize = 32;

/// A `Transport` to one radio over the link, for the host: its commands
/// go out as `Packet`s, its events come back. Everything else that comes
/// meanwhile - another radio's packets, a radio plugged in - is kept
/// (`KEPT` of it) for the host's main loop, `next_kept`.
pub struct Host<C: Channel> {
    pub channel: C,
    pub radio: u8,
    /// The radio was unplugged, or the transport started again.
    pub gone: bool,
    kept: [Option<Message>; KEPT],
    first: usize,
    count: usize,
    /// Messages dropped because `kept` was full.
    pub dropped: u32,
    /// This radio's commands or ACL packets `usb` could not deliver.
    pub undelivered: u32,
    /// This radio's ACL packets, kept for the host's L2CAP (bt-4: before,
    /// they were dropped). A ring of their own, so that a peer flooding
    /// ACL cannot push a radio's `Gone` out of `kept`.
    acl: [([u8; ACL_KEPT_MAX], u16); ACL_KEPT],
    acl_first: usize,
    acl_count: usize,
    /// ACL packets dropped because `acl` was full.
    pub acl_dropped: u32,
}

/// ACL packets kept for the host between two looks: as many as a radio
/// may have in flight to it, about.
pub const ACL_KEPT: usize = 16;
/// The largest ACL packet kept: its header and a piece.
pub const ACL_KEPT_MAX: usize = 4 + 1024;

impl<C: Channel> Host<C> {
    pub fn new(channel: C, radio: u8) -> Host<C> {
        Host {
            channel,
            radio,
            gone: false,
            kept: [None; KEPT],
            first: 0,
            count: 0,
            dropped: 0,
            undelivered: 0,
            acl: [([0; ACL_KEPT_MAX], 0); ACL_KEPT],
            acl_first: 0,
            acl_count: 0,
            acl_dropped: 0,
        }
    }

    /// Keeps a message for later; the oldest is dropped when full.
    fn keep(&mut self, message: Message) {
        let at = (self.first + self.count) % KEPT;
        self.kept[at] = Some(message);
        if self.count == KEPT {
            self.first = (self.first + 1) % KEPT;
            self.dropped += 1;
        } else {
            self.count += 1;
        }
    }

    /// The next message kept while this radio was being talked to.
    pub fn next_kept(&mut self) -> Option<Message> {
        if self.count == 0 {
            return None;
        }
        let message = self.kept[self.first].take();
        self.first = (self.first + 1) % KEPT;
        self.count -= 1;
        message
    }

    /// Keeps one of this radio's ACL packets; the newest is dropped when
    /// full (a frame missing a piece is dropped whole by L2CAP's
    /// reassembly anyway).
    fn keep_acl(&mut self, bytes: &[u8]) {
        if self.acl_count == ACL_KEPT || bytes.len() > ACL_KEPT_MAX {
            self.acl_dropped += 1;
            return;
        }
        let at = (self.acl_first + self.acl_count) % ACL_KEPT;
        self.acl[at].0[..bytes.len()].copy_from_slice(bytes);
        self.acl[at].1 = bytes.len() as u16;
        self.acl_count += 1;
    }

    /// The next ACL packet from this radio, kept while its events were
    /// read: its length in `into`.
    pub fn next_acl(&mut self, into: &mut [u8; ACL_KEPT_MAX]) -> Option<usize> {
        if self.acl_count == 0 {
            return None;
        }
        let (bytes, n) = &self.acl[self.acl_first];
        let n = usize::from(*n);
        into[..n].copy_from_slice(&bytes[..n]);
        self.acl_first = (self.acl_first + 1) % ACL_KEPT;
        self.acl_count -= 1;
        Some(n)
    }

    /// Sends an ACL packet to this radio (bt-4 uses it): false if it is
    /// not one, or could not go.
    pub fn acl(&mut self, bytes: &[u8]) -> bool {
        match Message::packet(self.radio, Kind::Acl, bytes) {
            Some(message) if !self.gone => self.channel.send(&message),
            _ => false,
        }
    }
}

impl<C: Channel> crate::Transport for Host<C> {
    fn command(&mut self, bytes: &[u8]) -> bool {
        match Message::packet(self.radio, Kind::Command, bytes) {
            Some(message) if !self.gone => self.channel.send(&message),
            _ => false,
        }
    }

    fn event(&mut self, into: &mut [u8; EVENT_MAX]) -> Option<usize> {
        while let Some(message) = self.channel.receive() {
            match message {
                Message::Packet { radio, kind: Kind::Event, length, data } if radio == self.radio => {
                    // Well-formed, and so no longer than EVENT_MAX: decode
                    // checked it.
                    let n = usize::from(length);
                    into[..n].copy_from_slice(&data[..n]);
                    return Some(n);
                }
                Message::Undelivered { radio, .. } if radio == self.radio => self.undelivered += 1,
                Message::Gone { radio } if radio == self.radio => {
                    self.gone = true;
                    self.keep(message);
                }
                Message::Hello { .. } => {
                    self.gone = true;
                    self.keep(message);
                }
                // This radio's ACL packets: for L2CAP (bt-4).
                Message::Packet { radio, kind: Kind::Acl, length, data } if radio == self.radio => {
                    let n = usize::from(length);
                    self.keep_acl(&data[..n]);
                }
                other => self.keep(other),
            }
        }
        None
    }

    fn pause(&mut self) {
        self.channel.pause()
    }

    fn ticks(&mut self) -> u64 {
        self.channel.ticks()
    }
}
