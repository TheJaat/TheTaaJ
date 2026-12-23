//! The LE links this host makes, and their security (bt-le-1, K219).
//!
//! The host connects out only when the user asks it to pair with one
//! device (`connect`) - it never advertises, so a link where it would be
//! the peripheral was not asked for and is closed. On the link:
//!
//! - **No bond with the device:** pairing, LE Secure Connections only
//!   (`smp::Pairing`, this host the initiator). The security manager's
//!   channel is opened to the host for the pairing (`Do::AllowPairing`)
//!   and closed again after it. The user is shown, or asked, what the
//!   method needs (`Do::Show`, `Do::Ask`, `Do::Compare`). Then the link
//!   is encrypted with the new key, the device tells its identity, and
//!   the bond is kept (`Do::Paired`).
//! - **A bond:** the link is encrypted with the bond's key, and no
//!   pairing is run. A device that has lost its side of the bond fails
//!   the encryption; the link is closed and the bond is kept - only the
//!   user forgets one (`forget`), so that a device cannot make the host
//!   drop a bond and pair again by saying it lost its key.
//!
//! A device is matched to a bond by its address, by its identity address,
//! or - for a resolvable private address - by the identity key it gave
//! (`smp::resolves`).
//!
//! The security each link has comes out as `Do::Security`, for L2CAP's
//! channels (`l2cap::Engine::set_security`): `Authenticated` after a
//! pairing that protected against a man in the middle, `Encrypted` after
//! Just Works. Whether a Just Works bond may serve a keyboard is the
//! profiles' to say (a keyboard's keys must not be readable by a device
//! that sat in the middle): HOGP asks for `Authenticated`.
//!
//! **Reconnecting** (bt-hogp-1): a keyboard that sleeps, or is turned
//! off and on, closes its link and then advertises to be connected again.
//! While the host asks it to (`watch`) and a bonded device has no link,
//! the central scans, passively (it never asks a device anything); a
//! connectable advertisement from a bonded device (`advertised`) is
//! answered with a connection, then encryption with the bond - no
//! pairing, ever, on a reconnection. A device that fails one (no
//! connection, or the wrong key: another device saying it is the bonded
//! one) is not tried again for `RETRY_FIRST_MS`, then twice as long each
//! time, up to `RETRY_MAX_MS`; a success starts it over. The scan stops
//! while a connection is being made or a pairing runs, and while the
//! host's own search (`bt scan`) has the controller's scanner (`pause`).
//!
//! Like `l2cap` and `smp`, nothing here does I/O: HCI commands and PDUs
//! come out through `out`; time in milliseconds and random bytes come in.
//! The bonds are kept here for the run; bt-bond-1 keeps them across boots,
//! sealed by the keyring.

use crate::l2cap::{self, Security};
use crate::smp::{self, Bond, Config, Pairing, Secret};
use crate::{op, Address};

/// Bonds kept at once.
pub const BONDS: usize = 8;
/// A connection not made in this long is cancelled, in ms.
pub const CONNECT_TIMEOUT_MS: u64 = 30_000;
/// Disconnect's reasons: "authentication failure" for a pairing or an
/// encryption that failed; "remote user terminated" otherwise.
pub const AUTHENTICATION_FAILURE: u8 = 0x05;
pub const TERMINATED: u8 = 0x13;

/// LE Create Connection's parameters, past the peer's address: how the
/// controller looks for the device, and the link it asks for.
/// - scanning: every 60 ms (0x60 x 0.625 ms), for 30 ms of it;
/// - the connection interval 30 to 50 ms (0x18 to 0x28 x 1.25 ms): a
///   key's press reaches the host within about one;
/// - no peripheral latency; the link given up after 5 s of silence
///   (0x1F4 x 10 ms).
const SCAN_INTERVAL: u16 = 0x0060;
const SCAN_WINDOW: u16 = 0x0030;
/// A bonded device's first wait after a failed reconnection, and the
/// longest.
pub const RETRY_FIRST_MS: u64 = 5_000;
pub const RETRY_MAX_MS: u64 = 300_000;
const INTERVAL_MIN: u16 = 0x0018;
const INTERVAL_MAX: u16 = 0x0028;
const LATENCY: u16 = 0;
const SUPERVISION_TIMEOUT: u16 = 0x01F4;

/// Why a connection or its security did not come to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// A connection is already being made, or the device is connected.
    Busy,
    /// The controller could not make the connection: its status.
    NotConnected(u8),
    /// Not made in `CONNECT_TIMEOUT_MS`, or cancelled by the user.
    TimedOut,
    Cancelled,
    /// The pairing failed: `smp::reason`, and whether the device said so.
    Pairing { reason: u8, by_peer: bool },
    /// The link could not be encrypted (with a bond's key, or the new
    /// one).
    Encryption,
    /// The link went down first.
    LinkLost,
}

/// What the host must do, or is told.
#[derive(Debug, PartialEq, Eq)]
pub enum Do<'a> {
    /// An HCI command to send.
    Command { opcode: u16, parameters: &'a [u8] },
    /// A security manager PDU to send on link `handle` (`l2cap::CID_SMP`,
    /// through `Engine::send_fixed`).
    Smp { handle: u16, pdu: &'a [u8] },
    /// The security manager's channel on `handle` to the host, or not
    /// (`Engine::allow_pairing`).
    AllowPairing { handle: u16, on: bool },
    /// The link's security now (`Engine::set_security`).
    Security { handle: u16, security: Security },
    /// Show the user these six digits: they are typed on the device.
    Show(u32),
    /// Ask the user for the six digits the device shows (`passkey`).
    Ask,
    /// Show these six digits and ask whether the device shows the same
    /// (`confirm`).
    Compare(u32),
    /// A link to the device asked for is up.
    Connected { handle: u16, peer: smp::Address },
    /// Paired: the bond is kept (if both sides asked to bond).
    Paired { handle: u16, peer: smp::Address, bond: Bond },
    /// A bonded device's link is encrypted with the bond's key.
    Secured { handle: u16, peer: smp::Address, authenticated: bool },
    /// The device asked for (or the link to it) did not get there.
    Failed { peer: smp::Address, why: Why },
}

/// A bond: the device's address as connected to, and what pairing gave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stored {
    pub peer: smp::Address,
    pub bond: Bond,
}

impl Stored {
    /// Whether `address` is this bond's device: its address, its identity
    /// address, or a private address made with its identity key.
    pub fn matches(&self, address: &smp::Address) -> bool {
        if *address == self.peer || Some(*address) == self.bond.peer_identity {
            return true;
        }
        match self.bond.peer_irk {
            Some(Secret(irk)) if address.random => smp::resolves(&irk, &address.bytes),
            _ => false,
        }
    }
}

enum State {
    Pairing(Pairing),
    /// Encrypting with bond `bond`'s key.
    Encrypting { bond: usize },
    /// Encrypted: by pairing, or with a bond.
    Secure,
    /// Being closed (a failure); nothing more is done on it.
    Closing,
}

struct Link {
    handle: u16,
    peer: smp::Address,
    state: State,
    /// A bonded device reconnected, not one the user asked for.
    again: bool,
}

struct Connecting {
    peer: smp::Address,
    /// A bonded device reconnected (`advertised`), not one the user asked
    /// for.
    again: bool,
    deadline: u64,
    /// Cancelled, by the user or the deadline: the Failed said when the
    /// controller says the connection is not made.
    cancelled: Option<Why>,
}

/// This host's LE links and bonds.
pub struct Central {
    local: smp::Address,
    config: Config,
    connecting: Option<Connecting>,
    links: [Option<Link>; l2cap::LINKS],
    bonds: [Option<Stored>; BONDS],
    /// Each bond's reconnections that failed in a row, and when it may be
    /// tried again (beside `bonds`, moved with it).
    retry: [(u8, u64); BONDS],
    /// The host asks for bonded devices to be reconnected.
    watching: bool,
    /// The host's own search has the scanner.
    paused: bool,
    /// The scan for bonded devices is on (as last asked of the radio).
    scanning: bool,
    /// The last time given.
    now: u64,
}

fn command(opcode: u16, parameters: &[u8], out: &mut dyn FnMut(Do)) {
    out(Do::Command { opcode, parameters });
}

fn disconnect(handle: u16, reason: u8, out: &mut dyn FnMut(Do)) {
    let mut parameters = [reason; 3];
    parameters[..2].copy_from_slice(&handle.to_le_bytes());
    command(op::DISCONNECT, &parameters, out);
}

fn encrypt(handle: u16, ltk: &Secret, out: &mut dyn FnMut(Do)) {
    // Handle, Rand (8) and EDIV (2) both zero - Secure Connections' keys
    // have none - and the key, as SMP gave it (little-endian).
    let mut parameters = [0u8; 28];
    parameters[..2].copy_from_slice(&handle.to_le_bytes());
    parameters[12..].copy_from_slice(&ltk.0);
    command(op::LE_ENABLE_ENCRYPTION, &parameters, out);
    parameters[12..].fill(0);
}

impl Central {
    /// `local`: this radio's address (its public one, which it connects
    /// from). `config`: what this host is and asks for in a pairing.
    pub fn new(local: smp::Address, config: Config) -> Central {
        Central {
            local,
            config,
            connecting: None,
            links: [const { None }; l2cap::LINKS],
            bonds: [None; BONDS],
            retry: [(0, 0); BONDS],
            watching: false,
            paused: false,
            scanning: false,
            now: 0,
        }
    }

    /// The host's usual pairing: it has a display and a keyboard; it
    /// asks for protection against a man in the middle and for a bond,
    /// and for the device's identity (a keyboard may use private
    /// addresses). It has no identity of its own to give.
    pub fn host_config() -> Config {
        Config { io: smp::io::KEYBOARD_DISPLAY, bonding: true, mitm: true, initiator_keys: 0, responder_keys: smp::dist::ID_KEY, identity: None }
    }

    /// Connect to `peer` (LE Create Connection), to pair with it or use
    /// its bond. Busy if a connection is being made, or `peer` has a link.
    pub fn connect(&mut self, peer: smp::Address, now: u64, out: &mut dyn FnMut(Do)) -> Result<(), Why> {
        self.now = now;
        self.open(peer, false, out)
    }

    fn open(&mut self, peer: smp::Address, again: bool, out: &mut dyn FnMut(Do)) -> Result<(), Why> {
        if self.connecting.is_some() || self.links.iter().flatten().any(|l| l.peer == peer) {
            return Err(Why::Busy);
        }
        // The scanner off first: a controller may refuse a connection
        // while it scans.
        self.scan(false, out);
        let now = self.now;
        let mut p = [0u8; 25];
        p[0..2].copy_from_slice(&SCAN_INTERVAL.to_le_bytes());
        p[2..4].copy_from_slice(&SCAN_WINDOW.to_le_bytes());
        // Filter policy 0: the address given, not the accept list.
        p[4] = 0;
        p[5] = peer.random as u8;
        p[6..12].copy_from_slice(&peer.bytes);
        // Own address type: public.
        p[12] = 0;
        p[13..15].copy_from_slice(&INTERVAL_MIN.to_le_bytes());
        p[15..17].copy_from_slice(&INTERVAL_MAX.to_le_bytes());
        p[17..19].copy_from_slice(&LATENCY.to_le_bytes());
        p[19..21].copy_from_slice(&SUPERVISION_TIMEOUT.to_le_bytes());
        // Connection event lengths (min, max): the controller's choice.
        command(op::LE_CREATE_CONNECTION, &p, out);
        self.connecting = Some(Connecting { peer, again, deadline: now + CONNECT_TIMEOUT_MS, cancelled: None });
        Ok(())
    }

    /// Whether to reconnect bonded devices (`advertised`).
    pub fn watch(&mut self, on: bool, out: &mut dyn FnMut(Do)) {
        self.watching = on;
        self.rewatch(out);
    }

    /// The host's own search wants the scanner (`on`), or is done with it.
    pub fn pause(&mut self, on: bool, out: &mut dyn FnMut(Do)) {
        self.paused = on;
        self.rewatch(out);
    }

    /// Whether the central is in the middle of something a Pair request
    /// would get in the way of: a connection being made, a pairing, or a
    /// bond's encryption.
    pub fn is_busy(&self) -> bool {
        self.connecting.is_some() || self.links.iter().flatten().any(|l| matches!(l.state, State::Pairing(_) | State::Encrypting { .. }))
    }

    /// Whether the scan for bonded devices is on.
    pub fn is_scanning(&self) -> bool {
        self.scanning
    }

    /// The scan on or off, as the bonds, the links and the host want it.
    fn rewatch(&mut self, out: &mut dyn FnMut(Do)) {
        let waiting = self.bonds.iter().flatten().any(|b| !self.links.iter().flatten().any(|l| b.matches(&l.peer)));
        let pairing = self.links.iter().flatten().any(|l| matches!(l.state, State::Pairing(_)));
        let on = self.watching && !self.paused && waiting && self.connecting.is_none() && !pairing;
        self.scan(on, out);
    }

    fn scan(&mut self, on: bool, out: &mut dyn FnMut(Do)) {
        if on == self.scanning {
            return;
        }
        self.scanning = on;
        if on {
            // Passive (0), the same interval and window as connecting,
            // own address public, every advertisement (the host matches).
            let mut p = [0u8; 7];
            p[1..3].copy_from_slice(&SCAN_INTERVAL.to_le_bytes());
            p[3..5].copy_from_slice(&SCAN_WINDOW.to_le_bytes());
            command(op::LE_SET_SCAN_PARAMETERS, &p, out);
            // On, duplicates filtered.
            command(op::LE_SET_SCAN_ENABLE, &[1, 1], out);
        } else {
            command(op::LE_SET_SCAN_ENABLE, &[0, 0], out);
        }
    }

    /// An advertisement seen while scanning (`bluetooth::found_in`'s,
    /// `connectable`): a bonded device without a link, its wait over, is
    /// connected to. Whether a connection was asked for.
    pub fn advertised(&mut self, address: smp::Address, connectable: bool, now: u64, out: &mut dyn FnMut(Do)) -> bool {
        self.now = now;
        if !self.scanning || !connectable || self.connecting.is_some() {
            return false;
        }
        let Some(at) = self.bonds.iter().position(|b| b.as_ref().is_some_and(|b| b.matches(&address))) else { return false };
        if now < self.retry[at].1 || self.links.iter().flatten().any(|l| self.bonds[at].as_ref().is_some_and(|b| b.matches(&l.peer))) {
            return false;
        }
        self.open(address, true, out).is_ok()
    }

    /// A bonded device's reconnection failed: it waits before the next.
    fn failed_again(&mut self, peer: &smp::Address) {
        let Some(at) = self.bonds.iter().position(|b| b.as_ref().is_some_and(|b| b.matches(peer))) else { return };
        let (failures, _) = self.retry[at];
        let wait = RETRY_FIRST_MS.saturating_mul(1 << failures.min(16)).min(RETRY_MAX_MS);
        self.retry[at] = (failures.saturating_add(1), self.now.saturating_add(wait));
    }

    /// The user gives up: a connection being made is cancelled, a link
    /// still pairing is closed.
    pub fn cancel(&mut self, out: &mut dyn FnMut(Do)) {
        if let Some(connecting) = self.connecting.as_mut().filter(|c| c.cancelled.is_none()) {
            connecting.cancelled = Some(Why::Cancelled);
            command(op::LE_CREATE_CONNECTION_CANCEL, &[], out);
        }
        for at in 0..l2cap::LINKS {
            if matches!(self.links[at].as_ref().map(|l| &l.state), Some(State::Pairing(_))) {
                self.close(at, Why::Cancelled, out);
            }
        }
        self.rewatch(out);
    }

    /// Whether a connection is being made.
    pub fn is_connecting(&self) -> bool {
        self.connecting.is_some()
    }

    /// The controller's LE Connection Complete with a failure status: the
    /// connection asked for was not made.
    pub fn connect_failed(&mut self, status: u8, out: &mut dyn FnMut(Do)) {
        if let Some(connecting) = self.connecting.take() {
            let why = connecting.cancelled.unwrap_or(Why::NotConnected(status));
            if connecting.again {
                self.failed_again(&connecting.peer);
            }
            out(Do::Failed { peer: connecting.peer, why });
        }
        self.rewatch(out);
    }

    /// An LE link is up. Whether the host keeps it: false for one it did
    /// not ask for (this host the peripheral, or a device not asked for),
    /// which the host closes (`TERMINATED`) and does not give to L2CAP.
    /// For one it keeps, the host gives the link to L2CAP first and then
    /// calls `start`.
    pub fn accepts(&self, address: &Address, random: bool, central: bool) -> bool {
        let peer = smp::Address { bytes: address.0, random };
        central && self.connecting.as_ref().is_some_and(|c| c.peer == peer) && self.links.iter().any(Option::is_none)
    }

    /// An accepted link's start: encryption with the device's bond, or
    /// pairing.
    pub fn start(&mut self, handle: u16, address: &Address, random: bool, now: u64, out: &mut dyn FnMut(Do)) {
        self.now = now;
        self.begin(handle, smp::Address { bytes: address.0, random }, now, out);
        self.rewatch(out);
    }

    fn begin(&mut self, handle: u16, peer: smp::Address, now: u64, out: &mut dyn FnMut(Do)) {
        let Some(connecting) = self.connecting.take_if(|c| c.peer == peer) else { return };
        let again = connecting.again;
        let Some(slot) = self.links.iter().position(Option::is_none) else {
            disconnect(handle, TERMINATED, out);
            out(Do::Failed { peer: connecting.peer, why: Why::Busy });
            return;
        };
        out(Do::Connected { handle, peer });
        if let Some(bond) = self.bonds.iter().position(|b| b.as_ref().is_some_and(|b| b.matches(&peer))) {
            if let Some(stored) = &self.bonds[bond] {
                encrypt(handle, &stored.bond.ltk, out);
            }
            self.links[slot] = Some(Link { handle, peer, state: State::Encrypting { bond }, again });
            return;
        }
        if again {
            // Its bond forgotten while it was being connected to: a
            // reconnection never pairs.
            self.links[slot] = Some(Link { handle, peer, state: State::Secure, again });
            return self.close(slot, Why::Cancelled, out);
        }
        out(Do::AllowPairing { handle, on: true });
        let mut done = Outcome::default();
        let pairing = Pairing::initiate(self.config, self.local, peer, now, &mut |o| done.take(handle, o, out));
        self.links[slot] = Some(Link { handle, peer, state: State::Pairing(pairing), again });
        self.after(slot, done, out);
    }

    fn find(&self, handle: u16) -> Option<usize> {
        self.links.iter().position(|l| l.as_ref().is_some_and(|l| l.handle == handle))
    }

    /// A security manager PDU from link `handle` (`l2cap::Out::Fixed` on
    /// `CID_SMP`).
    pub fn smp(&mut self, handle: u16, pdu: &[u8], now: u64, random: &mut dyn FnMut(&mut [u8]), out: &mut dyn FnMut(Do)) {
        self.now = now;
        self.with_pairing(handle, out, |pairing, o| pairing.receive(pdu, now, random, o));
        self.rewatch(out);
    }

    /// The user's six digits, typed (after `Do::Ask`), or None: given up.
    pub fn passkey(&mut self, typed: Option<u32>, random: &mut dyn FnMut(&mut [u8]), out: &mut dyn FnMut(Do)) -> bool {
        let Some(handle) = self.pairing_handle() else { return false };
        self.with_pairing(handle, out, |pairing, o| pairing.passkey(typed, random, o));
        self.rewatch(out);
        true
    }

    /// The user's answer to `Do::Compare`.
    pub fn confirm(&mut self, same: bool, out: &mut dyn FnMut(Do)) -> bool {
        let Some(handle) = self.pairing_handle() else { return false };
        self.with_pairing(handle, out, |pairing, o| pairing.confirm(same, o));
        self.rewatch(out);
        true
    }

    /// The link that is pairing, if one is (the user pairs one device at
    /// a time: `connect` takes one connection at once).
    fn pairing_handle(&self) -> Option<u16> {
        self.links.iter().flatten().find(|l| matches!(l.state, State::Pairing(_))).map(|l| l.handle)
    }

    fn with_pairing(&mut self, handle: u16, out: &mut dyn FnMut(Do), act: impl FnOnce(&mut Pairing, &mut dyn FnMut(smp::Out))) {
        let Some(at) = self.find(handle) else { return };
        let mut done = Outcome::default();
        if let Some(Link { state: State::Pairing(pairing), .. }) = self.links[at].as_mut() {
            act(pairing, &mut |o| done.take(handle, o, out));
        }
        self.after(at, done, out);
    }

    /// What a pairing's ending, or its ask for encryption, makes of its
    /// link.
    fn after(&mut self, at: usize, done: Outcome, out: &mut dyn FnMut(Do)) {
        let Some(link) = self.links[at].as_ref() else { return };
        let (handle, peer) = (link.handle, link.peer);
        if let Some(ltk) = done.encrypt {
            encrypt(handle, &ltk, out);
        }
        if let Some((reason, by_peer)) = done.failed {
            return self.close(at, Why::Pairing { reason, by_peer }, out);
        }
        if let Some(bond) = done.bond {
            out(Do::AllowPairing { handle, on: false });
            let security = if bond.authenticated { Security::Authenticated } else { Security::Encrypted };
            out(Do::Security { handle, security });
            if bond.bonding {
                self.keep(Stored { peer, bond });
            }
            if let Some(link) = self.links[at].as_mut() {
                link.state = State::Secure;
            }
            out(Do::Paired { handle, peer, bond });
        }
    }

    /// Keeps a bond: in the place of one for the same device, or a free
    /// one, or the oldest's.
    fn keep(&mut self, stored: Stored) {
        let same = self.bonds.iter().position(|b| {
            b.as_ref().is_some_and(|b| b.matches(&stored.peer) || stored.bond.peer_identity.is_some_and(|id| b.matches(&id)))
        });
        match same.or_else(|| self.bonds.iter().position(Option::is_none)) {
            Some(at) => {
                self.bonds[at] = Some(stored);
                self.retry[at] = (0, 0);
            }
            None => {
                self.bonds.rotate_left(1);
                self.retry.rotate_left(1);
                self.bonds[BONDS - 1] = Some(stored);
                self.retry[BONDS - 1] = (0, 0);
            }
        }
    }

    /// Closes link `at` for `why`: the pairing channel taken back, the
    /// link disconnected; it is forgotten when the controller says it is
    /// down.
    fn close(&mut self, at: usize, why: Why, out: &mut dyn FnMut(Do)) {
        let Some(link) = self.links[at].as_mut() else { return };
        if matches!(link.state, State::Closing) {
            return;
        }
        let (handle, peer, again) = (link.handle, link.peer, link.again);
        link.state = State::Closing;
        if again {
            self.failed_again(&peer);
        }
        out(Do::AllowPairing { handle, on: false });
        out(Do::Security { handle, security: Security::None });
        disconnect(handle, AUTHENTICATION_FAILURE, out);
        out(Do::Failed { peer, why });
    }

    /// The link's encryption changed (Encryption Change, or Key Refresh
    /// Complete).
    pub fn encryption(&mut self, handle: u16, on: bool, out: &mut dyn FnMut(Do)) {
        let Some(at) = self.find(handle) else { return };
        let Some(link) = self.links[at].as_mut() else { return };
        match (&mut link.state, on) {
            (State::Pairing(_), true) => self.with_pairing(handle, out, |pairing, o| pairing.encrypted(o)),
            (State::Encrypting { bond }, true) => {
                let authenticated = self.bonds[*bond].as_ref().is_some_and(|b| b.bond.authenticated);
                let peer = link.peer;
                let bond = *bond;
                link.state = State::Secure;
                self.retry[bond] = (0, 0);
                let security = if authenticated { Security::Authenticated } else { Security::Encrypted };
                out(Do::Security { handle, security });
                out(Do::Secured { handle, peer, authenticated });
            }
            (State::Closing, _) | (State::Secure, true) => {}
            // Off, or never on: the key was refused (a device that lost
            // its bond), or a link that was encrypted is no longer.
            (_, false) => self.close(at, Why::Encryption, out),
        }
        self.rewatch(out);
    }

    /// Time: a connection not made by its deadline is cancelled; a
    /// pairing not answered for 30 s fails.
    pub fn tick(&mut self, now: u64, out: &mut dyn FnMut(Do)) {
        // A wait over since the last look: the scan started again, so
        // that the controller (which says each device once a scan, its
        // duplicates filtered) says that device again.
        let since = self.now;
        if self.scanning && self.retry.iter().any(|&(failures, at)| failures > 0 && at > since && at <= now) {
            self.scan(false, out);
        }
        self.now = now;
        if let Some(connecting) = self.connecting.as_mut().filter(|c| c.cancelled.is_none() && now >= c.deadline) {
            connecting.cancelled = Some(Why::TimedOut);
            command(op::LE_CREATE_CONNECTION_CANCEL, &[], out);
        }
        for at in 0..l2cap::LINKS {
            let Some(handle) = self.links[at].as_ref().filter(|l| matches!(l.state, State::Pairing(_))).map(|l| l.handle) else { continue };
            self.with_pairing(handle, out, |pairing, o| pairing.tick(now, o));
        }
        self.rewatch(out);
    }

    /// A link is down: forgotten; a pairing on it failed.
    pub fn link_down(&mut self, handle: u16, out: &mut dyn FnMut(Do)) {
        let Some(at) = self.find(handle) else { return };
        if let Some(link) = self.links[at].take() {
            if matches!(link.state, State::Pairing(_) | State::Encrypting { .. }) {
                if link.again {
                    self.failed_again(&link.peer);
                }
                out(Do::Failed { peer: link.peer, why: Why::LinkLost });
            }
        }
        self.rewatch(out);
    }

    /// A bond from before (bt-bond-1: the keyring's). False if all
    /// `BONDS` places are taken.
    pub fn add_bond(&mut self, stored: Stored) -> bool {
        match self.bonds.iter().position(Option::is_none) {
            Some(at) => {
                self.bonds[at] = Some(stored);
                self.retry[at] = (0, 0);
                true
            }
            None => false,
        }
    }

    /// Forgets the bond of `peer` (any of its addresses). Its link, if
    /// one is up, stays as it is until it goes down.
    pub fn forget(&mut self, peer: &smp::Address) -> bool {
        let mut found = false;
        for (bond, retry) in self.bonds.iter_mut().zip(self.retry.iter_mut()) {
            if bond.as_ref().is_some_and(|b| b.matches(peer)) {
                *bond = None;
                *retry = (0, 0);
                found = true;
            }
        }
        found
    }

    /// The bonds kept.
    pub fn bonds(&self) -> impl Iterator<Item = &Stored> {
        self.bonds.iter().flatten()
    }
}

/// What a pairing said that its link must act on, gathered while the
/// pairing is borrowed; the rest is passed on at once.
#[derive(Default)]
struct Outcome {
    encrypt: Option<Secret>,
    bond: Option<Bond>,
    failed: Option<(u8, bool)>,
}

impl Outcome {
    fn take(&mut self, handle: u16, o: smp::Out, out: &mut dyn FnMut(Do)) {
        match o {
            smp::Out::Send(pdu) => out(Do::Smp { handle, pdu }),
            smp::Out::ShowPasskey(value) => out(Do::Show(value)),
            smp::Out::AskPasskey => out(Do::Ask),
            smp::Out::Compare(value) => out(Do::Compare(value)),
            smp::Out::Encrypt(ltk) => self.encrypt = Some(ltk),
            // This host is always the initiator: no key is asked of it.
            smp::Out::Key(_) => {}
            smp::Out::Done(bond) => self.bond = Some(bond),
            smp::Out::Failed { reason, by_peer } => self.failed = Some((reason, by_peer)),
        }
    }
}

#[cfg(test)]
#[path = "le_tests.rs"]
mod tests;
