//! The simulated radio's classic (BR/EDR) keyboards (bt-classic-hid-1):
//! what the controller says for them - inquiry, a link paged, Secure
//! Simple Pairing's events as a controller runs it, AES-CCM with a
//! 16-byte key - and what each keyboard is on its link: an L2CAP
//! acceptor, an SDP server with its HID record, and a HID device (its
//! control and interrupt channels, SET_PROTOCOL, input reports).
//!
//! - `CLASSIC_KEYBOARD` can only type (KeyboardOnly): with a host that
//!   has a display, it is paired by Passkey Entry - the controller gives
//!   the host six digits to show (User Passkey Notification), and the
//!   keyboard's user types them (`Note::ClassicPasskey`, then
//!   `PASSKEY_TYPING_MS` later the pairing ends) - so its key is type 8,
//!   authenticated. Its HID channels are open only on an authenticated,
//!   encrypted link. Once its interrupt channel is open it types
//!   `CLASSIC_TYPED`, in the protocol the host set: the report
//!   protocol's reports (its descriptor is `REPORT_MAP`), or the boot
//!   protocol's (report ID 1, then the eight bytes).
//! - `CLASSIC_JUST_WORKS` has neither display nor keys: Just Works (the
//!   host is asked to confirm, and agrees), a type 7 key. It is pushy:
//!   once its link is encrypted it opens the interrupt channel to the
//!   host itself and types `CLASSIC_JUST_WORKS_TYPED`, as CVE-2023-45866's
//!   keyboards did. A host that serves no HID channel refuses it.
//!
//! Each answers SDP with its HID record in pieces of `SDP_PIECE` bytes
//! (a continuation state between them), unless it has no SDP server
//! (`sdp: false`): then the channel is refused.
//!
//! **A headset** (k219-a2dp-1): `CLASSIC_HEADSET` has neither display
//! nor keys (Just Works, a type 7 key: encrypted, not authenticated),
//! its class of device says audio (`CLASS_HEADSET`), and it is an A2DP
//! sink: AVDTP's channels (PSM 0x0019) are granted on an encrypted link,
//! the first the signalling (answered by `avdtp::Acceptor`: one SBC sink
//! SEP, what `HEADSET_TAKES` says), the one opened after OPEN the
//! stream's. What comes on that is read as media packets and decoded
//! (`sbc::Decoder`): the frames heard are counted, each packet's
//! sequence number checked, and the sound's level measured - said as
//! `Note::Heard` at the first frame and every `HEARD_EVERY` frames after.
//!
//! **Coming back** (bt-classic-again-1): `CLASSIC_KEYBOARD` goes away
//! `CLASSIC_AWAY_MS` after it has typed (it drops the link, as one that
//! sleeps), and `CLASSIC_PAGE_MS` later pages the host (a Connection
//! Request, heard only while the host page scans), trying again each
//! `CLASSIC_PAGE_MS` while rejected or unheard, `CLASSIC_PAGES_MAX`
//! times. Taken, it authenticates the link it made with its bond's key
//! (the host is asked for the key), then encrypts it (AES-CCM);
//! `CLASSIC_OWN_CHANNELS_MS` later it opens its control channel, then
//! its interrupt channel, itself, and types `CLASSIC_AGAIN_TYPED`. It
//! goes away only once.
//!
//! **The headset back** (k219-reconnect-1): a bonded headset whose link
//! the controller's reset took (the host restarted) pages the host
//! `CLASSIC_PAGE_MS` later, as the keyboard does, its class of device in
//! its Connection Request. Taken, it authenticates and encrypts with its
//! key; it opens no channel itself (the host's A2DP source does).

use super::*;
use crate::classic::{self, io as classic_io};
use crate::hidp;
use crate::l2cap::{code, CID_SIGNALLING, PSM_AVDTP, PSM_HID_CONTROL, PSM_HID_INTERRUPT, PSM_SDP};
use crate::sdp;
use crate::{avdtp, sbc};

/// A simulated classic keyboard: who it is and how it behaves.
#[derive(Clone, Copy, Debug)]
pub struct ClassicDevice {
    pub address: crate::Address,
    pub name: &'static str,
    /// Its I/O capability (HCI's: `classic::io`).
    pub io: u8,
    /// Whether it has an SDP server (else its channel is refused).
    pub sdp: bool,
    /// It opens the interrupt channel itself and types as soon as its
    /// link is encrypted.
    pub pushy: bool,
    pub line: &'static [u8],
    /// It goes away after typing, comes back by paging the host, and
    /// types this (bt-classic-again-1).
    pub again: Option<&'static [u8]>,
    /// An A2DP sink, not a keyboard (k219-a2dp-1).
    pub audio: bool,
}

/// The line the classic keyboard types.
pub const CLASSIC_TYPED: &[u8] = b"echo bt-classic-ok\n";
/// The line the Just Works one types (and must never be shown).
pub const CLASSIC_JUST_WORKS_TYPED: &[u8] = b"echo bt-classic-justworks-typed\n";
/// The line the classic keyboard types when it is back.
pub const CLASSIC_AGAIN_TYPED: &[u8] = b"echo bt-classic-again-ok\n";
/// After typing, the keyboard goes away this much later; it pages the
/// host this much after, and again each as long, at most this many
/// times; back, it opens its own channels this long after encryption.
pub const CLASSIC_AWAY_MS: u64 = 500;
pub const CLASSIC_PAGE_MS: u64 = 1000;
pub const CLASSIC_PAGES_MAX: u32 = 10;
pub const CLASSIC_OWN_CHANNELS_MS: u64 = 300;

/// 00:54:61:61:4A:03, KeyboardOnly.
pub const CLASSIC_KEYBOARD: ClassicDevice = ClassicDevice {
    address: crate::Address([0x03, 0x4A, 0x61, 0x61, 0x54, 0x00]),
    name: "TaaJ classic keyboard",
    io: classic_io::KEYBOARD_ONLY,
    sdp: true,
    pushy: false,
    line: CLASSIC_TYPED,
    again: Some(CLASSIC_AGAIN_TYPED),
    audio: false,
};

/// 00:54:61:61:4A:04, NoInputNoOutput.
pub const CLASSIC_JUST_WORKS: ClassicDevice = ClassicDevice {
    address: crate::Address([0x04, 0x4A, 0x61, 0x61, 0x54, 0x00]),
    name: "TaaJ classic JW keyboard",
    io: classic_io::NO_INPUT_NO_OUTPUT,
    sdp: true,
    pushy: true,
    line: CLASSIC_JUST_WORKS_TYPED,
    again: None,
    audio: false,
};

/// 00:54:61:61:4A:05, NoInputNoOutput: a headset (k219-a2dp-1).
pub const CLASSIC_HEADSET: ClassicDevice = ClassicDevice {
    address: crate::Address([0x05, 0x4A, 0x61, 0x61, 0x54, 0x00]),
    name: "TaaJ headset",
    io: classic_io::NO_INPUT_NO_OUTPUT,
    sdp: false,
    pushy: false,
    line: b"",
    again: None,
    audio: true,
};

pub const CLASSIC_DEVICES: usize = 3;
pub const CLASSIC_ALL: [ClassicDevice; CLASSIC_DEVICES] = [CLASSIC_KEYBOARD, CLASSIC_JUST_WORKS, CLASSIC_HEADSET];

/// Class of device: peripheral (major class 5), a keyboard (minor bit 6).
pub const CLASS_KEYBOARD: u32 = 0x00_2540;
/// Class of device: rendering and audio services (bits 18, 21), audio
/// and video (major class 4), a wearable headset (minor 1).
pub const CLASS_HEADSET: u32 = 0x24_0404;
/// What the headset's sink takes: 44.1 and 48 kHz, every channel mode,
/// block length, subband count and allocation, bitpools 2 to 53.
pub const HEADSET_TAKES: avdtp::Sbc = avdtp::Sbc { rates: 0b0011, modes: 0b1111, blocks: 0b1111, subbands: 0b11, allocations: 0b11, min_bitpool: 2, max_bitpool: 53 };
/// The headset says what it has heard at its first frame, then every
/// this many (a second at 48 kHz, 128 samples a frame).
pub const HEARD_EVERY: u32 = 375;

impl ClassicDevice {
    /// Its class of device.
    pub const fn class(&self) -> u32 {
        if self.audio { CLASS_HEADSET } else { CLASS_KEYBOARD }
    }
}
/// After the host is given the digits to show, the keyboard's user takes
/// this long to type them.
pub const PASSKEY_TYPING_MS: u64 = 1000;
/// The SDP answer's pieces: at most this many bytes of the record each.
pub const SDP_PIECE: usize = 64;
/// Its channels' MTU.
const MTU: u16 = 672;
/// Where the pushy keyboard sends its reports when the host refused its
/// channel: a CID the host would give one, but has not (the host's own
/// start at 0x0040).
const PUSHY_CID: u16 = 0x0070;
/// HCI's "authentication failure", "key missing", "pairing not allowed".
const AUTHENTICATION_FAILURE: u8 = 0x05;
const PAIRING_NOT_ALLOWED: u8 = 0x18;
/// L2CAP's results.
const PSM_NOT_SUPPORTED: u16 = 0x0002;
const SECURITY_BLOCK: u16 = 0x0003;

/// One of the keyboard's channels.
#[derive(Clone, Copy, Debug)]
struct Channel {
    local: u16,
    /// The host's CID (0 while its own request waits).
    remote: u16,
    psm: u16,
    ours_done: bool,
    theirs_done: bool,
}

impl Channel {
    fn open(&self) -> bool {
        self.ours_done && self.theirs_done
    }
}

/// Where its pairing is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pairing {
    None,
    /// The host asked for authentication; the key it gives, or pairing.
    Authenticating,
    /// Paired, digits to be typed by `passkey_at`.
    Typing,
    /// Asked of the host to confirm (Just Works).
    Confirming,
}

pub(super) struct ClassicLink {
    handle: u16,
    pairing: Pairing,
    /// The host's I/O capability (its reply).
    host_io: u8,
    passkey: u32,
    passkey_at: Option<u64>,
    /// The key this pairing gives, once it ends.
    pending_key: [u8; 16],
    key: Option<([u8; 16], bool)>,
    encrypted: bool,
    authenticated: bool,
    reassembler: Reassembler,
    channels: [Option<Channel>; 4],
    next_identifier: u8,
    /// HIDP's protocol (1 report, 0 boot).
    protocol: u8,
    leds: u8,
    typing_at: Option<u64>,
    reports: u32,
    typed: bool,
    /// The pushy keyboard asked for its own interrupt channel.
    pushed: bool,
    /// The keyboard made this link (it paged the host), and when it
    /// opens its own channels.
    incoming: bool,
    own_at: Option<u64>,
    /// A headset's A2DP sink (k219-a2dp-1): its AVDTP signalling and
    /// stream channels (local CIDs), the acceptor, and what it heard.
    sink: Option<Sink>,
}

/// A headset's sink on its link.
pub(super) struct Sink {
    signalling: Option<u16>,
    stream: Option<u16>,
    acceptor: avdtp::Acceptor,
    decoder: sbc::Decoder,
    next_sequence: Option<u16>,
    heard: u32,
    lost: u32,
    bad: u32,
    /// The squares of the left channel's samples since the last note,
    /// and how many.
    squares: u64,
    samples: u64,
}

impl Sink {
    fn new() -> Sink {
        Sink { signalling: None, stream: None, acceptor: avdtp::Acceptor::new(1, HEADSET_TAKES), decoder: sbc::Decoder::new(), next_sequence: None, heard: 0, lost: 0, bad: 0, squares: 0, samples: 0 }
    }
}

impl ClassicLink {
    fn new(handle: u16, incoming: bool) -> ClassicLink {
        ClassicLink {
            handle,
            pairing: Pairing::None,
            host_io: classic_io::NO_INPUT_NO_OUTPUT,
            passkey: 0,
            passkey_at: None,
            pending_key: [0; 16],
            key: None,
            encrypted: false,
            authenticated: false,
            reassembler: Reassembler::new(),
            channels: [None; 4],
            next_identifier: 1,
            protocol: 1,
            leds: 0,
            typing_at: None,
            reports: 0,
            typed: false,
            pushed: false,
            incoming,
            own_at: None,
            sink: None,
        }
    }
}

pub(super) struct ClassicKeyboard {
    pub(super) device: ClassicDevice,
    pub(super) link: Option<ClassicLink>,
    /// The key it keeps, and whether a passkey made it.
    bond: Option<([u8; 16], bool)>,
    /// Coming back: when it goes away, when it pages the host next, how
    /// many times it has, whether its page waits for the host's answer,
    /// and whether it is back (it types its `again` line).
    away_at: Option<u64>,
    page_at: Option<u64>,
    pages: u32,
    paging_host: bool,
    back: bool,
}

impl ClassicKeyboard {
    pub(super) fn new(device: ClassicDevice) -> ClassicKeyboard {
        ClassicKeyboard { device, link: None, bond: None, away_at: None, page_at: None, pages: 0, paging_host: false, back: false }
    }

    /// The controller reset (the host restarted): its link gone. A
    /// bonded headset that had one pages the host `CLASSIC_PAGE_MS`
    /// later, as a headset turned on does (k219-reconnect-1).
    pub(super) fn reset(&mut self, now: u64) {
        let linked = self.link.take().is_some();
        self.paging_host = false;
        if self.device.audio && linked && self.bond.is_some() {
            self.page_at = Some(now + CLASSIC_PAGE_MS);
            self.pages = 0;
        }
    }
}

fn address_and(address: &crate::Address, rest: &[u8], out: &mut [u8; 32]) -> usize {
    out[..6].copy_from_slice(&address.0);
    out[6..6 + rest.len()].copy_from_slice(rest);
    6 + rest.len()
}

/// An event with the device's address first.
fn event_to(code: u8, address: &crate::Address, rest: &[u8], out: &mut dyn FnMut(Out)) {
    let mut p = [0u8; 32];
    let n = address_and(address, rest, &mut p);
    event(code, &p[..n], out);
}

/// A signalling command on the keyboard's link.
fn signal(handle: u16, code: u8, identifier: u8, data: &[u8], out: &mut dyn FnMut(Out)) {
    let mut payload = [0u8; 4 + 32];
    let n = l2cap::Signal::write(code, identifier, data, &mut payload);
    send(handle, CID_SIGNALLING, &payload[..n], out);
}

fn le16(values: &[u16], out: &mut [u8; 16]) -> usize {
    for (n, v) in values.iter().enumerate() {
        out[2 * n..2 * n + 2].copy_from_slice(&v.to_le_bytes());
    }
    2 * values.len()
}

/// The HID record's attribute lists (one record), as an SDP answer has
/// them: its length in `out`.
pub fn hid_record(device: &ClassicDevice, out: &mut [u8; 256]) -> usize {
    struct W<'a> {
        out: &'a mut [u8; 256],
        n: usize,
    }
    impl W<'_> {
        fn put(&mut self, bytes: &[u8]) {
            self.out[self.n..self.n + bytes.len()].copy_from_slice(bytes);
            self.n += bytes.len();
        }
        fn u8(&mut self, v: u8) {
            self.put(&[0x08, v]);
        }
        fn u16(&mut self, v: u16) {
            let [a, b] = v.to_be_bytes();
            self.put(&[0x09, a, b]);
        }
        fn uuid(&mut self, v: u16) {
            let [a, b] = v.to_be_bytes();
            self.put(&[0x19, a, b]);
        }
        fn boolean(&mut self, v: bool) {
            self.put(&[0x28, v as u8]);
        }
        fn text(&mut self, bytes: &[u8]) {
            self.put(&[0x25, bytes.len() as u8]);
            self.put(bytes);
        }
        /// A sequence with a 16-bit length, filled in by `end`.
        fn start(&mut self) -> usize {
            self.put(&[0x36, 0, 0]);
            self.n
        }
        fn end(&mut self, at: usize) {
            let length = (self.n - at) as u16;
            self.out[at - 2..at].copy_from_slice(&length.to_be_bytes());
        }
    }
    let mut w = W { out, n: 0 };
    let records = w.start();
    let record = w.start();
    w.u16(sdp::attribute::SERVICE_CLASS_ID_LIST);
    let s = w.start();
    w.uuid(sdp::uuid::HUMAN_INTERFACE_DEVICE);
    w.end(s);
    for (attribute, psm) in [(sdp::attribute::PROTOCOL_DESCRIPTOR_LIST, PSM_HID_CONTROL), (sdp::attribute::ADDITIONAL_PROTOCOL_DESCRIPTOR_LISTS, PSM_HID_INTERRUPT)] {
        w.u16(attribute);
        let outer = w.start();
        let lists = if attribute == sdp::attribute::ADDITIONAL_PROTOCOL_DESCRIPTOR_LISTS { Some(w.start()) } else { None };
        let l2cap = w.start();
        w.uuid(sdp::uuid::L2CAP);
        w.u16(psm);
        w.end(l2cap);
        let hidp = w.start();
        w.uuid(sdp::uuid::HIDP);
        w.end(hidp);
        if let Some(lists) = lists {
            w.end(lists);
        }
        w.end(outer);
    }
    w.u16(sdp::attribute::SERVICE_NAME);
    w.text(device.name.as_bytes());
    w.u16(sdp::attribute::HID_DEVICE_SUBCLASS);
    w.u8(0x40);
    w.u16(sdp::attribute::HID_VIRTUAL_CABLE);
    w.boolean(true);
    w.u16(sdp::attribute::HID_RECONNECT_INITIATE);
    w.boolean(true);
    w.u16(sdp::attribute::HID_DESCRIPTOR_LIST);
    let list = w.start();
    let descriptor = w.start();
    w.u8(0x22);
    w.text(REPORT_MAP);
    w.end(descriptor);
    w.end(list);
    w.u16(sdp::attribute::HID_BOOT_DEVICE);
    w.boolean(true);
    w.end(record);
    w.end(records);
    w.n
}

impl Radio {
    pub(super) fn classic_by_handle(&self, handle: u16) -> Option<usize> {
        self.classic.iter().position(|k| k.link.as_ref().is_some_and(|l| l.handle == handle))
    }

    fn classic_by_address(&self, p: &[u8]) -> Option<usize> {
        let address = p.get(..6)?;
        self.classic.iter().position(|k| k.device.address.0 == address && k.link.is_some())
    }

    /// Whether classic keyboard `device` has a link.
    pub fn classic_linked(&self, device: usize) -> bool {
        self.classic.get(device).is_some_and(|k| k.link.is_some())
    }

    /// Whether classic keyboard `device` came back (its link is the one
    /// it made).
    pub fn classic_back(&self, device: usize) -> bool {
        self.classic.get(device).is_some_and(|k| k.back)
    }

    /// Whether classic keyboard `device` keeps a bond.
    pub fn classic_bonded(&self, device: usize) -> bool {
        self.classic.get(device).is_some_and(|k| k.bond.is_some())
    }

    /// Inquiry: each classic keyboard without a link, with its name.
    pub(super) fn inquiry(&mut self, out: &mut dyn FnMut(Out)) {
        status(op::INQUIRY, 0, out);
        for k in self.classic.iter().filter(|k| k.link.is_none()) {
            // Count, address, page scan repetition mode, reserved, class,
            // clock offset, RSSI, then the extended inquiry response.
            let mut p = [0u8; 255];
            p[0] = 1;
            p[1..7].copy_from_slice(&k.device.address.0);
            p[7] = 1;
            p[9..12].copy_from_slice(&k.device.class().to_le_bytes()[..3]);
            p[14] = (-50i8) as u8;
            let name = k.device.name.as_bytes();
            p[15] = name.len() as u8 + 1;
            p[16] = ad::NAME_COMPLETE;
            p[17..17 + name.len()].copy_from_slice(name);
            event(ev::EXTENDED_INQUIRY_RESULT, &p, out);
        }
        event(ev::INQUIRY_COMPLETE, &[0], out);
    }

    /// A classic command from the host: true if it was one.
    pub(super) fn classic_command(&mut self, opcode: u16, p: &[u8], now: u64, random: &mut dyn FnMut(&mut [u8]), out: &mut dyn FnMut(Out)) -> bool {
        let handle_of = |p: &[u8]| p.get(..2).map_or(0, |h| u16::from_le_bytes([h[0], h[1]]) & 0x0FFF);
        match opcode {
            op::CREATE_CONNECTION => self.page(p, out),
            op::CREATE_CONNECTION_CANCEL => match self.paging.take() {
                Some(peer) => {
                    complete(opcode, 0, &peer.0, out);
                    let mut c = [0u8; 11];
                    c[0] = status::UNKNOWN_CONNECTION;
                    c[3..9].copy_from_slice(&peer.0);
                    c[9] = 1;
                    event(ev::CONNECTION_COMPLETE, &c, out);
                }
                None => complete(opcode, status::DISALLOWED, p.get(..6).unwrap_or(&[0; 6]), out),
            },
            op::AUTHENTICATION_REQUESTED => {
                let Some(at) = self.classic_by_handle(handle_of(p)) else {
                    status(opcode, status::UNKNOWN_CONNECTION, out);
                    return true;
                };
                status(opcode, 0, out);
                if let Some(link) = self.classic[at].link.as_mut() {
                    link.pairing = Pairing::Authenticating;
                }
                let address = self.classic[at].device.address;
                event_to(ev::LINK_KEY_REQUEST, &address, &[], out);
            }
            op::LINK_KEY_REQUEST_REPLY | op::LINK_KEY_REQUEST_NEGATIVE_REPLY => {
                complete(opcode, 0, p.get(..6).unwrap_or(&[0; 6]), out);
                let Some(at) = self.classic_by_address(p) else { return true };
                let k = &mut self.classic[at];
                let (address, audio) = (k.device.address, k.device.audio);
                let Some(link) = k.link.as_mut().filter(|l| l.pairing == Pairing::Authenticating) else { return true };
                let handle = link.handle;
                let [h0, h1] = handle.to_le_bytes();
                if opcode == op::LINK_KEY_REQUEST_NEGATIVE_REPLY {
                    event_to(ev::IO_CAPABILITY_REQUEST, &address, &[], out);
                    return true;
                }
                let given = p.get(6..22);
                match k.bond.filter(|(key, _)| given == Some(&key[..])) {
                    // Back: the keyboard authenticated the link it made,
                    // and encrypts it (no Authentication Complete for the
                    // host, which did not ask).
                    Some((key, authenticated)) if link.incoming => {
                        link.key = Some((key, authenticated));
                        link.authenticated = authenticated;
                        link.pairing = Pairing::None;
                        link.encrypted = true;
                        // A keyboard opens its own channels; a headset
                        // waits for the host's source.
                        link.own_at = (!audio).then_some(now + CLASSIC_OWN_CHANNELS_MS);
                        event(ev::ENCRYPTION_CHANGE, &[0, h0, h1, 2], out);
                        out(Out::Note(Note::ClassicBack { device: at, handle }));
                    }
                    Some((key, authenticated)) => {
                        link.key = Some((key, authenticated));
                        link.authenticated = authenticated;
                        link.pairing = Pairing::None;
                        event(ev::AUTHENTICATION_COMPLETE, &[0, h0, h1], out);
                    }
                    // Back, and the key is not its: it asks to pair.
                    None if link.incoming => {
                        link.pairing = Pairing::Authenticating;
                        out(Out::Note(Note::ClassicWrongKey { device: at }));
                        event_to(ev::IO_CAPABILITY_REQUEST, &address, &[], out);
                    }
                    None => {
                        link.pairing = Pairing::None;
                        out(Out::Note(Note::ClassicWrongKey { device: at }));
                        event(ev::AUTHENTICATION_COMPLETE, &[status::KEY_MISSING, h0, h1], out);
                    }
                }
            }
            op::IO_CAPABILITY_REQUEST_REPLY => {
                complete(opcode, 0, p.get(..6).unwrap_or(&[0; 6]), out);
                let Some(at) = self.classic_by_address(p) else { return true };
                let k = &mut self.classic[at];
                let (address, io) = (k.device.address, k.device.io);
                let Some(link) = k.link.as_mut() else { return true };
                link.host_io = p.get(6).copied().unwrap_or(classic_io::NO_INPUT_NO_OUTPUT);
                // Its capability, no OOB data, MITM (a keyboard) or not,
                // dedicated bonding.
                let mitm = if io == classic_io::KEYBOARD_ONLY { 0x03 } else { 0x02 };
                event_to(ev::IO_CAPABILITY_RESPONSE, &address, &[io, 0, mitm], out);
                let mut value = [0u8; 4];
                random(&mut value);
                link.passkey = u32::from_le_bytes(value) % 1_000_000;
                random(&mut link.pending_key);
                let passkey = link.passkey.to_le_bytes();
                // Core, vol 3, part C, 5.2.2.6: a keyboard and a host with
                // a display: Passkey Entry, shown there; one without either:
                // Just Works, confirmed by the host.
                match (io, link.host_io) {
                    (classic_io::KEYBOARD_ONLY, classic_io::DISPLAY_ONLY | classic_io::DISPLAY_YES_NO) => {
                        link.pairing = Pairing::Typing;
                        link.passkey_at = Some(now + PASSKEY_TYPING_MS);
                        event_to(ev::USER_PASSKEY_NOTIFICATION, &address, &passkey, out);
                        out(Out::Note(Note::ClassicPasskey { device: at, value: link.passkey }));
                    }
                    (classic_io::NO_INPUT_NO_OUTPUT, _) | (_, classic_io::NO_INPUT_NO_OUTPUT) => {
                        link.pairing = Pairing::Confirming;
                        event_to(ev::USER_CONFIRMATION_REQUEST, &address, &passkey, out);
                    }
                    _ => self.classic_pairing_failed(at, AUTHENTICATION_FAILURE, out),
                }
            }
            op::IO_CAPABILITY_REQUEST_NEGATIVE_REPLY => {
                complete(opcode, 0, p.get(..6).unwrap_or(&[0; 6]), out);
                if let Some(at) = self.classic_by_address(p) {
                    self.classic_pairing_failed(at, PAIRING_NOT_ALLOWED, out);
                }
            }
            op::USER_CONFIRMATION_REQUEST_REPLY | op::USER_CONFIRMATION_REQUEST_NEGATIVE_REPLY => {
                complete(opcode, 0, p.get(..6).unwrap_or(&[0; 6]), out);
                let Some(at) = self.classic_by_address(p) else { return true };
                if !self.classic[at].link.as_ref().is_some_and(|l| l.pairing == Pairing::Confirming) {
                    return true;
                }
                if opcode == op::USER_CONFIRMATION_REQUEST_REPLY {
                    self.classic_paired(at, out);
                } else {
                    self.classic_pairing_failed(at, AUTHENTICATION_FAILURE, out);
                }
            }
            op::SET_CONNECTION_ENCRYPTION => {
                let Some(at) = self.classic_by_handle(handle_of(p)) else {
                    status(opcode, status::UNKNOWN_CONNECTION, out);
                    return true;
                };
                status(opcode, 0, out);
                let pushy = self.classic[at].device.pushy;
                let Some(link) = self.classic[at].link.as_mut() else { return true };
                let [h0, h1] = link.handle.to_le_bytes();
                if link.key.is_none() || p.get(2) != Some(&1) {
                    event(ev::ENCRYPTION_CHANGE, &[status::KEY_MISSING, h0, h1, 0], out);
                    return true;
                }
                link.encrypted = true;
                // AES-CCM: what Secure Connections gives.
                event(ev::ENCRYPTION_CHANGE, &[0, h0, h1, 2], out);
                out(Out::Note(Note::ClassicEncrypted { device: at }));
                if pushy && link.typing_at.is_none() && !link.typed {
                    link.typing_at = Some(now);
                }
            }
            op::READ_ENCRYPTION_KEY_SIZE => {
                let handle = handle_of(p);
                let [h0, h1] = handle.to_le_bytes();
                match self.classic_by_handle(handle) {
                    Some(_) => complete(opcode, 0, &[h0, h1, 16], out),
                    None => complete(opcode, status::UNKNOWN_CONNECTION, &[h0, h1, 0], out),
                }
            }
            op::INQUIRY => self.inquiry(out),
            op::ACCEPT_CONNECTION_REQUEST | op::REJECT_CONNECTION_REQUEST => self.answered_page(opcode, p, now, out),
            _ => return false,
        }
        true
    }

    /// Create Connection: to a classic keyboard's address, a link; else
    /// paging until cancelled.
    fn page(&mut self, p: &[u8], out: &mut dyn FnMut(Out)) {
        if p.len() != 13 || self.paging.is_some() {
            return status(op::CREATE_CONNECTION, status::DISALLOWED, out);
        }
        status(op::CREATE_CONNECTION, 0, out);
        let peer = crate::Address(p[..6].try_into().unwrap_or([0; 6]));
        let Some(at) = self.classic.iter().position(|k| k.device.address == peer && k.link.is_none()) else {
            self.paging = Some(peer);
            out(Out::Note(Note::NobodyThere { address: smp::Address { bytes: peer.0, random: false } }));
            return;
        };
        self.classic_link_up(at, false, out);
    }

    /// A link to classic keyboard `at` up: Connection Complete.
    fn classic_link_up(&mut self, at: usize, incoming: bool, out: &mut dyn FnMut(Out)) -> u16 {
        let handle = self.next_handle;
        self.next_handle = if self.next_handle >= 0x0EFF { FIRST_HANDLE } else { self.next_handle + 1 };
        self.classic[at].link = Some(ClassicLink::new(handle, incoming));
        // Status, handle, address, ACL, not encrypted.
        let mut c = [0u8; 11];
        c[1..3].copy_from_slice(&handle.to_le_bytes());
        c[3..9].copy_from_slice(&self.classic[at].device.address.0);
        c[9] = 1;
        event(ev::CONNECTION_COMPLETE, &c, out);
        out(Out::Note(Note::ClassicConnected { device: at, handle }));
        handle
    }

    /// The host's answer to a keyboard's page: taken, the link up and
    /// authenticated by the keyboard (the host is asked for the key);
    /// rejected, Connection Complete with the reason, and paged again
    /// later.
    fn answered_page(&mut self, opcode: u16, p: &[u8], now: u64, out: &mut dyn FnMut(Out)) {
        let Some(at) = self.classic.iter().position(|k| k.paging_host && p.get(..6) == Some(&k.device.address.0[..])) else {
            return status(opcode, status::UNKNOWN_CONNECTION, out);
        };
        status(opcode, 0, out);
        self.classic[at].paging_host = false;
        let address = self.classic[at].device.address;
        if opcode == op::REJECT_CONNECTION_REQUEST {
            let reason = p.get(6).copied().unwrap_or(0);
            let mut c = [0u8; 11];
            c[0] = reason;
            c[3..9].copy_from_slice(&address.0);
            c[9] = 1;
            event(ev::CONNECTION_COMPLETE, &c, out);
            out(Out::Note(Note::ClassicRejected { device: at, reason }));
            self.classic[at].page_at = Some(now + CLASSIC_PAGE_MS);
            return;
        }
        self.classic_link_up(at, true, out);
        self.classic[at].back = true;
        if let Some(link) = self.classic[at].link.as_mut() {
            link.pairing = Pairing::Authenticating;
        }
        event_to(ev::LINK_KEY_REQUEST, &address, &[], out);
    }

    /// Coming back: away after typing, then paging the host.
    fn classic_come_back(&mut self, at: usize, now: u64, out: &mut dyn FnMut(Out)) {
        let k = &mut self.classic[at];
        // A keyboard that comes back, or a bonded headset (it pages the
        // host after a reset: `reset`).
        if (k.device.again.is_none() && !k.device.audio) || k.bond.is_none() {
            return;
        }
        if !k.back && k.away_at.is_none() && k.link.as_ref().is_some_and(|l| l.typed) {
            k.away_at = Some(now + CLASSIC_AWAY_MS);
        }
        if k.away_at.is_some_and(|t| now >= t) {
            k.away_at = None;
            if let Some(link) = k.link.take() {
                let [h0, h1] = link.handle.to_le_bytes();
                // "Remote user terminated the connection".
                event(ev::DISCONNECTION_COMPLETE, &[0, h0, h1, 0x13], out);
                out(Out::Note(Note::ClassicGoesAway { device: at, handle: link.handle }));
                k.page_at = Some(now + CLASSIC_PAGE_MS);
            }
        }
        if k.link.is_some() || k.paging_host || !k.page_at.is_some_and(|t| now >= t) {
            return;
        }
        k.page_at = None;
        if k.pages >= CLASSIC_PAGES_MAX {
            return;
        }
        k.pages += 1;
        out(Out::Note(Note::ClassicPages { device: at, scanning: self.page_scan }));
        if !self.page_scan {
            k.page_at = Some(now + CLASSIC_PAGE_MS);
            return;
        }
        k.paging_host = true;
        // Address, class of device, link type (ACL).
        let c = k.device.class().to_le_bytes();
        let address = k.device.address;
        event_to(ev::CONNECTION_REQUEST, &address, &[c[0], c[1], c[2], 1], out);
    }

    /// Back: its own channels asked for, control first, then interrupt
    /// once control is open.
    fn classic_own_channels(&mut self, at: usize, now: u64, out: &mut dyn FnMut(Out)) {
        let Some(link) = self.classic[at].link.as_mut().filter(|l| l.own_at.is_some_and(|t| now >= t)) else { return };
        let control = link.channels.iter().flatten().find(|c| c.psm == PSM_HID_CONTROL).copied();
        let psm = match control {
            None => PSM_HID_CONTROL,
            Some(c) if c.open() => {
                link.own_at = None;
                if link.channels.iter().flatten().any(|c| c.psm == PSM_HID_INTERRUPT) {
                    return;
                }
                PSM_HID_INTERRUPT
            }
            Some(_) => return,
        };
        Self::ask_host(at, link, psm, out);
    }

    /// The keyboard asks the host for a channel to `psm`.
    fn ask_host(at: usize, link: &mut ClassicLink, psm: u16, out: &mut dyn FnMut(Out)) {
        let Some(place) = link.channels.iter().position(Option::is_none) else { return };
        let local = l2cap::CID_DYNAMIC + place as u16;
        link.channels[place] = Some(Channel { local, remote: 0, psm, ours_done: false, theirs_done: false });
        let identifier = link.next_identifier;
        link.next_identifier = link.next_identifier.wrapping_add(1).max(1);
        let mut data = [0u8; 16];
        let n = le16(&[psm, local], &mut data);
        signal(link.handle, code::CONNECTION_REQUEST, identifier, &data[..n], out);
        out(Out::Note(Note::ClassicAsks { device: at, psm }));
    }

    /// The pairing's end, a success: Simple Pairing Complete, the key
    /// (type 8 with a passkey, 7 with Just Works), Authentication Complete.
    fn classic_paired(&mut self, at: usize, out: &mut dyn FnMut(Out)) {
        let k = &mut self.classic[at];
        let address = k.device.address;
        let Some(link) = k.link.as_mut() else { return };
        let authenticated = link.pairing == Pairing::Typing;
        let key = link.pending_key;
        link.key = Some((key, authenticated));
        link.authenticated = authenticated;
        link.pairing = Pairing::None;
        link.passkey_at = None;
        k.bond = Some((key, authenticated));
        let [h0, h1] = link.handle.to_le_bytes();
        let mut spc = [0u8; 7];
        spc[1..].copy_from_slice(&address.0);
        event(ev::SIMPLE_PAIRING_COMPLETE, &spc, out);
        let mut notification = [0u8; 16 + 1];
        notification[..16].copy_from_slice(&key);
        notification[16] = if authenticated { classic::KEY_AUTHENTICATED_P256 } else { classic::KEY_UNAUTHENTICATED_P256 };
        event_to(ev::LINK_KEY_NOTIFICATION, &address, &notification, out);
        event(ev::AUTHENTICATION_COMPLETE, &[0, h0, h1], out);
        out(Out::Note(Note::ClassicPaired { device: at, authenticated }));
    }

    fn classic_pairing_failed(&mut self, at: usize, reason: u8, out: &mut dyn FnMut(Out)) {
        let k = &mut self.classic[at];
        let address = k.device.address;
        let Some(link) = k.link.as_mut() else { return };
        link.pairing = Pairing::None;
        link.passkey_at = None;
        let [h0, h1] = link.handle.to_le_bytes();
        let mut spc = [0u8; 7];
        spc[0] = reason;
        spc[1..].copy_from_slice(&address.0);
        event(ev::SIMPLE_PAIRING_COMPLETE, &spc, out);
        event(ev::AUTHENTICATION_COMPLETE, &[reason, h0, h1], out);
        out(Out::Note(Note::ClassicPairingFailed { device: at, reason }));
    }

    /// The host closed a classic link: true if it was one.
    pub(super) fn classic_disconnect(&mut self, handle: u16, reason: u8, now: u64, out: &mut dyn FnMut(Out)) -> bool {
        let Some(at) = self.classic_by_handle(handle) else { return false };
        status(op::DISCONNECT, 0, out);
        let [h0, h1] = handle.to_le_bytes();
        event(ev::DISCONNECTION_COMPLETE, &[0, h0, h1, status::TERMINATED_LOCALLY], out);
        self.classic[at].link = None;
        // One that came back, closed by the host: it pages again.
        if self.classic[at].back {
            self.classic[at].page_at = Some(now + CLASSIC_PAGE_MS);
        }
        out(Out::Note(Note::ClassicDisconnected { device: at, reason }));
        true
    }

    /// Time: the passkey typed, the keyboards' typing.
    pub(super) fn classic_tick(&mut self, now: u64, out: &mut dyn FnMut(Out)) {
        for at in 0..CLASSIC_DEVICES {
            if self.classic[at].link.as_ref().is_some_and(|l| l.passkey_at.is_some_and(|t| now >= t)) {
                self.classic_paired(at, out);
            }
            self.classic_push(at, out);
            self.classic_own_channels(at, now, out);
            self.classic_type(at, now, out);
            self.classic_come_back(at, now, out);
        }
    }

    /// The pushy keyboard: its own interrupt channel asked for.
    fn classic_push(&mut self, at: usize, out: &mut dyn FnMut(Out)) {
        let k = &mut self.classic[at];
        let Some(link) = k.link.as_mut().filter(|l| k.device.pushy && l.encrypted && !l.pushed) else { return };
        link.pushed = true;
        Self::ask_host(at, link, PSM_HID_INTERRUPT, out);
    }

    /// The next report, if it is time: on the interrupt channel if it is
    /// open; a pushy keyboard's on `PUSHY_CID` anyway.
    fn classic_type(&mut self, at: usize, now: u64, out: &mut dyn FnMut(Out)) {
        let k = &mut self.classic[at];
        let pushy = k.device.pushy;
        let line = match k.device.again {
            Some(again) if k.back => again,
            _ => k.device.line,
        };
        let Some(link) = k.link.as_mut() else { return };
        let Some(due) = link.typing_at.filter(|&due| now >= due) else { return };
        let interrupt = link.channels.iter().flatten().find(|c| c.psm == PSM_HID_INTERRUPT && c.open()).map(|c| c.remote);
        let Some(cid) = interrupt.or(pushy.then_some(PUSHY_CID)) else { return };
        if link.reports == 0 {
            out(Out::Note(Note::ClassicTyping { device: at }));
        }
        let value = report(line, link.reports);
        let mut frame = [0u8; 2 + 8];
        frame[0] = hidp::DATA_INPUT;
        let n = if link.protocol == hidp::PROTOCOL_BOOT {
            frame[1] = hidp::BOOT_KEYBOARD_ID;
            frame[2..].copy_from_slice(&value);
            10
        } else {
            frame[1..9].copy_from_slice(&value);
            9
        };
        link.reports += 1;
        if link.reports as usize >= 2 * line.len() {
            link.typing_at = None;
            link.typed = true;
        } else {
            link.typing_at = Some(due.max(now) + REPORT_GAP_MS);
        }
        let (handle, typed, reports) = (link.handle, link.typed, link.reports);
        send(handle, cid, &frame[..n], out);
        if typed {
            out(Out::Note(Note::ClassicTyped { device: at, reports }));
        }
    }

    /// One whole frame from the host on a classic keyboard's link.
    pub(super) fn classic_acl(&mut self, at: usize, bytes: &[u8], now: u64, out: &mut dyn FnMut(Out)) {
        let mut frame = [0u8; 4 + l2cap::FRAME_MAX];
        let length = {
            let Some(link) = self.classic[at].link.as_mut() else { return };
            match link.reassembler.push(bytes) {
                Some((_, whole)) => {
                    frame[..whole.len()].copy_from_slice(whole);
                    whole.len()
                }
                None => return,
            }
        };
        let Some((cid, payload)) = l2cap::parse(&frame[..length]) else { return };
        if cid == CID_SIGNALLING {
            let mut commands = [(0u8, 0u8, [0u8; 32], 0usize); 8];
            let mut count = 0;
            l2cap::Signal::each(payload, |s| {
                if count < commands.len() && s.data.len() <= 32 {
                    commands[count].0 = s.code;
                    commands[count].1 = s.identifier;
                    commands[count].2[..s.data.len()].copy_from_slice(s.data);
                    commands[count].3 = s.data.len();
                    count += 1;
                }
            });
            for (code, identifier, data, n) in &commands[..count] {
                self.classic_signal(at, *code, *identifier, &data[..*n], now, out);
            }
            return;
        }
        let Some(channel) = self.classic[at].link.as_ref().and_then(|l| l.channels.iter().flatten().find(|c| c.local == cid && c.open()).copied()) else { return };
        match channel.psm {
            PSM_SDP => self.serve_sdp(at, channel.remote, payload, out),
            PSM_HID_CONTROL => self.hid_control(at, channel.remote, payload, out),
            PSM_AVDTP => self.avdtp(at, channel.local, channel.remote, payload, out),
            PSM_HID_INTERRUPT => {
                // An output report: the LEDs.
                if let ([0xA2, leds], Some(link)) = (payload, self.classic[at].link.as_mut()) {
                    link.leds = *leds;
                }
            }
            _ => {}
        }
    }

    fn classic_signal(&mut self, at: usize, command: u8, identifier: u8, data: &[u8], now: u64, out: &mut dyn FnMut(Out)) {
        let u16_at = |i: usize| data.get(i..i + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
        let sdp_served = self.classic[at].device.sdp;
        let audio = self.classic[at].device.audio;
        let Some(link) = self.classic[at].link.as_mut() else { return };
        let handle = link.handle;
        let mut answer = [0u8; 16];
        match command {
            code::CONNECTION_REQUEST if data.len() == 4 => {
                let (psm, remote) = (u16_at(0), u16_at(2));
                let secure = link.encrypted && link.authenticated;
                let place = link.channels.iter().position(Option::is_none);
                let result = match psm {
                    PSM_SDP if sdp_served => 0,
                    PSM_HID_CONTROL | PSM_HID_INTERRUPT if !secure => SECURITY_BLOCK,
                    PSM_HID_CONTROL | PSM_HID_INTERRUPT if !audio => 0,
                    // A headset's AVDTP: on an encrypted link.
                    PSM_AVDTP if audio && !link.encrypted => SECURITY_BLOCK,
                    PSM_AVDTP if audio => 0,
                    _ => PSM_NOT_SUPPORTED,
                };
                let (result, local) = match place {
                    Some(place) if result == 0 => (0, l2cap::CID_DYNAMIC + place as u16),
                    Some(_) => (result, 0),
                    None => (0x0004, 0),
                };
                let n = le16(&[local, remote, result, 0], &mut answer);
                signal(handle, code::CONNECTION_RESPONSE, identifier, &answer[..n], out);
                out(Out::Note(Note::ClassicChannel { device: at, psm, result }));
                if result != 0 {
                    return;
                }
                if let Some(place) = place {
                    link.channels[place] = Some(Channel { local, remote, psm, ours_done: false, theirs_done: false });
                }
                self.classic_configure(at, local, out);
            }
            code::CONNECTION_RESPONSE if data.len() == 8 => {
                // The host's answer to the pushy keyboard's request.
                let (remote, local, result) = (u16_at(0), u16_at(2), u16_at(4));
                let Some(place) = link.channels.iter().position(|c| c.is_some_and(|c| c.local == local && c.remote == 0)) else { return };
                if result != 0 {
                    let psm = link.channels[place].map_or(0, |c| c.psm);
                    link.channels[place] = None;
                    link.own_at = None;
                    out(Out::Note(Note::ClassicRefused { device: at, psm, result }));
                    return;
                }
                if let Some(c) = link.channels[place].as_mut() {
                    c.remote = remote;
                }
                self.classic_configure(at, local, out);
            }
            code::CONFIGURATION_REQUEST if data.len() >= 4 => {
                let local = u16_at(0);
                let Some(c) = link.channels.iter_mut().flatten().find(|c| c.local == local) else {
                    let n = le16(&[0x0002, local, 0], &mut answer);
                    return signal(handle, code::COMMAND_REJECT, identifier, &answer[..n], out);
                };
                c.theirs_done = true;
                let n = le16(&[c.remote, 0, 0], &mut answer);
                signal(handle, code::CONFIGURATION_RESPONSE, identifier, &answer[..n], out);
                self.classic_maybe_open(at, local, now, out);
            }
            code::CONFIGURATION_RESPONSE if data.len() >= 6 => {
                let (local, result) = (u16_at(0), u16_at(4));
                let Some(c) = link.channels.iter_mut().flatten().find(|c| c.local == local) else { return };
                if result == 0 {
                    c.ours_done = true;
                    self.classic_maybe_open(at, local, now, out);
                }
            }
            code::DISCONNECTION_REQUEST if data.len() == 4 => {
                let (local, remote) = (u16_at(0), u16_at(2));
                let n = le16(&[local, remote], &mut answer);
                signal(handle, code::DISCONNECTION_RESPONSE, identifier, &answer[..n], out);
                if let Some(slot) = link.channels.iter_mut().find(|c| c.is_some_and(|c| c.local == local)) {
                    let psm = slot.map_or(0, |c| c.psm);
                    *slot = None;
                    out(Out::Note(Note::ClassicClosed { device: at, psm }));
                }
                // A headset's AVDTP channel: the stream's gone, or all of it.
                if let Some(sink) = link.sink.as_mut() {
                    if sink.stream == Some(local) {
                        sink.stream = None;
                    }
                    if sink.signalling == Some(local) {
                        *sink = Sink::new();
                    }
                }
            }
            code::ECHO_REQUEST => signal(handle, code::ECHO_RESPONSE, identifier, &[], out),
            code::INFORMATION_REQUEST if data.len() == 2 => {
                let [a, b] = u16_at(0).to_le_bytes();
                signal(handle, code::INFORMATION_RESPONSE, identifier, &[a, b, 1, 0], out);
            }
            code::COMMAND_REJECT | code::DISCONNECTION_RESPONSE | code::ECHO_RESPONSE | code::INFORMATION_RESPONSE => {}
            _ => {
                let n = le16(&[0], &mut answer);
                signal(handle, code::COMMAND_REJECT, identifier, &answer[..n], out);
            }
        }
    }

    /// The keyboard's own configuration request: its MTU.
    fn classic_configure(&mut self, at: usize, local: u16, out: &mut dyn FnMut(Out)) {
        let Some(link) = self.classic[at].link.as_mut() else { return };
        let Some(c) = link.channels.iter().flatten().find(|c| c.local == local).copied() else { return };
        let identifier = link.next_identifier;
        link.next_identifier = link.next_identifier.wrapping_add(1).max(1);
        let [m0, m1] = MTU.to_le_bytes();
        let [r0, r1] = c.remote.to_le_bytes();
        signal(link.handle, code::CONFIGURATION_REQUEST, identifier, &[r0, r1, 0, 0, 1, 2, m0, m1], out);
    }

    /// Open both ways: the interrupt channel's opening starts the typing.
    fn classic_maybe_open(&mut self, at: usize, local: u16, now: u64, out: &mut dyn FnMut(Out)) {
        let Some(link) = self.classic[at].link.as_mut() else { return };
        let Some(c) = link.channels.iter().flatten().find(|c| c.local == local).copied() else { return };
        if !c.open() {
            return;
        }
        out(Out::Note(Note::ClassicOpen { device: at, psm: c.psm }));
        if c.psm == PSM_AVDTP {
            // The first is the signalling; the one opened once the stream
            // is open (OPEN accepted), the stream's.
            let sink = link.sink.get_or_insert_with(Sink::new);
            if sink.signalling.is_none() {
                sink.signalling = Some(local);
            } else if sink.stream.is_none() && sink.acceptor.state == avdtp::StreamState::Open {
                sink.stream = Some(local);
            }
        }
        if c.psm == PSM_HID_INTERRUPT && link.authenticated && link.typing_at.is_none() && !link.typed {
            link.typing_at = Some(now + TYPING_DELAY_MS);
        }
    }

    /// An SDP request: the HID record's next piece.
    fn serve_sdp(&mut self, at: usize, remote: u16, pdu: &[u8], out: &mut dyn FnMut(Out)) {
        let device = self.classic[at].device;
        let Some(link) = self.classic[at].link.as_ref() else { return };
        let handle = link.handle;
        let (Some(&id), Some(t)) = (pdu.first(), pdu.get(1..3)) else { return };
        let transaction = [t[0], t[1]];
        let mut answer = [0u8; 5 + 2 + SDP_PIECE + 2];
        answer[1..3].copy_from_slice(&transaction);
        // A Service Search Attribute request as this host sends it: the
        // pattern (HID), the attribute range, the continuation state.
        let wanted = pdu.get(8..10) == Some(&sdp::uuid::HUMAN_INTERFACE_DEVICE.to_be_bytes()[..]);
        let state = pdu.get(19).copied().map(usize::from);
        let offset = match (id, state, pdu.len()) {
            (sdp::pdu::SERVICE_SEARCH_ATTRIBUTE_REQUEST, Some(0), 20) => Some(0),
            (sdp::pdu::SERVICE_SEARCH_ATTRIBUTE_REQUEST, Some(1), 21) => Some(usize::from(pdu[20]) * SDP_PIECE),
            _ => None,
        };
        let Some(offset) = offset else {
            // "Invalid request syntax".
            answer[0] = sdp::pdu::ERROR_RESPONSE;
            answer[3..7].copy_from_slice(&[0, 2, 0, 3]);
            return send(handle, remote, &answer[..7], out);
        };
        let mut record = [0u8; 256];
        let length = if wanted { hid_record(&device, &mut record) } else { 0 };
        let start = offset.min(length);
        let end = (start + SDP_PIECE).min(length);
        let piece = &record[start..end];
        answer[0] = sdp::pdu::SERVICE_SEARCH_ATTRIBUTE_RESPONSE;
        answer[5..7].copy_from_slice(&(piece.len() as u16).to_be_bytes());
        answer[7..7 + piece.len()].copy_from_slice(piece);
        let mut n = 7 + piece.len();
        if end < length {
            answer[n..n + 2].copy_from_slice(&[1, (end / SDP_PIECE) as u8]);
            n += 2;
        } else {
            answer[n] = 0;
            n += 1;
        }
        answer[3..5].copy_from_slice(&((n - 5) as u16).to_be_bytes());
        out(Out::Note(Note::ClassicSdp { device: at, offset: start }));
        send(handle, remote, &answer[..n], out);
    }

    /// A headset's AVDTP channel: the signalling answered by its
    /// acceptor; the stream's packets decoded and counted.
    fn avdtp(&mut self, at: usize, local: u16, remote: u16, payload: &[u8], out: &mut dyn FnMut(Out)) {
        let Some(link) = self.classic[at].link.as_mut() else { return };
        let handle = link.handle;
        let Some(sink) = link.sink.as_mut() else { return };
        if sink.signalling == Some(local) {
            let mut answers = [[0u8; avdtp::MESSAGE_MAX]; 2];
            let mut lengths = [0usize; 2];
            let mut count = 0;
            let event = sink.acceptor.message(payload, &mut |a| {
                if count < 2 {
                    answers[count][..a.len()].copy_from_slice(a);
                    lengths[count] = a.len();
                    count += 1;
                }
            });
            for n in 0..count {
                send(handle, remote, &answers[n][..lengths[n]], out);
            }
            if let Some(event) = event {
                out(Out::Note(Note::Audio { device: at, event }));
            }
            return;
        }
        if sink.stream != Some(local) || sink.acceptor.state != avdtp::StreamState::Streaming {
            sink.bad += 1;
            return;
        }
        let Some((sequence, _, frames, mut bytes)) = avdtp::media::parse(payload) else {
            sink.bad += 1;
            return;
        };
        if let Some(next) = sink.next_sequence.filter(|n| *n != sequence) {
            sink.lost += u32::from(sequence.wrapping_sub(next));
        }
        sink.next_sequence = Some(sequence.wrapping_add(1));
        for _ in 0..frames {
            let mut pcm = [0i16; 2 * sbc::SAMPLES_MAX];
            let Ok((config, used)) = sink.decoder.decode(bytes, &mut pcm) else {
                sink.bad += 1;
                return;
            };
            bytes = &bytes[used..];
            if Some(config) != sink.acceptor.config {
                sink.bad += 1;
            }
            let channels = config.channels();
            for frame in pcm[..config.samples() * channels].chunks_exact(channels) {
                let s = i64::from(frame[0]);
                sink.squares += (s * s) as u64;
                sink.samples += 1;
            }
            sink.heard += 1;
            if sink.heard == 1 || sink.heard % HEARD_EVERY == 0 {
                let rms = isqrt(sink.squares / sink.samples.max(1));
                out(Out::Note(Note::Heard { device: at, frames: sink.heard, lost: sink.lost, bad: sink.bad, level: rms as u16 }));
                sink.squares = 0;
                sink.samples = 0;
            }
        }
    }

    /// HIDP on the control channel: SET_PROTOCOL taken; other requests
    /// refused as unsupported.
    fn hid_control(&mut self, at: usize, remote: u16, payload: &[u8], out: &mut dyn FnMut(Out)) {
        let Some(link) = self.classic[at].link.as_mut() else { return };
        let Some(&header) = payload.first() else { return };
        let handle = link.handle;
        let answer = match header >> 4 {
            hidp::message::SET_PROTOCOL => {
                link.protocol = header & 1;
                out(Out::Note(Note::ClassicProtocol { device: at, boot: link.protocol == hidp::PROTOCOL_BOOT }));
                hidp::result::SUCCESSFUL
            }
            hidp::message::HID_CONTROL => return,
            _ => hidp::result::ERR_UNSUPPORTED_REQUEST,
        };
        send(handle, remote, &[answer], out);
    }
}

/// The integer square root (the sound's level, without floating point).
fn isqrt(n: u64) -> u64 {
    let mut x = 0u64;
    let mut bit = 1u64 << 62;
    let mut n = n;
    while bit > n {
        bit >>= 2;
    }
    while bit != 0 {
        if n >= x + bit {
            n -= x + bit;
            x = (x >> 1) + bit;
        } else {
            x >>= 1;
        }
        bit >>= 2;
    }
    x
}
