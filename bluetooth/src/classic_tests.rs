//! The classic pairer's tests (bt-classic-1): a controller made here
//! runs Secure Simple Pairing's events as a real one does, with a device
//! of a given I/O capability, the key type it would give, and whether it
//! has the bond's key.

use super::*;
use std::vec::Vec;

const DEVICE: Address = Address([0x11, 0x22, 0x33, 0x44, 0x55, 0x66]);
const OTHER: Address = Address([0x77; 6]);
const HANDLE: u16 = 0x0B;
const KEY: [u8; 16] = [0x4C; 16];

#[derive(Clone, Debug, PartialEq)]
enum Said {
    Command(u16, Vec<u8>),
    Security(Security),
    Show(u32),
    Ask,
    Compare(u32),
    Connected,
    Paired(bool),
    Secured(bool),
    Failed(Why),
}

fn log(said: &mut Vec<Said>) -> impl FnMut(Do) + '_ {
    move |d| {
        said.push(match d {
            Do::Command { opcode, parameters } => Said::Command(opcode, parameters.to_vec()),
            Do::Security { handle, security } => {
                assert_eq!(handle, HANDLE);
                Said::Security(security)
            }
            Do::Show(v) => Said::Show(v),
            Do::Ask => Said::Ask,
            Do::Compare(v) => Said::Compare(v),
            Do::Connected { handle, peer } => {
                assert_eq!((handle, peer), (HANDLE, DEVICE));
                Said::Connected
            }
            Do::Paired { authenticated, .. } => Said::Paired(authenticated),
            Do::Secured { authenticated, .. } => Said::Secured(authenticated),
            Do::Failed { why, .. } => Said::Failed(why),
        })
    }
}

fn event(code: u8, parameters: &[u8]) -> Vec<u8> {
    let mut bytes = vec![code, parameters.len() as u8];
    bytes.extend_from_slice(parameters);
    bytes
}

fn with_address(address: &Address, rest: &[u8]) -> Vec<u8> {
    let mut p = address.0.to_vec();
    p.extend_from_slice(rest);
    p
}

/// The device: its I/O capability, the key type its pairing gives, the
/// key it keeps from a pairing before, the user's actions.
struct World {
    pairer: Pairer,
    said: Vec<Said>,
    history: Vec<Said>,
    now: u64,
    io: u8,
    key_type: u8,
    /// The key the device has (from a pairing).
    device_key: Option<[u8; 16]>,
    /// Encryption Change's value the controller gives; the key size.
    enabled: u8,
    key_size: u8,
    /// The digits the user types on the device after Show (None: what is
    /// shown); the answer to Compare; the passkey typed here after Ask.
    types: Option<u32>,
    same: bool,
    host_types: Option<u32>,
    in_range: bool,
    up: bool,
    /// The controller's events for this step, given in turn.
    pending: Vec<Vec<u8>>,
    /// A wrong passkey or a "no": the pairing fails at its end.
    wrong: bool,
    /// What the shown or compared value was.
    value: u32,
}

impl World {
    fn new(io: u8) -> World {
        World {
            pairer: Pairer::new(),
            said: Vec::new(),
            history: Vec::new(),
            now: 0,
            io,
            key_type: KEY_AUTHENTICATED_P256,
            device_key: None,
            enabled: AES_CCM,
            key_size: KEY_SIZE,
            types: None,
            same: true,
            host_types: None,
            in_range: true,
            up: false,
            pending: Vec::new(),
            wrong: false,
            value: 123_456,
        }
    }

    fn give(&mut self, bytes: Vec<u8>) {
        let parsed = Event::parse(&bytes).unwrap();
        let taken = self.pairer.on_event(&parsed, self.now, &mut log(&mut self.said));
        assert!(taken, "an event for the device not taken: {bytes:02x?}");
    }

    fn connect(&mut self) -> Result<(), Why> {
        let r = self.pairer.connect(DEVICE, self.now, &mut log(&mut self.said));
        self.settle();
        r
    }

    fn settle(&mut self) {
        for _ in 0..500 {
            if !self.said.is_empty() {
                let said = self.said.remove(0);
                self.history.push(said.clone());
                self.act(said);
                continue;
            }
            if !self.pending.is_empty() {
                let next = self.pending.remove(0);
                self.give(next);
                continue;
            }
            return;
        }
        panic!("never settled");
    }

    /// What the controller and the device do, said to the host.
    fn act(&mut self, said: Said) {
        match said {
            Said::Command(op::CREATE_CONNECTION, p) => {
                assert_eq!(p.len(), 13);
                assert_eq!(p[..6], DEVICE.0);
                if self.in_range {
                    assert!(self.pairer.accepts(&DEVICE));
                    self.up = true;
                    self.pairer.start(HANDLE, &DEVICE, self.now, &mut log(&mut self.said));
                }
            }
            Said::Command(op::CREATE_CONNECTION_CANCEL, p) => {
                assert_eq!(p, DEVICE.0);
                self.pairer.connect_failed(&DEVICE, 0x02, &mut log(&mut self.said));
            }
            Said::Command(op::AUTHENTICATION_REQUESTED, p) => {
                assert_eq!(p, HANDLE.to_le_bytes());
                self.pending.push(event(ev::LINK_KEY_REQUEST, &DEVICE.0));
            }
            Said::Command(op::LINK_KEY_REQUEST_REPLY, p) => {
                assert_eq!(p.len(), 22);
                assert_eq!(p[..6], DEVICE.0);
                let same = self.device_key.is_some_and(|k| k[..] == p[6..]);
                // The device without that key: "PIN or key missing".
                self.pending.push(event(ev::AUTHENTICATION_COMPLETE, &[if same { 0 } else { 0x06 }, HANDLE as u8, 0]));
            }
            Said::Command(op::LINK_KEY_REQUEST_NEGATIVE_REPLY, p) => {
                assert_eq!(p, DEVICE.0);
                self.pending.push(event(ev::IO_CAPABILITY_REQUEST, &DEVICE.0));
            }
            Said::Command(op::IO_CAPABILITY_REQUEST_REPLY, p) => {
                assert_eq!(p, with_address(&DEVICE, &[io::DISPLAY_YES_NO, 0, AUTH_MITM_DEDICATED_BONDING]));
                self.pending.push(event(ev::IO_CAPABILITY_RESPONSE, &with_address(&DEVICE, &[self.io, 0, 0x03])));
                let value = self.value.to_le_bytes();
                // What the controller does with DisplayYesNo here and the
                // device's capability (Core, vol 3, part C, 5.2.2.6): a
                // keyboard types what this host shows; any other a
                // comparison (a DisplayOnly device's confirmed by itself
                // there, by the user here; Just Works's, by nobody).
                match self.io {
                    io::KEYBOARD_ONLY => self.pending.push(event(ev::USER_PASSKEY_NOTIFICATION, &with_address(&DEVICE, &value))),
                    _ => self.pending.push(event(ev::USER_CONFIRMATION_REQUEST, &with_address(&DEVICE, &value))),
                }
            }
            Said::Command(op::IO_CAPABILITY_REQUEST_NEGATIVE_REPLY, p) => {
                assert_eq!(p[..6], DEVICE.0);
                self.finish(0x18);
            }
            Said::Show(v) => {
                assert_eq!(v, self.value);
                let typed = self.types.unwrap_or(v);
                self.wrong = typed != v;
                self.finish_pairing();
            }
            Said::Compare(v) => {
                assert_eq!(v, self.value);
                let same = self.same;
                assert!(self.pairer.confirm(same, &mut log(&mut self.said)));
            }
            Said::Ask => {
                let typed = self.host_types;
                assert!(self.pairer.passkey(typed, &mut log(&mut self.said)));
            }
            Said::Command(op::USER_CONFIRMATION_REQUEST_REPLY, p) => {
                assert_eq!(p, DEVICE.0);
                self.wrong = false;
                self.finish_pairing();
            }
            Said::Command(op::USER_CONFIRMATION_REQUEST_NEGATIVE_REPLY, p) | Said::Command(op::USER_PASSKEY_REQUEST_NEGATIVE_REPLY, p) => {
                assert_eq!(p, DEVICE.0);
                self.wrong = true;
                self.finish_pairing();
            }
            Said::Command(op::USER_PASSKEY_REQUEST_REPLY, p) => {
                assert_eq!(p.len(), 10);
                assert_eq!(p[..6], DEVICE.0);
                self.wrong = u32::from_le_bytes([p[6], p[7], p[8], p[9]]) != self.value;
                self.finish_pairing();
            }
            Said::Command(op::SET_CONNECTION_ENCRYPTION, p) => {
                assert_eq!(p, [HANDLE as u8, 0, 1]);
                let enabled = self.enabled;
                self.pairer.encryption(HANDLE, 0, enabled, &mut log(&mut self.said));
            }
            Said::Command(op::READ_ENCRYPTION_KEY_SIZE, p) => {
                assert_eq!(p, HANDLE.to_le_bytes());
                // Command Complete: commands 1, the opcode, status, handle,
                // size.
                let o = op::READ_ENCRYPTION_KEY_SIZE.to_le_bytes();
                self.pending.push(event(ev::COMMAND_COMPLETE, &[1, o[0], o[1], 0, HANDLE as u8, 0, self.key_size]));
            }
            Said::Command(op::DISCONNECT, p) => {
                assert_eq!(p, [HANDLE as u8, 0, AUTHENTICATION_FAILURE]);
                self.link_down();
            }
            Said::Command(opcode, _) => panic!("an unexpected command {opcode:#06x}"),
            _ => {}
        }
    }

    /// The pairing's end: Simple Pairing Complete, the key, then
    /// Authentication Complete.
    fn finish_pairing(&mut self) {
        if self.wrong {
            return self.finish(0x05);
        }
        let mut complete = vec![0];
        complete.extend_from_slice(&DEVICE.0);
        self.pending.push(event(ev::SIMPLE_PAIRING_COMPLETE, &complete));
        let mut p = with_address(&DEVICE, &KEY);
        p.push(self.key_type);
        self.pending.push(event(ev::LINK_KEY_NOTIFICATION, &p));
        self.device_key = Some(KEY);
        self.pending.push(event(ev::AUTHENTICATION_COMPLETE, &[0, HANDLE as u8, 0]));
    }

    fn finish(&mut self, status: u8) {
        let mut p = vec![status];
        p.extend_from_slice(&DEVICE.0);
        self.pending.push(event(ev::SIMPLE_PAIRING_COMPLETE, &p));
        self.pending.push(event(ev::AUTHENTICATION_COMPLETE, &[status, HANDLE as u8, 0]));
    }

    fn link_down(&mut self) {
        self.up = false;
        self.pending.clear();
        self.pairer.link_down(HANDLE, &mut log(&mut self.said));
        self.settle();
    }

    fn saw(&self, f: impl Fn(&Said) -> bool) -> bool {
        self.history.iter().any(f)
    }

    fn failed(&self) -> Option<Why> {
        self.history.iter().find_map(|s| if let Said::Failed(w) = s { Some(*w) } else { None })
    }

    fn security(&self) -> Option<Security> {
        self.history.iter().rev().find_map(|s| if let Said::Security(x) = s { Some(*x) } else { None })
    }
}

#[test]
fn a_keyboard_is_paired_by_the_passkey_shown_here_and_bonded() {
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.connect().unwrap();
    assert!(world.saw(|s| *s == Said::Show(123_456)));
    assert!(world.saw(|s| *s == Said::Paired(true)), "{:?}", world.history);
    assert_eq!(world.security(), Some(Security::Authenticated));
    let bond = world.pairer.bonds().next().copied().unwrap();
    assert_eq!((bond.peer, bond.key.0, bond.authenticated), (DEVICE, KEY, true));
    assert!(!world.pairer.is_busy());
    // In order: connected; key size read only after AES-CCM; secure last.
    let at = |f: &dyn Fn(&Said) -> bool| world.history.iter().position(f).unwrap();
    assert!(at(&|s| *s == Said::Connected) < at(&|s| matches!(s, Said::Show(_))));
    assert!(at(&|s| matches!(s, Said::Command(op::SET_CONNECTION_ENCRYPTION, _))) < at(&|s| matches!(s, Said::Command(op::READ_ENCRYPTION_KEY_SIZE, _))));
    assert!(at(&|s| matches!(s, Said::Command(op::READ_ENCRYPTION_KEY_SIZE, _))) < at(&|s| *s == Said::Security(Security::Authenticated)));
}

#[test]
fn a_wrong_passkey_fails_and_keeps_nothing() {
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.types = Some(654_321);
    world.connect().unwrap();
    assert_eq!(world.failed(), Some(Why::Pairing(0x05)));
    assert!(!world.up, "closed");
    assert_eq!(world.pairer.bonds().count(), 0);
    assert!(!world.saw(|s| matches!(s, Said::Security(Security::Authenticated | Security::Encrypted))));
}

#[test]
fn a_device_with_a_display_is_compared_and_one_that_shows_is_typed_here() {
    let mut world = World::new(io::DISPLAY_YES_NO);
    world.connect().unwrap();
    assert!(world.saw(|s| *s == Said::Compare(123_456)));
    assert!(world.saw(|s| *s == Said::Paired(true)));
    // "No": failed.
    let mut world = World::new(io::DISPLAY_YES_NO);
    world.same = false;
    world.connect().unwrap();
    assert_eq!(world.failed(), Some(Why::Pairing(0x05)));
    assert_eq!(world.pairer.bonds().count(), 0);
    // A device that only shows: its comparison is the user's here too,
    // never agreed to by itself (its key is type 7).
    let mut world = World::new(io::DISPLAY_ONLY);
    world.key_type = KEY_UNAUTHENTICATED_P256;
    world.connect().unwrap();
    assert!(world.saw(|s| *s == Said::Compare(123_456)), "{:?}", world.history);
    assert!(world.saw(|s| *s == Said::Paired(false)));
}

/// A passkey asked of this side (a controller that asks one: this host
/// says DisplayYesNo, so none should): the user's six digits sent, or a
/// negative reply.
fn asked(typed: Option<u32>) -> Vec<Said> {
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.pairer.connect(DEVICE, 0, &mut log(&mut world.said)).unwrap();
    world.pairer.start(HANDLE, &DEVICE, 0, &mut log(&mut world.said));
    world.give(event(ev::USER_PASSKEY_REQUEST, &DEVICE.0));
    world.said.clear();
    assert!(world.pairer.passkey(typed, &mut log(&mut world.said)));
    assert!(!world.pairer.passkey(typed, &mut log(&mut world.said)), "only once");
    world.said
}

#[test]
fn a_passkey_asked_here_is_sent_only_if_it_is_six_digits() {
    assert_eq!(asked(Some(123_456)), [Said::Command(op::USER_PASSKEY_REQUEST_REPLY, with_address(&DEVICE, &123_456u32.to_le_bytes()))]);
    assert_eq!(asked(None), [Said::Command(op::USER_PASSKEY_REQUEST_NEGATIVE_REPLY, DEVICE.0.to_vec())]);
    assert_eq!(asked(Some(PASSKEY_MAX + 1)), [Said::Command(op::USER_PASSKEY_REQUEST_NEGATIVE_REPLY, DEVICE.0.to_vec())]);
}

#[test]
fn just_works_is_agreed_to_without_asking_and_is_only_encrypted() {
    let mut world = World::new(io::NO_INPUT_NO_OUTPUT);
    world.key_type = KEY_UNAUTHENTICATED_P256;
    world.connect().unwrap();
    assert!(!world.saw(|s| matches!(s, Said::Compare(_) | Said::Show(_) | Said::Ask)), "{:?}", world.history);
    assert!(world.saw(|s| *s == Said::Paired(false)));
    assert_eq!(world.security(), Some(Security::Encrypted));
    assert!(!world.pairer.bonds().next().unwrap().authenticated);
}

#[test]
fn keys_that_are_not_secure_connections_are_never_kept() {
    // P-192 (4, 5), a combination key (0), a debug key (3), a changed
    // combination key (6).
    for kind in [0, 3, 4, 5, 6] {
        let mut world = World::new(io::KEYBOARD_ONLY);
        world.key_type = kind;
        world.connect().unwrap();
        assert_eq!(world.failed(), Some(Why::NotSecureConnections(kind)), "type {kind}");
        assert!(!world.up);
        assert_eq!(world.pairer.bonds().count(), 0, "type {kind} kept");
        assert!(!world.saw(|s| matches!(s, Said::Command(op::SET_CONNECTION_ENCRYPTION, _))));
    }
}

#[test]
fn encryption_must_be_aes_ccm_with_a_whole_key() {
    // E0 (1): not Secure Connections' encryption.
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.enabled = 1;
    world.connect().unwrap();
    assert_eq!(world.failed(), Some(Why::Encryption));
    assert_eq!(world.pairer.bonds().count(), 0);
    // Off.
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.enabled = 0;
    world.connect().unwrap();
    assert_eq!(world.failed(), Some(Why::Encryption));
    // Encryption Change with a failure status, whatever it says enabled.
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.pairer.connect(DEVICE, 0, &mut log(&mut world.said)).unwrap();
    world.pairer.start(HANDLE, &DEVICE, 0, &mut log(&mut world.said));
    world.up = true;
    world.give(event(ev::LINK_KEY_REQUEST, &DEVICE.0));
    world.give(event(ev::IO_CAPABILITY_REQUEST, &DEVICE.0));
    let mut key = with_address(&DEVICE, &KEY);
    key.push(KEY_AUTHENTICATED_P256);
    world.give(event(ev::LINK_KEY_NOTIFICATION, &key));
    world.give(event(ev::AUTHENTICATION_COMPLETE, &[0, HANDLE as u8, 0]));
    world.said.clear();
    world.pairer.encryption(HANDLE, 0x05, AES_CCM, &mut log(&mut world.said));
    world.settle();
    assert_eq!(world.failed(), Some(Why::Encryption));
    // Read Encryption Key Size failing, even if it says 16.
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.pairer.connect(DEVICE, 0, &mut log(&mut world.said)).unwrap();
    world.pairer.start(HANDLE, &DEVICE, 0, &mut log(&mut world.said));
    world.up = true;
    world.give(event(ev::LINK_KEY_REQUEST, &DEVICE.0));
    world.give(event(ev::IO_CAPABILITY_REQUEST, &DEVICE.0));
    world.give(event(ev::LINK_KEY_NOTIFICATION, &key));
    world.give(event(ev::AUTHENTICATION_COMPLETE, &[0, HANDLE as u8, 0]));
    world.pairer.encryption(HANDLE, 0, AES_CCM, &mut log(&mut world.said));
    world.said.clear();
    let o = op::READ_ENCRYPTION_KEY_SIZE.to_le_bytes();
    world.give(event(ev::COMMAND_COMPLETE, &[1, o[0], o[1], 0x0C, HANDLE as u8, 0, KEY_SIZE]));
    world.settle();
    assert_eq!(world.failed(), Some(Why::KeySize(0)));
    assert_eq!(world.pairer.bonds().count(), 0);
    // A short key (KNOB): 1, 7, 15 bytes.
    for size in [1, 7, 15] {
        let mut world = World::new(io::KEYBOARD_ONLY);
        world.key_size = size;
        world.connect().unwrap();
        assert_eq!(world.failed(), Some(Why::KeySize(size)));
        assert!(!world.up);
        assert_eq!(world.pairer.bonds().count(), 0);
        assert!(!world.saw(|s| matches!(s, Said::Security(Security::Authenticated))));
    }
}

#[test]
fn a_bonded_device_is_secured_with_its_key_and_never_paired_again() {
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.connect().unwrap();
    world.link_down();
    world.history.clear();
    world.connect().unwrap();
    assert!(world.saw(|s| *s == Said::Secured(true)), "{:?}", world.history);
    assert!(world.saw(|s| *s == Said::Command(op::LINK_KEY_REQUEST_REPLY, with_address(&DEVICE, &KEY))));
    assert!(!world.saw(|s| matches!(s, Said::Show(_) | Said::Command(op::IO_CAPABILITY_REQUEST_REPLY, _))));
    assert_eq!(world.security(), Some(Security::Authenticated));
    // The device lost its key: closed, the bond kept, no pairing.
    world.link_down();
    world.history.clear();
    world.device_key = Some([0xEE; 16]);
    world.connect().unwrap();
    assert_eq!(world.failed(), Some(Why::Pairing(0x06)));
    assert!(!world.up);
    assert_eq!(world.pairer.bonds().count(), 1, "only the user forgets a bond");
    // Forgotten by the user: paired again.
    assert!(world.pairer.forget(&DEVICE));
    world.history.clear();
    world.connect().unwrap();
    assert!(world.saw(|s| *s == Said::Paired(true)));
}

#[test]
fn a_bonds_link_asked_to_pair_again_is_refused() {
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.connect().unwrap();
    world.link_down();
    world.history.clear();
    // The controller asks to pair even though a key was given (as one
    // would after the device refused it, without saying so first).
    let r = world.pairer.connect(DEVICE, 0, &mut log(&mut world.said));
    assert!(r.is_ok());
    world.said.clear();
    world.pairer.start(HANDLE, &DEVICE, 0, &mut log(&mut world.said));
    world.said.clear();
    world.give(event(ev::LINK_KEY_REQUEST, &DEVICE.0));
    world.said.clear();
    world.give(event(ev::IO_CAPABILITY_REQUEST, &DEVICE.0));
    assert_eq!(world.said, [Said::Command(op::IO_CAPABILITY_REQUEST_NEGATIVE_REPLY, with_address(&DEVICE, &[0x18]))]);
}

#[test]
fn another_devices_pairing_events_are_left_to_the_policy() {
    let mut world = World::new(io::KEYBOARD_ONLY);
    let try_ = |pairer: &mut Pairer, bytes: Vec<u8>| {
        let mut said = Vec::new();
        let taken = pairer.on_event(&Event::parse(&bytes).unwrap(), 0, &mut log(&mut said));
        assert!(said.is_empty());
        taken
    };
    // Nothing being paired.
    for code in [ev::LINK_KEY_REQUEST, ev::IO_CAPABILITY_REQUEST, ev::USER_PASSKEY_REQUEST] {
        assert!(!try_(&mut world.pairer, event(code, &DEVICE.0)));
    }
    // Pairing DEVICE: OTHER's are not its, nor its link.
    world.pairer.connect(DEVICE, 0, &mut log(&mut world.said)).unwrap();
    assert!(world.pairer.accepts(&DEVICE));
    assert!(!world.pairer.accepts(&OTHER));
    world.pairer.start(HANDLE, &DEVICE, 0, &mut log(&mut world.said));
    for code in [ev::LINK_KEY_REQUEST, ev::IO_CAPABILITY_REQUEST, ev::USER_PASSKEY_REQUEST] {
        assert!(!try_(&mut world.pairer, event(code, &OTHER.0)));
    }
    let mut key = with_address(&OTHER, &KEY);
    key.push(KEY_AUTHENTICATED_P256);
    assert!(!try_(&mut world.pairer, event(ev::LINK_KEY_NOTIFICATION, &key)));
    assert!(!try_(&mut world.pairer, event(ev::AUTHENTICATION_COMPLETE, &[0, 0x0C, 0])), "another handle");
    let o = op::READ_ENCRYPTION_KEY_SIZE.to_le_bytes();
    assert!(!try_(&mut world.pairer, event(ev::COMMAND_COMPLETE, &[1, o[0], o[1], 0, HANDLE as u8, 0, 16])), "not asked for");
    // A link up to a device not asked for is not taken.
    assert!(!world.pairer.accepts(&OTHER));
}

#[test]
fn one_at_a_time_and_given_up_on_time_or_by_the_user() {
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.in_range = false;
    world.connect().unwrap();
    assert_eq!(world.pairer.connect(OTHER, 0, &mut log(&mut world.said)), Err(Why::Busy));
    world.now = TIMEOUT_MS;
    world.pairer.tick(world.now, &mut log(&mut world.said));
    world.settle();
    assert_eq!(world.failed(), Some(Why::TimedOut));
    assert!(!world.pairer.is_busy());
    // Cancelled while connecting.
    world.history.clear();
    world.connect().unwrap();
    world.pairer.cancel(&mut log(&mut world.said));
    world.settle();
    assert_eq!(world.failed(), Some(Why::Cancelled));
    // Refused at once by the controller (Command Status); one taken
    // (status 0) is not a failure.
    world.history.clear();
    world.pairer.connect(DEVICE, 0, &mut log(&mut world.said)).unwrap();
    world.said.clear();
    let o = op::CREATE_CONNECTION.to_le_bytes();
    let taken = world.pairer.on_event(&Event::parse(&event(ev::COMMAND_STATUS, &[0, 1, o[0], o[1]])).unwrap(), 0, &mut log(&mut world.said));
    assert!(!taken && world.said.is_empty() && world.pairer.is_busy());
    world.give(event(ev::COMMAND_STATUS, &[0x0C, 1, o[0], o[1]]));
    world.settle();
    assert_eq!(world.failed(), Some(Why::NotConnected(0x0C)));
    // The user does not answer at the prompt: timed out, closed.
    let mut world = World::new(io::DISPLAY_YES_NO);
    world.pairer.connect(DEVICE, 0, &mut log(&mut world.said)).unwrap();
    world.said.clear();
    world.pairer.start(HANDLE, &DEVICE, 0, &mut log(&mut world.said));
    world.up = true;
    world.said.clear();
    world.give(event(ev::USER_CONFIRMATION_REQUEST, &with_address(&DEVICE, &[1, 0, 0, 0])));
    world.said.clear();
    world.pairer.tick(TIMEOUT_MS, &mut log(&mut world.said));
    world.settle();
    assert_eq!(world.failed(), Some(Why::TimedOut));
    assert!(!world.up);
}

#[test]
fn a_link_lost_while_pairing_fails_it() {
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.pairer.connect(DEVICE, 0, &mut log(&mut world.said)).unwrap();
    world.pairer.start(HANDLE, &DEVICE, 0, &mut log(&mut world.said));
    world.said.clear();
    world.pairer.link_down(HANDLE, &mut log(&mut world.said));
    assert_eq!(world.said, [Said::Failed(Why::LinkLost)]);
    assert!(!world.pairer.is_busy());
}

#[test]
fn keys_do_not_show_in_what_is_said() {
    let bond = Bond { peer: DEVICE, key: Secret(KEY), authenticated: true };
    let shown = std::format!("{bond:?}");
    assert!(!shown.contains("76") && !shown.contains("4c"), "{shown}");
}

#[test]
fn a_downgrade_to_e0_at_any_step_closes_the_link() {
    // AES-CCM said, then E0 while the key size is being read.
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.pairer.connect(DEVICE, 0, &mut log(&mut world.said)).unwrap();
    world.pairer.start(HANDLE, &DEVICE, 0, &mut log(&mut world.said));
    world.up = true;
    world.give(event(ev::LINK_KEY_REQUEST, &DEVICE.0));
    world.give(event(ev::IO_CAPABILITY_REQUEST, &DEVICE.0));
    let mut key = with_address(&DEVICE, &KEY);
    key.push(KEY_AUTHENTICATED_P256);
    world.give(event(ev::LINK_KEY_NOTIFICATION, &key));
    world.give(event(ev::AUTHENTICATION_COMPLETE, &[0, HANDLE as u8, 0]));
    world.pairer.encryption(HANDLE, 0, AES_CCM, &mut log(&mut world.said));
    world.said.clear();
    world.pairer.encryption(HANDLE, 0, 1, &mut log(&mut world.said));
    world.settle();
    assert_eq!(world.failed(), Some(Why::Encryption));
    // The key size answered after: nothing secure, nothing kept.
    let o = op::READ_ENCRYPTION_KEY_SIZE.to_le_bytes();
    let late = Event::parse(&event(ev::COMMAND_COMPLETE, &[1, o[0], o[1], 0, HANDLE as u8, 0, KEY_SIZE])).map(|e| world.pairer.on_event(&e, 0, &mut log(&mut world.said)));
    assert_eq!(late, Some(false));
    assert!(!world.said.iter().any(|s| matches!(s, Said::Paired(_) | Said::Security(Security::Authenticated))));
    assert_eq!(world.pairer.bonds().count(), 0);
    // AES-CCM said twice: the second changes nothing.
    let mut world = World::new(io::KEYBOARD_ONLY);
    world.pairer.connect(DEVICE, 0, &mut log(&mut world.said)).unwrap();
    world.pairer.start(HANDLE, &DEVICE, 0, &mut log(&mut world.said));
    world.give(event(ev::LINK_KEY_REQUEST, &DEVICE.0));
    world.give(event(ev::IO_CAPABILITY_REQUEST, &DEVICE.0));
    world.give(event(ev::LINK_KEY_NOTIFICATION, &key));
    world.give(event(ev::AUTHENTICATION_COMPLETE, &[0, HANDLE as u8, 0]));
    world.pairer.encryption(HANDLE, 0, AES_CCM, &mut log(&mut world.said));
    world.said.clear();
    world.pairer.encryption(HANDLE, 0, AES_CCM, &mut log(&mut world.said));
    assert!(world.said.is_empty());
}
