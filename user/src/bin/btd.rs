//! btd - the Bluetooth host (K219, bt-3, bt-4).
//!
//! The host's half of Bluetooth: it speaks HCI to a radio over the link
//! from `usbbt`, the transport (`bluetooth::link`), and is where
//! everything that reads what a remote device says lives - L2CAP
//! (`bluetooth::l2cap::Engine`, bt-4), pairing with Secure Connections
//! only and the bonds sealed in the keyring (bt-5, bt-6), the HID
//! profiles. It holds no hardware: a bug in a parser here costs this
//! program a restart, not a USB device.
//!
//! One radio is driven at a time (the first announced); others are
//! listed as not used until it is gone. Driving it:
//!   - its start, then the defaults before any pairing
//!     (`bluetooth::policy`): not discoverable, not connectable, no link
//!     key kept in it; every pairing, PIN, key or connection asked of it
//!     refused;
//!   - every event read in one loop (none waited for but a command's
//!     answer): links up and down and their encryption given to L2CAP;
//!     its ACL packets to L2CAP, and L2CAP's answers back as ACL packets,
//!     no more in flight than the radio has buffers for (its Number of
//!     Completed Packets gives them back), and no more queued than 16;
//!   - requests on "bluetooth" (idl/bluetooth.idl): the radios, a search
//!     for devices of 1 to 30 s (answered when it ends), what it found;
//!   - requests on "bluetooth.admin" (idl/bluetooth_admin.idl, bt-le-1):
//!     pairing with an LE device (`bluetooth::le::Central`: LE Secure
//!     Connections only), the user shown or asked what the pairing needs
//!     through the Pair request's answers; the bonds, kept across boots
//!     (bt-keyring-1: `taaj::bonds_kept`, sealed by keyring.bluetooth's
//!     `bluetooth.bonds` in /var/bluetooth/bonds; while the ring is locked
//!     btd works unbonded and reads them once it is unlocked; a bad file
//!     is set aside as bonds.bad). The passkey is never written to the log:
//!     only to the one who asked to pair;
//!   - an LE device paired or secured with its bond: HID over GATT read
//!     on it (`bluetooth::hogp`, bt-hogp-1). A keyboard's reports become
//!     keys as a USB keyboard's do in usbhid (`hid::report::keyboard`,
//!     `input::usb::BootKeyboard`, the PS/2 decoder), to the keys'
//!     channel and the display. Only a link paired with a passkey (or a
//!     comparison) types: one paired with Just Works is closed. A device
//!     without a HID keyboard is closed too (nothing else is driven yet);
//!   - a classic device paired or secured with its bond
//!     (`bluetooth::classic`, bt-classic-1): the HID profile run on it
//!     (`bluetooth::hidp`, bt-classic-hid-1) - its SDP record read, its
//!     control and interrupt channels opened (only on an authenticated
//!     link), its reports typed as an LE keyboard's. A Just Works one is
//!     closed and its bond forgotten, as on LE;
//!   - a classic device whose class of device is audio (a headset,
//!     headphones, a speaker: `a2dp::is_audio_class`) paired or secured -
//!     the class a search found, the one its own page carried, or the one
//!     kept with its bond (k219-reconnect-1: so a bonded headset back
//!     after btd starts again, or after a reboot, needs no search):
//!     A2DP's source run on it instead (`bluetooth::a2dp`, k219-a2dp-1),
//!     Just Works enough (AVDTP needs encryption, not a passkey), and the
//!     headset ready is the sound card served on "bluetooth.audio"
//!     (`speakers`, common/btd_audio.rs).
//!
//!   - before a radio is started, its maker's firmware or patch loaded
//!     if it needs one and the file is on the disk
//!     (`bluetooth::firmware`, k219-firmware-1: Intel, Realtek, Broadcom,
//!     from /system/firmware/bluetooth/); a radio whose file is not
//!     there runs on its ROM firmware, said once.
//!
//! Started again, it says `Hello` and `usbbt` announces each radio again;
//! when `usbbt` starts again, its `Hello` makes this forget every radio.
//!
//! Startup handles, from init:
//!   0  the link to usbbt (send and receive)
//!   1  pings from init (abi::PING)
//!   2  requests on "bluetooth"
//!   3  requests on "bluetooth.admin"
//!   4  the keys' channel: Bluetooth keyboards' bytes (send only)
//!   5  the display's channel: their key codes (send only)
//!   6  its names (the bonds' files and keyring.bluetooth)
//!   7  requests on "bluetooth.audio" (abi::audio: a headset as a sound
//!      card, k219-a2dp-1)

#![no_std]
#![no_main]

extern crate alloc;

use alloc::boxed::Box;
use alloc::string::String;
use bluetooth::l2cap::{self, Engine, Out, Policy, Security};
use bluetooth::link::{self, Channel, Host, ACL_KEPT_MAX};
use bluetooth::policy::{self, Act};
use bluetooth::{ev, found_in, merge, op, Controller, Event, Found, Info, Printable, EVENT_MAX};
use core::fmt::Write;
use bluetooth::le::{self, Central, Do, Stored, Why};
use bluetooth::classic::{self, Pairer};
use bluetooth::firmware::{self, Outcome};
use bluetooth::keep::Read;
use taaj::files::{FileError, Files, Status};
use bluetooth::hidp;
use bluetooth::hogp;
use bluetooth::keep;
use bluetooth::smp;
use hid::report::{self as hid_report, Descriptor};
use input::usb::{BootKeyboard, Repeat};
use input::{evdev, terminal_bytes, Decoder};
use protocols::bluetooth as proto;
use protocols::bluetooth_admin as admin;
use taaj::bonds_kept::Keeping;
use taaj::{keys, println, Error, Handle};
use usb::class::Place;

taaj::program!(main);

// Headsets: A2DP, and the sound card they are (k219-a2dp-1).
#[path = "common/btd_audio.rs"]
mod speakers;
use speakers::Speakers;

/// Statuses (idl/bluetooth.idl).
const OK: u8 = 0;
const NO_RADIO: u8 = 1;
const BUSY: u8 = 2;
const FAILED: u8 = 3;
const REFUSED: u8 = 4;
/// And idl/bluetooth_admin.idl's, past those.
const SHOW: u8 = 5;
const ASK: u8 = 6;
const COMPARE: u8 = 7;
const BAD: u8 = 8;

/// Time as `le` and `smp` take it: ms (a tick is 10 ms).
fn ms(ticks: u64) -> u64 {
    ticks * 10
}

/// Random bytes for pairing, from the kernel. Without them no key can be
/// made that an onlooker could not guess: btd stops (init starts it
/// again) rather than pair with anything less.
fn random(out: &mut [u8]) {
    if taaj::random(out).is_err() {
        panic!("btd: no random bytes from the kernel: no pairing without them");
    }
}

/// The link, as the host's `Channel`: init's pings answered while it
/// waits, as a radio's start takes a while.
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
        let mut message = [0u8; link::MESSAGE_MAX];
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
                // Longer than any of the link's: dropped, the next read.
                Err(_) => {}
            }
        }
    }

    fn pause(&mut self) {
        self.answer_pings();
        let waiting = self.pings.map_or([self.channel, self.channel], |p| [self.channel, p]);
        let _ = taaj::object_wait_until(&waiting, taaj::ticks() + 1);
    }

    fn ticks(&mut self) -> u64 {
        taaj::ticks()
    }
}

impl Link {
    fn answer_pings(&mut self) {
        if let Some(channel) = self.pings {
            if !taaj::answer_pings(channel) {
                self.pings = None;
            }
        }
    }

    /// What to wait on: the link, pings, requests (both kinds); and where
    /// pings are.
    fn waiting(&self, requests: Requests) -> ([Handle; 4], usize, Option<usize>) {
        let mut waiting = [self.channel; 4];
        let mut length = 1;
        let mut pings_at = None;
        if let Some(pings) = self.pings {
            pings_at = Some(length);
            waiting[length] = pings;
            length += 1;
        }
        for requests in [requests.plain, requests.admin].into_iter().flatten() {
            waiting[length] = requests;
            length += 1;
        }
        (waiting, length, pings_at)
    }
}

/// The file service, as `firmware` reads from it: looked up through
/// btd's names (handle 6) only when a radio wants a file.
struct FirmwareDisk {
    names: Option<Handle>,
    files: Option<Files>,
}

impl firmware::Disk for FirmwareDisk {
    fn read(&mut self, path: &str, into: &mut [u8]) -> Read {
        if self.files.is_none() {
            let services = self.names.map(taaj::services::Services::new);
            self.files = services.and_then(|s| s.lookup("files").ok()).map(Files::new);
        }
        let Some(files) = self.files.as_ref() else { return Read::Failed };
        let mut length = 0usize;
        let mut long = false;
        let read = files.read(path, |piece| {
            match into.get_mut(length..length + piece.len()) {
                Some(place) if !long => place.copy_from_slice(piece),
                _ => long = true,
            }
            length += piece.len();
        });
        match read {
            Ok(_) if long => Read::TooLong,
            Ok(_) => Read::Bytes(length),
            Err(FileError::Refused(Status::NotFound)) => Read::Missing,
            Err(_) => Read::Failed,
        }
    }
}

impl Drop for FirmwareDisk {
    fn drop(&mut self) {
        // The file service's channel looked up for this radio's start.
        if let Some(files) = self.files.take() {
            let _ = taaj::close(files.channel());
        }
    }
}

/// The files' space, made only when a file is wanted.
struct FirmwareSpace(Option<alloc::vec::Vec<u8>>);

impl firmware::Space for FirmwareSpace {
    fn space(&mut self) -> &mut [u8] {
        self.0.get_or_insert_with(|| alloc::vec![0u8; firmware::FILE_MAX])
    }
}

/// The radio's firmware, before it is started (k219-firmware-1). A radio
/// that needs none is not said; one whose firmware failed is still
/// started (its ROM may do).
fn load_firmware(host: &mut Host<Link>, radio: &Radio, names: Option<Handle>) {
    let mut disk = FirmwareDisk { names, files: None };
    let mut space = FirmwareSpace(None);
    match firmware::load(host, radio.vendor, radio.product, &mut disk, &mut space) {
        Ok(Outcome::NotKnown { .. }) => {}
        Ok(outcome) => println!("[btd] radio {}: firmware: {outcome}", radio.radio),
        Err(why) => println!("[btd] radio {}: its firmware was not loaded: {why}", radio.radio),
    }
}

/// What became of a radio.
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    /// Announced, not driven: another one is.
    Waiting,
    Driven,
    /// It would not start, or failed: not tried again until it is
    /// plugged in again.
    Failed,
}

#[derive(Clone, Copy)]
struct Radio {
    radio: u8,
    vendor: u16,
    product: u16,
    place: Place,
    state: State,
    info: Option<Info>,
}

/// The radios usbbt announced, at most.
const RADIOS: usize = 4;

struct Radios([Option<Radio>; RADIOS]);

impl Radios {
    fn add(&mut self, radio: u8, vendor: u16, product: u16, place: Place) {
        // The radio being driven, announced again - its transport answers
        // this btd's Hello after its own announcement had come
        // (bt-sim-1): still the same radio, still driven. Taken for a new
        // one, it was listed as "not used" while it was in use.
        if self.get(radio).is_some_and(|r| r.state == State::Driven && (r.vendor, r.product, r.place.0, r.place.1) == (vendor, product, place.0, place.1)) {
            return;
        }
        self.remove(radio);
        let Some(slot) = self.0.iter().position(Option::is_none) else {
            println!("[btd] radio {radio}: more radios than {RADIOS}: not used");
            return;
        };
        if self.0.iter().flatten().any(|r| r.state == State::Driven) {
            println!("[btd] radio {radio} (port {place}, {vendor:04x}:{product:04x}): not used - one radio at a time");
        }
        self.0[slot] = Some(Radio { radio, vendor, product, place, state: State::Waiting, info: None });
    }

    fn remove(&mut self, radio: u8) {
        for slot in self.0.iter_mut() {
            if slot.is_some_and(|r| r.radio == radio) {
                *slot = None;
            }
        }
    }

    fn get(&mut self, radio: u8) -> Option<&mut Radio> {
        self.0.iter_mut().flatten().find(|r| r.radio == radio)
    }

    fn next_waiting(&self) -> Option<Radio> {
        self.0.iter().flatten().find(|r| r.state == State::Waiting).copied()
    }

    /// What usbbt said, past what drive() read.
    fn note(&mut self, message: link::Message) {
        match message {
            link::Message::Radio { radio, vendor, product, port, route } => self.add(radio, vendor, product, Place(port, route)),
            link::Message::Gone { radio } => {
                println!("[btd] radio {radio}: gone");
                self.remove(radio);
            }
            link::Message::Hello { .. } => {
                println!("[btd] usbbt started again");
                self.0 = [None; RADIOS];
            }
            _ => {} // other radios' packets: not driven
        }
    }

    /// A line each, for Radios.
    fn text(&self) -> String {
        let mut text = String::new();
        for r in self.0.iter().flatten() {
            let _ = write!(text, "radio {}: port {}, {:04x}:{:04x}, ", r.radio, r.place, r.vendor, r.product);
            match (r.state, r.info) {
                (State::Driven, Some(info)) => {
                    let _ = write!(
                        text,
                        "{}, HCI version {}, maker {:#06x}{}",
                        info.address,
                        info.hci_version,
                        info.manufacturer,
                        if info.le { ", LE" } else { "" }
                    );
                }
                (State::Driven, None) => text.push_str("starting"),
                (State::Waiting, _) => text.push_str("not used (one radio at a time)"),
                (State::Failed, _) => text.push_str("failed (plug it in again)"),
            }
            text.push('\n');
        }
        text
    }
}

/// Devices kept from the last search: the library's bound (a flood of
/// made-up addresses gives way to stronger signals, bt-adv-1).
const FOUND: usize = bluetooth::FOUND_MAX;

fn devices_text(found: &[Option<Found>]) -> String {
    let mut text = String::new();
    for device in found.iter().flatten() {
        let _ = write!(text, "{} {}", device.address, match (device.le, device.random) {
            (false, _) => "classic",
            (true, false) => "LE",
            (true, true) => "LE random",
        });
        if let Some(rssi) = device.rssi {
            let _ = write!(text, " {rssi} dBm");
        }
        if !device.name().is_empty() {
            // A name is the device's to say: shown without control
            // characters, reordering marks or bad bytes, 32 at most
            // (bluetooth::Printable).
            let _ = write!(text, " \"{}\"", Printable(device.name()));
        }
        if let Some(kind) = device.kind() {
            let _ = write!(text, " ({kind})");
        }
        text.push('\n');
    }
    if text.is_empty() {
        text.push_str("no devices found\n");
    }
    text
}

/// Answers a request on its `answer` channel, and closes it.
fn reply(answer: Option<Handle>, status: u8, text: &str) {
    let Some(answer) = answer else { return };
    // Cut at a line, to fit one message.
    let mut text = text;
    let room = abi::MESSAGE_MAX as usize - 8;
    if text.len() > room {
        let end = text[..room].rfind('\n').map_or(0, |n| n + 1);
        text = &text[..end];
    }
    let mut out = alloc::vec![0u8; text.len() + 8];
    if let Some(n) = (proto::Answer { status, text }).encode(&mut out) {
        let _ = taaj::send(answer, &out[..n], &[]);
    }
    let _ = taaj::close(answer);
}

/// A request read from "bluetooth", with its answer channel; None when
/// none is waiting.
fn next_request(requests: Option<Handle>) -> Option<(Option<proto::Request>, Option<Handle>)> {
    let requests = requests?;
    if !matches!(taaj::poll(&[requests]), Ok(Some(_))) {
        return None;
    }
    let mut message = [0u8; 16];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    match taaj::receive(requests, &mut message, &mut handles) {
        Ok((n, given)) => {
            for &extra in handles.iter().take(given).skip(1) {
                let _ = taaj::close(extra);
            }
            Some((proto::Request::decode(&message[..n]), (given >= 1).then_some(handles[0])))
        }
        // Longer than any request: dropped.
        Err(_) => Some((None, None)),
    }
}

/// The two request channels: "bluetooth" and "bluetooth.admin". Either
/// is None once closed (or never given).
#[derive(Clone, Copy)]
struct Requests {
    plain: Option<Handle>,
    admin: Option<Handle>,
}

/// An answer on `answer` that is not the last: the channel stays open for
/// the next (Pair's SHOW, ASK, COMPARE).
fn say(answer: Option<Handle>, status: u8, text: &str) {
    let Some(answer) = answer else { return };
    let mut out = [0u8; 64];
    if let Some(n) = (admin::Answer { status, text }).encode(&mut out) {
        let _ = taaj::send(answer, &out[..n], &[]);
    }
}

/// A request read from "bluetooth.admin", with its answer channel; None
/// when none is waiting. Its address is copied out (the message is
/// read into a buffer of this call's).
fn next_admin(requests: Option<Handle>) -> Option<(Option<AdminRequest>, Option<Handle>)> {
    let requests = requests?;
    if !matches!(taaj::poll(&[requests]), Ok(Some(_))) {
        return None;
    }
    let mut message = [0u8; 64];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    match taaj::receive(requests, &mut message, &mut handles) {
        Ok((n, given)) => {
            for &extra in handles.iter().take(given).skip(1) {
                let _ = taaj::close(extra);
            }
            let answer = (given >= 1).then_some(handles[0]);
            // Its type: 0 public, 1 random (LE), 2 classic (bt-classic-1).
            let address = |text: &str, random: u8| {
                let address = bluetooth::Address::parse(text).filter(|_| random <= 2);
                address.map(|a| smp::Address { bytes: a.0, random: random == 1 })
            };
            let request = admin::Request::decode(&message[..n]).map(|request| match request {
                admin::Request::Pair(p) => AdminRequest::Pair(address(p.address, p.random), p.random == 2),
                admin::Request::Passkey(p) => AdminRequest::Passkey(p.value),
                admin::Request::Confirm(c) => AdminRequest::Confirm(c.same == 1),
                admin::Request::Cancel(_) => AdminRequest::Cancel,
                admin::Request::Bonds(_) => AdminRequest::Bonds,
                admin::Request::Forget(f) => AdminRequest::Forget(address(f.address, f.random)),
                admin::Request::Version(_) => AdminRequest::Version,
            });
            Some((request, answer))
        }
        Err(_) => Some((None, None)),
    }
}

/// A "bluetooth.admin" request, read. An address None: not one.
enum AdminRequest {
    /// The device, and whether it was asked for as a classic one.
    Pair(Option<smp::Address>, bool),
    Passkey(u32),
    Confirm(bool),
    Cancel,
    Bonds,
    Forget(Option<smp::Address>),
    Version,
}

fn address_text(address: &smp::Address) -> String {
    let mut text = String::new();
    let _ = write!(text, "{}{}", bluetooth::Address(address.bytes), if address.random { " random" } else { "" });
    text
}

/// The bonds, a line each.
/// The bonds, LE's and classic's, kept across radios' drives.
struct Bonds {
    le: [Option<Stored>; le::BONDS],
    classic: [Option<classic::Bond>; classic::BONDS],
    /// Across boots (bt-keyring-1): sealed by the keyring, in a file.
    kept: Keeping,
}

fn bonds_text(bonds: &Bonds) -> String {
    let mut text = String::new();
    for bond in bonds.classic.iter().flatten() {
        let _ = writeln!(
            text,
            "{} classic, {}{}",
            bond.peer,
            if bond.authenticated { "protected against a man in the middle" } else { "Just Works: not protected against a man in the middle" },
            if bluetooth::a2dp::is_audio_class(bond.class) { ", audio" } else { "" }
        );
    }
    for stored in bonds.le.iter().flatten() {
        let _ = write!(text, "{}", address_text(&stored.peer));
        if let Some(identity) = stored.bond.peer_identity.filter(|id| *id != stored.peer) {
            let _ = write!(text, ", identity {}", address_text(&identity));
        }
        let _ = writeln!(text, ", {}", if stored.bond.authenticated { "protected against a man in the middle" } else { "Just Works: not protected against a man in the middle" });
    }
    if text.is_empty() {
        text.push_str("no bonds\n");
    }
    text
}

fn why_text(why: Why) -> String {
    let mut text = String::new();
    let _ = match why {
        Why::Busy => write!(text, "a connection or pairing is already running"),
        Why::NotConnected(status) => write!(text, "the device could not be connected to (status {status:#04x})"),
        Why::TimedOut => write!(text, "the device was not found in {} s", le::CONNECT_TIMEOUT_MS / 1000),
        Why::Cancelled => write!(text, "cancelled"),
        Why::Pairing { reason, by_peer } => write!(
            text,
            "pairing failed: {} ({reason:#04x}){}",
            match reason {
                smp::reason::PASSKEY_ENTRY_FAILED => "no passkey",
                smp::reason::AUTHENTICATION_REQUIREMENTS => "the device offers only legacy pairing, which this host refuses",
                smp::reason::CONFIRM_VALUE_FAILED => "a wrong passkey, or someone in the middle",
                smp::reason::PAIRING_NOT_SUPPORTED => "the device does not pair",
                smp::reason::ENCRYPTION_KEY_SIZE => "the device's key is shorter than 16 bytes",
                smp::reason::DHKEY_CHECK_FAILED => "the key checks did not agree: someone in the middle?",
                smp::reason::NUMERIC_COMPARISON_FAILED => "the numbers were not the same",
                smp::reason::INVALID_PARAMETERS => "the device sent something not allowed",
                smp::reason::TIMEOUT => "no answer for 30 s",
                _ => "refused",
            },
            if by_peer { ", said by the device" } else { "" }
        ),
        Why::Encryption => write!(text, "the link could not be encrypted with the bond's key: the device may have forgotten it (bt forget, then pair again)"),
        Why::LinkLost => write!(text, "the link was lost"),
    };
    text.push('\n');
    text
}

fn method_text(method: smp::Method) -> &'static str {
    match method {
        smp::Method::JustWorks => "Just Works: not protected against a man in the middle",
        smp::Method::NumericComparison => "numeric comparison: protected against a man in the middle",
        smp::Method::Passkey { .. } => "passkey entry: protected against a man in the middle",
    }
}

/// An admin request with no radio driven.
fn answer_admin_idle(request: Option<AdminRequest>, answer: Option<Handle>, bonds: &mut Bonds) {
    match request {
        Some(AdminRequest::Bonds) => reply(answer, OK, &bonds_text(bonds)),
        Some(AdminRequest::Forget(Some(peer))) => {
            let mut found = false;
            for bond in bonds.le.iter_mut() {
                if bond.as_ref().is_some_and(|b| b.matches(&peer)) {
                    *bond = None;
                    found = true;
                }
            }
            for bond in bonds.classic.iter_mut() {
                if !peer.random && bond.as_ref().is_some_and(|b| b.peer.0 == peer.bytes) {
                    *bond = None;
                    found = true;
                }
            }
            if found {
                reply(answer, OK, "forgotten\n")
            } else {
                reply(answer, FAILED, "no bond with that device")
            }
        }
        Some(AdminRequest::Pair(None, _) | AdminRequest::Forget(None)) => reply(answer, BAD, ""),
        Some(AdminRequest::Version) => {
            if let Some(answer) = answer {
                let mut out = [0u8; 3];
                out[1..].copy_from_slice(&admin::VERSION.to_le_bytes());
                let _ = taaj::send(answer, &out, &[]);
                let _ = taaj::close(answer);
            }
        }
        Some(AdminRequest::Pair(Some(_), _)) => reply(answer, NO_RADIO, ""),
        Some(AdminRequest::Passkey(_) | AdminRequest::Confirm(_) | AdminRequest::Cancel) | None => reply(answer, REFUSED, ""),
    }
}

/// What does not need a radio: answered the same, driven or not.
fn answer_common(request: Option<proto::Request>, answer: Option<Handle>, radios: &Radios, found: &[Option<Found>]) {
    match request {
        Some(proto::Request::Ping(_)) => reply(answer, OK, ""),
        Some(proto::Request::Version(_)) => {
            if let Some(answer) = answer {
                let mut out = [0u8; 3];
                out[1..].copy_from_slice(&proto::VERSION.to_le_bytes());
                let _ = taaj::send(answer, &out, &[]);
                let _ = taaj::close(answer);
            }
        }
        Some(proto::Request::Radios(_)) if radios.0.iter().any(Option::is_some) => reply(answer, OK, &radios.text()),
        Some(proto::Request::Radios(_)) | Some(proto::Request::Scan(_)) => reply(answer, NO_RADIO, ""),
        Some(proto::Request::Devices(_)) => reply(answer, OK, &devices_text(found)),
        None => reply(answer, REFUSED, ""),
    }
}

/// A search running: its answer, and when it ends.
struct Search {
    answer: Option<Handle>,
    end: u64,
}

/// ACL packets waiting for the radio's buffers: L2CAP's answers. Past
/// this many, more are dropped (and counted) - a peer cannot make this
/// host keep an unbounded queue by not taking what it is sent.
const QUEUE: usize = 16;

struct Queue {
    packets: [([u8; ACL_KEPT_MAX], u16); QUEUE],
    first: usize,
    count: usize,
    dropped: u32,
}

impl Queue {
    fn push(&mut self, packet: &[u8]) {
        if self.count == QUEUE || packet.len() > ACL_KEPT_MAX {
            self.dropped += 1;
            return;
        }
        let at = (self.first + self.count) % QUEUE;
        self.packets[at].0[..packet.len()].copy_from_slice(packet);
        self.packets[at].1 = packet.len() as u16;
        self.count += 1;
    }

    fn front(&self) -> Option<&[u8]> {
        (self.count > 0).then(|| {
            let (bytes, n) = &self.packets[self.first];
            &bytes[..usize::from(*n)]
        })
    }

    fn pop(&mut self) {
        self.first = (self.first + 1) % QUEUE;
        self.count -= 1;
    }
}

/// A link's ACL packets in the radio's buffers.
#[derive(Clone, Copy)]
struct Flight {
    handle: u16,
    le: bool,
    in_flight: u16,
}

/// The radio's ACL buffers free: classic's, and LE's if it has its own.
struct Credits {
    classic: u16,
    le: Option<u16>,
    links: [Option<Flight>; l2cap::LINKS],
}

impl Credits {
    fn pool(&mut self, le: bool) -> &mut u16 {
        match (&mut self.le, le) {
            (Some(le), true) => le,
            _ => &mut self.classic,
        }
    }

    fn link(&mut self, handle: u16) -> Option<&mut Flight> {
        self.links.iter_mut().flatten().find(|f| f.handle == handle)
    }

    fn is_le(&self, handle: u16) -> bool {
        self.links.iter().flatten().any(|f| f.handle == handle && f.le)
    }

    /// A link gone: what it had in flight is the radio's again (Core,
    /// volume 4, part E, 4.3).
    fn gone(&mut self, handle: u16) {
        if let Some(slot) = self.links.iter_mut().find(|f| f.is_some_and(|f| f.handle == handle)) {
            let flight = slot.take().unwrap();
            *self.pool(flight.le) += flight.in_flight;
        }
    }

    fn completed(&mut self, handle: u16, count: u16) {
        let Some(flight) = self.link(handle) else { return };
        // Never more than was sent: a radio's miscount is no credit.
        let count = count.min(flight.in_flight);
        flight.in_flight -= count;
        let le = flight.le;
        *self.pool(le) += count;
    }
}

/// Why a radio stopped being driven.
enum Ending {
    /// It would not start, or failed.
    Failed,
    /// Gone, or usbbt started again, or the link closed.
    Gone,
}

/// What L2CAP says, put where it goes: frames cut to the radio's ACL
/// size into the queue; the rest said on the log (no profile uses a
/// channel yet: bt-5).
fn put(out: Out, info: &Info, le: bool, queue: &mut Queue) {
    match out {
        Out::Frame { handle, frame } => {
            let size = if le && info.le_acl_length > 0 { info.le_acl_length } else { info.acl_length };
            l2cap::fragment(handle, frame, usize::from(size.max(1)), |packet| queue.push(packet));
        }
        Out::Opened { handle, cid, psm, mtu } => println!("[btd] link {handle:#x}: channel {cid:#x} open (PSM {psm:#x}, MTU {mtu})"),
        Out::Closed { handle, cid, psm } => println!("[btd] link {handle:#x}: channel {cid:#x} closed (PSM {psm:#x})"),
        Out::Data { .. } => {}
        Out::Refused { handle, psm, result } => println!("[btd] link {handle:#x}: a channel to PSM {psm:#x} refused ({result})"),
        // The host's own fixed-channel PDUs are read where `receive` is
        // called; one past that (none is made) is dropped.
        Out::Fixed { .. } => {}
    }
}

/// What the central asks, done: commands to the radio, PDUs and
/// security to L2CAP, and the user told through the Pair request's
/// answer (`pairing`).
#[allow(clippy::too_many_arguments)]
fn act<T: bluetooth::Transport>(
    d: Do,
    controller: &mut Controller<T>,
    engine: &mut Engine,
    queue: &mut Queue,
    info: &Info,
    now: u64,
    pairing: &mut Option<Handle>,
    keyboards: &mut Keyboards,
) {
    match d {
        Do::Command { opcode, parameters } => {
            if let Err(why) = controller.send(opcode, parameters) {
                println!("[btd] a command to the radio was not sent: {why}");
            }
        }
        Do::Smp { handle, pdu } => {
            engine.send_fixed(handle, l2cap::CID_SMP, pdu, &mut |o| put(o, info, true, queue));
        }
        Do::AllowPairing { handle, on } => {
            engine.allow_pairing(handle, on);
        }
        Do::Security { handle, security } => {
            engine.set_security(handle, security, now, &mut |o| put(o, info, true, queue));
            if security == Security::None {
                // Its encryption lost: the central closes the link; its
                // keyboard, if any, is let go of now.
                keyboards.end(handle, engine);
            } else {
                keyboards.security(handle, security, now, engine, queue, info, &mut |h, r| disconnect(controller, h, r));
            }
        }
        Do::Show(value) => {
            let mut text = String::new();
            let _ = write!(text, "{value:06}");
            say(*pairing, SHOW, &text);
        }
        Do::Ask => say(*pairing, ASK, ""),
        Do::Compare(value) => {
            let mut text = String::new();
            let _ = write!(text, "{value:06}");
            say(*pairing, COMPARE, &text);
        }
        Do::Connected { handle, peer } => println!("[btd] link {handle:#x} to {}: connected, as asked; securing it", address_text(&peer)),
        Do::Paired { handle, peer, bond } => {
            let mut text = String::new();
            let _ = writeln!(text, "paired with {} ({}){}", address_text(&peer), method_text(bond.method), if bond.bonding { "; bonded" } else { "" });
            println!("[btd] link {handle:#x}: {}", text.trim_end());
            reply(pairing.take(), OK, &text);
            let security = if bond.authenticated { Security::Authenticated } else { Security::Encrypted };
            keyboards.start(handle, peer, security, now, engine, queue, info, &mut |h, r| disconnect(controller, h, r));
        }
        Do::Secured { handle, peer, authenticated } => {
            let mut text = String::new();
            let _ = writeln!(
                text,
                "{} connected, encrypted with its bond ({})",
                address_text(&peer),
                if authenticated { "protected against a man in the middle" } else { "Just Works: not protected against a man in the middle" }
            );
            println!("[btd] link {handle:#x}: {}", text.trim_end());
            reply(pairing.take(), OK, &text);
            let security = if authenticated { Security::Authenticated } else { Security::Encrypted };
            keyboards.start(handle, peer, security, now, engine, queue, info, &mut |h, r| disconnect(controller, h, r));
        }
        Do::Failed { peer, why } => {
            let text = why_text(why);
            println!("[btd] {}: {}", address_text(&peer), text.trim_end());
            reply(pairing.take(), FAILED, &text);
        }
    }
}

/// What the classic pairer asks, done (bt-classic-1): as `act` for LE.
#[allow(clippy::too_many_arguments)]
fn act_classic<T: bluetooth::Transport>(
    d: classic::Do,
    controller: &mut Controller<T>,
    engine: &mut Engine,
    queue: &mut Queue,
    info: &Info,
    now: u64,
    pairing: &mut Option<Handle>,
    keyboards: &mut Keyboards,
    speakers: &mut Speakers,
    found: &[Option<Found>],
) {
    // A headset: its class of device audio - the pairer's (a search's
    // given at connect, the device's page's, or the one kept with its
    // bond: k219-reconnect-1), else a search's since (a bond kept before
    // classes were, by bond format 2).
    let audio = |peer: &bluetooth::Address, class: u32| match class {
        0 => found_class(found, peer).is_some_and(bluetooth::a2dp::is_audio_class),
        class => bluetooth::a2dp::is_audio_class(class),
    };
    match d {
        classic::Do::Command { opcode, parameters } => {
            if let Err(why) = controller.send(opcode, parameters) {
                println!("[btd] a command to the radio was not sent: {why}");
            }
        }
        classic::Do::Security { handle, security } => {
            engine.set_security(handle, security, now, &mut |o| put(o, info, false, queue));
            if security == Security::None {
                keyboards.end(handle, engine);
                speakers.end(handle);
            } else if speakers.has(handle) {
                // A headset: L2CAP has its link's security; its source
                // needs no more.
            } else {
                keyboards.security(handle, security, now, engine, queue, info, &mut |h, r| disconnect(controller, h, r));
            }
        }
        classic::Do::Show(value) => {
            let mut text = String::new();
            let _ = write!(text, "{value:06}");
            say(*pairing, SHOW, &text);
        }
        classic::Do::Ask => say(*pairing, ASK, ""),
        classic::Do::Compare(value) => {
            let mut text = String::new();
            let _ = write!(text, "{value:06}");
            say(*pairing, COMPARE, &text);
        }
        classic::Do::Connected { handle, peer } => println!("[btd] link {handle:#x} to {peer} (classic): connected, as asked; securing it"),
        classic::Do::Back { handle, peer } => {
            println!("[btd] link {handle:#x}: {peer} classic is back (it connected to this host): securing it with its bond");
            // A keyboard's own channels are awaited on it
            // (`Keyboards::start_classic`); a headset's source opens its
            // channels itself, and lets `back` go.
            keyboards.back = Some(handle);
        }
        classic::Do::Paired { handle, peer, authenticated, class } => {
            let mut text = String::new();
            let _ = writeln!(
                text,
                "paired with {peer} classic ({}); bonded",
                if authenticated { "Secure Connections, protected against a man in the middle" } else { "Just Works: not protected against a man in the middle" }
            );
            println!("[btd] link {handle:#x}: {}", text.trim_end());
            reply(pairing.take(), OK, &text);
            let security = if authenticated { Security::Authenticated } else { Security::Encrypted };
            if audio(&peer, class) {
                keyboards.back = keyboards.back.filter(|&b| b != handle);
                speakers.start(handle, peer, now, engine, queue, info, &mut |h, r| disconnect(controller, h, r));
            } else {
                keyboards.start_classic(handle, peer, security, now, engine, queue, info, &mut |h, r| disconnect(controller, h, r));
            }
        }
        classic::Do::Secured { handle, peer, authenticated, class } => {
            let mut text = String::new();
            let _ = writeln!(
                text,
                "{peer} classic connected, encrypted with its bond ({})",
                if authenticated { "protected against a man in the middle" } else { "Just Works: not protected against a man in the middle" }
            );
            println!("[btd] link {handle:#x}: {}", text.trim_end());
            reply(pairing.take(), OK, &text);
            let security = if authenticated { Security::Authenticated } else { Security::Encrypted };
            if audio(&peer, class) {
                keyboards.back = keyboards.back.filter(|&b| b != handle);
                speakers.start(handle, peer, now, engine, queue, info, &mut |h, r| disconnect(controller, h, r));
            } else {
                keyboards.start_classic(handle, peer, security, now, engine, queue, info, &mut |h, r| disconnect(controller, h, r));
            }
        }
        classic::Do::Failed { peer, why } => {
            keyboards.back = None;
            let text = classic_why_text(why);
            println!("[btd] {peer} classic: {}", text.trim_end());
            reply(pairing.take(), FAILED, &text);
        }
    }
}

/// The class of device a search found for classic device `peer`.
fn found_class(found: &[Option<Found>], peer: &bluetooth::Address) -> Option<u32> {
    found.iter().flatten().find(|f| !f.le && f.address == *peer).and_then(|f| f.class)
}

fn classic_why_text(why: classic::Why) -> String {
    let mut text = String::new();
    let _ = match why {
        classic::Why::Busy => write!(text, "a connection or pairing is already running"),
        classic::Why::NotConnected(status) => write!(text, "the device could not be connected to (status {status:#04x})"),
        classic::Why::TimedOut => write!(text, "the device did not answer in {} s", classic::TIMEOUT_MS / 1000),
        classic::Why::Cancelled => write!(text, "cancelled"),
        classic::Why::Pairing(0x05) => write!(text, "pairing failed: the digits were wrong, or refused on one side"),
        classic::Why::Pairing(0x06) => write!(text, "the device no longer has its key: forget it (bt forget), then pair again"),
        classic::Why::Pairing(status) => write!(text, "pairing failed (status {status:#04x})"),
        classic::Why::NotSecureConnections(kind) => {
            write!(text, "the device or this radio paired without Secure Connections (key type {kind}): refused, nothing kept")
        }
        classic::Why::Encryption => write!(text, "the link was not encrypted with AES-CCM: closed"),
        classic::Why::KeySize(size) => write!(text, "the link's key is {size} bytes, not 16: closed (a man in the middle may have shortened it)"),
        classic::Why::LinkLost => write!(text, "the link was lost"),
    };
    text.push('\n');
    text
}

/// The most keyboards (LE or classic) typed with at once.
const KEYBOARDS: usize = 4;

/// What a keyboard's reports are made into keys with.
struct Typing {
    /// Its Report Map, read; None for the boot protocol (or not yet).
    map: Option<Box<Descriptor>>,
    boot: bool,
    keyboard: BootKeyboard,
    decoder: Decoder,
    repeat: Repeat,
}

/// A keyboard's protocol: HID over GATT's client on an LE link
/// (bt-hogp-1), or the HID profile's host on a classic one's channels
/// (bt-classic-hid-1). LE's is kept in place, as before; the board is
/// boxed either way.
#[allow(clippy::large_enum_variant)]
enum Client {
    Le(hogp::Client),
    Classic(Box<hidp::Client>),
}

/// A keyboard's device, as paired or secured: LE's (for the central's
/// bonds) or classic's (for the pairer's).
#[derive(Clone, Copy)]
enum Peer {
    Le(smp::Address),
    Classic(bluetooth::Address),
}

/// A keyboard on a link.
struct Board {
    handle: u16,
    peer: Peer,
    client: Client,
    typing: Typing,
    /// Its link's security, as L2CAP has it.
    security: Security,
}

/// The keyboards, and where their keys go (the keys' channel and the
/// display, as every keyboard driver's do).
struct Keyboards {
    boards: [Option<Box<Board>>; KEYBOARDS],
    keys: Option<keys::Out>,
    /// Devices closed for a bond too weak for a keyboard (Just Works),
    /// whose bonds the central or the pairer is to forget.
    refused: [Option<Peer>; KEYBOARDS],
    /// A bonded classic keyboard back (it connected to this host): its
    /// link, until it is secured (bt-classic-again-1).
    back: Option<u16>,
    /// The report descriptors classic keyboards' pairings read (SDP), for
    /// when they come back. In memory only: lost when btd restarts (the
    /// keyboard then types in the boot protocol), until the keyring keeps
    /// them with the bond.
    descriptors: [Option<(bluetooth::Address, Box<[u8]>)>; KEYBOARDS],
}

/// A call of a classic keyboard's client, with what it says.
type HidCall<'a> = dyn FnMut(&mut hidp::Client, &mut dyn FnMut(hidp::Out)) + 'a;

/// A classic link's channel opened or closed (L2CAP's say, kept for
/// the keyboards until L2CAP is done).
#[derive(Clone, Copy)]
enum ChannelNote {
    Opened { handle: u16, cid: u16, psm: u16, mtu: u16 },
    Closed { handle: u16, cid: u16, psm: u16 },
}

/// One key going down or up, as usbhid's: through the PS/2 decoder, out
/// as terminal bytes and (not a repeat) as the key's code.
fn press(decoder: &mut Decoder, keys: &mut Option<keys::Out>, events: bool, code: u16, pressed: bool) {
    let Some(out) = keys else { return };
    let Some((bytes, length)) = evdev::scancode(code, pressed) else { return };
    for &byte in &bytes[..length] {
        let Some(event) = decoder.feed(byte) else { continue };
        if events {
            out.code(code, event.pressed);
        }
        if let Some(text) = terminal_bytes(event, decoder.control_held(), decoder.alt_held()) {
            out.bytes(text.as_bytes());
        }
    }
}

/// What a keyboard's client says, done: PDUs to its link, reports to
/// keys. Sets `close` to the reason its link is to be closed with.
#[allow(clippy::too_many_arguments)]
fn board_out(
    o: hogp::Out,
    handle: u16,
    security: Security,
    typing: &mut Typing,
    close: &mut Option<u8>,
    engine: &mut Engine,
    queue: &mut Queue,
    info: &Info,
    keys: &mut Option<keys::Out>,
) {
    match o {
        hogp::Out::Send(pdu) => {
            engine.send_fixed(handle, l2cap::CID_ATT, pdu, &mut |o| put(o, info, true, queue));
        }
        // Pairing, or the bond, gave what it gave: a keyboard paired
        // without a passkey (Just Works) is never raised to more, and
        // types nothing (CVE-2023-45866's keyboards).
        hogp::Out::NeedsSecurity(wanted) if security < wanted => {
            println!("[btd] link {handle:#x}: a keyboard must be paired with a passkey; this one was not: closed, and its bond forgotten (bt pair it again, with a passkey)");
            *close = Some(le::AUTHENTICATION_FAILURE);
        }
        hogp::Out::NeedsSecurity(_) => {}
        hogp::Out::Ready(k) => {
            if k.boot {
                typing.boot = true;
                println!("[btd] link {handle:#x}: a keyboard (the boot protocol), typing");
                return;
            }
            match Descriptor::parse(k.report_map) {
                Ok(d) if d.applications().any(|a| a == hid_report::KEYBOARD) => {
                    println!("[btd] link {handle:#x}: a keyboard ({} bytes of Report Map), typing", k.report_map.len());
                    typing.map = Some(Box::new(d));
                }
                Ok(_) => {
                    println!("[btd] link {handle:#x}: a HID device, not a keyboard: not driven, closed");
                    *close = Some(le::TERMINATED);
                }
                Err(why) => {
                    println!("[btd] link {handle:#x}: its Report Map is not read ({why:?}): closed");
                    *close = Some(le::TERMINATED);
                }
            }
        }
        hogp::Out::Report(report) => typed(typing, report, keys),
        hogp::Out::Failed(why) => {
            println!("[btd] link {handle:#x}: HID over GATT failed ({why:?}): closed");
            *close = Some(le::TERMINATED);
        }
    }
}

/// An input report (LE's or classic's), typed: as the boot keyboard's
/// eight bytes, or read by the report descriptor.
fn typed(typing: &mut Typing, report: &[u8], keys: &mut Option<keys::Out>) {
    let boot = if typing.boot {
        report.get(..8).map(|r| {
            let mut b = [0u8; 8];
            b.copy_from_slice(r);
            b
        })
    } else {
        typing.map.as_deref().and_then(|d| hid_report::keyboard(d, report))
    };
    let Some(boot) = boot else { return };
    let Typing { keyboard, decoder, repeat, .. } = typing;
    keyboard.feed(&boot, |code, pressed| press(decoder, keys, true, code, pressed));
    repeat.held(keyboard.held(), taaj::ticks());
}

/// What a classic keyboard's HID profile says, done: channels asked of
/// L2CAP (one it would not ask for set in `refused`), frames sent,
/// reports typed. Sets `close` to the reason its link is to be closed
/// with. `now` in ticks.
#[allow(clippy::too_many_arguments)]
fn classic_out(
    o: hidp::Out,
    handle: u16,
    typing: &mut Typing,
    close: &mut Option<u8>,
    refused: &mut Option<u16>,
    kept: &mut Option<Box<[u8]>>,
    now: u64,
    engine: &mut Engine,
    queue: &mut Queue,
    info: &Info,
    keys: &mut Option<keys::Out>,
) {
    match o {
        hidp::Out::Connect(psm) => {
            if let Err(why) = engine.connect(handle, psm, now, &mut |o| put(o, info, false, queue)) {
                println!("[btd] link {handle:#x}: a channel to PSM {psm:#x} not asked for ({why:?})");
                *refused = Some(psm);
            }
        }
        hidp::Out::Send { cid, payload } => {
            if let Err(why) = engine.send(handle, cid, payload, &mut |o| put(o, info, false, queue)) {
                println!("[btd] link {handle:#x}: a frame on channel {cid:#x} not sent ({why:?})");
            }
        }
        hidp::Out::Disconnect(cid) => engine.disconnect(handle, cid, now, &mut |o| put(o, info, false, queue)),
        // Just Works: as on LE, closed and its bond forgotten.
        hidp::Out::NeedsSecurity(_) => {
            println!("[btd] link {handle:#x}: a keyboard must be paired with a passkey; this one was not: closed, and its bond forgotten (bt pair it again, with a passkey)");
            *close = Some(classic::AUTHENTICATION_FAILURE);
        }
        hidp::Out::Ready(k) => {
            if k.boot {
                typing.boot = true;
                println!("[btd] link {handle:#x}: a classic keyboard (the boot protocol: {}), typing", fallback_text(k.fallback));
                return;
            }
            match Descriptor::parse(k.descriptor) {
                Ok(d) if d.applications().any(|a| a == hid_report::KEYBOARD) => {
                    println!("[btd] link {handle:#x}: a classic keyboard ({} bytes of report descriptor), typing", k.descriptor.len());
                    typing.map = Some(Box::new(d));
                    *kept = Some(k.descriptor.into());
                }
                Ok(_) => {
                    println!("[btd] link {handle:#x}: a HID device, not a keyboard: not driven, closed");
                    *close = Some(classic::TERMINATED);
                }
                Err(why) => {
                    println!("[btd] link {handle:#x}: its report descriptor is not read ({why:?}): closed");
                    *close = Some(classic::TERMINATED);
                }
            }
        }
        hidp::Out::Report(report) => typed(typing, report, keys),
        // Its bond kept: only the user forgets one.
        hidp::Out::Unplugged => {
            println!("[btd] link {handle:#x}: the device unplugged its virtual cable: closed (its bond is kept; bt forget forgets it)");
            *close = Some(classic::TERMINATED);
        }
        hidp::Out::Failed(hidp::Why::NotHid) => {
            println!("[btd] link {handle:#x}: not a HID device (its SDP record says so): not driven, closed");
            *close = Some(classic::TERMINATED);
        }
        hidp::Out::Failed(why) => {
            println!("[btd] link {handle:#x}: the HID profile failed ({why:?}): closed");
            *close = Some(classic::TERMINATED);
        }
    }
}

fn fallback_text(why: Option<hidp::Fallback>) -> String {
    let mut text = String::new();
    let _ = match why {
        Some(hidp::Fallback::NoDescriptor) => write!(text, "its SDP record has no report descriptor"),
        Some(hidp::Fallback::NotKept) => write!(text, "back, with no report descriptor kept from its pairing"),
        Some(hidp::Fallback::Closed) => write!(text, "SDP refused"),
        Some(hidp::Fallback::TimedOut) => write!(text, "SDP did not answer"),
        Some(hidp::Fallback::Sdp(why)) => write!(text, "its SDP answer was not read: {why:?}"),
        None => write!(text, "asked"),
    };
    text
}

impl Keyboards {
    fn board(&mut self, handle: u16) -> Option<&mut Board> {
        self.boards.iter_mut().flatten().find(|b| b.handle == handle).map(|b| &mut **b)
    }

    /// A link paired or secured: its HID service read, if it has one.
    /// `close(handle, reason)` for a link that is to be closed.
    #[allow(clippy::too_many_arguments)]
    fn start(
        &mut self,
        handle: u16,
        peer: smp::Address,
        security: Security,
        now: u64,
        engine: &mut Engine,
        queue: &mut Queue,
        info: &Info,
        close: &mut dyn FnMut(u16, u8),
    ) {
        if let Some(board) = self.board(handle) {
            // Secured again (a key refresh): the client goes on.
            board.security = security;
            return self.security(handle, security, now, engine, queue, info, close);
        }
        let Some(place) = self.boards.iter_mut().find(|b| b.is_none()) else {
            println!("[btd] link {handle:#x}: {KEYBOARDS} keyboards already: not read");
            return;
        };
        if !engine.att_client(handle, true) {
            return;
        }
        let config = hogp::Config { mtu: bluetooth::att::MTU_MAX, needs: Security::Authenticated };
        let typing = Typing { map: None, boot: false, keyboard: BootKeyboard::new(), decoder: Decoder::new(), repeat: Repeat::new() };
        let board = place.insert(Box::new(Board { handle, peer: Peer::Le(peer), client: Client::Le(hogp::Client::new(config, security)), typing, security }));
        let mut reason = None;
        let Board { client: Client::Le(client), typing, .. } = &mut **board else { return };
        let keys = &mut self.keys;
        client.start(ms(now), &mut |o| board_out(o, handle, security, typing, &mut reason, engine, queue, info, keys));
        if let Some(reason) = reason {
            self.note_refused(handle, reason);
            self.end(handle, engine);
            close(handle, reason);
        }
    }

    /// A classic link paired or secured: the HID profile run on it.
    #[allow(clippy::too_many_arguments)]
    fn start_classic(
        &mut self,
        handle: u16,
        peer: bluetooth::Address,
        security: Security,
        now: u64,
        engine: &mut Engine,
        queue: &mut Queue,
        info: &Info,
        close: &mut dyn FnMut(u16, u8),
    ) {
        if self.board(handle).is_some() {
            return self.security(handle, security, now, engine, queue, info, close);
        }
        let Some(place) = self.boards.iter_mut().find(|b| b.is_none()) else {
            println!("[btd] link {handle:#x}: {KEYBOARDS} keyboards already: not read");
            return;
        };
        let typing = Typing { map: None, boot: false, keyboard: BootKeyboard::new(), decoder: Decoder::new(), repeat: Repeat::new() };
        *place = Some(Box::new(Board { handle, peer: Peer::Classic(peer), client: Client::Classic(Box::new(hidp::Client::new(security))), typing, security }));
        if self.back.take() == Some(handle) {
            // Back: it opens its own channels; SDP is not asked again.
            let kept: Option<Box<[u8]>> = self.descriptors.iter().flatten().find(|(p, _)| *p == peer).map(|(_, d)| d.clone());
            println!("[btd] link {handle:#x}: a keyboard back: its channels awaited ({})", if kept.is_some() { "its report descriptor kept" } else { "no report descriptor kept: the boot protocol" });
            return self.classic(handle, now, engine, queue, info, close, &mut |c, o| c.again(kept.as_deref(), ms(now), o));
        }
        self.classic(handle, now, engine, queue, info, close, &mut |c, o| c.start(ms(now), o));
    }

    /// A classic device's descriptor kept, or forgotten (None).
    fn keep_descriptor(&mut self, peer: bluetooth::Address, descriptor: Option<Box<[u8]>>) {
        for place in self.descriptors.iter_mut().filter(|d| d.as_ref().is_some_and(|(p, _)| *p == peer)) {
            *place = None;
        }
        let Some(descriptor) = descriptor else { return };
        let at = self.descriptors.iter().position(Option::is_none).unwrap_or(0);
        self.descriptors[at] = Some((peer, descriptor));
    }

    /// Calls `handle`'s classic keyboard's client (`call`), and does what
    /// it says. A channel L2CAP would not ask for is told to it as
    /// refused (SDP's, the control's, the interrupt's: three at most, in
    /// turn).
    #[allow(clippy::too_many_arguments)]
    fn classic(
        &mut self,
        handle: u16,
        now: u64,
        engine: &mut Engine,
        queue: &mut Queue,
        info: &Info,
        close: &mut dyn FnMut(u16, u8),
        call: &mut HidCall,
    ) {
        let keys = &mut self.keys;
        let Some(board) = self.boards.iter_mut().flatten().find(|b| b.handle == handle) else { return };
        let Board { client: Client::Classic(client), typing, .. } = &mut **board else { return };
        let mut reason = None;
        let mut refused = None;
        let mut kept = None;
        call(client, &mut |o| classic_out(o, handle, typing, &mut reason, &mut refused, &mut kept, now, engine, queue, info, keys));
        while let Some(psm) = refused.take() {
            client.closed(0, psm, ms(now), &mut |o| classic_out(o, handle, typing, &mut reason, &mut refused, &mut kept, now, engine, queue, info, keys));
        }
        if let (Some(descriptor), Peer::Classic(peer)) = (kept, board.peer) {
            self.keep_descriptor(peer, Some(descriptor));
        }
        if let Some(reason) = reason {
            self.note_refused(handle, reason);
            self.end(handle, engine);
            close(handle, reason);
        }
    }

    /// A classic link's channel opened or closed: to its keyboard.
    #[allow(clippy::too_many_arguments)]
    fn channel(&mut self, note: ChannelNote, now: u64, engine: &mut Engine, queue: &mut Queue, info: &Info, close: &mut dyn FnMut(u16, u8)) {
        match note {
            // A channel a device opened on a link with no keyboard (more
            // than KEYBOARDS of them): closed.
            ChannelNote::Opened { handle, cid, .. } if !self.boards.iter().flatten().any(|b| b.handle == handle) => {
                engine.disconnect(handle, cid, now, &mut |o| put(o, info, false, queue));
            }
            ChannelNote::Opened { handle, cid, psm, mtu } => self.classic(handle, now, engine, queue, info, close, &mut |c, o| c.opened(cid, psm, mtu, ms(now), o)),
            ChannelNote::Closed { handle, cid, psm } => self.classic(handle, now, engine, queue, info, close, &mut |c, o| c.closed(cid, psm, ms(now), o)),
        }
    }

    /// An ATT PDU from `handle`'s peer.
    #[allow(clippy::too_many_arguments)]
    fn receive(&mut self, handle: u16, pdu: &[u8], now: u64, engine: &mut Engine, queue: &mut Queue, info: &Info, close: &mut dyn FnMut(u16, u8)) {
        let keys = &mut self.keys;
        let Some(board) = self.boards.iter_mut().flatten().find(|b| b.handle == handle) else { return };
        let mut reason = None;
        let Board { client: Client::Le(client), typing, security, .. } = &mut **board else { return };
        let security = *security;
        client.receive(pdu, ms(now), &mut |o| board_out(o, handle, security, typing, &mut reason, engine, queue, info, keys));
        if let Some(reason) = reason {
            self.note_refused(handle, reason);
            self.end(handle, engine);
            close(handle, reason);
        }
    }

    /// `handle`'s link's security changed.
    #[allow(clippy::too_many_arguments)]
    fn security(&mut self, handle: u16, security: Security, now: u64, engine: &mut Engine, queue: &mut Queue, info: &Info, close: &mut dyn FnMut(u16, u8)) {
        if let Some(board) = self.board(handle).filter(|b| matches!(b.client, Client::Classic(_))) {
            board.security = security;
            return self.classic(handle, now, engine, queue, info, close, &mut |c, o| c.security(security, o));
        }
        let keys = &mut self.keys;
        let Some(board) = self.boards.iter_mut().flatten().find(|b| b.handle == handle) else { return };
        board.security = security;
        let mut reason = None;
        let Board { client: Client::Le(client), typing, .. } = &mut **board else { return };
        client.security(security, ms(now), &mut |o| board_out(o, handle, security, typing, &mut reason, engine, queue, info, keys));
        if let Some(reason) = reason {
            self.note_refused(handle, reason);
            self.end(handle, engine);
            close(handle, reason);
        }
    }

    /// The clients' timeouts, and held keys' repeats; when to look next
    /// for a repeat.
    fn tick(&mut self, now: u64, engine: &mut Engine, queue: &mut Queue, info: &Info, close: &mut dyn FnMut(u16, u8)) -> Option<u64> {
        let mut next: Option<u64> = None;
        // The classic keyboards' clients' timeouts first.
        let classic: [Option<u16>; KEYBOARDS] = core::array::from_fn(|n| self.boards[n].as_ref().filter(|b| matches!(b.client, Client::Classic(_))).map(|b| b.handle));
        for handle in classic.into_iter().flatten() {
            self.classic(handle, now, engine, queue, info, close, &mut |c, o| c.tick(ms(now), o));
        }
        for slot in 0..KEYBOARDS {
            let keys = &mut self.keys;
            let Some(board) = &mut self.boards[slot] else { continue };
            let handle = board.handle;
            let security = board.security;
            let mut reason = None;
            let Board { client, typing, .. } = &mut **board;
            if let Client::Le(client) = client {
                client.tick(ms(now), &mut |o| board_out(o, handle, security, typing, &mut reason, engine, queue, info, keys));
            }
            if let Some(code) = typing.repeat.due(now) {
                // A repeat: bytes again, no new key event (the display
                // repeats held keys itself, K116).
                press(&mut typing.decoder, keys, false, code, true);
            }
            if let Some(at) = typing.repeat.next() {
                next = Some(next.map_or(at, |n| n.min(at)));
            }
            if let Some(reason) = reason {
                self.note_refused(handle, reason);
                self.end(handle, engine);
                close(handle, reason);
            }
        }
        next
    }

    /// `handle`'s keyboard let go of: its keys still down said up (nobody
    /// else will), its client gone.
    fn end(&mut self, handle: u16, engine: &mut Engine) {
        let keys = &mut self.keys;
        let Some(slot) = self.boards.iter_mut().find(|b| b.as_ref().is_some_and(|b| b.handle == handle)) else { return };
        if let Some(mut board) = slot.take() {
            let Typing { keyboard, decoder, .. } = &mut board.typing;
            keyboard.let_go(|code, pressed| press(decoder, keys, true, code, pressed));
            match &board.client {
                Client::Le(client) => {
                    engine.att_client(handle, false);
                    let c = client.counts();
                    if c != Default::default() {
                        println!("[btd] link {handle:#x}: HID over GATT {c:?}");
                    }
                }
                Client::Classic(client) => {
                    let c = client.counts();
                    if c != Default::default() {
                        println!("[btd] link {handle:#x}: the HID profile {c:?}");
                    }
                }
            }
        }
    }

    /// A link closed for a Just Works bond (Authentication Failure, said
    /// only for that): noted for its bond to be forgotten.
    fn note_refused(&mut self, handle: u16, reason: u8) {
        if reason != le::AUTHENTICATION_FAILURE {
            return;
        }
        let Some(peer) = self.boards.iter().flatten().find(|b| b.handle == handle).map(|b| b.peer) else { return };
        if let Some(place) = self.refused.iter_mut().find(|r| r.is_none()) {
            *place = Some(peer);
        }
    }

    /// What is held for a lagging reader, tried again.
    fn flush(&mut self) {
        if let Some(keys) = &mut self.keys {
            keys.flush();
        }
    }
}

/// Closes `handle`'s link with `reason`.
fn disconnect<T: bluetooth::Transport>(controller: &mut Controller<T>, handle: u16, reason: u8) {
    let mut parameters = [reason; 3];
    parameters[..2].copy_from_slice(&handle.to_le_bytes());
    if let Err(why) = controller.send(op::DISCONNECT, &parameters) {
        println!("[btd] link {handle:#x}: Disconnect was not sent: {why}");
    }
}

/// The bonds the central keeps, copied out (to outlive the radio's drive).
fn keep_bonds(central: &Central, pairer: &Pairer, bonds: &mut Bonds) {
    bonds.le = [None; le::BONDS];
    for (place, stored) in bonds.le.iter_mut().zip(central.bonds()) {
        *place = Some(*stored);
    }
    bonds.classic = [None; classic::BONDS];
    for (place, bond) in bonds.classic.iter_mut().zip(pairer.bonds()) {
        *place = Some(*bond);
    }
    bonds.kept.store(&bonds.le, &bonds.classic, taaj::ticks());
}

/// The kept bonds read (bt-keyring-1), if a read is due: added to the
/// run's - a device bonded meanwhile keeps its newer bond - and written
/// back with them. True if a read was done.
fn take_kept(bonds: &mut Bonds, now: u64) -> bool {
    let mut le = [None; le::BONDS];
    let mut classic = [None; classic::BONDS];
    if !bonds.kept.load(&mut le, &mut classic, now) {
        return false;
    }
    keep::merge(&le, &classic, &mut bonds.le, &mut bonds.classic);
    for stored in le.iter_mut().flatten() {
        crypto::ct::wipe(&mut stored.bond.ltk.0);
    }
    for bond in classic.iter_mut().flatten() {
        crypto::ct::wipe(&mut bond.key.0);
    }
    bonds.kept.store(&bonds.le, &bonds.classic, now);
    true
}

fn failure_text(why: impl core::fmt::Display) -> String {
    let mut text = String::new();
    let _ = writeln!(text, "{why}");
    text
}

/// Drives the radio `host` talks to until it is gone or fails.
fn drive(
    host: &mut Host<Link>,
    radios: &mut Radios,
    found: &mut [Option<Found>; FOUND],
    mut requests: Requests,
    bonds: &mut Bonds,
    keyboards: &mut Keyboards,
    speakers: &mut Speakers,
) -> Ending {
    let radio = host.radio;
    let mut controller = match Controller::start(&mut *host) {
        Ok(controller) => controller,
        Err(why) => {
            println!("[btd] radio {radio}: it would not start: {why}");
            return Ending::Failed;
        }
    };
    if let Err(why) = policy::start(&mut controller) {
        println!("[btd] radio {radio}: its defaults were refused: {why}");
        return Ending::Failed;
    }
    let info = controller.info;
    if let Some(r) = radios.get(radio) {
        r.info = Some(info);
    }
    println!(
        "[btd] radio {radio}: Bluetooth radio {}, HCI version {} (revision {:#06x}), maker {:#06x}, {}ACL {} x {} bytes; not discoverable, not pairable",
        info.address,
        info.hci_version,
        info.hci_revision,
        info.manufacturer,
        if info.le { "LE, " } else { "" },
        info.acl_packets,
        info.acl_length
    );
    // Nothing served yet: every channel a peer asks for is refused (SDP
    // and the HID profiles come with pairing, bt-5).
    // The HID channels served, on authenticated links only: a bonded
    // classic keyboard back opens them itself (bt-classic-again-1). On any
    // other link L2CAP refuses them (security block); one opened on an
    // authenticated link that its keyboard did not wait for is closed.
    let mut policy = Policy::none();
    policy.serve(l2cap::PSM_HID_CONTROL, Security::Authenticated);
    policy.serve(l2cap::PSM_HID_INTERRUPT, Security::Authenticated);
    // AVDTP (k219-a2dp-1), on encrypted links: a headset may open its
    // signalling channel itself. On a link with no headset driven it is
    // closed, as a keyboard's channel on a link without one.
    policy.serve(l2cap::PSM_AVDTP, Security::Encrypted);
    let mut engine = Engine::new(policy);
    // Page scan while a classic bond exists (`policy::start` turned it
    // off): for a bonded keyboard to come back.
    let mut page_scan = false;
    let mut credits = Credits {
        classic: info.acl_packets,
        le: (info.le_acl_packets > 0 && info.le_acl_length > 0).then_some(u16::from(info.le_acl_packets)),
        links: [None; l2cap::LINKS],
    };
    let mut queue = Queue { packets: [([0; ACL_KEPT_MAX], 0); QUEUE], first: 0, count: 0, dropped: 0 };
    let mut search: Option<Search> = None;
    // LE links out, pairing and bonds (bt-le-1).
    let mut central = Central::new(smp::Address { bytes: info.address.0, random: false }, Central::host_config());
    for stored in bonds.le.iter().flatten() {
        central.add_bond(*stored);
    }
    // Classic links out and their pairing (bt-classic-1).
    let mut classic = Pairer::new();
    for bond in bonds.classic.iter().flatten() {
        classic.add_bond(*bond);
    }
    // The Pair request being answered, as it goes.
    let mut pairing: Option<Handle> = None;
    let mut fixed = [0u8; l2cap::FRAME_MAX];
    // A pairing done (k219-a2dp-1): its bond kept at the next turn, not
    // only at the next admin request (a bond made and the machine turned
    // off before any was lost).
    let mut bonded = false;
    // The central's asks, done (`act`), at each call.
    macro_rules! out {
        ($now:expr) => {
            &mut |d| {
                bonded |= matches!(d, Do::Paired { .. });
                act(d, &mut controller, &mut engine, &mut queue, &info, $now, &mut pairing, keyboards)
            }
        };
    }
    macro_rules! classic_out {
        ($now:expr) => {
            &mut |d| {
                // A bond's link secured may have taught its bond a class.
                bonded |= matches!(d, classic::Do::Paired { .. } | classic::Do::Secured { .. });
                act_classic(d, &mut controller, &mut engine, &mut queue, &info, $now, &mut pairing, keyboards, speakers, &*found)
            }
        };
    }
    // Bonded devices reconnected when they advertise (bt-hogp-1).
    central.watch(true, out!(taaj::ticks()));
    let mut next_tick = taaj::ticks() + 50;
    let mut event_bytes = [0u8; EVENT_MAX];
    let mut acl = [0u8; ACL_KEPT_MAX];
    let ending = 'drive: loop {
        let now = taaj::ticks();
        let mut busy = false;
        // The kept bonds, once the ring is unlocked (bt-keyring-1): into
        // the radio's central and pairer, and reconnected when they
        // advertise.
        if core::mem::take(&mut bonded) {
            keep_bonds(&central, &classic, bonds);
        }
        if bonds.kept.due(now) {
            keep_bonds(&central, &classic, bonds);
            if take_kept(bonds, now) {
                for stored in bonds.le.iter().flatten() {
                    if keep::new_le(stored, central.bonds()) {
                        central.add_bond(*stored);
                    }
                }
                for bond in bonds.classic.iter().flatten() {
                    if keep::new_classic(bond, classic.bonds()) {
                        classic.add_bond(*bond);
                    }
                }
                central.watch(true, out!(now));
            }
        }
        // Keys a lagging reader did not take, first.
        keyboards.flush();
        // Events: devices found, links, what the defaults answer.
        while let Some(n) = controller.next_event(&mut event_bytes) {
            busy = true;
            let Some(event) = Event::parse(&event_bytes[..n]) else { continue };
            if event.code == ev::HARDWARE_ERROR {
                println!("[btd] radio {radio}: hardware error {:#x}", event.parameters.first().copied().unwrap_or(0));
                break 'drive Ending::Failed;
            }
            if search.is_some() {
                for report in found_in(&event).into_iter().flatten() {
                    merge(found, report);
                }
            } else if central.is_scanning() && event.code == ev::LE_META {
                // A bonded device back: connected to, and secured with
                // its bond.
                for report in found_in(&event).into_iter().flatten().filter(|r| r.le) {
                    let address = smp::Address { bytes: report.address.0, random: report.random };
                    if central.advertised(address, report.connectable, ms(now), out!(now)) {
                        println!("[btd] radio {radio}: a bonded device is back, at {}: reconnecting", address_text(&address));
                    }
                }
            }
            if event.code == ev::INQUIRY_COMPLETE {
                controller.inquiry_complete = true;
            }
            // Classic pairing's steps, for the device being paired; the
            // rest of them is the policy's to refuse.
            if classic.on_event(&event, ms(now), classic_out!(now)) {
                continue;
            }
            match policy::on_event(&mut controller, &event) {
                // An LE link not asked for: this host never advertises,
                // and connects only to the device the user pairs with.
                Act::LinkUp { handle, address, le: true, random, central: is_central } if !central.accepts(&address, random, is_central) => {
                    println!("[btd] link {handle:#x} to {address}: not asked for, closed");
                    let mut parameters = [le::TERMINATED; 3];
                    parameters[..2].copy_from_slice(&handle.to_le_bytes());
                    let _ = controller.send(op::DISCONNECT, &parameters);
                }
                // A classic link not asked for: closed.
                Act::LinkUp { handle, address, le: false, .. } if !classic.accepts(&address) => {
                    println!("[btd] link {handle:#x} to {address} (classic): not asked for, closed");
                    let mut parameters = [classic::TERMINATED; 3];
                    parameters[..2].copy_from_slice(&handle.to_le_bytes());
                    let _ = controller.send(op::DISCONNECT, &parameters);
                }
                Act::LinkUp { handle, address, le, random, .. } => {
                    let free = credits.links.iter().position(Option::is_none);
                    match free.filter(|_| engine.link_up(handle, le)) {
                        Some(slot) => {
                            credits.links[slot] = Some(Flight { handle, le, in_flight: 0 });
                            println!("[btd] link {handle:#x} to {address} up");
                            if le {
                                central.start(handle, &address, random, ms(now), out!(now));
                            } else {
                                classic.start(handle, &address, ms(now), classic_out!(now));
                            }
                        }
                        None => {
                            if le {
                                // "Connection limit exceeded".
                                central.connect_failed(0x09, out!(now));
                            } else {
                                classic.connect_failed(&address, 0x09, classic_out!(now));
                            }
                            println!("[btd] link {handle:#x} to {address}: too many links, closed");
                            // "Remote user terminated" (0x13): one of the
                            // reasons Disconnect may give.
                            let mut parameters = [0x13u8; 3];
                            parameters[..2].copy_from_slice(&handle.to_le_bytes());
                            let _ = controller.send(op::DISCONNECT, &parameters);
                        }
                    }
                }
                Act::ConnectFailed { status } => {
                    central.connect_failed(status, out!(now));
                }
                Act::ClassicFailed { address, status } => {
                    classic.connect_failed(&address, status, classic_out!(now));
                }
                Act::LinkDown { handle, reason } => {
                    let le = credits.is_le(handle);
                    keyboards.end(handle, &mut engine);
                    speakers.end(handle);
                    engine.link_down(handle, &mut |o| put(o, &info, le, &mut queue));
                    central.link_down(handle, out!(now));
                    classic.link_down(handle, classic_out!(now));
                    credits.gone(handle);
                    println!("[btd] link {handle:#x} down ({reason:#x})");
                }
                // An LE link's: the central says what it is worth (with
                // the key pairing made, or a bond's).
                Act::Encryption { handle, on, .. } if credits.is_le(handle) => {
                    central.encryption(handle, on, out!(now));
                }
                // A classic link's: secure only once the pairer has seen
                // AES-CCM and a whole key (bt-classic-1); off is none.
                Act::Encryption { handle, on, enabled } => {
                    if enabled != policy::REFRESHED {
                        classic.encryption(handle, if on { 0 } else { 1 }, enabled, classic_out!(now));
                    }
                    if !on {
                        engine.set_security(handle, Security::None, now, &mut |o| put(o, &info, false, &mut queue));
                        keyboards.end(handle, &mut engine);
                        speakers.end(handle);
                    } else if enabled != classic::AES_CCM && enabled != policy::REFRESHED {
                        // A secure link's encryption gone to E0 (a
                        // downgrade the pairer, done with it, does not
                        // see): its security none, the link closed.
                        engine.set_security(handle, Security::None, now, &mut |o| put(o, &info, false, &mut queue));
                        keyboards.end(handle, &mut engine);
                        speakers.end(handle);
                        if !classic.is_busy() {
                            println!("[btd] link {handle:#x} (classic): its encryption is no longer AES-CCM: closed");
                            let mut parameters = [classic::AUTHENTICATION_FAILURE; 3];
                            parameters[..2].copy_from_slice(&handle.to_le_bytes());
                            let _ = controller.send(op::DISCONNECT, &parameters);
                        }
                    }
                }
                Act::Completed { done, count } => {
                    for &(handle, packets) in &done[..count] {
                        credits.completed(handle, packets);
                    }
                }
                Act::Refused { what, address: Some(address) } => println!("[btd] radio {radio}: refused {what} from {address}"),
                Act::Refused { what, address: None } => println!("[btd] radio {radio}: refused {what}"),
                Act::Nothing => {}
            }
        }
        // Its ACL packets, to L2CAP.
        while let Some(n) = controller.transport().next_acl(&mut acl) {
            busy = true;
            let handle = u16::from_le_bytes([acl[0], acl[1]]) & 0x0FFF;
            let le = credits.is_le(handle);
            let mut mine = None;
            let mut data = None;
            let mut notes: alloc::vec::Vec<ChannelNote> = alloc::vec::Vec::new();
            engine.receive(&acl[..n], now, &mut |o| match o {
                Out::Fixed { handle, cid, payload } => {
                    let length = payload.len().min(fixed.len());
                    fixed[..length].copy_from_slice(&payload[..length]);
                    mine = Some((handle, cid, length));
                }
                // A classic channel's frame: a keyboard's (bt-classic-hid-1).
                Out::Data { handle, cid, payload } => {
                    let length = payload.len().min(fixed.len());
                    fixed[..length].copy_from_slice(&payload[..length]);
                    data = Some((handle, cid, length));
                }
                o @ Out::Opened { handle, cid, psm, mtu } => {
                    notes.push(ChannelNote::Opened { handle, cid, psm, mtu });
                    put(o, &info, le, &mut queue);
                }
                o @ Out::Closed { handle, cid, psm } => {
                    notes.push(ChannelNote::Closed { handle, cid, psm });
                    put(o, &info, le, &mut queue);
                }
                o => put(o, &info, le, &mut queue),
            });
            for note in notes {
                let handle = match note {
                    ChannelNote::Opened { handle, .. } | ChannelNote::Closed { handle, .. } => handle,
                };
                if speakers.has(handle) {
                    speakers.channel(note, now, &mut engine, &mut queue, &info, &mut |h, r| disconnect(&mut controller, h, r));
                } else {
                    keyboards.channel(note, now, &mut engine, &mut queue, &info, &mut |h, r| disconnect(&mut controller, h, r));
                }
            }
            if let Some((handle, cid, length)) = data {
                let payload = &fixed[..length];
                if speakers.has(handle) {
                    speakers.data(handle, cid, payload, now, &mut engine, &mut queue, &info, &mut |h, r| disconnect(&mut controller, h, r));
                } else {
                    keyboards.classic(handle, now, &mut engine, &mut queue, &info, &mut |h, r| disconnect(&mut controller, h, r), &mut |c, o| c.data(cid, payload, ms(now), o));
                }
            }
            match mine {
                Some((handle, l2cap::CID_SMP, length)) => {
                    central.smp(handle, &fixed[..length], ms(now), &mut random, out!(now));
                }
                // Attributes: a keyboard's (bt-hogp-1).
                Some((handle, l2cap::CID_ATT, length)) => {
                    keyboards.receive(handle, &fixed[..length], now, &mut engine, &mut queue, &info, &mut |h, r| disconnect(&mut controller, h, r));
                }
                _ => {}
            }
        }
        // Bonds too weak for the keyboards they are: forgotten, so that
        // they are not reconnected each time they advertise.
        let refused: [Option<Peer>; KEYBOARDS] = core::array::from_fn(|n| keyboards.refused[n].take());
        for peer in refused.into_iter().flatten() {
            match peer {
                Peer::Le(peer) => {
                    if central.forget(&peer) {
                        println!("[btd] {}: its Just Works bond forgotten", address_text(&peer));
                        keep_bonds(&central, &classic, bonds);
                    }
                }
                Peer::Classic(peer) => {
                    keyboards.keep_descriptor(peer, None);
                    if classic.forget(&peer) {
                        println!("[btd] {peer} classic: its Just Works bond forgotten");
                        keep_bonds(&central, &classic, bonds);
                    }
                }
            }
        }
        // Page scan on while a classic bond exists, off with the last.
        if classic.page_scan() != page_scan {
            page_scan = !page_scan;
            match controller.send(op::WRITE_SCAN_ENABLE, &[if page_scan { 0x02 } else { 0 }]) {
                Ok(()) => println!("[btd] radio {radio}: page scan {}", if page_scan { "on (a classic bond exists: its device may come back)" } else { "off (no classic bond)" }),
                Err(why) => println!("[btd] radio {radio}: page scan not set: {why}"),
            }
        }
        // Keyboards' timeouts and held keys' repeats, each turn.
        let repeat_at = keyboards.tick(now, &mut engine, &mut queue, &info, &mut |h, r| disconnect(&mut controller, h, r));
        // Headsets: their timeouts, the card's requests, the sound sent.
        busy |= speakers.tick(now, &mut engine, &mut queue, &info, &mut |h, r| disconnect(&mut controller, h, r));
        if now >= next_tick {
            central.tick(ms(now), out!(now));
            classic.tick(ms(now), classic_out!(now));
            let mut notes: alloc::vec::Vec<ChannelNote> = alloc::vec::Vec::new();
            engine.tick(now, &mut |o| {
                let le = match &o {
                    Out::Frame { handle, .. } => credits.is_le(*handle),
                    _ => false,
                };
                // A channel asked for, never answered: its keyboard told.
                if let Out::Closed { handle, cid, psm } = o {
                    notes.push(ChannelNote::Closed { handle, cid, psm });
                }
                put(o, &info, le, &mut queue)
            });
            for note in notes {
                let handle = match note {
                    ChannelNote::Opened { handle, .. } | ChannelNote::Closed { handle, .. } => handle,
                };
                if speakers.has(handle) {
                    speakers.channel(note, now, &mut engine, &mut queue, &info, &mut |h, r| disconnect(&mut controller, h, r));
                } else {
                    keyboards.channel(note, now, &mut engine, &mut queue, &info, &mut |h, r| disconnect(&mut controller, h, r));
                }
            }
            next_tick = now + 50;
        }
        // L2CAP's packets, as the radio's buffers allow.
        while let Some(packet) = queue.front() {
            let handle = u16::from_le_bytes([packet[0], packet[1]]) & 0x0FFF;
            let Some(flight) = credits.link(handle).copied() else {
                queue.pop(); // its link is gone
                continue;
            };
            if *credits.pool(flight.le) == 0 {
                break;
            }
            let sent = controller.transport().acl(packet);
            queue.pop();
            if sent {
                *credits.pool(flight.le) -= 1;
                if let Some(flight) = credits.link(handle) {
                    flight.in_flight += 1;
                }
            }
        }
        if queue.dropped > 0 {
            println!("[btd] radio {radio}: {} ACL packets dropped (the radio took none)", queue.dropped);
            queue.dropped = 0;
        }
        // What came for the main loop: radios come and gone.
        while let Some(message) = controller.transport().next_kept() {
            let ends = match message {
                link::Message::Gone { radio: r } => r == radio,
                link::Message::Hello { .. } => true,
                _ => false,
            };
            radios.note(message);
            if ends {
                break 'drive Ending::Gone;
            }
        }
        if controller.transport().gone || controller.transport().channel.closed {
            break Ending::Gone;
        }
        // Administration: pairing and bonds.
        while let Some((request, answer)) = next_admin(requests.admin) {
            busy = true;
            match request {
                Some(AdminRequest::Pair(Some(_), _)) if pairing.is_some() || central.is_busy() || classic.is_busy() => reply(answer, BUSY, ""),
                // Classic if asked so, or if a search found it by inquiry
                // (and not by its LE advertising).
                Some(AdminRequest::Pair(Some(peer), asked_classic))
                    if asked_classic
                        || (!peer.random
                            && found.iter().flatten().any(|f| !f.le && f.address.0 == peer.bytes)
                            && !found.iter().flatten().any(|f| f.le && f.address.0 == peer.bytes)) =>
                {
                    let address = bluetooth::Address(peer.bytes);
                    // The class a search found, kept with the bond.
                    let class = found_class(found, &address).unwrap_or(0);
                    match classic.connect_with_class(address, class, ms(now), classic_out!(now)) {
                        Ok(()) => {
                            println!("[btd] radio {radio}: connecting to {address} (classic) to pair, as the user asked");
                            pairing = answer;
                        }
                        Err(_) => reply(answer, BUSY, ""),
                    }
                }
                Some(AdminRequest::Pair(Some(peer), _)) => {
                    match central.connect(peer, ms(now), out!(now)) {
                        Ok(()) => {
                            println!("[btd] radio {radio}: connecting to {} to pair, as the user asked", address_text(&peer));
                            pairing = answer;
                        }
                        Err(_) => reply(answer, BUSY, ""),
                    }
                }
                Some(AdminRequest::Passkey(value)) if classic.is_busy() => {
                    let taken = classic.passkey(Some(value), classic_out!(now));
                    reply(answer, if taken { OK } else { REFUSED }, "");
                }
                Some(AdminRequest::Confirm(same)) if classic.is_busy() => {
                    let taken = classic.confirm(same, classic_out!(now));
                    reply(answer, if taken { OK } else { REFUSED }, "");
                }
                Some(AdminRequest::Passkey(value)) => {
                    let taken = central.passkey(Some(value), &mut random, out!(now));
                    reply(answer, if taken { OK } else { REFUSED }, "");
                }
                Some(AdminRequest::Confirm(same)) => {
                    let taken = central.confirm(same, out!(now));
                    reply(answer, if taken { OK } else { REFUSED }, "");
                }
                Some(AdminRequest::Cancel) => {
                    central.cancel(out!(now));
                    classic.cancel(classic_out!(now));
                    reply(answer, OK, "");
                }
                Some(AdminRequest::Forget(Some(peer))) => {
                    let classic_forgotten = !peer.random && classic.forget(&bluetooth::Address(peer.bytes));
                    if classic_forgotten {
                        keyboards.keep_descriptor(bluetooth::Address(peer.bytes), None);
                    }
                    if central.forget(&peer) | classic_forgotten {
                        reply(answer, OK, "forgotten\n");
                    } else {
                        reply(answer, FAILED, "no bond with that device\n");
                    }
                }
                other => {
                    keep_bonds(&central, &classic, bonds);
                    answer_admin_idle(other, answer, bonds);
                }
            }
            keep_bonds(&central, &classic, bonds);
        }
        // Requests.
        while let Some((request, answer)) = next_request(requests.plain) {
            busy = true;
            match request {
                Some(proto::Request::Scan(_)) if search.is_some() => reply(answer, BUSY, ""),
                Some(proto::Request::Scan(proto::Scan { seconds })) => {
                    let seconds = if (1..=30).contains(&seconds) { seconds } else { 10 };
                    *found = [None; FOUND];
                    // Inquiry in units of 1.28 s, within the search; what
                    // is left of it at the end is cancelled.
                    let units = (u16::from(seconds) * 100 / 128).max(1) as u8;
                    // The scanner is the search's while it runs.
                    central.pause(true, out!(now));
                    match controller.scan(units) {
                        Ok(()) => search = Some(Search { answer, end: taaj::ticks() + u64::from(seconds) * 100 }),
                        Err(why) => {
                            central.pause(false, out!(now));
                            reply(answer, FAILED, &failure_text(why));
                        }
                    }
                }
                other => answer_common(other, answer, radios, found),
            }
        }
        // A search's end.
        if search.as_ref().is_some_and(|s| taaj::ticks() >= s.end) {
            let running = search.take().unwrap();
            match controller.stop_scan() {
                Ok(()) => reply(running.answer, OK, &devices_text(found)),
                Err(why) => reply(running.answer, FAILED, &failure_text(why)),
            }
            central.pause(false, out!(now));
            println!("[btd] radio {radio}: a search found {} devices", found.iter().flatten().count());
            busy = true;
        }
        if busy {
            continue;
        }
        // Nothing to do: wait for the link, a ping, a request, or the
        // next deadline.
        let (some, length, pings_at) = controller.transport().channel.waiting(requests);
        let mut waiting = [some[0]; 5];
        waiting[..length].copy_from_slice(&some[..length]);
        let length = match speakers.card {
            Some(card) => {
                waiting[length] = card;
                length + 1
            }
            None => length,
        };
        let mut deadline = search.as_ref().map_or(next_tick, |s| s.end.min(next_tick));
        // A headset playing: each tick, for its pace.
        if speakers.playing() {
            deadline = deadline.min(now + 1);
        }
        if let Some(at) = repeat_at {
            deadline = deadline.min(at);
        }
        if keyboards.keys.as_ref().is_some_and(|k| k.waiting()) {
            deadline = deadline.min(now + 1);
        }
        match taaj::object_wait_until(&waiting[..length], deadline) {
            Ok(Some(n)) if Some(n) == pings_at => controller.transport().channel.answer_pings(),
            Ok(_) => {}
            // One of them closed: init's pings or requests (the system
            // going down), or the link - which the next look at it finds.
            // Only the link is waited on from then on.
            Err(_) if controller.transport().channel.pings.is_some() || requests.plain.is_some() || requests.admin.is_some() || speakers.card.is_some() => {
                controller.transport().channel.pings = None;
                requests = Requests { plain: None, admin: None };
                speakers.card = None;
            }
            Err(_) => break Ending::Gone,
        }
    };
    if let Some(running) = search.take() {
        reply(running.answer, FAILED, "the radio is gone\n");
    }
    reply(pairing.take(), FAILED, "the radio is gone\n");
    for handle in keyboards.boards.iter().flatten().map(|b| b.handle).collect::<alloc::vec::Vec<_>>() {
        keyboards.end(handle, &mut engine);
    }
    speakers.end_all();
    keep_bonds(&central, &classic, bonds);
    let (acl_dropped, dropped, events_dropped) = (controller.transport().acl_dropped, controller.transport().dropped, controller.events_dropped);
    if acl_dropped > 0 || dropped > 0 || events_dropped > 0 {
        println!("[btd] radio {radio}: dropped {acl_dropped} ACL packets, {dropped} messages for others, {events_dropped} events");
    }
    let counts = engine.counts;
    if counts != Default::default() {
        println!("[btd] radio {radio}: L2CAP {counts:?}");
    }
    ending
}

fn main() -> i64 {
    let Some(channel) = taaj::startup_handle(0) else {
        println!("[btd] started without its link to usbbt");
        return 1;
    };
    let mut link = Link { channel, pings: taaj::startup_handle(1), closed: false };
    let requests = Requests { plain: taaj::startup_handle(2), admin: taaj::startup_handle(3) };
    // Keyboards' keys (bt-hogp-1, bt-classic-hid-1): bytes to the shell, codes to the
    // display, as every keyboard driver's.
    let mut keys = taaj::startup_handle(4).map(|bytes| keys::Out::new("btd", abi::display::KEY_FROM_BLUETOOTH, bytes, taaj::startup_handle(5)));
    // What a life before this one left held down is up (K285), as kbd,
    // hid and usbhid say as they start: a btd that ended with a
    // Bluetooth keyboard's key down took that key's up with it, and the
    // display would repeat the key for ever. A link or radio lost while
    // btd runs needs none of this: `Keyboards::end` says each held key
    // up then.
    if let Some(keys) = keys.as_mut() {
        keys.keys_up();
    }
    let mut keyboards = Keyboards { boards: [const { None }; KEYBOARDS], keys, refused: [None; KEYBOARDS], back: None, descriptors: [const { None }; KEYBOARDS] };
    // The headsets' card (k219-a2dp-1).
    let mut speakers = Speakers::new(taaj::startup_handle(7));
    if requests.plain.is_none() {
        println!("[btd] started without \"bluetooth\": no requests are taken");
    }
    if requests.admin.is_none() {
        println!("[btd] started without \"bluetooth.admin\": no pairing is taken");
    }
    // The bonds, kept for the run across radios' drives, and across
    // boots (bt-keyring-1): read now if the ring is unlocked, else once
    // it is.
    // btd's names (handle 6): the bonds' file service and keyring, and the
    // firmware's files (k219-firmware-1).
    let names = taaj::startup_handle(6);
    let mut bonds = Bonds { le: [None; le::BONDS], classic: [None; classic::BONDS], kept: Keeping::new(names) };
    take_kept(&mut bonds, taaj::ticks());
    // Whatever usbbt knows, it announces again.
    let nonce = (taaj::ticks() as u32) | 1;
    if !link.send(&link::Message::Hello { nonce }) {
        println!("[btd] usbbt is not there");
        return 2;
    }
    let mut radios = Radios([None; RADIOS]);
    let mut found: [Option<Found>; FOUND] = [None; FOUND];
    loop {
        if let Some(next) = radios.next_waiting() {
            println!("[btd] radio {} (port {}, {:04x}:{:04x}): starting it", next.radio, next.place, next.vendor, next.product);
            if let Some(r) = radios.get(next.radio) {
                r.state = State::Driven;
            }
            let mut host = Host::new(link, next.radio);
            load_firmware(&mut host, &next, names);
            let ending = drive(&mut host, &mut radios, &mut found, requests, &mut bonds, &mut keyboards, &mut speakers);
            if let (Ending::Failed, Some(r)) = (ending, radios.get(next.radio)) {
                r.state = State::Failed;
            }
            // What came meanwhile that the drive did not read.
            while let Some(message) = host.next_kept() {
                radios.note(message);
            }
            link = host.channel;
            continue;
        }
        if link.closed {
            return 0;
        }
        // No radio driven: the link's messages, and requests.
        let mut busy = false;
        while let Some(message) = link.receive() {
            busy = true;
            radios.note(message);
        }
        while let Some((request, answer)) = next_request(requests.plain) {
            busy = true;
            answer_common(request, answer, &radios, &found);
        }
        while let Some((request, answer)) = next_admin(requests.admin) {
            busy = true;
            answer_admin_idle(request, answer, &mut bonds);
            bonds.kept.store(&bonds.le, &bonds.classic, taaj::ticks());
        }
        busy |= speakers.idle();
        if bonds.kept.due(taaj::ticks()) {
            busy = take_kept(&mut bonds, taaj::ticks()) || busy;
        }
        if busy {
            continue;
        }
        // Also keyd's answer to the bonds' wait (bt-keyring-1), and the
        // time a failed read of them is tried again.
        let (some, length, pings_at) = link.waiting(requests);
        let mut waiting = [some[0]; 6];
        waiting[..length].copy_from_slice(&some[..length]);
        let length = match bonds.kept.waiting_on() {
            Some(answer) => {
                waiting[length] = answer;
                length + 1
            }
            None => length,
        };
        let length = match speakers.card {
            Some(card) => {
                waiting[length] = card;
                length + 1
            }
            None => length,
        };
        match taaj::object_wait_until(&waiting[..length], bonds.kept.again_at().unwrap_or(u64::MAX)) {
            Ok(Some(n)) if Some(n) == pings_at => link.answer_pings(),
            Ok(_) => {}
            Err(error) => {
                // keyd's answer to the bonds' wait, or keyd gone with it:
                // not btd's end (`due` says which, and asks again later).
                let had = bonds.kept.waiting_on().is_some();
                let now = taaj::ticks();
                let ready = had && bonds.kept.due(now);
                if ready {
                    take_kept(&mut bonds, now);
                } else if !had || bonds.kept.waiting_on().is_some() {
                    return if error == Error::PeerClosed { 0 } else { 3 };
                }
            }
        }
    }
}
