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

/// A bond: the device and the key pairing gave it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bond {
    pub peer: Address,
    pub key: Secret,
    /// A type 8 key: protected against a man in the middle.
    pub authenticated: bool,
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
    /// Paired, the link secure, the bond kept.
    Paired { handle: u16, peer: Address, authenticated: bool },
    /// A bond's link secure with its key.
    Secured { handle: u16, peer: Address, authenticated: bool },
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
}

pub struct Pairer {
    current: Option<Current>,
    bonds: [Option<Bond>; BONDS],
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
        Pairer { current: None, bonds: [None; BONDS], now: 0 }
    }

    /// Connect to `peer` (Create Connection), to pair with it or use its
    /// bond.
    pub fn connect(&mut self, peer: Address, now: u64, out: &mut dyn FnMut(Do)) -> Result<(), Why> {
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
        self.current = Some(Current { peer, handle: None, step: Step::Connecting, deadline: now + TIMEOUT_MS, key: None, bonded: false, peer_io: None, cancelled: None });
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
        out(Do::Connected { handle, peer: *address });
        command(op::AUTHENTICATION_REQUESTED, &handle.to_le_bytes(), out);
    }

    /// The controller did not make the connection asked for (Connection
    /// Complete's, or Create Connection's Command Status, status).
    pub fn connect_failed(&mut self, address: &Address, status: u8, out: &mut dyn FnMut(Do)) {
        if self.current.as_ref().is_some_and(|c| c.step == Step::Connecting && c.handle.is_none() && c.peer == *address) {
            let current = self.current.take().unwrap();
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
                Some((op::CREATE_CONNECTION, status)) if status != 0 => {
                    if let Some(peer) = self.current.as_ref().filter(|c| c.step == Step::Connecting && c.handle.is_none()).map(|c| c.peer) {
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
        if current.step != Step::Encrypting {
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
            out(Do::Secured { handle, peer, authenticated });
        } else {
            self.keep(Bond { peer, key, authenticated });
            out(Do::Paired { handle, peer, authenticated });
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
        let peer = current.peer;
        if let Some(handle) = current.handle {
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
        if self.current.as_ref().is_some_and(|c| c.step != Step::Closing && now >= c.deadline) {
            self.give_up(Why::TimedOut, out);
        }
    }

    /// A classic link is down. One still being paired failed.
    pub fn link_down(&mut self, handle: u16, out: &mut dyn FnMut(Do)) {
        if let Some(current) = self.current.take_if(|c| c.handle == Some(handle)) {
            if current.step != Step::Closing {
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
}

#[cfg(test)]
#[path = "classic_tests.rs"]
mod tests;
