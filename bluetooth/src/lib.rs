//! Bluetooth's host controller interface over USB (K219: the first step).
//!
//! A Bluetooth radio - a USB dongle, or the one inside a laptop, which is
//! a USB device too - is a *controller*: it does the radio, the timing
//! and the link layer by itself, and speaks HCI, the Host Controller
//! Interface of the Bluetooth Core Specification (volume 4, part E), to
//! the computer, the *host*. Four kinds of packet:
//!
//!   - **commands** (host to controller): a 16-bit opcode - a group
//!     (OGF, 6 bits) and a command in it (OCF, 10 bits) - a length, the
//!     parameters;
//!   - **events** (controller to host): a code, a length, the parameters
//!     - "that command completed, with this answer", "a device was
//!     found", "a connection is up";
//!   - **ACL data**, both ways: a connection's handle, flags, length,
//!     the data - L2CAP's frames for keyboards, mice and headsets;
//!   - SCO and ISO audio, not used yet.
//!
//! Over USB (volume 4, part B) each kind has its pipe: commands are
//! control transfers to the device (class request 0, to the interface),
//! events come from the interrupt IN endpoint, ACL data goes and comes on
//! the bulk endpoints. A device says it is one with class E0 (wireless),
//! subclass 01 (RF), protocol 01 (Bluetooth), on the device or on its
//! first interface. An event may be longer than the interrupt endpoint's
//! packets (16 or 64 bytes); `Assembler` puts it together again.
//!
//! This crate is HCI itself - packets made and read, an event put
//! together from its pieces, advertising data read, and a `Controller`
//! that starts one (Reset, its version, its address, its buffers, the
//! events wanted) and finds devices (LE scanning and classic inquiry) -
//! written against `Transport`, "send this command, give me the next
//! event", so that all of it is tested on the host against a simulated
//! controller (`tests`). QEMU has no Bluetooth device any more, and
//! nothing here has met a real radio yet.
//!
//! Who uses it (bt-3): `usbbt`, the transport, puts a radio's events and
//! ACL packets together from what `usb` hands it (`usb`) and passes each
//! whole packet to `btd`, the host, over a channel (`link`); `btd` runs
//! the `Controller` over that link (`link::Host`). So everything that
//! reads what a remote device says is in a program with no hardware.
//!
//! Not yet (written as "left" in its journal entries): connections and
//! L2CAP's channels (bt-4), pairing - Secure Connections only, the keys
//! sealed in the keyring (bt-5, bt-6) - HID over L2CAP and over GATT
//! (keyboards and mice), A2DP for headsets.

#![cfg_attr(not(test), no_std)]

/// A Bluetooth controller on USB: class E0, subclass 01, protocol 01.
pub const USB_CLASS: u8 = 0xE0;
pub const USB_SUBCLASS: u8 = 0x01;
pub const USB_PROTOCOL: u8 = 0x01;

/// Whether a USB device's (or its first interface's) class, subclass
/// and protocol say it is a Bluetooth controller.
pub fn is_usb_controller(class: u8, subclass: u8, protocol: u8) -> bool {
    (class, subclass, protocol) == (USB_CLASS, USB_SUBCLASS, USB_PROTOCOL)
}

/// The control request a command goes in, over USB: class, to the
/// interface, host to device; request 0; the command is the data.
pub const USB_COMMAND_REQUEST_TYPE: u8 = 0x20;
pub const USB_COMMAND_REQUEST: u8 = 0;

/// Opcodes: the group (OGF) in bits 15:10, the command (OCF) in 9:0.
pub mod op {
    pub const fn opcode(group: u16, command: u16) -> u16 {
        group << 10 | command
    }
    // Link control (1).
    pub const INQUIRY: u16 = opcode(0x01, 0x0001);
    pub const INQUIRY_CANCEL: u16 = opcode(0x01, 0x0002);
    pub const REMOTE_NAME_REQUEST: u16 = opcode(0x01, 0x0019);
    pub const DISCONNECT: u16 = opcode(0x01, 0x0006);
    pub const REJECT_CONNECTION_REQUEST: u16 = opcode(0x01, 0x000A);
    pub const LINK_KEY_REQUEST_NEGATIVE_REPLY: u16 = opcode(0x01, 0x000C);
    pub const PIN_CODE_REQUEST_NEGATIVE_REPLY: u16 = opcode(0x01, 0x000E);
    pub const USER_CONFIRMATION_REQUEST_NEGATIVE_REPLY: u16 = opcode(0x01, 0x002D);
    pub const USER_PASSKEY_REQUEST_NEGATIVE_REPLY: u16 = opcode(0x01, 0x002F);
    pub const IO_CAPABILITY_REQUEST_NEGATIVE_REPLY: u16 = opcode(0x01, 0x0034);
    pub const DELETE_STORED_LINK_KEY: u16 = opcode(0x03, 0x0012);
    // Controller and baseband (3).
    pub const SET_EVENT_MASK: u16 = opcode(0x03, 0x0001);
    pub const RESET: u16 = opcode(0x03, 0x0003);
    pub const WRITE_LOCAL_NAME: u16 = opcode(0x03, 0x0013);
    pub const WRITE_SCAN_ENABLE: u16 = opcode(0x03, 0x001A);
    pub const WRITE_CLASS_OF_DEVICE: u16 = opcode(0x03, 0x0024);
    pub const WRITE_LE_HOST_SUPPORTED: u16 = opcode(0x03, 0x006D);
    // Informational (4).
    pub const READ_LOCAL_VERSION: u16 = opcode(0x04, 0x0001);
    pub const READ_LOCAL_FEATURES: u16 = opcode(0x04, 0x0003);
    pub const READ_BUFFER_SIZE: u16 = opcode(0x04, 0x0005);
    pub const READ_BD_ADDR: u16 = opcode(0x04, 0x0009);
    // LE (8).
    pub const LE_SET_EVENT_MASK: u16 = opcode(0x08, 0x0001);
    pub const LE_READ_BUFFER_SIZE: u16 = opcode(0x08, 0x0002);
    pub const LE_SET_SCAN_PARAMETERS: u16 = opcode(0x08, 0x000B);
    pub const LE_SET_SCAN_ENABLE: u16 = opcode(0x08, 0x000C);
    pub const LE_LONG_TERM_KEY_REQUEST_NEGATIVE_REPLY: u16 = opcode(0x08, 0x001B);
    // A connection out, and its encryption (bt-le-1).
    pub const LE_CREATE_CONNECTION: u16 = opcode(0x08, 0x000D);
    pub const LE_CREATE_CONNECTION_CANCEL: u16 = opcode(0x08, 0x000E);
    pub const LE_ENABLE_ENCRYPTION: u16 = opcode(0x08, 0x0019);
    // Classic links out, Secure Simple Pairing's answers, encryption
    // (bt-classic-1).
    pub const CREATE_CONNECTION: u16 = opcode(0x01, 0x0005);
    pub const CREATE_CONNECTION_CANCEL: u16 = opcode(0x01, 0x0008);
    // A bonded device's connection to this host taken (bt-classic-again-1).
    pub const ACCEPT_CONNECTION_REQUEST: u16 = opcode(0x01, 0x0009);
    pub const LINK_KEY_REQUEST_REPLY: u16 = opcode(0x01, 0x000B);
    pub const AUTHENTICATION_REQUESTED: u16 = opcode(0x01, 0x0011);
    pub const SET_CONNECTION_ENCRYPTION: u16 = opcode(0x01, 0x0013);
    pub const IO_CAPABILITY_REQUEST_REPLY: u16 = opcode(0x01, 0x002B);
    pub const USER_CONFIRMATION_REQUEST_REPLY: u16 = opcode(0x01, 0x002C);
    pub const USER_PASSKEY_REQUEST_REPLY: u16 = opcode(0x01, 0x002E);
    pub const WRITE_SIMPLE_PAIRING_MODE: u16 = opcode(0x03, 0x0056);
    pub const WRITE_SECURE_CONNECTIONS_HOST_SUPPORT: u16 = opcode(0x03, 0x007A);
    pub const READ_ENCRYPTION_KEY_SIZE: u16 = opcode(0x05, 0x0008);
}

/// Event codes.
pub mod ev {
    pub const INQUIRY_COMPLETE: u8 = 0x01;
    pub const INQUIRY_RESULT: u8 = 0x02;
    pub const CONNECTION_COMPLETE: u8 = 0x03;
    pub const CONNECTION_REQUEST: u8 = 0x04;
    pub const DISCONNECTION_COMPLETE: u8 = 0x05;
    pub const ENCRYPTION_CHANGE: u8 = 0x08;
    pub const PIN_CODE_REQUEST: u8 = 0x16;
    pub const LINK_KEY_REQUEST: u8 = 0x17;
    pub const IO_CAPABILITY_REQUEST: u8 = 0x31;
    pub const USER_CONFIRMATION_REQUEST: u8 = 0x33;
    pub const USER_PASSKEY_REQUEST: u8 = 0x34;
    pub const REMOTE_NAME_COMPLETE: u8 = 0x07;
    pub const COMMAND_COMPLETE: u8 = 0x0E;
    pub const COMMAND_STATUS: u8 = 0x0F;
    pub const HARDWARE_ERROR: u8 = 0x10;
    pub const NUMBER_OF_COMPLETED_PACKETS: u8 = 0x13;
    pub const INQUIRY_RESULT_WITH_RSSI: u8 = 0x22;
    pub const EXTENDED_INQUIRY_RESULT: u8 = 0x2F;
    pub const LE_META: u8 = 0x3E;
    // Secure Simple Pairing's (bt-classic-1).
    pub const AUTHENTICATION_COMPLETE: u8 = 0x06;
    pub const LINK_KEY_NOTIFICATION: u8 = 0x18;
    pub const IO_CAPABILITY_RESPONSE: u8 = 0x32;
    pub const SIMPLE_PAIRING_COMPLETE: u8 = 0x36;
    pub const USER_PASSKEY_NOTIFICATION: u8 = 0x3B;
    /// An encrypted link's key refreshed (encryption started again on a
    /// link already encrypted, bt-le-1).
    pub const ENCRYPTION_KEY_REFRESH_COMPLETE: u8 = 0x30;
    /// LE meta subevents.
    pub const LE_CONNECTION_COMPLETE: u8 = 0x01;
    pub const LE_ADVERTISING_REPORT: u8 = 0x02;
    pub const LE_LONG_TERM_KEY_REQUEST: u8 = 0x05;
}

/// The most a command's or an event's parameters are: their length is
/// a byte.
pub const PARAMETERS_MAX: usize = 255;
/// A whole event: code, length, parameters.
pub const EVENT_MAX: usize = 2 + PARAMETERS_MAX;
/// A whole command: opcode, length, parameters.
pub const COMMAND_MAX: usize = 3 + PARAMETERS_MAX;

/// A device's address: six bytes, sent least significant first, written
/// most significant first ("00:1A:7D:DA:71:13").
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct Address(pub [u8; 6]);

impl Address {
    fn from(bytes: &[u8]) -> Address {
        let mut address = [0u8; 6];
        address.copy_from_slice(&bytes[..6]);
        Address(address)
    }

    /// An address as `Display` writes it: six pairs of hex digits, the
    /// most significant first, joined by colons. None for anything else.
    pub fn parse(text: &str) -> Option<Address> {
        let mut address = [0u8; 6];
        let mut parts = text.split(':');
        for at in (0..6).rev() {
            let part = parts.next()?;
            if part.len() != 2 || !part.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            address[at] = u8::from_str_radix(part, 16).ok()?;
        }
        parts.next().is_none().then_some(Address(address))
    }
}

impl core::fmt::Display for Address {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        let b = self.0;
        write!(f, "{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}", b[5], b[4], b[3], b[2], b[1], b[0])
    }
}

impl core::fmt::Debug for Address {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        core::fmt::Display::fmt(self, f)
    }
}

/// A command, made: the bytes to send, and how many of them there are.
pub struct Command {
    bytes: [u8; COMMAND_MAX],
    length: usize,
}

impl Command {
    pub fn new(opcode: u16, parameters: &[u8]) -> Command {
        assert!(parameters.len() <= PARAMETERS_MAX);
        let mut bytes = [0u8; COMMAND_MAX];
        bytes[0..2].copy_from_slice(&opcode.to_le_bytes());
        bytes[2] = parameters.len() as u8;
        bytes[3..3 + parameters.len()].copy_from_slice(parameters);
        Command { bytes, length: 3 + parameters.len() }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.length]
    }

    pub fn opcode(&self) -> u16 {
        u16::from_le_bytes([self.bytes[0], self.bytes[1]])
    }
}

/// An event, read: its code and parameters (borrowed from the bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event<'a> {
    pub code: u8,
    pub parameters: &'a [u8],
}

impl<'a> Event<'a> {
    /// A whole event's bytes: None if they are not one (too short, or a
    /// length that disagrees).
    pub fn parse(bytes: &'a [u8]) -> Option<Event<'a>> {
        let (&code, rest) = bytes.split_first()?;
        let (&length, parameters) = rest.split_first()?;
        (parameters.len() == length as usize).then_some(Event { code, parameters })
    }

    /// Command Complete: the opcode, the status, the rest of the answer.
    pub fn command_complete(&self) -> Option<(u16, u8, &'a [u8])> {
        if self.code != ev::COMMAND_COMPLETE || self.parameters.len() < 3 {
            return None;
        }
        let opcode = u16::from_le_bytes([self.parameters[1], self.parameters[2]]);
        // A command with no answer completes with no status (opcode 0, a
        // "the controller can take N commands" only).
        let status = self.parameters.get(3).copied().unwrap_or(0);
        Some((opcode, status, self.parameters.get(4..).unwrap_or(&[])))
    }

    /// Command Status: the status, the opcode - for a command whose
    /// result comes later as its own event (Inquiry).
    pub fn command_status(&self) -> Option<(u16, u8)> {
        if self.code != ev::COMMAND_STATUS || self.parameters.len() < 4 {
            return None;
        }
        Some((u16::from_le_bytes([self.parameters[2], self.parameters[3]]), self.parameters[0]))
    }
}

/// An event put together from the interrupt endpoint's packets: the
/// first says the length, the rest follow until it is there.
pub struct Assembler {
    bytes: [u8; EVENT_MAX],
    have: usize,
}

impl Default for Assembler {
    fn default() -> Self {
        Self::new()
    }
}

impl Assembler {
    pub const fn new() -> Assembler {
        Assembler { bytes: [0; EVENT_MAX], have: 0 }
    }

    /// Takes one packet. Returns the length of the whole event once it is
    /// there (read it with `event`); the next packet starts a new one.
    /// A packet that would go past the event's length is the controller's
    /// mistake: what is past it is dropped.
    pub fn push(&mut self, packet: &[u8]) -> Option<usize> {
        if self.have == EVENT_MAX || self.complete() {
            self.have = 0;
        }
        let room = match self.have {
            0 | 1 => EVENT_MAX - self.have,
            _ => 2 + self.bytes[1] as usize - self.have,
        };
        let take = packet.len().min(room);
        self.bytes[self.have..self.have + take].copy_from_slice(&packet[..take]);
        self.have += take;
        // The header came within this packet: now the length is known,
        // and what was taken past it is not this event's.
        if self.have >= 2 {
            self.have = self.have.min(2 + self.bytes[1] as usize);
        }
        self.complete().then_some(self.have)
    }

    fn complete(&self) -> bool {
        self.have >= 2 && self.have == 2 + self.bytes[1] as usize
    }

    /// The event put together, once `push` said it is there.
    pub fn event(&self) -> Option<Event<'_>> {
        self.complete().then(|| Event::parse(&self.bytes[..self.have])).flatten()
    }

    /// The event's bytes - code, length, parameters - once it is there.
    pub fn bytes(&self) -> Option<&[u8]> {
        self.complete().then_some(&self.bytes[..self.have])
    }
}

/// An ACL data packet's header: the connection's handle (12 bits), the
/// packet boundary and broadcast flags (2 + 2), the length.
pub fn acl_header(handle: u16, boundary: u8, length: u16) -> [u8; 4] {
    let first = (handle & 0x0FFF) | u16::from(boundary & 0b11) << 12;
    let [a, b] = first.to_le_bytes();
    let [c, d] = length.to_le_bytes();
    [a, b, c, d]
}

/// An ACL packet read: handle, boundary flag, data.
pub fn acl_parse(bytes: &[u8]) -> Option<(u16, u8, &[u8])> {
    if bytes.len() < 4 {
        return None;
    }
    let first = u16::from_le_bytes([bytes[0], bytes[1]]);
    let length = u16::from_le_bytes([bytes[2], bytes[3]]) as usize;
    let data = bytes.get(4..4 + length)?;
    Some((first & 0x0FFF, (first >> 12) as u8 & 0b11, data))
}

/// Advertising data (and a classic device's extended inquiry response):
/// length-type-value structures.
pub mod ad {
    pub const FLAGS: u8 = 0x01;
    pub const UUID16_SOME: u8 = 0x02;
    pub const UUID16_ALL: u8 = 0x03;
    pub const NAME_SHORT: u8 = 0x08;
    pub const NAME_COMPLETE: u8 = 0x09;
    pub const TX_POWER: u8 = 0x0A;
    pub const APPEARANCE: u8 = 0x19;

    /// The flags' discoverable bits: limited (0) and general (1). An LE
    /// device advertising with neither is not looking to be found
    /// (Core, volume 3, part C, 9.2): not listed by a search.
    pub const DISCOVERABLE: u8 = 0x03;

    /// The HID service (HID over GATT): a keyboard, mouse or the like.
    pub const UUID_HID: u16 = 0x1812;

    /// Appearances (Assigned Numbers, 2.6): the HID ones.
    pub const KEYBOARD: u16 = 0x03C1;
    pub const MOUSE: u16 = 0x03C2;
    pub const GAMEPAD: u16 = 0x03C4;

    /// Each structure: its type and value. Stops at a length of 0 (the
    /// padding) or one that goes past the end.
    pub fn fields(data: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
        let mut rest = data;
        core::iter::from_fn(move || {
            let (&length, after) = rest.split_first()?;
            if length == 0 || length as usize > after.len() {
                rest = &[];
                return None;
            }
            let (field, next) = after.split_at(length as usize);
            rest = next;
            Some((field[0], &field[1..]))
        })
    }

    /// The device's name: the complete one, else the short one.
    pub fn name(data: &[u8]) -> Option<&[u8]> {
        let mut short = None;
        for (kind, value) in fields(data) {
            match kind {
                NAME_COMPLETE => return Some(value),
                NAME_SHORT => short = Some(value),
                _ => {}
            }
        }
        short
    }

    /// Its flags, if it says them.
    pub fn flags(data: &[u8]) -> Option<u8> {
        fields(data).find(|&(kind, value)| kind == FLAGS && !value.is_empty()).map(|(_, value)| value[0])
    }

    /// Its transmit power, dBm.
    pub fn tx_power(data: &[u8]) -> Option<i8> {
        fields(data).find(|&(kind, value)| kind == TX_POWER && value.len() == 1).map(|(_, value)| value[0] as i8)
    }

    /// Whether one of its 16-bit service UUIDs is `uuid`.
    pub fn has_uuid16(data: &[u8], uuid: u16) -> bool {
        fields(data)
            .filter(|&(kind, _)| kind == UUID16_SOME || kind == UUID16_ALL)
            .any(|(_, value)| value.chunks_exact(2).any(|u| u16::from_le_bytes([u[0], u[1]]) == uuid))
    }

    /// What the device says it is.
    pub fn appearance(data: &[u8]) -> Option<u16> {
        fields(data).find(|&(kind, value)| kind == APPEARANCE && value.len() == 2).map(|(_, value)| u16::from_le_bytes([value[0], value[1]]))
    }
}

/// The computer's side of the transport: commands sent (USB: control
/// transfers), events received (USB: the interrupt endpoint's packets,
/// put together by `Assembler` before they come here), and a way to wait.
pub trait Transport {
    /// Sends one command: false if the controller refused the transfer.
    fn command(&mut self, bytes: &[u8]) -> bool;
    /// The next whole event, into `into`: its length, or None if there is
    /// none yet.
    fn event(&mut self, into: &mut [u8; EVENT_MAX]) -> Option<usize>;
    /// Waits a little: until the controller interrupts, or a tick.
    fn pause(&mut self);
    /// The time, in ticks (100 a second).
    fn ticks(&mut self) -> u64;
}

/// A transport lent: the controller runs over it, and its owner keeps
/// it when the controller is done or failed (`btd` reads what its
/// `link::Host` kept for later either way).
impl<T: Transport> Transport for &mut T {
    fn command(&mut self, bytes: &[u8]) -> bool {
        (**self).command(bytes)
    }
    fn event(&mut self, into: &mut [u8; EVENT_MAX]) -> Option<usize> {
        (**self).event(into)
    }
    fn pause(&mut self) {
        (**self).pause()
    }
    fn ticks(&mut self) -> u64 {
        (**self).ticks()
    }
}

/// How long a command may take: 1 s (Reset's limit, which is the
/// longest of the start's).
pub const COMMAND_WAIT: u64 = 100;

/// Why a controller did not start, or a command failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The transport refused to send it.
    NotSent(u16),
    /// No answer in time.
    TimedOut(u16),
    /// The controller answered with an error (Core, volume 1, part F).
    Status(u16, u8),
    /// An answer too short for what it should hold.
    Short(u16),
    /// The controller said its hardware failed.
    Hardware(u8),
}

impl core::fmt::Display for Failure {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        match *self {
            Failure::NotSent(opcode) => write!(f, "command {opcode:#06x} could not be sent"),
            Failure::TimedOut(opcode) => write!(f, "command {opcode:#06x}: no answer"),
            Failure::Status(opcode, status) => write!(f, "command {opcode:#06x} failed: status {status:#04x}"),
            Failure::Short(opcode) => write!(f, "command {opcode:#06x}: an answer too short"),
            Failure::Hardware(code) => write!(f, "the controller's hardware failed (code {code:#04x})"),
        }
    }
}

/// What a controller said about itself when it started.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Info {
    pub address: Address,
    /// The HCI version (Assigned Numbers: 6 is 4.0, 9 is 5.0, 12 is 5.3),
    /// its revision, the maker (company identifier).
    pub hci_version: u8,
    pub hci_revision: u16,
    pub manufacturer: u16,
    /// ACL packets: the most data in one, and how many it holds at once.
    pub acl_length: u16,
    pub acl_packets: u16,
    /// LE's own ACL buffers, if it has them (LE Read Buffer Size; 0: LE
    /// links share the ones above).
    pub le_acl_length: u16,
    pub le_acl_packets: u8,
    /// LE (bit 6 of the features' byte 4): whether it can scan for
    /// Bluetooth Low Energy devices - keyboards and mice, mostly.
    pub le: bool,
}

/// A device found by scanning or inquiry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub address: Address,
    /// LE (advertising) or classic (inquiry).
    pub le: bool,
    pub rssi: Option<i8>,
    /// Its name, if it said it (up to 32 bytes).
    pub name: [u8; 32],
    pub name_length: u8,
    pub appearance: Option<u16>,
    /// A classic device's class (24 bits: major class in 12:8 - 5 is
    /// peripheral, keyboards and mice).
    pub class: Option<u32>,
    /// An LE address that is random (its address type 1 or 3), not the
    /// device's public one: a different device from the public address
    /// with the same bytes.
    pub random: bool,
    /// Its advertising says it offers the HID service.
    pub hid_service: bool,
    pub tx_power: Option<i8>,
    /// This report may add the device to a list: an inquiry's answer, or
    /// an LE advertisement with a discoverable flag. A scan response, or
    /// an advertisement without the flags, only fills in a device
    /// already listed.
    pub discoverable: bool,
    /// An LE advertisement a connection may answer (ADV_IND, or
    /// ADV_DIRECT_IND to this host): what a bonded device sends to be
    /// reconnected (bt-hogp-1's `le::Central::advertised`).
    pub connectable: bool,
}

/// Devices kept by a search, at most (btd's list): past it, the weakest
/// signal gives way to a stronger one - a flood of advertisements from
/// made-up addresses costs no memory, and cannot push out the device
/// next to the computer.
pub const FOUND_MAX: usize = 64;

/// A name, as a terminal may be shown it (bt-adv-1). A device's name is
/// its own say, and anyone in radio range can send one: bytes that are
/// not UTF-8, control characters (ESC among them: a terminal's escape
/// sequences, which could move the cursor, rewrite the screen or set the
/// title), and the characters that reorder text (bidi overrides and
/// isolates, so that a name cannot show as something it is not) each
/// become `?`. At most `NAME_SHOWN` characters are shown.
pub struct Printable<'a>(pub &'a [u8]);

/// Characters of a name shown, at most.
pub const NAME_SHOWN: usize = 32;

/// Whether `c` changes how text around it is shown rather than being
/// shown itself: bidi marks, embeddings, overrides and isolates, the
/// line and paragraph separators, the zero-width characters.
pub fn is_unshowable(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061C}' | '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}')
}

impl core::fmt::Display for Printable<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        use core::fmt::Write;
        let mut shown = 0;
        for chunk in self.0.utf8_chunks() {
            for c in chunk.valid().chars() {
                if shown == NAME_SHOWN {
                    return Ok(());
                }
                f.write_char(if is_unshowable(c) { '?' } else { c })?;
                shown += 1;
            }
            if !chunk.invalid().is_empty() {
                if shown == NAME_SHOWN {
                    return Ok(());
                }
                f.write_char('?')?;
                shown += 1;
            }
        }
        Ok(())
    }
}

impl Found {
    fn new(address: Address, le: bool) -> Found {
        Found { address, le, rssi: None, name: [0; 32], name_length: 0, appearance: None, class: None, random: false, hid_service: false, tx_power: None, discoverable: true, connectable: false }
    }

    pub fn name(&self) -> &[u8] {
        &self.name[..self.name_length as usize]
    }

    fn set_name(&mut self, name: &[u8]) {
        let length = name.len().min(32);
        self.name[..length].copy_from_slice(&name[..length]);
        self.name_length = length as u8;
    }

    /// Whether it is a keyboard or a mouse: by its appearance (LE), or
    /// its class's major (5, peripheral) and minor bits (classic), or
    /// the HID service in its advertising.
    pub fn is_input(&self) -> bool {
        self.hid_service
            || match (self.appearance, self.class) {
                (Some(appearance), _) => appearance >> 6 == ad::KEYBOARD >> 6,
                (_, Some(class)) => (class >> 8) & 0x1F == 5,
                _ => false,
            }
    }

    /// What it says it is, in a word or two, for a list: from its
    /// appearance (Assigned Numbers, 2.6), else its class of device
    /// (2.8), else its HID service. None if it says nothing known.
    pub fn kind(&self) -> Option<&'static str> {
        if let Some(appearance) = self.appearance {
            let named = match (appearance >> 6, appearance & 0x3F) {
                (0x0F, 1) => Some("keyboard"),
                (0x0F, 2) => Some("mouse"),
                (0x0F, 3) => Some("joystick"),
                (0x0F, 4) => Some("gamepad"),
                (0x0F, 5) => Some("drawing tablet"),
                (0x0F, 7) => Some("pen"),
                (0x0F, _) => Some("input device"),
                (0x01, _) => Some("phone"),
                (0x02, _) => Some("computer"),
                (0x03, _) => Some("watch"),
                (0x25, _) => Some("headphones"),
                (0x26, _) => Some("speaker"),
                (0x0A, _) => Some("media player"),
                _ => None,
            };
            if named.is_some() {
                return named;
            }
        }
        if let Some(class) = self.class {
            let minor = (class >> 2) & 0x3F;
            let named = match (class >> 8) & 0x1F {
                1 => Some("computer"),
                2 => Some("phone"),
                4 => Some(match minor {
                    1 | 2 => "headset",
                    6 => "headphones",
                    5 => "speaker",
                    _ => "audio device",
                }),
                5 => Some(match (minor >> 4, minor & 0xF) {
                    (1, _) => "keyboard",
                    (2, _) => "mouse",
                    (3, _) => "keyboard and mouse",
                    (_, 1) => "joystick",
                    (_, 2) => "gamepad",
                    (_, 5) => "drawing tablet",
                    _ => "input device",
                }),
                6 => Some("printer or camera"),
                _ => None,
            };
            if named.is_some() {
                return named;
            }
        }
        self.hid_service.then_some("input device")
    }
}

/// A controller, started.
pub struct Controller<T: Transport> {
    transport: T,
    pub info: Info,
    /// The last event read.
    event: [u8; EVENT_MAX],
    /// Inquiry Complete has come since the last `scan`.
    pub inquiry_complete: bool,
    /// Events that came while a command's answer was waited for, kept
    /// for `next_event` (bt-4: before, they were dropped - a device found,
    /// a PIN asked for, packets completed). The oldest is dropped when
    /// it is full, and counted.
    deferred: [([u8; EVENT_MAX], usize); DEFERRED],
    first: usize,
    count: usize,
    pub events_dropped: u32,
}

/// Events kept while a command is waited for.
pub const DEFERRED: usize = 8;

impl<T: Transport> Controller<T> {
    /// Starts the controller: Reset; its version, features, address and
    /// buffers; the events wanted; LE switched on for the host, if it
    /// has LE. Waits up to a second for each.
    pub fn start(transport: T) -> Result<Controller<T>, Failure> {
        let mut controller = Controller {
            transport,
            info: Info::default(),
            event: [0; EVENT_MAX],
            inquiry_complete: false,
            deferred: [([0; EVENT_MAX], 0); DEFERRED],
            first: 0,
            count: 0,
            events_dropped: 0,
        };
        controller.run(op::RESET, &[])?;
        let version = controller.run_answer(op::READ_LOCAL_VERSION, &[], 8)?;
        controller.info.hci_version = version[0];
        controller.info.hci_revision = u16::from_le_bytes([version[1], version[2]]);
        controller.info.manufacturer = u16::from_le_bytes([version[4], version[5]]);
        let features = controller.run_answer(op::READ_LOCAL_FEATURES, &[], 8)?;
        controller.info.le = features[4] & 1 << 6 != 0;
        let address = controller.run_answer(op::READ_BD_ADDR, &[], 6)?;
        controller.info.address = Address::from(&address);
        let buffers = controller.run_answer(op::READ_BUFFER_SIZE, &[], 7)?;
        controller.info.acl_length = u16::from_le_bytes([buffers[0], buffers[1]]);
        controller.info.acl_packets = u16::from_le_bytes([buffers[3], buffers[4]]);
        // Every event this host reads (Core, 7.3.1): inquiry, connections,
        // names, the completed packets, LE meta events.
        let mask: u64 = 1 << (ev::INQUIRY_COMPLETE - 1)
            | 1 << (ev::INQUIRY_RESULT - 1)
            | 1 << (ev::CONNECTION_COMPLETE - 1)
            | 1 << (ev::DISCONNECTION_COMPLETE - 1)
            | 1 << (ev::REMOTE_NAME_COMPLETE - 1)
            | 1 << (ev::HARDWARE_ERROR - 1)
            | 1 << (ev::INQUIRY_RESULT_WITH_RSSI - 1)
            | 1 << (ev::EXTENDED_INQUIRY_RESULT - 1)
            // What a host that pairs with nobody yet must refuse (bt-4,
            // `policy`): connections asked of it, PINs, link keys, I/O
            // capabilities, confirmations, passkeys; and encryption's
            // changes, which set a link's security.
            | 1 << (ev::CONNECTION_REQUEST - 1)
            | 1 << (ev::ENCRYPTION_CHANGE - 1)
            | 1 << (ev::PIN_CODE_REQUEST - 1)
            | 1 << (ev::LINK_KEY_REQUEST - 1)
            | 1 << (ev::IO_CAPABILITY_REQUEST - 1)
            | 1 << (ev::USER_CONFIRMATION_REQUEST - 1)
            | 1 << (ev::USER_PASSKEY_REQUEST - 1)
            | 1 << (ev::ENCRYPTION_KEY_REFRESH_COMPLETE - 1)
            // Classic pairing's steps (bt-classic-1, `classic`).
            | 1 << (ev::AUTHENTICATION_COMPLETE - 1)
            | 1 << (ev::LINK_KEY_NOTIFICATION - 1)
            | 1 << (ev::IO_CAPABILITY_RESPONSE - 1)
            | 1 << (ev::SIMPLE_PAIRING_COMPLETE - 1)
            | 1 << (ev::USER_PASSKEY_NOTIFICATION - 1)
            | 1 << 61; // LE meta (bit 61)
        controller.run(op::SET_EVENT_MASK, &mask.to_le_bytes())?;
        if controller.info.le {
            controller.run(op::WRITE_LE_HOST_SUPPORTED, &[1, 0])?;
            // Connections, advertising reports, updates, remote features,
            // and the long-term key asked for (refused until bt-5).
            controller.run(op::LE_SET_EVENT_MASK, &0x1Fu64.to_le_bytes())?;
            let buffers = controller.run_answer(op::LE_READ_BUFFER_SIZE, &[], 3)?;
            controller.info.le_acl_length = u16::from_le_bytes([buffers[0], buffers[1]]);
            controller.info.le_acl_packets = buffers[2];
        }
        Ok(controller)
    }

    /// Sends a command and waits for its Command Complete: its status
    /// must be 0. Other events are kept for `next_event` - except a
    /// hardware error, which is a failure.
    pub fn run(&mut self, opcode: u16, parameters: &[u8]) -> Result<(), Failure> {
        self.run_answer(opcode, parameters, 0).map(|_| ())
    }

    /// Sends a command without waiting for its answer (a negative reply,
    /// whose Command Complete says nothing the host needs).
    pub fn send(&mut self, opcode: u16, parameters: &[u8]) -> Result<(), Failure> {
        let command = Command::new(opcode, parameters);
        if self.transport.command(command.bytes()) {
            Ok(())
        } else {
            Err(Failure::NotSent(opcode))
        }
    }

    fn defer(&mut self, n: usize) {
        let at = (self.first + self.count) % DEFERRED;
        self.deferred[at].0[..n].copy_from_slice(&self.event[..n]);
        self.deferred[at].1 = n;
        if self.count == DEFERRED {
            self.first = (self.first + 1) % DEFERRED;
            self.events_dropped += 1;
        } else {
            self.count += 1;
        }
    }

    /// The next event: one kept while a command was waited for, else the
    /// transport's next. Its bytes in `into`.
    pub fn next_event(&mut self, into: &mut [u8; EVENT_MAX]) -> Option<usize> {
        if self.count > 0 {
            let (bytes, n) = &self.deferred[self.first];
            into[..*n].copy_from_slice(&bytes[..*n]);
            let n = *n;
            self.first = (self.first + 1) % DEFERRED;
            self.count -= 1;
            return Some(n);
        }
        self.transport.event(into)
    }

    /// As `run`, giving the answer after the status (at least `length`
    /// bytes of it).
    fn run_answer(&mut self, opcode: u16, parameters: &[u8], length: usize) -> Result<[u8; PARAMETERS_MAX], Failure> {
        let command = Command::new(opcode, parameters);
        if !self.transport.command(command.bytes()) {
            return Err(Failure::NotSent(opcode));
        }
        let start = self.transport.ticks();
        loop {
            while let Some(n) = self.transport.event(&mut self.event) {
                let Some(event) = Event::parse(&self.event[..n]) else { continue };
                if event.code == ev::HARDWARE_ERROR {
                    return Err(Failure::Hardware(event.parameters.first().copied().unwrap_or(0)));
                }
                match (event.command_complete(), event.command_status()) {
                    (Some((done, status, answer)), _) if done == opcode => {
                        if status != 0 {
                            return Err(Failure::Status(opcode, status));
                        }
                        if answer.len() < length {
                            return Err(Failure::Short(opcode));
                        }
                        let mut out = [0u8; PARAMETERS_MAX];
                        out[..answer.len()].copy_from_slice(answer);
                        return Ok(out);
                    }
                    (_, Some((done, status))) if done == opcode && status != 0 => return Err(Failure::Status(opcode, status)),
                    // A status of 0 for a command answered later (Inquiry):
                    // it has been taken.
                    (_, Some((done, 0))) if done == opcode => return Ok([0; PARAMETERS_MAX]),
                    // Another command's answer, or a device found, a PIN
                    // asked for: kept for the host's own loop.
                    _ => self.defer(n),
                }
            }
            if self.transport.ticks() - start > COMMAND_WAIT {
                return Err(Failure::TimedOut(opcode));
            }
            self.transport.pause();
        }
    }

    /// Starts looking for devices: LE scanning (active: the devices'
    /// names come in their scan responses), if the controller has LE, and
    /// classic inquiry for `seconds` (in units of 1.28 s, up to 48).
    /// What is found comes from `next_found`.
    pub fn scan(&mut self, inquiry_units: u8) -> Result<(), Failure> {
        if self.info.le {
            // Active scanning, 60 ms every 100 ms (in 0.625 ms units),
            // public address, every advertiser.
            let parameters = [1, 160, 0, 96, 0, 0, 0];
            self.run(op::LE_SET_SCAN_PARAMETERS, &parameters)?;
            self.run(op::LE_SET_SCAN_ENABLE, &[1, 1])?; // on, duplicates filtered
        }
        self.inquiry_complete = inquiry_units == 0;
        if inquiry_units > 0 {
            // The General Inquiry Access Code (0x9E8B33), no limit on answers.
            self.run(op::INQUIRY, &[0x33, 0x8B, 0x9E, inquiry_units.min(48), 0])?;
        }
        Ok(())
    }

    /// Stops looking: an inquiry still running is cancelled (bt-4: a
    /// search shorter than its inquiry units; its failure - the inquiry
    /// had just ended - is no failure), and LE scanning stops.
    pub fn stop_scan(&mut self) -> Result<(), Failure> {
        if !self.inquiry_complete {
            self.inquiry_complete = true;
            match self.run(op::INQUIRY_CANCEL, &[]) {
                Ok(()) | Err(Failure::Status(_, _)) => {}
                Err(other) => return Err(other),
            }
        }
        if self.info.le {
            self.run(op::LE_SET_SCAN_ENABLE, &[0, 0])?;
        }
        Ok(())
    }

    /// The next device found, from the events waiting: None when there
    /// are none (it does not wait). `into` holds the found devices up to
    /// now: a report about one already in it fills in what it lacked
    /// (an LE device's name comes in its scan response, after its
    /// advertisement). Returns the index of the device changed or added.
    pub fn next_found(&mut self, into: &mut [Option<Found>]) -> Option<usize> {
        loop {
            let mut bytes = [0u8; EVENT_MAX];
            let n = self.next_event(&mut bytes)?;
            self.event = bytes;
            let Some(event) = Event::parse(&self.event[..n]) else { continue };
            if event.code == ev::INQUIRY_COMPLETE {
                self.inquiry_complete = true;
            }
            let reports = found_in(&event);
            let mut changed = None;
            for report in reports.into_iter().flatten() {
                changed = merge(into, report).or(changed);
            }
            if changed.is_some() {
                return changed;
            }
        }
    }

    /// The transport, for the caller's own use.
    pub fn transport(&mut self) -> &mut T {
        &mut self.transport
    }
}

/// Looks for devices for `inquiry_units` x 1.28 s: classic inquiry and,
/// on an LE controller, LE scanning, until Inquiry Complete or the time
/// is up (and a second more). Fills `found`; returns how many there are.
pub fn discover<T: Transport>(controller: &mut Controller<T>, inquiry_units: u8, found: &mut [Option<Found>]) -> Result<usize, Failure> {
    controller.scan(inquiry_units)?;
    let deadline = controller.transport().ticks() + u64::from(inquiry_units) * 128 + 100;
    while !controller.inquiry_complete && controller.transport().ticks() < deadline {
        if controller.next_found(found).is_none() {
            controller.transport().pause();
        }
    }
    controller.stop_scan()?;
    Ok(found.iter().flatten().count())
}

/// The devices an event reports (up to 4 here: an LE advertising report
/// may carry several, an inquiry result too).
pub fn found_in(event: &Event) -> [Option<Found>; 4] {
    let mut out = [None; 4];
    let p = event.parameters;
    match event.code {
        ev::LE_META if p.first() == Some(&ev::LE_ADVERTISING_REPORT) && p.len() >= 2 => {
            // Subevent, count, then each report: type, address type,
            // address, data length, data, RSSI. (The Core lays the
            // reports out field by field; controllers, and the other
            // hosts, one report after another - the same for the one
            // report a controller sends at a time.)
            let mut at = 2;
            for slot in out.iter_mut().take(p[1] as usize) {
                let Some(header) = p.get(at..at + 9) else { break };
                let length = header[8] as usize;
                let Some(data) = p.get(at + 9..at + 9 + length) else { break };
                let Some(&rssi) = p.get(at + 9 + length) else { break };
                let mut found = Found::new(Address::from(&header[2..8]), true);
                // 127: no RSSI known.
                found.rssi = (rssi != 127).then_some(rssi as i8);
                // Types 1 and 3: random (or its identity resolved from
                // one).
                found.random = header[1] & 1 != 0;
                // A scan response (4) answers this host's scan request:
                // it fills in, it does not list. An advertisement lists
                // only with a discoverable flag.
                found.discoverable = header[0] != 4 && ad::flags(data).is_some_and(|f| f & ad::DISCOVERABLE != 0);
                found.connectable = header[0] <= 1;
                if let Some(name) = ad::name(data) {
                    found.set_name(name);
                }
                found.appearance = ad::appearance(data);
                found.hid_service = ad::has_uuid16(data, ad::UUID_HID);
                found.tx_power = ad::tx_power(data);
                *slot = Some(found);
                at += 10 + length;
            }
        }
        ev::INQUIRY_RESULT | ev::INQUIRY_RESULT_WITH_RSSI | ev::EXTENDED_INQUIRY_RESULT if !p.is_empty() => {
            // Count, then each: address, page scan mode(s), class, clock
            // offset (and RSSI, and the extended response). Inquiry Result
            // has the fields one array after another (Core, 7.7.2); the
            // others only ever carry one.
            let count = p[0] as usize;
            let with_rssi = event.code != ev::INQUIRY_RESULT;
            if with_rssi && count == 1 && p.len() >= 15 {
                let mut found = Found::new(Address::from(&p[1..7]), false);
                found.class = Some(u32::from_le_bytes([p[9], p[10], p[11], 0]));
                found.rssi = Some(p[14] as i8);
                if event.code == ev::EXTENDED_INQUIRY_RESULT {
                    if let Some(name) = ad::name(&p[15..]) {
                        found.set_name(name);
                    }
                }
                out[0] = Some(found);
            } else if !with_rssi && p.len() >= 1 + 14 * count {
                for (n, slot) in out.iter_mut().take(count).enumerate() {
                    let address = Address::from(&p[1 + 6 * n..]);
                    let class = 1 + 9 * count + 3 * n;
                    let mut found = Found::new(address, false);
                    found.class = Some(u32::from_le_bytes([p[class], p[class + 1], p[class + 2], 0]));
                    *slot = Some(found);
                }
            }
        }
        _ => {}
    }
    out
}

/// Adds a report to the devices found, or fills in one already there
/// (the same address, public or random alike): the index changed, if
/// anything was. A report that may not list a device (`discoverable`)
/// only fills in. With `into` full, a new device takes the place of the
/// one heard weakest, if it is heard stronger; else it is not kept.
pub fn merge(into: &mut [Option<Found>], report: Found) -> Option<usize> {
    if let Some(n) = into.iter().position(|kept| kept.is_some_and(|kept| kept.address == report.address && kept.random == report.random)) {
        let kept = into[n].as_mut().unwrap();
        let mut changed = false;
        if kept.name_length == 0 && report.name_length > 0 {
            kept.set_name(report.name());
            changed = true;
        }
        if kept.appearance.is_none() && report.appearance.is_some() {
            kept.appearance = report.appearance;
            changed = true;
        }
        if kept.tx_power.is_none() && report.tx_power.is_some() {
            kept.tx_power = report.tx_power;
        }
        if !kept.hid_service && report.hid_service {
            kept.hid_service = true;
            changed = true;
        }
        if report.rssi.is_some() {
            kept.rssi = report.rssi;
        }
        return changed.then_some(n);
    }
    if !report.discoverable {
        return None;
    }
    let strength = |f: &Found| f.rssi.map_or(i16::MIN, i16::from);
    let free = into.iter().position(Option::is_none).or_else(|| {
        let (weakest, kept) = into.iter().enumerate().filter_map(|(n, f)| f.map(|f| (n, f))).min_by_key(|(_, f)| strength(f))?;
        (strength(&report) > strength(&kept)).then_some(weakest)
    })?;
    into[free] = Some(report);
    Some(free)
}

pub mod att;
pub mod hidp;
pub mod hogp;
pub mod l2cap;
pub mod classic;
pub mod bonds;
pub mod keep;
pub mod firmware;
pub mod le;
pub mod link;
pub mod policy;
pub mod sdp;
// A2DP (k219-a2dp-1): SBC, the codec; AVDTP, the streams' signalling;
// the source that sends a headset sound.
pub mod sbc;
pub mod avdtp;
pub mod a2dp;
/// A radio and two LE keyboards, simulated (bt-sim-1): for `btsim`
/// and the tests, never for a real radio.
#[cfg(any(test, feature = "sim"))]
pub mod sim;
pub mod smp;
pub mod usb;

#[cfg(test)]
mod tests;
