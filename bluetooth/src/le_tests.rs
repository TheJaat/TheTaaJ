//! The central's tests (bt-le-1): a host and a keyboard, the keyboard's
//! security manager a `smp::Pairing` responder, and between them a
//! controller made here - it makes the connection asked for, takes the
//! key encryption is started with, and says the link is encrypted only if
//! the keyboard has the same key.

use super::*;
use crate::smp::{io, Address as SmpAddress};
use std::collections::VecDeque;

const HOST: SmpAddress = SmpAddress { bytes: [1, 2, 3, 4, 5, 6], random: false };
/// The keyboard's identity: a random static address (top bits 11).
const KEYBOARD: SmpAddress = SmpAddress { bytes: [0x11, 0x12, 0x13, 0x14, 0x15, 0xD6], random: true };
const IRK: [u8; 16] = [0x5A; 16];
const HANDLE: u16 = 0x40;

/// What the central said, owned.
#[derive(Clone, Debug, PartialEq)]
enum Said {
    Command(u16, Vec<u8>),
    Smp(Vec<u8>),
    Allow(bool),
    Security(Security),
    Show(u32),
    Ask,
    Compare(u32),
    Connected(SmpAddress),
    Paired(Bond),
    Secured(bool),
    Failed(Why),
}

fn log(said: &mut Vec<Said>) -> impl FnMut(Do) + '_ {
    move |d| {
        said.push(match d {
            Do::Command { opcode, parameters } => Said::Command(opcode, parameters.to_vec()),
            Do::Smp { handle, pdu } => {
                assert_eq!(handle, HANDLE);
                Said::Smp(pdu.to_vec())
            }
            Do::AllowPairing { on, .. } => Said::Allow(on),
            Do::Security { security, .. } => Said::Security(security),
            Do::Show(v) => Said::Show(v),
            Do::Ask => Said::Ask,
            Do::Compare(v) => Said::Compare(v),
            Do::Connected { peer, .. } => Said::Connected(peer),
            Do::Paired { bond, .. } => Said::Paired(bond),
            Do::Secured { authenticated, .. } => Said::Secured(authenticated),
            Do::Failed { why, .. } => Said::Failed(why),
        })
    }
}

struct Random(u64);

impl Random {
    fn fill(&mut self, bytes: &mut [u8]) {
        for byte in bytes {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            *byte = (self.0 >> 32) as u8;
        }
    }
}

/// The keyboard: its address now, its pairing, the key it has.
struct Keyboard {
    io: u8,
    address: SmpAddress,
    pairing: Option<Pairing>,
    key: Option<[u8; 16]>,
    /// What its user types when asked (None: what the host shows).
    types: Option<u32>,
    in_range: bool,
    /// Its user was asked for the passkey: answered once everything said
    /// has arrived (a person reads the host's screen first).
    asked: bool,
}

struct World {
    central: Central,
    keyboard: Keyboard,
    said: Vec<Said>,
    /// Everything said, for the tests' looks.
    history: Vec<Said>,
    allowed: bool,
    security: Security,
    up: bool,
    now: u64,
    random: Random,
    to_host: VecDeque<Vec<u8>>,
    /// The user's answer to Compare.
    same: bool,
    /// Whether the keyboard asks to bond.
    keyboard_bonds: bool,
    /// The controller's scanner on (and set up passive before).
    scanning: bool,
    passive: bool,
    /// The controller never says whether encryption started.
    silent: bool,
}

impl World {
    fn new(keyboard_io: u8) -> World {
        World {
            central: Central::new(HOST, Central::host_config()),
            keyboard: Keyboard { io: keyboard_io, address: KEYBOARD, pairing: None, key: None, types: None, in_range: true, asked: false },
            said: Vec::new(),
            history: Vec::new(),
            allowed: false,
            security: Security::None,
            up: false,
            now: 0,
            random: Random(0x0123_4567_89AB_CDEF),
            to_host: VecDeque::new(),
            same: true,
            keyboard_bonds: true,
            scanning: false,
            passive: false,
            silent: false,
        }
    }

    fn keyboard_config(&self) -> Config {
        Config {
            io: self.keyboard.io,
            bonding: self.keyboard_bonds,
            mitm: true,
            initiator_keys: 0,
            responder_keys: smp::dist::ID_KEY,
            identity: Some((IRK, KEYBOARD)),
        }
    }

    fn connect(&mut self) -> Result<(), Why> {
        let peer = self.keyboard.address;
        let result = self.central.connect(peer, self.now, &mut log(&mut self.said));
        self.settle();
        result
    }

    /// The keyboard's own security manager's outputs.
    fn keyboard_out(&mut self, outs: Vec<(Option<Vec<u8>>, Option<[u8; 16]>, bool)>) {
        for (pdu, key, asked) in outs {
            if let Some(pdu) = pdu {
                self.to_host.push_back(pdu);
            }
            if let Some(key) = key {
                self.keyboard.key = Some(key);
            }
            if asked {
                self.keyboard.asked = true;
            }
        }
    }

    /// The keyboard's user types: what the host showed, or `types`. Or,
    /// comparing, says yes.
    fn keyboard_types(&mut self) {
        self.keyboard.asked = false;
        if self.keyboard.pairing.as_ref().is_some_and(|p| p.method() == smp::Method::NumericComparison) {
            let mut outs = Vec::new();
            if let Some(pairing) = self.keyboard.pairing.as_mut() {
                pairing.confirm(true, &mut keyboard_sink(&mut outs));
            }
            return self.keyboard_out(outs);
        }
        let shown = self.history.iter().rev().find_map(|s| if let Said::Show(v) = s { Some(*v) } else { None });
        let typed = self.keyboard.types.or(shown);
        let mut outs = Vec::new();
        let mut random = |b: &mut [u8]| self.random.fill(b);
        if let Some(pairing) = self.keyboard.pairing.as_mut() {
            pairing.passkey(typed, &mut random, &mut keyboard_sink(&mut outs));
        }
        self.keyboard_out(outs);
    }

    /// Runs everything said until nothing more is.
    fn settle(&mut self) {
        for _ in 0..2000 {
            if let Some(said) = (!self.said.is_empty()).then(|| self.said.remove(0)) {
                self.history.push(said.clone());
                self.act(said);
                continue;
            }
            if let Some(pdu) = self.to_host.pop_front() {
                if self.allowed && self.up {
                    let mut random = |b: &mut [u8]| self.random.fill(b);
                    self.central.smp(HANDLE, &pdu, self.now, &mut random, &mut log(&mut self.said));
                }
                continue;
            }
            if self.keyboard.asked {
                self.keyboard_types();
                continue;
            }
            return;
        }
        panic!("never settled");
    }

    fn act(&mut self, said: Said) {
        match said {
            Said::Command(op::LE_CREATE_CONNECTION, p) => {
                assert_eq!(p.len(), 25);
                let peer = SmpAddress { bytes: p[6..12].try_into().unwrap(), random: p[5] == 1 };
                if self.keyboard.in_range && peer == self.keyboard.address {
                    let address = Address(peer.bytes);
                    assert!(self.central.accepts(&address, peer.random, true));
                    self.up = true;
                    self.keyboard.pairing = Some(Pairing::respond(self.keyboard_config(), peer, HOST, self.now));
                    self.central.start(HANDLE, &address, peer.random, self.now, &mut log(&mut self.said));
                }
            }
            Said::Command(op::LE_CREATE_CONNECTION_CANCEL, p) => {
                assert!(p.is_empty());
                self.central.connect_failed(0x02, &mut log(&mut self.said));
            }
            Said::Command(op::LE_ENABLE_ENCRYPTION, p) => {
                assert_eq!(p.len(), 28);
                assert_eq!(p[..2], HANDLE.to_le_bytes());
                assert_eq!(p[2..12], [0; 10], "Rand and EDIV zero");
                if self.silent {
                    return;
                }
                let on = self.keyboard.key.is_some_and(|k| k[..] == p[12..]);
                self.central.encryption(HANDLE, on, &mut log(&mut self.said));
                if on {
                    let mut outs = Vec::new();
                    if let Some(pairing) = self.keyboard.pairing.as_mut() {
                        pairing.encrypted(&mut keyboard_sink(&mut outs));
                    }
                    self.keyboard_out(outs);
                }
            }
            Said::Command(op::DISCONNECT, p) => {
                assert_eq!(p[..2], HANDLE.to_le_bytes());
                self.link_down();
            }
            Said::Command(op::LE_SET_SCAN_PARAMETERS, p) => {
                assert_eq!(p.len(), 7);
                assert!(!self.scanning, "set up while it scans");
                self.passive = p[0] == 0;
            }
            Said::Command(op::LE_SET_SCAN_ENABLE, p) => {
                assert_eq!(p.len(), 2);
                assert!(p[0] == 0 || self.passive, "a scan of this host's own must be passive");
                assert_ne!(self.scanning, p[0] == 1, "the scanner set as it was");
                self.scanning = p[0] == 1;
            }
            Said::Command(opcode, _) => panic!("an unexpected command {opcode:#06x}"),
            Said::Smp(pdu) => {
                assert!(self.allowed, "an SMP PDU sent while the channel is not the host's");
                let mut outs = Vec::new();
                let mut random = |b: &mut [u8]| self.random.fill(b);
                if let Some(pairing) = self.keyboard.pairing.as_mut() {
                    pairing.receive(&pdu, self.now, &mut random, &mut keyboard_sink(&mut outs));
                }
                self.keyboard_out(outs);
            }
            Said::Allow(on) => self.allowed = on,
            Said::Security(security) => self.security = security,
            Said::Compare(_) => {
                let same = self.same;
                self.central.confirm(same, &mut log(&mut self.said));
            }
            _ => {}
        }
    }

    fn link_down(&mut self) {
        self.up = false;
        self.allowed = false;
        self.security = Security::None;
        self.keyboard.pairing = None;
        self.keyboard.asked = false;
        self.central.link_down(HANDLE, &mut log(&mut self.said));
        self.settle();
    }

    /// The keyboard advertises, connectable, from its address now.
    fn advertise(&mut self) -> bool {
        let address = self.keyboard.address;
        let asked = self.central.advertised(address, true, self.now, &mut log(&mut self.said));
        self.settle();
        asked
    }

    fn watch(&mut self, on: bool) {
        self.central.watch(on, &mut log(&mut self.said));
        self.settle();
    }

    fn saw(&self, f: impl Fn(&Said) -> bool) -> bool {
        self.history.iter().any(f)
    }

    fn paired(&self) -> Option<Bond> {
        self.history.iter().find_map(|s| if let Said::Paired(b) = s { Some(*b) } else { None })
    }

    fn failed(&self) -> Option<Why> {
        self.history.iter().find_map(|s| if let Said::Failed(w) = s { Some(*w) } else { None })
    }
}

/// The keyboard side's outputs: a PDU to send, its key, whether its user
/// was asked for the passkey.
fn keyboard_sink(outs: &mut Vec<(Option<Vec<u8>>, Option<[u8; 16]>, bool)>) -> impl FnMut(smp::Out) + '_ {
    move |o| match o {
        smp::Out::Send(pdu) => outs.push((Some(pdu.to_vec()), None, false)),
        smp::Out::Key(Secret(key)) => outs.push((None, Some(key), false)),
        smp::Out::AskPasskey => outs.push((None, None, true)),
        // Its user says yes: a comparison here is the host's user's to
        // refuse (`World::same`).
        smp::Out::Compare(_) => outs.push((None, None, true)),
        _ => {}
    }
}

/// A resolvable private address made with `irk` (Core Vol 6 Part B
/// 1.3.2.2): prand (top bits 01) above, its hash below.
fn private_address(irk: &[u8; 16], prand: [u8; 3]) -> SmpAddress {
    let prand = [prand[0], prand[1], (prand[2] & 0x3F) | 0x40];
    let hash = smp::ah(irk, &prand);
    SmpAddress { bytes: [hash[0], hash[1], hash[2], prand[0], prand[1], prand[2]], random: true }
}

#[test]
fn a_keyboard_is_paired_by_the_passkey_the_host_shows_and_bonded() {
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.connect().unwrap();
    assert!(world.saw(|s| *s == Said::Connected(KEYBOARD)));
    assert!(world.saw(|s| matches!(s, Said::Show(v) if *v <= smp::PASSKEY_MAX)));
    let bond = world.paired().expect("paired");
    assert!(bond.authenticated && bond.bonding);
    assert_eq!(bond.peer_irk, Some(Secret(IRK)));
    assert_eq!(bond.peer_identity, Some(KEYBOARD));
    assert_eq!(Some(bond.ltk.0), world.keyboard.key, "both sides have the key");
    assert_eq!(world.security, Security::Authenticated);
    assert!(!world.allowed, "the pairing channel is taken back after");
    assert!(world.up && world.failed().is_none());
    assert_eq!(world.central.bonds().count(), 1);
    assert_eq!(world.central.bonds().next().unwrap().peer, KEYBOARD);
}

#[test]
fn a_bonded_keyboard_is_encrypted_with_its_bond_and_not_paired_again() {
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.connect().unwrap();
    let bond = world.paired().unwrap();
    world.link_down();
    world.history.clear();
    world.connect().unwrap();
    assert!(world.saw(|s| *s == Said::Secured(true)));
    assert!(!world.saw(|s| matches!(s, Said::Smp(_) | Said::Allow(true) | Said::Show(_))), "no pairing: {:?}", world.history);
    let key = world.history.iter().find_map(|s| match s {
        Said::Command(op::LE_ENABLE_ENCRYPTION, p) => Some(p[12..].to_vec()),
        _ => None,
    });
    assert_eq!(key, Some(bond.ltk.0.to_vec()));
    assert_eq!(world.security, Security::Authenticated);
}

#[test]
fn a_bonded_keyboard_on_a_private_address_is_known_by_its_identity_key() {
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.connect().unwrap();
    world.link_down();
    world.history.clear();
    world.keyboard.address = private_address(&IRK, [0x31, 0x32, 0x33]);
    world.connect().unwrap();
    assert!(world.saw(|s| *s == Said::Secured(true)), "{:?}", world.history);
    // Another device's private address is not the keyboard's.
    world.link_down();
    world.history.clear();
    world.keyboard.address = private_address(&[0x77; 16], [0x31, 0x32, 0x33]);
    world.keyboard.key = None;
    world.connect().unwrap();
    assert!(world.saw(|s| matches!(s, Said::Allow(true))), "paired as a new device");
}

#[test]
fn a_keyboard_that_lost_its_bond_is_closed_and_the_bond_kept() {
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.connect().unwrap();
    world.link_down();
    world.history.clear();
    // The keyboard forgot its key (or is another device with its address).
    world.keyboard.key = Some([0xEE; 16]);
    world.connect().unwrap();
    assert_eq!(world.failed(), Some(Why::Encryption));
    assert!(world.saw(|s| *s == Said::Command(op::DISCONNECT, vec![HANDLE as u8, 0, AUTHENTICATION_FAILURE])));
    assert!(!world.up);
    assert_eq!(world.central.bonds().count(), 1, "only the user forgets a bond");
    assert!(!world.saw(|s| matches!(s, Said::Allow(true))), "no pairing because a device asked for one");
    // Forgotten by the user: paired again.
    assert!(world.central.forget(&KEYBOARD));
    assert_eq!(world.central.bonds().count(), 0);
    world.history.clear();
    world.keyboard.key = None;
    world.connect().unwrap();
    assert!(world.paired().is_some());
}

#[test]
fn a_wrong_passkey_fails_closes_the_link_and_keeps_no_bond() {
    let mut world = World::new(io::KEYBOARD_ONLY);
    // Typed: anything but what is shown (one of its bits differs).
    world.keyboard.types = Some(1_000_000 - 1);
    world.connect().unwrap();
    if world.paired().is_some() {
        // The shown passkey happened to be 999999: type another.
        panic!("the test's random bytes chose 999999");
    }
    assert!(matches!(world.failed(), Some(Why::Pairing { reason: smp::reason::CONFIRM_VALUE_FAILED, .. })), "{:?}", world.failed());
    assert!(!world.up && world.central.bonds().count() == 0);
    assert!(world.saw(|s| *s == Said::Security(Security::None)));
}

#[test]
fn numeric_comparison_answered_no_fails() {
    let mut world = World::new(io::KEYBOARD_DISPLAY);
    world.same = false;
    world.connect().unwrap();
    assert!(world.saw(|s| matches!(s, Said::Compare(_))));
    assert!(matches!(world.failed(), Some(Why::Pairing { reason: smp::reason::NUMERIC_COMPARISON_FAILED, by_peer: false })));
    // Answered yes: paired, authenticated.
    let mut world = World::new(io::KEYBOARD_DISPLAY);
    world.connect().unwrap();
    assert!(world.paired().unwrap().authenticated);
}

#[test]
fn just_works_leaves_a_link_encrypted_not_authenticated() {
    let mut world = World::new(io::NO_INPUT_NO_OUTPUT);
    world.connect().unwrap();
    let bond = world.paired().unwrap();
    assert!(!bond.authenticated);
    assert_eq!(world.security, Security::Encrypted);
    // And so again with its bond.
    world.link_down();
    world.history.clear();
    world.connect().unwrap();
    assert!(world.saw(|s| *s == Said::Secured(false)));
    assert_eq!(world.security, Security::Encrypted);
}

#[test]
fn one_connection_at_a_time_and_one_link_per_device() {
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.keyboard.in_range = false;
    world.connect().unwrap();
    assert!(world.central.is_connecting());
    assert_eq!(world.connect(), Err(Why::Busy));
    let other = SmpAddress { bytes: [9; 6], random: false };
    assert_eq!(world.central.connect(other, 0, &mut log(&mut world.said)), Err(Why::Busy));
    // Not made in time: cancelled, and said so when the controller says.
    world.central.tick(CONNECT_TIMEOUT_MS - 1, &mut log(&mut world.said));
    assert!(world.said.is_empty());
    world.central.tick(CONNECT_TIMEOUT_MS, &mut log(&mut world.said));
    world.central.tick(CONNECT_TIMEOUT_MS + 5, &mut log(&mut world.said));
    assert_eq!(world.said.iter().filter(|s| **s == Said::Command(op::LE_CREATE_CONNECTION_CANCEL, vec![])).count(), 1, "cancelled once");
    world.settle();
    assert_eq!(world.failed(), Some(Why::TimedOut));
    assert!(!world.central.is_connecting());
    // In range: connected; a second connection to it is busy.
    world.keyboard.in_range = true;
    world.history.clear();
    world.connect().unwrap();
    assert!(world.paired().is_some());
    assert_eq!(world.connect(), Err(Why::Busy));
}

#[test]
fn the_user_cancels_a_connection_or_a_pairing() {
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.keyboard.in_range = false;
    world.connect().unwrap();
    world.central.cancel(&mut log(&mut world.said));
    world.settle();
    assert_eq!(world.failed(), Some(Why::Cancelled));
    // A controller that made the connection anyway, past the cancel: its
    // failure with another status is still the user's cancel.
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.keyboard.in_range = false;
    world.connect().unwrap();
    world.central.cancel(&mut log(&mut world.said));
    world.said.clear();
    world.central.connect_failed(0x3E, &mut log(&mut world.said));
    assert_eq!(world.said, [Said::Failed(Why::Cancelled)]);
    // Failed by the controller itself: its status.
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.keyboard.in_range = false;
    world.connect().unwrap();
    world.central.connect_failed(0x3E, &mut log(&mut world.said));
    assert_eq!(world.said, [Said::Failed(Why::NotConnected(0x3E))]);
}

#[test]
fn links_not_asked_for_are_not_taken() {
    let world = World::new(io::KEYBOARD_ONLY);
    let address = Address(KEYBOARD.bytes);
    assert!(!world.central.accepts(&address, true, true), "nothing asked for");
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.keyboard.in_range = false;
    world.connect().unwrap();
    assert!(!world.central.accepts(&address, true, false), "this host the peripheral");
    assert!(!world.central.accepts(&address, false, true), "the same bytes, a public address: another device");
    assert!(!world.central.accepts(&Address([9; 6]), true, true), "another device");
    assert!(world.central.accepts(&address, true, true));
    // A start for a device not asked for does nothing.
    world.central.start(HANDLE, &Address([9; 6]), true, 0, &mut log(&mut world.said));
    assert!(world.said.is_empty());
}

#[test]
fn a_link_lost_while_pairing_fails_it() {
    let mut world = World::new(io::KEYBOARD_ONLY);
    // The keyboard's user never types: the pairing waits.
    world.keyboard.types = None;
    world.keyboard.io = io::KEYBOARD_ONLY;
    let peer = world.keyboard.address;
    world.central.connect(peer, 0, &mut log(&mut world.said)).unwrap();
    // Up, but stop before the keyboard answers.
    let said = std::mem::take(&mut world.said);
    for s in said {
        world.history.push(s.clone());
        if let Said::Command(op::LE_CREATE_CONNECTION, _) = s {
            world.up = true;
            world.central.start(HANDLE, &Address(peer.bytes), peer.random, 0, &mut log(&mut world.said));
        }
    }
    assert!(world.said.iter().any(|s| matches!(s, Said::Smp(pdu) if pdu[0] == smp::code::PAIRING_REQUEST)));
    world.said.clear();
    world.central.link_down(HANDLE, &mut log(&mut world.said));
    assert_eq!(world.said, [Said::Failed(Why::LinkLost)]);
    // And a pairing never answered times out: 30 s.
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.central.connect(peer, 0, &mut log(&mut world.said)).unwrap();
    world.said.clear();
    world.central.start(HANDLE, &Address(peer.bytes), peer.random, 0, &mut log(&mut world.said));
    world.said.clear();
    world.central.tick(smp::TIMEOUT_MS, &mut log(&mut world.said));
    assert!(world.said.contains(&Said::Failed(Why::Pairing { reason: smp::reason::TIMEOUT, by_peer: false })), "{:?}", world.said);
    assert!(world.said.contains(&Said::Command(op::DISCONNECT, vec![HANDLE as u8, 0, AUTHENTICATION_FAILURE])));
}

#[test]
fn encryption_lost_on_a_secure_link_closes_it() {
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.connect().unwrap();
    world.history.clear();
    world.central.encryption(HANDLE, false, &mut log(&mut world.said));
    world.settle();
    assert_eq!(world.failed(), Some(Why::Encryption));
    assert!(!world.up);
}

#[test]
fn bonds_are_kept_one_per_device_and_the_oldest_gives_way() {
    let mut central = Central::new(HOST, Central::host_config());
    let bond = |n: u8| Stored {
        peer: SmpAddress { bytes: [n; 6], random: false },
        bond: Bond { ltk: Secret([n; 16]), authenticated: true, method: smp::Method::NumericComparison, bonding: true, peer_irk: None, peer_identity: None },
    };
    for n in 0..BONDS as u8 {
        assert!(central.add_bond(bond(n)));
    }
    assert!(!central.add_bond(bond(99)), "full");
    // A pairing's bond for a device that has one replaces it...
    let mut again = bond(3);
    again.bond.ltk = Secret([0xAA; 16]);
    central.keep(again);
    assert_eq!(central.bonds().count(), BONDS);
    assert_eq!(central.bonds().find(|b| b.peer.bytes == [3; 6]).unwrap().bond.ltk, Secret([0xAA; 16]));
    // ...and one for a new device, when full, takes the oldest's place.
    central.keep(bond(50));
    assert_eq!(central.bonds().count(), BONDS);
    assert!(central.bonds().all(|b| b.peer.bytes != [0; 6]));
    assert!(central.bonds().any(|b| b.peer.bytes == [50; 6]));
    // A bond found by identity: the device paired on a private address,
    // then again on another.
    let mut central = Central::new(HOST, Central::host_config());
    let first = private_address(&IRK, [1, 2, 3]);
    let mut stored = Stored { peer: first, bond: bond(1).bond };
    stored.bond.peer_irk = Some(Secret(IRK));
    stored.bond.peer_identity = Some(KEYBOARD);
    central.keep(stored);
    let mut second = stored;
    second.peer = private_address(&IRK, [4, 5, 6]);
    second.bond.ltk = Secret([2; 16]);
    central.keep(second);
    assert_eq!(central.bonds().count(), 1, "the same device");
    assert!(central.forget(&KEYBOARD), "forgotten by its identity");
    assert_eq!(central.bonds().count(), 0);
}

#[test]
fn a_pairing_without_a_bond_asked_keeps_none() {
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.keyboard_bonds = false;
    world.connect().unwrap();
    let bond = world.paired().expect("paired, for this link only");
    assert!(!bond.bonding && bond.authenticated);
    assert_eq!(world.central.bonds().count(), 0);
    // Next time: paired again.
    world.link_down();
    world.history.clear();
    world.keyboard.key = None;
    world.connect().unwrap();
    assert!(world.saw(|s| matches!(s, Said::Allow(true))));
}

#[test]
fn a_public_address_is_never_taken_for_a_private_one() {
    // The same six bytes as a private address the keyboard's key makes,
    // but public: another device, whatever its bytes.
    let private = private_address(&IRK, [7, 8, 9]);
    let public = SmpAddress { bytes: private.bytes, random: false };
    let stored = Stored {
        peer: KEYBOARD,
        bond: Bond { ltk: Secret([1; 16]), authenticated: true, method: smp::Method::NumericComparison, bonding: true, peer_irk: Some(Secret(IRK)), peer_identity: Some(KEYBOARD) },
    };
    assert!(stored.matches(&private));
    assert!(!stored.matches(&public));
}

#[test]
fn keys_do_not_show_in_what_is_said() {
    let shown = format!("{:?}", Do::Paired { handle: 1, peer: HOST, bond: Bond { ltk: Secret([0xAB; 16]), authenticated: true, method: smp::Method::JustWorks, bonding: true, peer_irk: Some(Secret([0xCD; 16])), peer_identity: None } });
    assert!(!shown.contains("171") && !shown.contains("205"), "{shown}");
}

#[test]
fn a_bonded_keyboard_that_comes_back_is_reconnected_and_not_paired() {
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.connect().unwrap();
    world.watch(true);
    assert!(!world.scanning, "its only bond has a link: nothing to wait for");
    world.link_down();
    assert!(world.scanning && world.central.is_scanning(), "a bonded device without a link: scanning for it");
    world.history.clear();
    // Back, on a private address of its own.
    world.keyboard.address = private_address(&IRK, [0x41, 0x42, 0x43]);
    assert!(world.advertise());
    assert!(world.saw(|s| *s == Said::Secured(true)), "{:?}", world.history);
    assert!(!world.saw(|s| matches!(s, Said::Smp(_) | Said::Allow(true) | Said::Show(_))), "no pairing on a reconnection");
    assert_eq!(world.security, Security::Authenticated);
    assert!(!world.scanning, "nothing left to wait for");
    // The scanner went off before the connection was asked for.
    let off = world.history.iter().position(|s| *s == Said::Command(op::LE_SET_SCAN_ENABLE, vec![0, 0]));
    let create = world.history.iter().position(|s| matches!(s, Said::Command(op::LE_CREATE_CONNECTION, _)));
    assert!(off.unwrap() < create.unwrap());
    // Watching off: no scan when it goes again.
    world.watch(false);
    world.link_down();
    assert!(!world.scanning);
}

#[test]
fn the_hosts_own_search_pauses_the_scan() {
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.connect().unwrap();
    world.watch(true);
    world.link_down();
    assert!(world.scanning);
    world.central.pause(true, &mut log(&mut world.said));
    world.settle();
    assert!(!world.scanning);
    assert!(!world.advertise(), "not answered while paused");
    world.central.pause(false, &mut log(&mut world.said));
    world.settle();
    assert!(world.scanning);
    assert!(world.advertise());
}

#[test]
fn a_device_that_fails_a_reconnection_waits_longer_each_time() {
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.connect().unwrap();
    world.watch(true);
    world.link_down();
    // Another device with the keyboard's address: it has no key.
    let real = world.keyboard.key;
    world.keyboard.key = Some([0xEE; 16]);
    world.now = 1_000;
    assert!(world.advertise());
    assert_eq!(world.failed(), Some(Why::Encryption));
    assert!(!world.up);
    assert!(world.scanning, "still waiting for the real one");
    let mut wait = RETRY_FIRST_MS;
    for _ in 0..8 {
        let failed_at = world.now;
        world.now = failed_at + wait - 1;
        assert!(!world.advertise(), "tried again before its wait ({wait} ms) was over");
        world.now = failed_at + wait;
        world.history.clear();
        assert!(world.advertise());
        assert_eq!(world.failed(), Some(Why::Encryption));
        wait = (wait * 2).min(RETRY_MAX_MS);
    }
    assert_eq!(wait, RETRY_MAX_MS);
    // The real keyboard: secured, and its waits start over.
    world.keyboard.key = real;
    world.now += wait;
    world.history.clear();
    assert!(world.advertise());
    assert!(world.saw(|s| *s == Said::Secured(true)));
    world.link_down();
    world.keyboard.key = Some([0xEE; 16]);
    assert!(world.advertise());
    let failed_at = world.now;
    world.now = failed_at + RETRY_FIRST_MS;
    assert!(world.advertise(), "the first wait again after a success");
    // A connection that is never made counts as a failure too.
    world.now += 2 * RETRY_FIRST_MS;
    world.keyboard.in_range = false;
    world.history.clear();
    assert!(world.central.advertised(world.keyboard.address, true, world.now, &mut log(&mut world.said)));
    world.settle();
    world.now += CONNECT_TIMEOUT_MS;
    world.central.tick(world.now, &mut log(&mut world.said));
    world.settle();
    assert_eq!(world.failed(), Some(Why::TimedOut));
    assert!(!world.central.advertised(world.keyboard.address, true, world.now + 1, &mut log(&mut world.said)));
}

#[test]
fn the_scan_starts_again_when_a_wait_is_over() {
    // The controller says each device once a scan: one that advertised
    // while it waited would otherwise not be said again.
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.connect().unwrap();
    world.watch(true);
    world.link_down();
    world.keyboard.key = Some([0xEE; 16]);
    world.now = 1_000;
    assert!(world.advertise());
    let failed_at = world.now;
    world.central.tick(failed_at + RETRY_FIRST_MS - 1, &mut log(&mut world.said));
    world.history.clear();
    world.settle();
    assert!(world.history.is_empty(), "no restart before the wait is over: {:?}", world.history);
    world.central.tick(failed_at + RETRY_FIRST_MS, &mut log(&mut world.said));
    world.settle();
    assert_eq!(
        world.history,
        [
            Said::Command(op::LE_SET_SCAN_ENABLE, vec![0, 0]),
            Said::Command(op::LE_SET_SCAN_PARAMETERS, vec![0, 0x60, 0, 0x30, 0, 0, 0]),
            Said::Command(op::LE_SET_SCAN_ENABLE, vec![1, 1]),
        ]
    );
    assert!(world.scanning);
    // Only once.
    world.history.clear();
    world.central.tick(failed_at + RETRY_FIRST_MS + 100, &mut log(&mut world.said));
    world.settle();
    assert!(world.history.is_empty());
}

#[test]
fn only_a_bonded_devices_connectable_advertisement_is_answered() {
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.watch(true);
    assert!(!world.scanning, "no bonds: nothing to scan for");
    world.connect().unwrap();
    world.link_down();
    assert!(world.scanning);
    let keyboard = world.keyboard.address;
    assert!(!world.central.advertised(keyboard, false, 0, &mut log(&mut world.said)), "not connectable");
    let stranger = SmpAddress { bytes: [9, 9, 9, 9, 9, 9], random: false };
    assert!(!world.central.advertised(stranger, true, 0, &mut log(&mut world.said)));
    assert!(!world.central.advertised(private_address(&[0x77; 16], [1, 2, 3]), true, 0, &mut log(&mut world.said)));
    // The same bytes as a public address are another device.
    assert!(!world.central.advertised(SmpAddress { random: false, ..keyboard }, true, 0, &mut log(&mut world.said)));
    world.settle();
    assert!(world.said.is_empty() && !world.up);
    // Forgotten: no longer scanned for.
    assert!(world.central.forget(&KEYBOARD));
    world.central.tick(world.now, &mut log(&mut world.said));
    world.settle();
    assert!(!world.scanning);
    assert!(!world.advertise());
}

#[test]
fn a_reconnection_never_pairs_even_if_its_bond_is_forgotten_meanwhile() {
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.connect().unwrap();
    world.watch(true);
    world.link_down();
    world.history.clear();
    let address = world.keyboard.address;
    assert!(world.central.advertised(address, true, world.now, &mut log(&mut world.said)));
    assert!(world.central.is_busy(), "a Pair request now would be refused");
    // The user forgets it before the connection is made.
    assert!(world.central.forget(&KEYBOARD));
    world.settle();
    assert!(!world.saw(|s| matches!(s, Said::Allow(true) | Said::Smp(_))), "{:?}", world.history);
    assert!(world.saw(|s| matches!(s, Said::Command(op::DISCONNECT, _))));
    assert!(!world.up);
    assert!(!world.central.is_busy());
}

#[test]
fn a_pairing_stops_the_scan_until_it_is_over() {
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.connect().unwrap();
    world.watch(true);
    world.link_down();
    assert!(world.scanning);
    // The user pairs another device: the scanner is off while it runs.
    world.keyboard.address = SmpAddress { bytes: [0x21, 0x22, 0x23, 0x24, 0x25, 0xC6], random: true };
    world.keyboard.key = None;
    world.history.clear();
    let peer = world.keyboard.address;
    world.central.connect(peer, world.now, &mut log(&mut world.said)).unwrap();
    assert!(world.said.first() == Some(&Said::Command(op::LE_SET_SCAN_ENABLE, vec![0, 0])), "{:?}", world.said);
    world.settle();
    assert!(world.paired().is_some());
    // The harness's keyboard gives the same identity: the same device,
    // its one bond replaced - and up, so nothing is waited for.
    assert_eq!(world.central.bonds().count(), 1);
    assert!(!world.scanning);
    // Gone again: waited for again.
    world.link_down();
    assert!(world.scanning);
}

#[test]
fn no_scan_while_a_connection_is_made_or_a_pairing_runs() {
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.connect().unwrap();
    world.watch(true);
    world.link_down();
    // A reconnection that takes time: the time passes, the scan stays off.
    world.keyboard.in_range = false;
    assert!(world.advertise());
    assert!(!world.scanning);
    world.now += 1_000;
    world.central.tick(world.now, &mut log(&mut world.said));
    world.settle();
    assert!(!world.scanning, "scanning again while a connection is being made");
    world.now += CONNECT_TIMEOUT_MS;
    world.central.tick(world.now, &mut log(&mut world.said));
    world.settle();
    assert!(world.scanning, "back to waiting once it failed");
    // A pairing of the user's: no scan from its start to its end.
    world.keyboard.in_range = true;
    world.keyboard.address = SmpAddress { bytes: [0x21, 0x22, 0x23, 0x24, 0x25, 0xC6], random: true };
    world.keyboard.key = None;
    world.history.clear();
    let peer = world.keyboard.address;
    world.central.connect(peer, world.now, &mut log(&mut world.said)).unwrap();
    world.settle();
    let start = world.history.iter().position(|s| *s == Said::Allow(true)).unwrap();
    let end = world.history.iter().position(|s| matches!(s, Said::Paired(_))).unwrap();
    assert!(
        !world.history[start..end].iter().any(|s| *s == Said::Command(op::LE_SET_SCAN_ENABLE, vec![1, 1])),
        "scanning during the pairing: {:?}",
        world.history
    );
}

#[test]
fn a_reconnection_lost_before_it_is_encrypted_counts_as_failed() {
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.connect().unwrap();
    world.watch(true);
    world.link_down();
    world.silent = true;
    world.history.clear();
    assert!(world.advertise());
    assert!(world.up && world.central.is_busy(), "encrypting with the bond: a Pair request waits");
    world.link_down();
    assert_eq!(world.failed(), Some(Why::LinkLost));
    assert!(!world.central.is_busy());
    assert!(!world.advertise(), "it waits before it is tried again");
    world.now += RETRY_FIRST_MS;
    assert!(world.advertise());
}
