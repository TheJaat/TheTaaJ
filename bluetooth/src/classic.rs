//! The classic (BR/EDR) links this host makes, and their security
//! (bt-classic-1, K219): Secure Simple Pairing with Secure Connections
//! only, run by the controller and answered here.
//!
//! As LE's `le::Central`, the host connects out only to the device the
//! user names (`connect`); connections asked of it stay refused
//! (`policy`). On the link it asks for authentication; the controller
//! then asks the host, in turn:
//!
//! - **the link key** (Link Key Request): the bond's, if the device has
//!   one; otherwise none, and the controller pairs;
//! - **this host's I/O capability**: DisplayYesNo, MITM protection
//!   required, dedicated bonding - so a keyboard (KeyboardOnly) is paired
//!   by Passkey Entry (this host shows six digits, `Do::Show`, the user
//!   types them on the keyboard), a device with a display by Numeric
//!   Comparison (`Do::Compare`, the user answers `confirm`), and one with
//!   neither by Just Works, which no profile that needs `Authenticated`
//!   takes;
//! - the user's answer, if a passkey is asked of this side (`Do::Ask`).
//!
//! The pairing gives a link key (Link Key Notification). **Only a Secure
//! Connections key is kept**: type 8 (authenticated, P-256) or 7 (Just
//! Works, P-256). Any other - P-192 (4, 5), a legacy combination key (0),
//! a debug key (3) - means the radio or the device fell back from Secure
//! Connections; the link is closed and the key forgotten, never kept. The
//! link is then encrypted, and **must be AES-CCM** (Encryption Change's
//! "enabled" 2, what Secure Connections gives), **with a key of 16
//! bytes** (Read Encryption Key Size): a smaller one is what the KNOB
//! attack (CVE-2019-9506) makes a man in the middle agree to. Only then
//! is the link secure (`Do::Security`: `Authenticated` for a type 8 key,
//! `Encrypted` for 7) and the bond kept (`Do::Paired`, or `Do::Secured`
//! for a bond's link).
//!
//! A bond whose key the device no longer has fails authentication; the
//! link is closed and the bond kept (only the user forgets one), as on LE.
//!
//! **A bonded device that comes back** (bt-classic-again-1): a keyboard
//! that slept, or was turned off and on, pages this host, which page
//! scans while any classic bond exists. Its Connection Request is taken
//! only if the address has a bond, its class of device is a peripheral
//! or audio (a headset turned on pages its host too: k219-reconnect-1),
//! nothing else is being connected or paired, and its wait (below) is
//! over; this host stays the peripheral (`ROLE_STAY_PERIPHERAL`). The
//! device then authenticates: the bond's key is given (Link Key Request
//! Reply), and the device starts encryption, which the controller does
//! only on a link the key authenticated. If the device asks for neither
//! within `AUTH_WAIT_MS`, this host asks for authentication itself, as on
//! a link it made. From there it is as on a link out: AES-CCM and a
//! 16-byte key, then `Do::Secured`. A device that asks to pair instead
//! (it lost its key) is refused ("pairing not allowed") and closed; the
//! bond is kept: never a pairing the user did not ask for. A reconnection
//! that fails makes the device wait `RETRY_FIRST_MS` before the next is
//! taken, then twice as long each time, up to `RETRY_MAX_MS`; a success
//! starts it over. A busy host, or a device still waiting, is rejected
//! with "limited resources" (0x0D). An address without a bond is not
//! taken here: `policy` rejects it at once, and nothing is kept for it.
//!
//! **The class of device** (k219-reconnect-1): what a device is - a
//! keyboard, a headset - decides which profile btd runs on its link, so
//! it is kept with the bond (`Bond::class`, bond format 3) and said with
//! `Do::Paired` and `Do::Secured`. It is the class the caller gave
//! (`connect_with_class`: what a search found), or the one a device's
//! own Connection Request carries; a bond's link with neither says the
//! bond's. A bond's class is updated only once its link is secure with
//! the bond's key (the device is the one bonded), and only by a class
//! known (not 0).
//!
//! Every pairing event for an address this host is not pairing with is
//! not taken here (`on_event` says false): `policy` refuses it.
//!
//! Nothing here does I/O: HCI commands come out through `out`; time in
//! milliseconds comes in.

use crate::l2cap::Security;
use crate::smp::Secret;
use crate::{ev, op, Address, Event};

/// Bonds kept at once.
pub const BONDS: usize = 8;
/// How long a connection, or a pairing step, may take.
pub const TIMEOUT_MS: u64 = 30_000;
/// The key size a link must have.
pub const KEY_SIZE: u8 = 16;
/// Disconnect's reasons: authentication failure; "remote user
/// terminated".
pub const AUTHENTICATION_FAILURE: u8 = 0x05;
pub const TERMINATED: u8 = 0x13;
/// Link key types (Link Key Notification).
pub const KEY_UNAUTHENTICATED_P256: u8 = 7;
pub const KEY_AUTHENTICATED_P256: u8 = 8;
/// I/O capabilities (HCI's, not SMP's: there is no KeyboardDisplay).
pub mod io {
    pub const DISPLAY_ONLY: u8 = 0;
    pub const DISPLAY_YES_NO: u8 = 1;
    pub const KEYBOARD_ONLY: u8 = 2;
    pub const NO_INPUT_NO_OUTPUT: u8 = 3;
}
/// Authentication requirements: MITM protection required, dedicated
/// bonding.
pub const AUTH_MITM_DEDICATED_BONDING: u8 = 0x03;
/// Encryption Change's "enabled" for AES-CCM (Secure Connections).
pub const AES_CCM: u8 = 2;
/// Create Connection's packet types: DM1, DH1, DM3, DH3, DM5, DH5.
const PACKET_TYPES: u16 = 0xCC18;
/// The largest passkey.
pub const PASSKEY_MAX: u32 = 999_999;
/// A bonded device that connected to this host: how long it has to
/// authenticate itself before this host asks.
pub const AUTH_WAIT_MS: u64 = 2_000;
/// The waits after a failed reconnection (as LE's, `le::RETRY_*`).
pub const RETRY_FIRST_MS: u64 = 5_000;
pub const RETRY_MAX_MS: u64 = 300_000;
/// Accept Connection Request's role: stay the peripheral. A keyboard
/// needs nothing of this host as its central, and a role switch is one
/// more step that may fail (a device may refuse it).
pub const ROLE_STAY_PERIPHERAL: u8 = 0x01;
/// Reject Connection Request's reason for a bonded device that must wait
/// (this host busy, or its wait not over): "limited resources".
pub const LIMITED_RESOURCES: u8 = 0x0D;
/// The major device class "peripheral" (keyboards, mice), bits 12-8 of
/// the class of device.
pub const MAJOR_PERIPHERAL: u32 = 0x05;
/// The major device class "audio/video" (headsets, headphones,
/// speakers): a bonded one's page is taken too (k219-reconnect-1).
pub const MAJOR_AUDIO: u32 = 0x04;

/// A class of device's major class (bits 12-8).
pub const fn major(class: u32) -> u32 {
    (class >> 8) & 0x1F
}

/// A bond: the device and the key pairing gave it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bond {
    pub peer: Address,
    pub key: Secret,
    /// A type 8 key: protected against a man in the middle.
    pub authenticated: bool,
    /// Its class of device (24 bits: what it is, a keyboard or a
    /// headset), as a search or its own page said it; 0 not known (a
    /// bond kept by bond format 2, before k219-reconnect-1).
    pub class: u32,
}

/// Why a device, or its link, did not get there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// A connection is being made, or the device has a link.
    Busy,
    /// The controller did not make the connection: its status.
    NotConnected(u8),
    TimedOut,
    Cancelled,
    /// Pairing failed (the controller's status: 0x05 a wrong passkey or
    /// a "no" on one side, 0x06 the device lost its key, ...).
    Pairing(u8),
    /// Not Secure Connections: the link key's type.
    NotSecureConnections(u8),
    /// The link's encryption was refused, is not AES-CCM, or is gone.
    Encryption,
    /// The key is shorter than `KEY_SIZE`: its size.
    KeySize(u8),
    LinkLost,
}

/// What the host must do, or say.
#[derive(Debug, PartialEq, Eq)]
pub enum Do<'a> {
    /// An HCI command.
    Command { opcode: u16, parameters: &'a [u8] },
    /// The link's security, for L2CAP's channels.
    Security { handle: u16, security: Security },
    /// Show the user six digits to type on the device.
    Show(u32),
    /// Ask the user for the six digits the device shows (`passkey`).
    Ask,
    /// Ask whether the device shows these six digits (`confirm`).
    Compare(u32),
    Connected { handle: u16, peer: Address },
    /// A bonded device connected to this host: being secured with its
    /// bond (bt-classic-again-1).
    Back { handle: u16, peer: Address },
    /// Paired, the link secure, the bond kept. `class`: the device's
    /// class of device, 0 if not known.
    Paired { handle: u16, peer: Address, authenticated: bool, class: u32 },
    /// A bond's link secure with its key. `class`: as for `Paired` (the
    /// link's, else the bond's).
    Secured { handle: u16, peer: Address, authenticated: bool, class: u32 },
    Failed { peer: Address, why: Why },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// Create Connection sent.
    Connecting,
    /// Authentication Requested sent; the controller asks for the key,
    /// or pairs.
    Authenticating,
    /// Waiting for the user: the digits shown, a passkey asked, or a
    /// comparison asked.
    Showing,
    Asking,
    Comparing,
    /// Set Connection Encryption sent.
    Encrypting,
    /// Read Encryption Key Size sent.
    Sizing,
    /// Being closed (a failure said).
    Closing,
}

/// The one device being connected, paired or secured.
struct Current {
    peer: Address,
    handle: Option<u16>,
    step: Step,
    deadline: u64,
    /// The bond it has (a key given to the controller), or the key this
    /// pairing gave, and whether it is authenticated.
    key: Option<(Secret, bool)>,
    /// Whether the key is a bond's (not this pairing's).
    bonded: bool,
    /// The device's I/O capability (IO Capability Response).
    peer_io: Option<u8>,
    cancelled: Option<Why>,
    /// The device connected to this host (a bonded one, back), and
    /// whether this host has asked for authentication on it.
    incoming: bool,
    asked: bool,
    /// Its class of device: the caller's (a search's) or its Connection
    /// Request's; 0 not known.
    class: u32,
}

pub struct Pairer {
    current: Option<Current>,
    bonds: [Option<Bond>; BONDS],
    /// Bonded devices whose reconnection failed: the failures, and until
    /// when the next is rejected.
    again: [Option<(Address, u8, u64)>; BONDS],
    now: u64,
}

impl Default for Pairer {
    fn default() -> Self {
        Self::new()
    }
}

fn u16_at(p: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*p.get(at)?, *p.get(at + 1)?]))
}

fn address_at(p: &[u8], at: usize) -> Option<Address> {
    Some(Address::from(p.get(at..at + 6)?))
}

fn command(opcode: u16, parameters: &[u8], out: &mut dyn FnMut(Do)) {
    out(Do::Command { opcode, parameters });
}

/// A command whose parameters are an address and then `rest`.
fn to(opcode: u16, peer: &Address, rest: &[u8], out: &mut dyn FnMut(Do)) {
    let mut p = [0u8; 6 + 16];
    p[..6].copy_from_slice(&peer.0);
    p[6..6 + rest.len()].copy_from_slice(rest);
    command(opcode, &p[..6 + rest.len()], out);
    wipe(&mut p);
}

fn wipe(bytes: &mut [u8]) {
    for byte in bytes.iter_mut() {
        // SAFETY: `byte` is a valid, aligned &mut u8; a volatile write
        // keeps the compiler from dropping the wipe of a key's copy.
        unsafe { core::ptr::write_volatile(byte, 0) };
    }
}

impl Pairer {
    pub const fn new() -> Pairer {
        Pairer { current: None, bonds: [None; BONDS], again: [None; BONDS], now: 0 }
    }

    /// Connect to `peer` (Create Connection), to pair with it or use its
    /// bond; its class of device not known.
    pub fn connect(&mut self, peer: Address, now: u64, out: &mut dyn FnMut(Do)) -> Result<(), Why> {
        self.connect_with_class(peer, 0, now, out)
    }

    /// `connect`, with the class of device a search found for `peer` (0
    /// none): kept with a bond this pairing makes, said with
    /// `Do::Paired` and `Do::Secured`.
    pub fn connect_with_class(&mut self, peer: Address, class: u32, now: u64, out: &mut dyn FnMut(Do)) -> Result<(), Why> {
        self.now = now;
        if self.current.is_some() {
            return Err(Why::Busy);
        }
        let mut p = [0u8; 13];
        p[..6].copy_from_slice(&peer.0);
        p[6..8].copy_from_slice(&PACKET_TYPES.to_le_bytes());
        // Page scan repetition mode R1, reserved, no clock offset known,
        // a role switch allowed.
        p[8] = 1;
        p[12] = 1;
        command(op::CREATE_CONNECTION, &p, out);
        self.current = Some(Current { peer, handle: None, step: Step::Connecting, deadline: now + TIMEOUT_MS, key: None, bonded: false, peer_io: None, cancelled: None, incoming: false, asked: false, class: class & 0xFF_FFFF });
        Ok(())
    }

    /// Whether a device is being connected, paired or secured.
    pub fn is_busy(&self) -> bool {
        self.current.is_some()
    }

    /// The user gives up.
    pub fn cancel(&mut self, out: &mut dyn FnMut(Do)) {
        self.give_up(Why::Cancelled, out);
    }

    fn give_up(&mut self, why: Why, out: &mut dyn FnMut(Do)) {
        let Some(current) = self.current.as_mut() else { return };
        match (current.step, current.handle) {
            // A device's connection to this host not up in time: there
            // is nothing to cancel.
            (Step::Connecting, None) if current.incoming => {
                let peer = current.peer;
                self.current = None;
                self.wait_longer(&peer);
                out(Do::Failed { peer, why });
            }
            (Step::Connecting, _) => {
                if current.cancelled.is_none() {
                    current.cancelled = Some(why);
                    let peer = current.peer;
                    to(op::CREATE_CONNECTION_CANCEL, &peer, &[], out);
                }
            }
            (Step::Closing, _) | (_, None) => {}
            (_, Some(_)) => self.close(why, out),
        }
    }

    /// Whether a classic link that is up is the one asked for (this
    /// host's to keep); the caller closes one it does not keep.
    pub fn accepts(&self, address: &Address) -> bool {
        self.current.as_ref().is_some_and(|c| c.step == Step::Connecting && c.handle.is_none() && c.peer == *address)
    }

    /// The link asked for is up (after L2CAP has it): authentication
    /// asked for.
    pub fn start(&mut self, handle: u16, address: &Address, now: u64, out: &mut dyn FnMut(Do)) {
        self.now = now;
        let Some(current) = self.current.as_mut().filter(|c| c.step == Step::Connecting && c.peer == *address) else { return };
        current.handle = Some(handle);
        current.deadline = now + TIMEOUT_MS;
        if let Some(why) = current.cancelled {
            // Cancelled too late: up anyway, and closed.
            return self.close(why, out);
        }
        current.step = Step::Authenticating;
        if current.incoming {
            // The device authenticates (it made the link); asked for here
            // only if it does not (`tick`).
            current.deadline = now + AUTH_WAIT_MS;
            out(Do::Back { handle, peer: *address });
            return;
        }
        out(Do::Connected { handle, peer: *address });
        command(op::AUTHENTICATION_REQUESTED, &handle.to_le_bytes(), out);
    }

    /// The controller did not make the connection asked for (Connection
    /// Complete's, or Create Connection's Command Status, status).
    pub fn connect_failed(&mut self, address: &Address, status: u8, out: &mut dyn FnMut(Do)) {
        if self.current.as_ref().is_some_and(|c| c.step == Step::Connecting && c.handle.is_none() && c.peer == *address) {
            let current = self.current.take().unwrap();
            if current.incoming {
                self.wait_longer(&current.peer);
            }
            out(Do::Failed { peer: current.peer, why: current.cancelled.unwrap_or(Why::NotConnected(status)) });
        }
    }

    /// The link being paired: its handle, if `address` is its device.
    fn ours(&self, address: Option<Address>) -> bool {
        let Some(address) = address else { return false };
        self.current.as_ref().is_some_and(|c| c.handle.is_some() && c.peer == address && c.step != Step::Closing)
    }

    fn bond_of(&self, address: &Address) -> Option<usize> {
        self.bonds.iter().position(|b| b.as_ref().is_some_and(|b| b.peer == *address))
    }

    /// An event of Secure Simple Pairing's, or an answer to a command
    /// sent here. True if it was for the device being paired (answered
    /// here); false: not this host's to answer, for `policy` (which
    /// refuses it).
    pub fn on_event(&mut self, event: &Event, now: u64, out: &mut dyn FnMut(Do)) -> bool {
        self.now = now;
        let p = event.parameters;
        match event.code {
            // Address, class of device, link type (1: ACL): a device pages
            // this host. Only a bonded peripheral's or audio device's is
            // taken here.
            ev::CONNECTION_REQUEST if p.len() >= 10 && p[9] == 1 => {
                let peer = address_at(p, 0).unwrap();
                let class = u32::from_le_bytes([p[6], p[7], p[8], 0]);
                if self.bond_of(&peer).is_none() || !matches!(major(class), MAJOR_PERIPHERAL | MAJOR_AUDIO) {
                    return false;
                }
                if self.current.is_some() || now < self.wait_of(&peer).map_or(0, |(_, until)| until) {
                    to(op::REJECT_CONNECTION_REQUEST, &peer, &[LIMITED_RESOURCES], out);
                    return true;
                }
                to(op::ACCEPT_CONNECTION_REQUEST, &peer, &[ROLE_STAY_PERIPHERAL], out);
                self.current = Some(Current { peer, handle: None, step: Step::Connecting, deadline: now + TIMEOUT_MS, key: None, bonded: true, peer_io: None, cancelled: None, incoming: true, asked: false, class });
                true
            }
            ev::LINK_KEY_REQUEST if self.ours(address_at(p, 0)) => {
                let peer = address_at(p, 0).unwrap();
                match self.bond_of(&peer).and_then(|at| self.bonds[at]) {
                    Some(bond) => {
                        if let Some(current) = self.current.as_mut() {
                            current.key = Some((bond.key, bond.authenticated));
                            current.bonded = true;
                        }
                        to(op::LINK_KEY_REQUEST_REPLY, &peer, &bond.key.0, out);
                    }
                    None => to(op::LINK_KEY_REQUEST_NEGATIVE_REPLY, &peer, &[], out),
                }
                true
            }
            ev::IO_CAPABILITY_REQUEST if self.ours(address_at(p, 0)) => {
                let peer = address_at(p, 0).unwrap();
                // A bond's link pairs only if its key was refused, which
                // fails authentication first: a pairing asked for then
                // is refused (a device must not make the host pair again
                // by saying it lost its key).
                if self.current.as_ref().is_some_and(|c| c.bonded) {
                    to(op::IO_CAPABILITY_REQUEST_NEGATIVE_REPLY, &peer, &[crate::policy::PAIRING_NOT_ALLOWED], out);
                    // A device back that asks to pair: no Authentication
                    // Complete follows here (the device asked), so it is
                    // closed now; the bond is kept.
                    if self.current.as_ref().is_some_and(|c| c.incoming) {
                        self.close(Why::Pairing(crate::policy::PAIRING_NOT_ALLOWED), out);
                    }
                    return true;
                }
                to(op::IO_CAPABILITY_REQUEST_REPLY, &peer, &[io::DISPLAY_YES_NO, 0, AUTH_MITM_DEDICATED_BONDING], out);
                true
            }
            // Address, the device's capability, OOB, its requirements.
            ev::IO_CAPABILITY_RESPONSE if self.ours(address_at(p, 0)) => {
                if let Some(current) = self.current.as_mut() {
                    current.peer_io = p.get(6).copied();
                }
                true
            }
            ev::USER_CONFIRMATION_REQUEST if self.ours(address_at(p, 0)) => {
                let value = p.get(6..10).map_or(0, |v| u32::from_le_bytes([v[0], v[1], v[2], v[3]]));
                let Some(current) = self.current.as_mut() else { return true };
                if current.peer_io == Some(io::NO_INPUT_NO_OUTPUT) {
                    // Just Works (the device can neither show nor take
                    // digits): asked as a comparison, with digits nothing
                    // shows. The user chose this device (`connect`), so
                    // it is agreed to; its key is type 7 - `Encrypted`,
                    // which no keyboard is taken with.
                    let peer = current.peer;
                    to(op::USER_CONFIRMATION_REQUEST_REPLY, &peer, &[], out);
                    return true;
                }
                current.step = Step::Comparing;
                current.deadline = now + TIMEOUT_MS;
                out(Do::Compare(value.min(PASSKEY_MAX)));
                true
            }
            ev::USER_PASSKEY_NOTIFICATION if self.ours(address_at(p, 0)) => {
                let value = p.get(6..10).map_or(0, |v| u32::from_le_bytes([v[0], v[1], v[2], v[3]]));
                if let Some(current) = self.current.as_mut() {
                    current.step = Step::Showing;
                    current.deadline = now + TIMEOUT_MS;
                }
                out(Do::Show(value.min(PASSKEY_MAX)));
                true
            }
            ev::USER_PASSKEY_REQUEST if self.ours(address_at(p, 0)) => {
                if let Some(current) = self.current.as_mut() {
                    current.step = Step::Asking;
                    current.deadline = now + TIMEOUT_MS;
                }
                out(Do::Ask);
                true
            }
            // Status, address: a failure is said again by Authentication
            // Complete, which ends it.
            ev::SIMPLE_PAIRING_COMPLETE if self.ours(address_at(p, 1)) => true,
            // Address, key, type.
            ev::LINK_KEY_NOTIFICATION if self.ours(address_at(p, 0)) && p.len() >= 23 => {
                let kind = p[22];
                // A device back is never paired: a key from a pairing
                // nobody here agreed to.
                if self.current.as_ref().is_some_and(|c| c.incoming) {
                    self.close(Why::Pairing(0), out);
                    return true;
                }
                let mut key = [0u8; 16];
                key.copy_from_slice(&p[6..22]);
                if kind == KEY_AUTHENTICATED_P256 || kind == KEY_UNAUTHENTICATED_P256 {
                    if let Some(current) = self.current.as_mut() {
                        current.key = Some((Secret(key), kind == KEY_AUTHENTICATED_P256));
                        current.bonded = false;
                    }
                } else {
                    self.close(Why::NotSecureConnections(kind), out);
                }
                wipe(&mut key);
                true
            }
            // Status, handle.
            ev::AUTHENTICATION_COMPLETE if p.len() >= 3 => {
                let handle = u16_at(p, 1).unwrap_or(0) & 0x0FFF;
                let Some(current) = self.current.as_mut().filter(|c| c.handle == Some(handle) && c.step != Step::Closing) else { return false };
                match (p[0], current.key) {
                    (0, Some(_)) => {
                        current.step = Step::Encrypting;
                        current.deadline = now + TIMEOUT_MS;
                        command(op::SET_CONNECTION_ENCRYPTION, &[handle as u8, (handle >> 8) as u8, 1], out);
                    }
                    // Authenticated with no key kept here: never (a
                    // controller that kept one of its own).
                    (0, None) => self.close(Why::Pairing(0), out),
                    (status, _) => {
                        // A bond's key refused (0x06, the device lost its
                        // key): the bond is kept.
                        if let Some(current) = self.current.as_mut() {
                            current.key = None;
                        }
                        self.close(Why::Pairing(status), out)
                    }
                }
                true
            }
            // Read Encryption Key Size: status, handle, size.
            ev::COMMAND_COMPLETE => {
                let Some((op::READ_ENCRYPTION_KEY_SIZE, status, answer)) = event.command_complete() else { return false };
                let handle = u16_at(answer, 0).map(|h| h & 0x0FFF);
                if !self.current.as_ref().is_some_and(|c| c.step == Step::Sizing && c.handle == handle) {
                    return false;
                }
                match (status, answer.get(2).copied()) {
                    (0, Some(KEY_SIZE)) => self.secure(out),
                    (0, Some(size)) => self.close(Why::KeySize(size), out),
                    _ => self.close(Why::KeySize(0), out),
                }
                true
            }
            // Create Connection refused at once.
            ev::COMMAND_STATUS => match event.command_status() {
                Some((opcode @ (op::CREATE_CONNECTION | op::ACCEPT_CONNECTION_REQUEST), status)) if status != 0 => {
                    let incoming = opcode == op::ACCEPT_CONNECTION_REQUEST;
                    if let Some(peer) = self.current.as_ref().filter(|c| c.step == Step::Connecting && c.handle.is_none() && c.incoming == incoming).map(|c| c.peer) {
                        self.connect_failed(&peer, status, out);
                        return true;
                    }
                    false
                }
                _ => false,
            },
            _ => false,
        }
    }

    /// The user's six digits (after `Do::Ask`), or None: given up.
    pub fn passkey(&mut self, typed: Option<u32>, out: &mut dyn FnMut(Do)) -> bool {
        let Some(current) = self.current.as_mut().filter(|c| c.step == Step::Asking) else { return false };
        let peer = current.peer;
        current.step = Step::Authenticating;
        match typed.filter(|&v| v <= PASSKEY_MAX) {
            Some(value) => to(op::USER_PASSKEY_REQUEST_REPLY, &peer, &value.to_le_bytes(), out),
            None => to(op::USER_PASSKEY_REQUEST_NEGATIVE_REPLY, &peer, &[], out),
        }
        true
    }

    /// The user's answer to `Do::Compare`.
    pub fn confirm(&mut self, same: bool, out: &mut dyn FnMut(Do)) -> bool {
        let Some(current) = self.current.as_mut().filter(|c| c.step == Step::Comparing) else { return false };
        let peer = current.peer;
        current.step = Step::Authenticating;
        let opcode = if same { op::USER_CONFIRMATION_REQUEST_REPLY } else { op::USER_CONFIRMATION_REQUEST_NEGATIVE_REPLY };
        to(opcode, &peer, &[], out);
        true
    }

    /// The link's encryption changed. `enabled`: Encryption Change's
    /// value (0 off, 1 E0, 2 AES-CCM). Not for a key refresh, which says
    /// no mode. Once a link is secure the pairer no longer has it: the
    /// caller drops a secure link whose encryption is not AES-CCM.
    pub fn encryption(&mut self, handle: u16, status: u8, enabled: u8, out: &mut dyn FnMut(Do)) {
        let Some(current) = self.current.as_mut().filter(|c| c.handle == Some(handle) && c.step != Step::Closing) else { return };
        // Anything but AES-CCM on, at any step - off, a failure, or E0
        // (a downgrade, even after AES-CCM was said) - closes the link.
        if status != 0 || enabled != AES_CCM {
            return self.close(Why::Encryption, out);
        }
        // A device back starts encryption itself, after the key was
        // given: the controller encrypts only a link that key
        // authenticated.
        let theirs = current.incoming && current.step == Step::Authenticating && current.key.is_some();
        if current.step != Step::Encrypting && !theirs {
            // Said again (the controller repeating itself): nothing new.
            return;
        }
        current.step = Step::Sizing;
        current.deadline = self.now + TIMEOUT_MS;
        command(op::READ_ENCRYPTION_KEY_SIZE, &handle.to_le_bytes(), out);
    }

    /// Encrypted with a whole key: secure, and the bond kept.
    fn secure(&mut self, out: &mut dyn FnMut(Do)) {
        let Some(current) = self.current.take() else { return };
        let (Some(handle), Some((key, authenticated))) = (current.handle, current.key) else { return };
        let security = if authenticated { Security::Authenticated } else { Security::Encrypted };
        out(Do::Security { handle, security });
        let peer = current.peer;
        if current.bonded {
            if current.incoming {
                self.again.iter_mut().filter(|a| a.is_some_and(|(p, _, _)| p == peer)).for_each(|a| *a = None);
            }
            // Secure with the bond's key: the device is the one bonded,
            // and a class known now is kept with its bond.
            let mut class = current.class;
            if let Some(bond) = self.bond_of(&peer).and_then(|at| self.bonds[at].as_mut()) {
                if class == 0 {
                    class = bond.class;
                } else {
                    bond.class = class;
                }
            }
            out(Do::Secured { handle, peer, authenticated, class });
        } else {
            let class = current.class;
            self.keep(Bond { peer, key, authenticated, class });
            out(Do::Paired { handle, peer, authenticated, class });
        }
    }

    fn keep(&mut self, bond: Bond) {
        match self.bond_of(&bond.peer).or_else(|| self.bonds.iter().position(Option::is_none)) {
            Some(at) => self.bonds[at] = Some(bond),
            None => {
                self.bonds.rotate_left(1);
                self.bonds[BONDS - 1] = Some(bond);
            }
        }
    }

    /// The link being paired closed for `why`: its security none, the
    /// link disconnected, the failure said. A key this pairing gave is
    /// forgotten; a bond is kept.
    fn close(&mut self, why: Why, out: &mut dyn FnMut(Do)) {
        let Some(current) = self.current.as_mut() else { return };
        if current.step == Step::Closing {
            return;
        }
        current.step = Step::Closing;
        current.key = None;
        let (peer, handle, incoming) = (current.peer, current.handle, current.incoming);
        if incoming {
            self.wait_longer(&peer);
        }
        if let Some(handle) = handle {
            out(Do::Security { handle, security: Security::None });
            let mut p = [AUTHENTICATION_FAILURE; 3];
            p[..2].copy_from_slice(&handle.to_le_bytes());
            command(op::DISCONNECT, &p, out);
        }
        out(Do::Failed { peer, why });
    }

    /// Time: a step not done by its deadline is given up.
    pub fn tick(&mut self, now: u64, out: &mut dyn FnMut(Do)) {
        self.now = now;
        // A device back that did not authenticate itself: asked to.
        if let Some(current) = self.current.as_mut().filter(|c| c.incoming && !c.asked && c.step == Step::Authenticating && now >= c.deadline) {
            current.asked = true;
            current.deadline = now + TIMEOUT_MS;
            if let Some(handle) = current.handle {
                command(op::AUTHENTICATION_REQUESTED, &handle.to_le_bytes(), out);
            }
            return;
        }
        if self.current.as_ref().is_some_and(|c| c.step != Step::Closing && now >= c.deadline) {
            self.give_up(Why::TimedOut, out);
        }
    }

    /// A classic link is down. One still being paired failed.
    pub fn link_down(&mut self, handle: u16, out: &mut dyn FnMut(Do)) {
        if let Some(current) = self.current.take_if(|c| c.handle == Some(handle)) {
            if current.step != Step::Closing {
                if current.incoming {
                    self.wait_longer(&current.peer);
                }
                out(Do::Failed { peer: current.peer, why: Why::LinkLost });
            }
        }
    }

    /// A bond from before. False if all places are taken.
    pub fn add_bond(&mut self, bond: Bond) -> bool {
        match self.bonds.iter().position(Option::is_none) {
            Some(at) => {
                self.bonds[at] = Some(bond);
                true
            }
            None => false,
        }
    }

    pub fn forget(&mut self, peer: &Address) -> bool {
        self.again.iter_mut().filter(|a| a.is_some_and(|(p, _, _)| p == *peer)).for_each(|a| *a = None);
        match self.bond_of(peer) {
            Some(at) => {
                self.bonds[at] = None;
                true
            }
            None => false,
        }
    }

    pub fn bonds(&self) -> impl Iterator<Item = &Bond> {
        self.bonds.iter().flatten()
    }

    /// Whether this host should page scan: while any classic bond
    /// exists, for its device to come back (Write Scan Enable 2; never
    /// inquiry scan - this host is not discoverable).
    pub fn page_scan(&self) -> bool {
        self.bonds.iter().any(Option::is_some)
    }

    /// A bonded device's wait: its failures, and until when.
    pub fn wait_of(&self, peer: &Address) -> Option<(u8, u64)> {
        self.again.iter().flatten().find(|(p, _, _)| p == peer).map(|&(_, failures, until)| (failures, until))
    }

    /// A bonded device's reconnection failed: it waits before the next.
    /// Only bonded devices have a place (at most `BONDS`); the one whose
    /// wait ends first gives way.
    fn wait_longer(&mut self, peer: &Address) {
        let failures = self.wait_of(peer).map_or(0, |(f, _)| f);
        let wait = RETRY_FIRST_MS.saturating_mul(1 << failures.min(16)).min(RETRY_MAX_MS);
        let entry = Some((*peer, failures.saturating_add(1), self.now.saturating_add(wait)));
        let at = self.again.iter().position(|a| a.is_some_and(|(p, _, _)| p == *peer)).or_else(|| self.again.iter().position(Option::is_none));
        let at = at.unwrap_or_else(|| (0..BONDS).min_by_key(|&i| self.again[i].map_or(0, |(_, _, until)| until)).unwrap_or(0));
        self.again[at] = entry;
    }
}

#[cfg(test)]
#[path = "classic_tests.rs"]
mod tests;
