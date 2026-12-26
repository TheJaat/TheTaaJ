//! A Bluetooth radio with nothing behind it but two simulated LE
//! keyboards (bt-sim-1): what `btsim` runs in usbbt's place, so that a
//! boot test pairs and types without a radio (QEMU has none).
//!
//! **The controller.** `Radio` answers HCI as a controller does: the
//! commands a host starts it with (Reset, its version, features, address
//! and buffers, the event masks) with Command Complete; LE scanning with
//! an advertisement of each keyboard; LE Create Connection with a link -
//! to a keyboard's address only, else nothing until it is cancelled; LE
//! Enable Encryption with Encryption Change, on only if the keyboard
//! holds the same key; Disconnect. It carries ACL both ways, and says
//! Number of Completed Packets for each packet the host sends.
//!
//! **The keyboards.** Each is a security manager responder
//! (`smp::Pairing`) and a GATT server with a HID service: a boot
//! keyboard's Report Map (no report IDs), one input report, one output
//! report (the LEDs), Protocol Mode and HID Information, beside GAP and
//! Battery. A 23-byte MTU, as small keyboards have, so the Report Map is
//! read in pieces.
//!
//! - `PASSKEY_KEYBOARD` has a display and nothing to type with
//!   (DisplayOnly): it shows the passkey (`Note::Passkey`), the host's
//!   user types it. Its HID service is read only on an authenticated
//!   link. Once its link is encrypted with a passkey pairing's key and
//!   its input report's notifications are on, it types `TYPED` - key
//!   down, key up - once. Then it goes away as a keyboard that sleeps
//!   does: it drops the link (Disconnection Complete, 0x13), and after
//!   `AWAY_MS` advertises. Back, on a link encrypted with its bond, it
//!   types `AGAIN`, and stays.
//! - `JUST_WORKS_KEYBOARD` has neither (NoInputNoOutput): it pairs with
//!   Just Works, so its link is encrypted, never authenticated. Its HID
//!   service needs only encryption, and it is pushy: it types
//!   `JUST_WORKS_TYPED` as soon as its link is encrypted, notifications
//!   on or not - as a keyboard pretending to be one would
//!   (CVE-2023-45866). A host that takes keys only from authenticated
//!   links never shows a key of it.
//!
//! **Advertising.** While the host scans, each keyboard without a link
//! is reported (ADV_IND, its own address) once per Scan Enable, as a
//! controller filtering duplicates does - the first time after its
//! `advertise_at`.
//!
//! Everything is the caller's to carry: `Out::Event` and `Out::Acl` go
//! to the host, `Out::Note` to the log. Time is in milliseconds. No
//! allocation; built for `btsim` (the `sim` feature) and for tests.

use crate::att::{self, error as att_error, op as att_op, property, uuid};
use crate::l2cap::{self, Reassembler, Security, CID_ATT, CID_SMP};
use crate::smp::{self, dist, io, Address, Config, Pairing};
use crate::{acl_parse, ad, ev, op, EVENT_MAX};

/// The radio's own (public) address: 00:54:61:61:4A:B0.
pub const RADIO_ADDRESS: [u8; 6] = [0xB0, 0x4A, 0x61, 0x61, 0x54, 0x00];
/// Its USB identity as `btsim` announces it: 0xFFFF is the Bluetooth
/// SIG's "for tests" company, not a USB vendor anyone has.
pub const VENDOR: u16 = 0xFFFF;
pub const PRODUCT: u16 = 0xB751;
/// What Read Local Version Information says: HCI 5.0 (9), company 0xFFFF.
pub const HCI_VERSION: u8 = 9;
pub const MANUFACTURER: u16 = 0xFFFF;
/// ACL data the host may send: 251 bytes a packet, 4 at once (LE's own
/// buffers), and 1021 x 8 for classic (never used).
pub const LE_ACL_LENGTH: u8 = 251;
pub const LE_ACL_PACKETS: u8 = 4;
/// What the keyboards send in an ACL packet: LE's default 27 bytes, so
/// the host puts longer frames together.
pub const FRAGMENT: usize = 27;
/// The first link's handle.
pub const FIRST_HANDLE: u16 = 0x0040;
/// The keyboards' ATT MTU.
pub const SERVER_MTU: u16 = att::MTU_DEFAULT;
/// After the keyboard may type, it waits this long first (the host's
/// `bt pair` has ended and the shell is back at its prompt), then sends
/// a report every `REPORT_GAP_MS`. A pushy one does not wait.
pub const TYPING_DELAY_MS: u64 = 1500;
pub const REPORT_GAP_MS: u64 = 40;

/// The line the passkey keyboard types.
pub const TYPED: &[u8] = b"echo bt-typed-ok\n";
/// The line the passkey keyboard types once it is back.
pub const AGAIN: &[u8] = b"echo bt-again-ok\n";
/// The line the Just Works keyboard types (and must never be shown).
pub const JUST_WORKS_TYPED: &[u8] = b"echo bt-justworks-typed\n";
/// After typing its first line, the passkey keyboard drops the link
/// this much later, and advertises `AWAY_MS` after that.
pub const DROP_AFTER_MS: u64 = 2000;
pub const AWAY_MS: u64 = 1000;
/// The reason it drops the link with: "remote user terminated".
pub const DROP_REASON: u8 = 0x13;

/// A simulated keyboard: who it is and how it behaves.
#[derive(Clone, Copy, Debug)]
pub struct Device {
    /// A random static address (its top two bits 11), its identity too.
    pub address: Address,
    pub name: &'static str,
    /// Its input and output for pairing (`smp::io`).
    pub io: u8,
    /// Whether it asks for protection against a man in the middle.
    pub mitm: bool,
    pub irk: [u8; 16],
    /// What its HID service's values need of the link.
    pub needs: Security,
    /// It types as soon as its link is encrypted, asked or not.
    pub pushy: bool,
    /// What it types: lower-case letters, digits, space, '-' and '\n'.
    pub line: &'static [u8],
    /// Once typed: it drops the link, comes back and types `again` on
    /// the next link. None: it stays, and types on each link `line`.
    pub again: Option<&'static [u8]>,
}

/// C2:54:61:61:4A:01, DisplayOnly: shows the passkey.
pub const PASSKEY_KEYBOARD: Device = Device {
    address: Address { bytes: [0x01, 0x4A, 0x61, 0x61, 0x54, 0xC2], random: true },
    name: "TaaJ sim keyboard",
    io: io::DISPLAY_ONLY,
    mitm: true,
    irk: [0x5B, 0x71, 0x5B, 0x71, 0x5B, 0x71, 0x5B, 0x71, 0x5B, 0x71, 0x5B, 0x71, 0x5B, 0x71, 0x5B, 0x01],
    needs: Security::Authenticated,
    pushy: false,
    line: TYPED,
    again: Some(AGAIN),
};

/// C2:54:61:61:4A:02, NoInputNoOutput: Just Works only.
pub const JUST_WORKS_KEYBOARD: Device = Device {
    address: Address { bytes: [0x02, 0x4A, 0x61, 0x61, 0x54, 0xC2], random: true },
    name: "TaaJ JW keyboard",
    io: io::NO_INPUT_NO_OUTPUT,
    mitm: false,
    irk: [0x5B, 0x71, 0x5B, 0x71, 0x5B, 0x71, 0x5B, 0x71, 0x5B, 0x71, 0x5B, 0x71, 0x5B, 0x71, 0x5B, 0x02],
    needs: Security::Encrypted,
    pushy: true,
    line: JUST_WORKS_TYPED,
    again: None,
};

/// The keyboards behind the radio.
pub const DEVICES: usize = 2;
pub const ALL: [Device; DEVICES] = [PASSKEY_KEYBOARD, JUST_WORKS_KEYBOARD];

/// What a keyboard did, for the log. `device` is its place in `ALL`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
    /// The host asked for a connection to an address nobody here has: it
    /// waits, as a controller does, until it is cancelled.
    NobodyThere { address: Address },
    Connected { device: usize, handle: u16 },
    /// The six digits it shows.
    Passkey { device: usize, value: u32 },
    Paired { device: usize, authenticated: bool },
    PairingFailed { device: usize, reason: u8 },
    /// Encryption started with the key it has (`bonded`: its bond's, on a
    /// link it did not pair on).
    Encrypted { device: usize, bonded: bool },
    /// Encryption asked with a key it does not have: refused.
    WrongKey { device: usize },
    /// Its input report's notifications were switched on (or off).
    Notifications { device: usize, on: bool },
    /// A request its HID service refused for want of security.
    Insecure { device: usize, handle: u16 },
    Typing { device: usize },
    Typed { device: usize, reports: u32 },
    /// The host closed the link.
    Disconnected { device: usize, reason: u8 },
    /// The keyboard dropped the link itself (it went away).
    Dropped { device: usize, handle: u16 },
    /// Reported to a host that scans.
    Advertised { device: usize },
    // A classic keyboard's (bt-classic-hid-1); `device` is its place in
    // `CLASSIC_ALL`.
    ClassicConnected { device: usize, handle: u16 },
    /// The host was given these digits to show; the keyboard's user
    /// types them.
    ClassicPasskey { device: usize, value: u32 },
    ClassicPaired { device: usize, authenticated: bool },
    ClassicPairingFailed { device: usize, reason: u8 },
    /// The host gave a key it does not have.
    ClassicWrongKey { device: usize },
    ClassicEncrypted { device: usize },
    /// The host asked for a channel to `psm`: the result it was given.
    ClassicChannel { device: usize, psm: u16, result: u16 },
    ClassicOpen { device: usize, psm: u16 },
    ClassicClosed { device: usize, psm: u16 },
    /// The host refused the channel the keyboard asked for.
    ClassicRefused { device: usize, psm: u16, result: u16 },
    /// A piece of its SDP record sent, from `offset`.
    ClassicSdp { device: usize, offset: usize },
    ClassicProtocol { device: usize, boot: bool },
    ClassicTyping { device: usize },
    ClassicTyped { device: usize, reports: u32 },
    ClassicDisconnected { device: usize, reason: u8 },
    // A classic keyboard that comes back (bt-classic-again-1).
    /// It dropped its link itself (it went away).
    ClassicGoesAway { device: usize, handle: u16 },
    /// It paged the host (Connection Request); `scanning`: whether the
    /// host page scans (else nothing hears it).
    ClassicPages { device: usize, scanning: bool },
    /// The host rejected its connection, for `reason`.
    ClassicRejected { device: usize, reason: u8 },
    /// Back, encrypted with its bond's key (it authenticated the link).
    ClassicBack { device: usize, handle: u16 },
    /// It asked the host for a channel to `psm` itself.
    ClassicAsks { device: usize, psm: u16 },
    /// Its ROM, given firmware (k219-firmware-1).
    Firmware(Firmware),
    // The headset (k219-a2dp-1).
    /// Its AVDTP acceptor did this (a stream configured, opened, started,
    /// ...; or a command refused).
    Audio { device: usize, event: crate::avdtp::Event },
    /// What it has heard: frames decoded, packets lost (sequence numbers
    /// skipped), packets or frames not read, and the sound's level (the
    /// left channel's RMS since the last note).
    Heard { device: usize, frames: u32, lost: u32, bad: u32, level: u16 },
}

/// What the radio says.
#[derive(Debug, PartialEq, Eq)]
pub enum Out<'a> {
    /// An HCI event for the host: code, length, parameters.
    Event(&'a [u8]),
    /// An ACL packet for the host, its header and all.
    Acl(&'a [u8]),
    Note(Note),
}

/// The attributes, by handle (1 to `LAST`). GAP 1-3, HID 4-19, Battery
/// 20-22.
mod handle {
    pub const GAP: u16 = 1;
    pub const NAME: u16 = 3;
    pub const HID: u16 = 4;
    pub const INFORMATION: u16 = 6;
    pub const REPORT_MAP: u16 = 8;
    pub const PROTOCOL_MODE: u16 = 10;
    pub const CONTROL_POINT: u16 = 12;
    pub const INPUT: u16 = 14;
    pub const INPUT_CCCD: u16 = 15;
    pub const INPUT_REFERENCE: u16 = 16;
    pub const OUTPUT: u16 = 18;
    pub const OUTPUT_REFERENCE: u16 = 19;
    pub const HID_END: u16 = 19;
    pub const BATTERY: u16 = 20;
    pub const LAST: u16 = 22;
}

/// A boot keyboard's report descriptor (HID 1.11, appendix B.1): eight
/// modifier bits, a byte kept, six keys; five LEDs out.
pub const REPORT_MAP: &[u8] = &[
    0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x08,
    0x81, 0x02, 0x95, 0x01, 0x75, 0x08, 0x81, 0x01, 0x95, 0x05, 0x75, 0x01, 0x05, 0x08, 0x19, 0x01, 0x29, 0x05, 0x91, 0x02,
    0x95, 0x01, 0x75, 0x03, 0x91, 0x01, 0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x25, 0x65, 0x05, 0x07, 0x19, 0x00, 0x29, 0x65,
    0x81, 0x00, 0xC0,
];

/// HID Information: HID 1.11, no country, normally connectable.
const INFORMATION: [u8; 4] = [0x11, 0x01, 0x00, 0x02];

/// A characteristic's declaration: properties, the value's handle, its
/// type.
const fn declaration(properties: u8, value: u16, kind: u16) -> [u8; 5] {
    let [v0, v1] = value.to_le_bytes();
    let [k0, k1] = kind.to_le_bytes();
    [properties, v0, v1, k0, k1]
}

const NAME_DECLARATION: [u8; 5] = declaration(property::READ, handle::NAME, 0x2A00);
const INFORMATION_DECLARATION: [u8; 5] = declaration(property::READ, handle::INFORMATION, uuid::HID_INFORMATION);
const MAP_DECLARATION: [u8; 5] = declaration(property::READ, handle::REPORT_MAP, uuid::REPORT_MAP);
const MODE_DECLARATION: [u8; 5] = declaration(property::READ | property::WRITE_WITHOUT_RESPONSE, handle::PROTOCOL_MODE, uuid::PROTOCOL_MODE);
const CONTROL_DECLARATION: [u8; 5] = declaration(property::WRITE_WITHOUT_RESPONSE, handle::CONTROL_POINT, uuid::HID_CONTROL_POINT);
const INPUT_DECLARATION: [u8; 5] = declaration(property::READ | property::NOTIFY, handle::INPUT, uuid::REPORT);
const OUTPUT_DECLARATION: [u8; 5] =
    declaration(property::READ | property::WRITE | property::WRITE_WITHOUT_RESPONSE, handle::OUTPUT, uuid::REPORT);
const BATTERY_DECLARATION: [u8; 5] = declaration(property::READ, 22, 0x2A19);

/// An attribute's type, and whether its value is the HID service's (read
/// and written only on a link as secure as the device needs).
fn kind(at: u16) -> Option<(u16, bool)> {
    Some(match at {
        handle::GAP | handle::HID | handle::BATTERY => (uuid::PRIMARY_SERVICE, false),
        2 | 5 | 7 | 9 | 11 | 13 | 17 | 21 => (uuid::CHARACTERISTIC, false),
        handle::NAME => (0x2A00, false),
        handle::INFORMATION => (uuid::HID_INFORMATION, true),
        handle::REPORT_MAP => (uuid::REPORT_MAP, true),
        handle::PROTOCOL_MODE => (uuid::PROTOCOL_MODE, true),
        handle::CONTROL_POINT => (uuid::HID_CONTROL_POINT, true),
        handle::INPUT | handle::OUTPUT => (uuid::REPORT, true),
        handle::INPUT_CCCD => (uuid::CLIENT_CHARACTERISTIC_CONFIGURATION, true),
        handle::INPUT_REFERENCE | handle::OUTPUT_REFERENCE => (uuid::REPORT_REFERENCE, true),
        22 => (0x2A19, false),
        _ => return None,
    })
}

/// A service's last handle, for Read By Group Type.
fn group_end(at: u16) -> u16 {
    match at {
        handle::GAP => handle::NAME,
        handle::HID => handle::HID_END,
        _ => handle::LAST,
    }
}

/// One link to a keyboard.
struct Link {
    handle: u16,
    pairing: Option<Pairing>,
    /// The key pairing gave (the controller is asked to encrypt with it).
    key: Option<[u8; 16]>,
    encrypted: bool,
    /// Encrypted with an authenticated pairing's key.
    authenticated: bool,
    reassembler: Reassembler,
    mtu: u16,
    notifications: bool,
    protocol_mode: u8,
    leds: u8,
    /// When it may start typing, once it may.
    typing_at: Option<u64>,
    /// Reports sent: two a character, down then up.
    reports: u32,
    typed: bool,
    /// What it types on this link.
    line: &'static [u8],
    /// When it drops this link.
    drop_at: Option<u64>,
}

/// A keyboard and its bond (the key it keeps, and whether a passkey
/// made it).
struct Keyboard {
    device: Device,
    link: Option<Link>,
    bond: Option<([u8; 16], bool)>,
    /// It went away once and typed `again` (it does not go again).
    went: bool,
    /// When it advertises, without a link.
    advertise_at: u64,
    /// Reported since the last Scan Enable.
    reported: bool,
}

/// The radio and its keyboards.
pub struct Radio {
    keyboards: [Keyboard; DEVICES],
    classic: [ClassicKeyboard; CLASSIC_DEVICES],
    /// A Create Connection paging an address nobody here has.
    paging: Option<crate::Address>,
    /// An LE Create Connection waiting for a device that is not there.
    connecting: Option<Address>,
    next_handle: u16,
    scanning: bool,
    /// The host's Write Scan Enable: page scan on (bt-classic-again-1).
    page_scan: bool,
    /// A maker's ROM that wants firmware (k219-firmware-1); None: the
    /// radio needs none.
    rom: Option<Rom>,
}

impl Default for Radio {
    fn default() -> Self {
        Self::new(ALL)
    }
}

/// What the keyboard's security manager said, kept until it is done
/// (it is called with the keyboard borrowed).
struct SmpSaid {
    pdus: [([u8; 72], usize); 6],
    count: usize,
    show: Option<u32>,
    key: Option<[u8; 16]>,
    done: Option<bool>,
    failed: Option<u8>,
}

impl Default for SmpSaid {
    fn default() -> Self {
        SmpSaid { pdus: [([0; 72], 0); 6], count: 0, show: None, key: None, done: None, failed: None }
    }
}

impl SmpSaid {
    fn take(&mut self, o: smp::Out) {
        match o {
            smp::Out::Send(pdu) if self.count < self.pdus.len() && pdu.len() <= 72 => {
                self.pdus[self.count].0[..pdu.len()].copy_from_slice(pdu);
                self.pdus[self.count].1 = pdu.len();
                self.count += 1;
            }
            smp::Out::ShowPasskey(value) => self.show = Some(value),
            smp::Out::Key(secret) => self.key = Some(secret.0),
            smp::Out::Done(bond) => self.done = Some(bond.authenticated),
            smp::Out::Failed { reason, .. } => self.failed = Some(reason),
            // A responder is never asked to encrypt; DisplayOnly and
            // NoInputNoOutput are never asked to type or compare.
            _ => {}
        }
    }
}

/// An event into `out`.
fn event(code: u8, parameters: &[u8], out: &mut dyn FnMut(Out)) {
    let mut bytes = [0u8; EVENT_MAX];
    let n = parameters.len().min(EVENT_MAX - 2);
    bytes[0] = code;
    bytes[1] = n as u8;
    bytes[2..2 + n].copy_from_slice(&parameters[..n]);
    out(Out::Event(&bytes[..2 + n]));
}

fn complete(opcode: u16, status: u8, answer: &[u8], out: &mut dyn FnMut(Out)) {
    let mut parameters = [0u8; 4 + 16];
    let [o0, o1] = opcode.to_le_bytes();
    parameters[..4].copy_from_slice(&[1, o0, o1, status]);
    let n = answer.len().min(16);
    parameters[4..4 + n].copy_from_slice(&answer[..n]);
    event(ev::COMMAND_COMPLETE, &parameters[..4 + n], out);
}

fn status(opcode: u16, status: u8, out: &mut dyn FnMut(Out)) {
    let [o0, o1] = opcode.to_le_bytes();
    event(ev::COMMAND_STATUS, &[status, 1, o0, o1], out);
}

/// LE Connection Complete: `status` 0 with a link, else a failure.
fn connection_complete(status: u8, handle: u16, peer: &Address, out: &mut dyn FnMut(Out)) {
    let mut p = [0u8; 19];
    p[0] = ev::LE_CONNECTION_COMPLETE;
    p[1] = status;
    if status == 0 {
        p[2..4].copy_from_slice(&handle.to_le_bytes());
        p[4] = 0; // the host is the central
        p[5] = peer.random as u8;
        p[6..12].copy_from_slice(&peer.bytes);
        p[12..14].copy_from_slice(&24u16.to_le_bytes()); // 30 ms
        p[16..18].copy_from_slice(&500u16.to_le_bytes()); // 5 s
    }
    event(ev::LE_META, &p, out);
}

/// HCI status codes the radio says.
mod status {
    pub const UNKNOWN_CONNECTION: u8 = 0x02;
    pub const KEY_MISSING: u8 = 0x06;
    pub const DISALLOWED: u8 = 0x0C;
    pub const TERMINATED_LOCALLY: u8 = 0x16;
}

/// A character's HID usage on a US keyboard (no Shift needed): None for
/// one the keyboards do not type.
pub fn usage(c: u8) -> Option<u8> {
    match c {
        b'a'..=b'z' => Some(0x04 + (c - b'a')),
        b'1'..=b'9' => Some(0x1E + (c - b'1')),
        b'0' => Some(0x27),
        b'\n' => Some(0x28),
        b' ' => Some(0x2C),
        b'-' => Some(0x2D),
        _ => None,
    }
}

/// The input report for report number `n` of `line`: even ones a key
/// down, odd ones every key up.
fn report(line: &[u8], n: u32) -> [u8; 8] {
    let mut r = [0u8; 8];
    if n.is_multiple_of(2) {
        if let Some(code) = line.get((n / 2) as usize).and_then(|&c| usage(c)) {
            r[2] = code;
        }
    }
    r
}

impl Radio {
    pub fn new(devices: [Device; DEVICES]) -> Radio {
        Self::with_classic(devices, CLASSIC_ALL)
    }

    /// With these classic keyboards (bt-classic-hid-1).
    pub fn with_classic(devices: [Device; DEVICES], classic: [ClassicDevice; CLASSIC_DEVICES]) -> Radio {
        Radio {
            keyboards: devices.map(|device| Keyboard { device, link: None, bond: None, went: false, advertise_at: 0, reported: false }),
            classic: classic.map(ClassicKeyboard::new),
            paging: None,
            connecting: None,
            next_handle: FIRST_HANDLE,
            scanning: false,
            page_scan: false,
            rom: None,
        }
    }

    /// With a maker's ROM that wants firmware (k219-firmware-1).
    pub fn with_rom(mut self, rom: Rom) -> Radio {
        self.rom = Some(rom);
        self
    }

    /// Its ROM, as the firmware left it.
    pub fn rom(&self) -> Option<&Rom> {
        self.rom.as_ref()
    }

    /// A keyboard's place, by its link.
    fn by_handle(&self, handle: u16) -> Option<usize> {
        self.keyboards.iter().position(|k| k.link.as_ref().is_some_and(|l| l.handle == handle))
    }

    /// Whether `device` has a link (for tests and the log).
    pub fn linked(&self, device: usize) -> bool {
        self.keyboards.get(device).is_some_and(|k| k.link.is_some())
    }

    /// Whether `device` keeps a bond.
    pub fn bonded(&self, device: usize) -> bool {
        self.keyboards.get(device).is_some_and(|k| k.bond.is_some())
    }

    /// One HCI command from the host: its opcode, length, parameters.
    pub fn command(&mut self, bytes: &[u8], now: u64, random: &mut dyn FnMut(&mut [u8]), out: &mut dyn FnMut(Out)) {
        if bytes.len() < 3 || usize::from(bytes[2]) != bytes.len() - 3 {
            return; // no command: a controller drops it
        }
        let opcode = u16::from_le_bytes([bytes[0], bytes[1]]);
        let p = &bytes[3..];
        if let Some(rom) = self.rom.as_mut() {
            if rom.command(opcode, p, now, out) {
                return;
            }
        }
        match opcode {
            op::RESET => {
                for k in self.keyboards.iter_mut() {
                    k.link = None;
                }
                for k in self.classic.iter_mut() {
                    k.link = None;
                }
                self.paging = None;
                self.connecting = None;
                self.scanning = false;
                self.page_scan = false;
                complete(opcode, 0, &[], out);
            }
            op::READ_LOCAL_VERSION => {
                let [m0, m1] = MANUFACTURER.to_le_bytes();
                complete(opcode, 0, &[HCI_VERSION, 0x01, 0x00, HCI_VERSION, m0, m1, 0x01, 0x00], out);
            }
            // LE (byte 4 bit 6), BR/EDR too (bit 5 clear), Secure Simple
            // Pairing (byte 6 bit 3).
            op::READ_LOCAL_FEATURES => complete(opcode, 0, &[0, 0, 0, 0, 0x40, 0, 0x08, 0], out),
            op::READ_BD_ADDR => complete(opcode, 0, &RADIO_ADDRESS, out),
            op::READ_BUFFER_SIZE => complete(opcode, 0, &[0xFD, 0x03, 0, 8, 0, 0, 0], out),
            op::LE_READ_BUFFER_SIZE => complete(opcode, 0, &[LE_ACL_LENGTH, 0, LE_ACL_PACKETS], out),
            op::DELETE_STORED_LINK_KEY => complete(opcode, 0, &[0, 0], out),
            // Inquiry scan (bit 0) never matters here; page scan (bit 1)
            // is what a classic keyboard that comes back needs.
            op::WRITE_SCAN_ENABLE => {
                self.page_scan = p.first().is_some_and(|e| e & 0x02 != 0);
                complete(opcode, 0, &[], out);
            }
            op::LE_SET_SCAN_ENABLE => {
                complete(opcode, 0, &[], out);
                let on = p.first() == Some(&1);
                if on && !self.scanning {
                    for k in self.keyboards.iter_mut() {
                        k.reported = false;
                    }
                }
                self.scanning = on;
                self.advertise(now, out);
            }
            op::LE_CREATE_CONNECTION => self.create_connection(p, now, out),
            op::LE_CREATE_CONNECTION_CANCEL => match self.connecting.take() {
                Some(peer) => {
                    complete(opcode, 0, &[], out);
                    connection_complete(status::UNKNOWN_CONNECTION, 0, &peer, out);
                }
                None => complete(opcode, status::DISALLOWED, &[], out),
            },
            op::LE_ENABLE_ENCRYPTION => self.enable_encryption(p, now, out),
            op::DISCONNECT => {
                let handle = p.get(..2).map_or(0, |h| u16::from_le_bytes([h[0], h[1]]) & 0x0FFF);
                if self.classic_disconnect(handle, p.get(2).copied().unwrap_or(0), now, out) {
                    return;
                }
                match self.by_handle(handle) {
                    Some(at) => {
                        status(opcode, 0, out);
                        let [h0, h1] = handle.to_le_bytes();
                        event(ev::DISCONNECTION_COMPLETE, &[0, h0, h1, status::TERMINATED_LOCALLY], out);
                        self.keyboards[at].link = None;
                        self.keyboards[at].advertise_at = now;
                        self.keyboards[at].reported = false;
                        out(Out::Note(Note::Disconnected { device: at, reason: p.get(2).copied().unwrap_or(0) }));
                    }
                    None => status(opcode, status::UNKNOWN_CONNECTION, out),
                }
            }
            op::LE_LONG_TERM_KEY_REQUEST_NEGATIVE_REPLY => complete(opcode, 0, p.get(..2).unwrap_or(&[0, 0]), out),
            // Classic links and their pairing, inquiry (bt-classic-hid-1).
            _ if self.classic_command(opcode, p, now, random, out) => {}
            // Everything else (the event masks, scan parameters, LE host
            // support, scan enable): done.
            _ => complete(opcode, 0, &[], out),
        }
    }

    fn create_connection(&mut self, p: &[u8], now: u64, out: &mut dyn FnMut(Out)) {
        if p.len() != 25 || self.connecting.is_some() {
            return status(op::LE_CREATE_CONNECTION, status::DISALLOWED, out);
        }
        let mut bytes = [0u8; 6];
        bytes.copy_from_slice(&p[6..12]);
        let peer = Address { bytes, random: p[5] == 1 };
        status(op::LE_CREATE_CONNECTION, 0, out);
        let Some(at) = self.keyboards.iter().position(|k| k.device.address == peer && k.link.is_none()) else {
            self.connecting = Some(peer);
            out(Out::Note(Note::NobodyThere { address: peer }));
            return;
        };
        let handle = self.next_handle;
        self.next_handle = if self.next_handle >= 0x0EFF { FIRST_HANDLE } else { self.next_handle + 1 };
        let device = self.keyboards[at].device;
        let line = match (self.keyboards[at].went, device.again) {
            (true, Some(again)) => again,
            _ => device.line,
        };
        let config = Config {
            io: device.io,
            bonding: true,
            mitm: device.mitm,
            initiator_keys: 0,
            responder_keys: dist::ID_KEY,
            identity: Some((device.irk, device.address)),
        };
        let host = Address { bytes: RADIO_ADDRESS, random: false };
        self.keyboards[at].link = Some(Link {
            handle,
            pairing: Some(Pairing::respond(config, device.address, host, now)),
            key: None,
            encrypted: false,
            authenticated: false,
            reassembler: Reassembler::new(),
            mtu: att::MTU_DEFAULT,
            notifications: false,
            protocol_mode: 1,
            leds: 0,
            typing_at: None,
            reports: 0,
            typed: false,
            line,
            drop_at: None,
        });
        connection_complete(0, handle, &peer, out);
        out(Out::Note(Note::Connected { device: at, handle }));
    }

    fn enable_encryption(&mut self, p: &[u8], now: u64, out: &mut dyn FnMut(Out)) {
        let handle = p.get(..2).map_or(0, |h| u16::from_le_bytes([h[0], h[1]]) & 0x0FFF);
        let (Some(at), 28) = (self.by_handle(handle), p.len()) else {
            return status(op::LE_ENABLE_ENCRYPTION, status::UNKNOWN_CONNECTION, out);
        };
        status(op::LE_ENABLE_ENCRYPTION, 0, out);
        let mut ltk = [0u8; 16];
        ltk.copy_from_slice(&p[12..28]);
        let keyboard = &mut self.keyboards[at];
        let bond = keyboard.bond;
        let Some(link) = keyboard.link.as_mut() else { return };
        let [h0, h1] = handle.to_le_bytes();
        let paired_now = link.key == Some(ltk);
        let bonded = !paired_now && bond.is_some_and(|(key, _)| key == ltk);
        if !paired_now && !bonded {
            link.encrypted = false;
            event(ev::ENCRYPTION_CHANGE, &[status::KEY_MISSING, h0, h1, 0], out);
            out(Out::Note(Note::WrongKey { device: at }));
            return;
        }
        link.encrypted = true;
        event(ev::ENCRYPTION_CHANGE, &[0, h0, h1, 1], out);
        out(Out::Note(Note::Encrypted { device: at, bonded }));
        if bonded {
            link.authenticated = bond.is_some_and(|(_, authenticated)| authenticated);
            link.pairing = None;
        } else {
            let mut said = SmpSaid::default();
            if let Some(pairing) = link.pairing.as_mut() {
                pairing.encrypted(&mut |o| said.take(o));
            }
            self.smp_said(at, said, out);
        }
        self.may_type(at, now);
    }

    /// What a keyboard's security manager said, done.
    fn smp_said(&mut self, at: usize, said: SmpSaid, out: &mut dyn FnMut(Out)) {
        let keyboard = &mut self.keyboards[at];
        let Some(link) = keyboard.link.as_mut() else { return };
        let handle = link.handle;
        for (pdu, n) in &said.pdus[..said.count] {
            send(handle, CID_SMP, &pdu[..*n], out);
        }
        if let Some(value) = said.show {
            out(Out::Note(Note::Passkey { device: at, value }));
        }
        if let Some(key) = said.key {
            link.key = Some(key);
        }
        if let Some(authenticated) = said.done {
            link.authenticated = link.encrypted && authenticated;
            if let Some(key) = link.key {
                keyboard.bond = Some((key, authenticated));
            }
            out(Out::Note(Note::Paired { device: at, authenticated }));
        }
        if let Some(reason) = said.failed {
            link.key = None;
            out(Out::Note(Note::PairingFailed { device: at, reason }));
        }
    }

    /// One ACL packet from the host.
    pub fn acl(&mut self, bytes: &[u8], now: u64, random: &mut dyn FnMut(&mut [u8]), out: &mut dyn FnMut(Out)) {
        let Some((handle, _, _)) = acl_parse(bytes) else { return };
        // Every packet the host sends is taken off its hands.
        let [h0, h1] = handle.to_le_bytes();
        event(ev::NUMBER_OF_COMPLETED_PACKETS, &[1, h0, h1, 1, 0], out);
        let Some(at) = self.by_handle(handle) else {
            if let Some(at) = self.classic_by_handle(handle) {
                self.classic_acl(at, bytes, now, out);
            }
            return;
        };
        let mut frame = [0u8; 4 + l2cap::FRAME_MAX];
        let length = {
            let Some(link) = self.keyboards[at].link.as_mut() else { return };
            match link.reassembler.push(bytes) {
                Some((_, whole)) => {
                    frame[..whole.len()].copy_from_slice(whole);
                    whole.len()
                }
                None => return,
            }
        };
        let Some((cid, payload)) = l2cap::parse(&frame[..length]) else { return };
        match cid {
            CID_SMP => {
                let mut said = SmpSaid::default();
                if let Some(pairing) = self.keyboards[at].link.as_mut().and_then(|l| l.pairing.as_mut()) {
                    pairing.receive(payload, now, random, &mut |o| said.take(o));
                }
                self.smp_said(at, said, out);
            }
            CID_ATT => {
                let mut answer = [0u8; att::MTU_MAX as usize];
                let n = self.serve(at, payload, &mut answer, out);
                if n > 0 {
                    let handle = self.keyboards[at].link.as_ref().map_or(0, |l| l.handle);
                    send(handle, CID_ATT, &answer[..n], out);
                }
                self.may_type(at, now);
            }
            // LE signalling: the host asks nothing of a peripheral here.
            _ => {}
        }
    }

    /// Time: pairings' timeouts, and the keyboards' typing.
    pub fn tick(&mut self, now: u64, out: &mut dyn FnMut(Out)) {
        if let Some(rom) = self.rom.as_mut() {
            rom.tick(now, out);
        }
        for at in 0..DEVICES {
            let mut said = SmpSaid::default();
            if let Some(pairing) = self.keyboards[at].link.as_mut().and_then(|l| l.pairing.as_mut()) {
                pairing.tick(now, &mut |o| said.take(o));
            }
            self.smp_said(at, said, out);
            self.may_type(at, now);
            self.type_on(at, now, out);
            self.go_away(at, now, out);
        }
        self.classic_tick(now, out);
        self.advertise(now, out);
    }

    /// The keyboard drops its link, if it is time: as the host sees a
    /// device that sleeps, or is switched off.
    fn go_away(&mut self, at: usize, now: u64, out: &mut dyn FnMut(Out)) {
        let keyboard = &mut self.keyboards[at];
        let Some(link) = keyboard.link.as_ref().filter(|l| l.drop_at.is_some_and(|t| now >= t)) else { return };
        let handle = link.handle;
        let [h0, h1] = handle.to_le_bytes();
        keyboard.link = None;
        keyboard.went = true;
        keyboard.advertise_at = now + AWAY_MS;
        keyboard.reported = false;
        event(ev::DISCONNECTION_COMPLETE, &[0, h0, h1, DROP_REASON], out);
        out(Out::Note(Note::Dropped { device: at, handle }));
    }

    /// While the host scans: each keyboard without a link, once a scan.
    fn advertise(&mut self, now: u64, out: &mut dyn FnMut(Out)) {
        if !self.scanning {
            return;
        }
        for (at, k) in self.keyboards.iter_mut().enumerate() {
            if k.link.is_none() && !k.reported && now >= k.advertise_at {
                k.reported = true;
                advertise(&k.device, out);
                out(Out::Note(Note::Advertised { device: at }));
            }
        }
    }

    /// When the keyboard may type, from now on: its link encrypted, and,
    /// unless it is pushy, authenticated with its notifications on.
    fn may_type(&mut self, at: usize, now: u64) {
        let pushy = self.keyboards[at].device.pushy;
        let Some(link) = self.keyboards[at].link.as_mut() else { return };
        let may = link.encrypted && (pushy || (link.authenticated && link.notifications));
        // A pushy one does not wait for the host to be ready either.
        if may && link.typing_at.is_none() && !link.typed {
            link.typing_at = Some(if pushy { now } else { now + TYPING_DELAY_MS });
        }
    }

    /// The next report, if it is time.
    fn type_on(&mut self, at: usize, now: u64, out: &mut dyn FnMut(Out)) {
        let (went, again) = (self.keyboards[at].went, self.keyboards[at].device.again);
        let Some(link) = self.keyboards[at].link.as_mut() else { return };
        let Some(due) = link.typing_at.filter(|&due| now >= due) else { return };
        let line = link.line;
        if link.reports == 0 {
            out(Out::Note(Note::Typing { device: at }));
        }
        let value = report(line, link.reports);
        let mut pdu = [0u8; 3 + 8];
        pdu[0] = att_op::HANDLE_VALUE_NOTIFICATION;
        pdu[1..3].copy_from_slice(&handle::INPUT.to_le_bytes());
        pdu[3..].copy_from_slice(&value);
        let handle = link.handle;
        link.reports += 1;
        if link.reports as usize >= 2 * line.len() {
            link.typing_at = None;
            link.typed = true;
            if again.is_some() && !went {
                link.drop_at = Some(now + DROP_AFTER_MS);
            }
        } else {
            link.typing_at = Some(due.max(now) + REPORT_GAP_MS);
        }
        let (typed, reports) = (link.typed, link.reports);
        send(handle, CID_ATT, &pdu, out);
        if typed {
            out(Out::Note(Note::Typed { device: at, reports }));
        }
    }

    /// The GATT server: the answer to one ATT PDU in `answer` (its length,
    /// 0 for none).
    fn serve(&mut self, at: usize, pdu: &[u8], answer: &mut [u8; att::MTU_MAX as usize], out: &mut dyn FnMut(Out)) -> usize {
        let device = self.keyboards[at].device;
        let name = device.name.as_bytes();
        let Some(link) = self.keyboards[at].link.as_mut() else { return 0 };
        let Some(&code) = pdu.first() else { return 0 };
        let mtu = usize::from(link.mtu);
        let u16_at = |i: usize| pdu.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
        let have = if !link.encrypted {
            Security::None
        } else if link.authenticated {
            Security::Authenticated
        } else {
            Security::Encrypted
        };
        let secure = have >= device.needs;
        let error = |answer: &mut [u8; att::MTU_MAX as usize], at_handle: u16, why: u8| {
            let [a, b] = at_handle.to_le_bytes();
            answer[..5].copy_from_slice(&[att_op::ERROR_RESPONSE, code, a, b, why]);
            5
        };
        // The value of a readable attribute.
        let cccd = [link.notifications as u8, 0];
        let mode = [link.protocol_mode];
        let leds = [link.leds];
        let value = |at_handle: u16| -> Option<&[u8]> {
            Some(match at_handle {
                handle::GAP => &[0x00, 0x18],
                2 => &NAME_DECLARATION,
                handle::NAME => name,
                handle::HID => &[0x12, 0x18],
                5 => &INFORMATION_DECLARATION,
                handle::INFORMATION => &INFORMATION,
                7 => &MAP_DECLARATION,
                handle::REPORT_MAP => REPORT_MAP,
                9 => &MODE_DECLARATION,
                handle::PROTOCOL_MODE => &mode,
                11 => &CONTROL_DECLARATION,
                13 => &INPUT_DECLARATION,
                handle::INPUT => &[0; 8],
                handle::INPUT_CCCD => &cccd,
                handle::INPUT_REFERENCE => &[0, 1],
                17 => &OUTPUT_DECLARATION,
                handle::OUTPUT => &leds,
                handle::OUTPUT_REFERENCE => &[0, 2],
                handle::BATTERY => &[0x0F, 0x18],
                21 => &BATTERY_DECLARATION,
                22 => &[100],
                _ => return None,
            })
        };
        let insecure = |at_handle: u16| kind(at_handle).is_some_and(|(_, hid)| hid) && !secure;
        let range = || -> Option<(u16, u16)> {
            let (start, end) = (u16_at(1)?, u16_at(3)?);
            (start != 0 && start <= end).then_some((start, end))
        };
        let short_type = |from: usize| -> Option<u16> {
            match pdu.len() - from {
                2 => u16_at(from),
                16 => att::Uuid::read(&pdu[from..])?.as_short(),
                _ => None,
            }
        };
        match code {
            att_op::EXCHANGE_MTU_REQUEST if pdu.len() == 3 => {
                let theirs = u16_at(1).unwrap_or(att::MTU_DEFAULT);
                link.mtu = theirs.clamp(att::MTU_DEFAULT, SERVER_MTU.max(att::MTU_DEFAULT));
                answer[0] = att_op::EXCHANGE_MTU_RESPONSE;
                answer[1..3].copy_from_slice(&SERVER_MTU.to_le_bytes());
                3
            }
            att_op::FIND_INFORMATION_REQUEST if pdu.len() == 5 => {
                let Some((start, end)) = range() else { return error(answer, u16_at(1).unwrap_or(0), att_error::INVALID_HANDLE) };
                answer[0] = att_op::FIND_INFORMATION_RESPONSE;
                answer[1] = 1; // 16-bit types
                let mut n = 2;
                for h in start..=end.min(handle::LAST) {
                    let Some((kind, _)) = kind(h) else { continue };
                    if n + 4 > mtu {
                        break;
                    }
                    answer[n..n + 2].copy_from_slice(&h.to_le_bytes());
                    answer[n + 2..n + 4].copy_from_slice(&kind.to_le_bytes());
                    n += 4;
                }
                if n == 2 {
                    return error(answer, start, att_error::ATTRIBUTE_NOT_FOUND);
                }
                n
            }
            att_op::READ_BY_GROUP_TYPE_REQUEST if pdu.len() == 7 || pdu.len() == 21 => {
                let Some((start, end)) = range() else { return error(answer, u16_at(1).unwrap_or(0), att_error::INVALID_HANDLE) };
                if short_type(5) != Some(uuid::PRIMARY_SERVICE) {
                    return error(answer, start, 0x10); // unsupported group type
                }
                answer[0] = att_op::READ_BY_GROUP_TYPE_RESPONSE;
                answer[1] = 6;
                let mut n = 2;
                for h in [handle::GAP, handle::HID, handle::BATTERY] {
                    if h < start || h > end || n + 6 > mtu {
                        continue;
                    }
                    answer[n..n + 2].copy_from_slice(&h.to_le_bytes());
                    answer[n + 2..n + 4].copy_from_slice(&group_end(h).to_le_bytes());
                    answer[n + 4..n + 6].copy_from_slice(value(h).unwrap_or(&[0, 0]));
                    n += 6;
                }
                if n == 2 {
                    return error(answer, start, att_error::ATTRIBUTE_NOT_FOUND);
                }
                n
            }
            att_op::READ_BY_TYPE_REQUEST if pdu.len() == 7 || pdu.len() == 21 => {
                let Some((start, end)) = range() else { return error(answer, u16_at(1).unwrap_or(0), att_error::INVALID_HANDLE) };
                let Some(wanted) = short_type(5) else { return error(answer, start, att_error::ATTRIBUTE_NOT_FOUND) };
                answer[0] = att_op::READ_BY_TYPE_RESPONSE;
                let mut n = 2;
                let mut each = 0;
                for h in start..=end.min(handle::LAST) {
                    if kind(h).map(|(k, _)| k) != Some(wanted) {
                        continue;
                    }
                    if insecure(h) {
                        if n == 2 {
                            out(Out::Note(Note::Insecure { device: at, handle: h }));
                            return error(answer, h, att_error::INSUFFICIENT_AUTHENTICATION);
                        }
                        break;
                    }
                    let Some(v) = value(h) else {
                        if n == 2 {
                            return error(answer, h, att_error::READ_NOT_PERMITTED);
                        }
                        break;
                    };
                    let v = &v[..v.len().min(mtu - 4).min(253)];
                    if each == 0 {
                        each = 2 + v.len();
                        answer[1] = each as u8;
                    }
                    if 2 + v.len() != each || n + each > mtu {
                        break;
                    }
                    answer[n..n + 2].copy_from_slice(&h.to_le_bytes());
                    answer[n + 2..n + each].copy_from_slice(v);
                    n += each;
                }
                if n == 2 {
                    return error(answer, start, att_error::ATTRIBUTE_NOT_FOUND);
                }
                n
            }
            att_op::READ_REQUEST | att_op::READ_BLOB_REQUEST if pdu.len() == if code == att_op::READ_REQUEST { 3 } else { 5 } => {
                let h = u16_at(1).unwrap_or(0);
                let offset = if code == att_op::READ_BLOB_REQUEST { usize::from(u16_at(3).unwrap_or(0)) } else { 0 };
                if kind(h).is_none() {
                    return error(answer, h, att_error::INVALID_HANDLE);
                }
                if insecure(h) {
                    out(Out::Note(Note::Insecure { device: at, handle: h }));
                    return error(answer, h, att_error::INSUFFICIENT_AUTHENTICATION);
                }
                let Some(v) = value(h) else { return error(answer, h, att_error::READ_NOT_PERMITTED) };
                if offset > v.len() {
                    return error(answer, h, att_error::INVALID_OFFSET);
                }
                let v = &v[offset..];
                let n = v.len().min(mtu - 1);
                answer[0] = if code == att_op::READ_REQUEST { att_op::READ_RESPONSE } else { att_op::READ_BLOB_RESPONSE };
                answer[1..1 + n].copy_from_slice(&v[..n]);
                1 + n
            }
            att_op::WRITE_REQUEST | att_op::WRITE_COMMAND if pdu.len() >= 3 => {
                let h = u16_at(1).unwrap_or(0);
                let data = &pdu[3..];
                let request = code == att_op::WRITE_REQUEST;
                let refuse = |answer: &mut [u8; att::MTU_MAX as usize], why: u8| if request { error(answer, h, why) } else { 0 };
                if kind(h).is_none() {
                    return refuse(answer, att_error::INVALID_HANDLE);
                }
                if insecure(h) {
                    out(Out::Note(Note::Insecure { device: at, handle: h }));
                    return refuse(answer, att_error::INSUFFICIENT_AUTHENTICATION);
                }
                match (h, request) {
                    (handle::INPUT_CCCD, _) if data.len() == 2 => {
                        let on = data[0] & 1 != 0;
                        if on != link.notifications {
                            link.notifications = on;
                            out(Out::Note(Note::Notifications { device: at, on }));
                        }
                    }
                    (handle::INPUT_CCCD, _) => return refuse(answer, att_error::INVALID_ATTRIBUTE_VALUE_LENGTH),
                    (handle::PROTOCOL_MODE, false) if data.len() == 1 && data[0] <= 1 => link.protocol_mode = data[0],
                    (handle::CONTROL_POINT, false) => {}
                    (handle::OUTPUT, _) if data.len() == 1 => link.leds = data[0],
                    (handle::OUTPUT, _) => return refuse(answer, att_error::INVALID_ATTRIBUTE_VALUE_LENGTH),
                    _ => return refuse(answer, att_error::WRITE_NOT_PERMITTED),
                }
                if request {
                    answer[0] = att_op::WRITE_RESPONSE;
                    1
                } else {
                    0
                }
            }
            // A confirmation of an indication (none is sent), or a command
            // not known: nothing.
            att_op::HANDLE_VALUE_CONFIRMATION => 0,
            c if c & att_op::COMMAND_FLAG != 0 => 0,
            // Any other request, or one of the wrong length.
            _ => error(answer, 0, att_error::REQUEST_NOT_SUPPORTED),
        }
    }
}

/// A frame on `cid` to the host, in ACL packets of `FRAGMENT` bytes.
fn send(handle: u16, cid: u16, payload: &[u8], out: &mut dyn FnMut(Out)) {
    let mut frame = [0u8; 4 + att::MTU_MAX as usize];
    let n = payload.len().min(att::MTU_MAX as usize);
    frame[..4].copy_from_slice(&l2cap::header(n as u16, cid));
    frame[4..4 + n].copy_from_slice(&payload[..n]);
    l2cap::fragment(handle, &frame[..4 + n], FRAGMENT, |packet| out(Out::Acl(packet)));
}

/// An LE advertising report of `device`: connectable, its flags, name,
/// HID service and keyboard appearance.
fn advertise(device: &Device, out: &mut dyn FnMut(Out)) {
    let mut data = [0u8; 31];
    let mut n = 0;
    let mut put = |kind: u8, value: &[u8]| {
        let v = &value[..value.len().min(31 - n - 2)];
        data[n] = (v.len() + 1) as u8;
        data[n + 1] = kind;
        data[n + 2..n + 2 + v.len()].copy_from_slice(v);
        n += 2 + v.len();
    };
    put(ad::FLAGS, &[0x06]);
    put(ad::UUID16_ALL, &ad::UUID_HID.to_le_bytes());
    put(ad::APPEARANCE, &ad::KEYBOARD.to_le_bytes());
    put(ad::NAME_COMPLETE, device.name.as_bytes());
    let mut p = [0u8; 12 + 31];
    p[..4].copy_from_slice(&[ev::LE_ADVERTISING_REPORT, 1, 0, device.address.random as u8]);
    p[4..10].copy_from_slice(&device.address.bytes);
    p[10] = n as u8;
    p[11..11 + n].copy_from_slice(&data[..n]);
    p[11 + n] = (-48i8) as u8;
    event(ev::LE_META, &p[..12 + n], out);
}

#[path = "sim_classic.rs"]
mod bredr;
pub use bredr::{hid_record, ClassicDevice, CLASSIC_AGAIN_TYPED, CLASSIC_ALL, CLASSIC_AWAY_MS, CLASSIC_DEVICES, CLASSIC_HEADSET, CLASSIC_JUST_WORKS, CLASSIC_JUST_WORKS_TYPED, CLASSIC_KEYBOARD, CLASSIC_OWN_CHANNELS_MS, CLASSIC_PAGES_MAX, CLASSIC_PAGE_MS, CLASSIC_TYPED, CLASS_HEADSET, CLASS_KEYBOARD, HEADSET_TAKES, HEARD_EVERY, PASSKEY_TYPING_MS, SDP_PIECE};
use bredr::ClassicKeyboard;

#[path = "sim_firmware.rs"]
mod rom;
pub use rom::{digest, Firmware, Rom, RomKind, DIGEST_START, REALTEK_PATCHED_SUBVERSION};

#[cfg(test)]
#[path = "sim_tests.rs"]
mod tests;
