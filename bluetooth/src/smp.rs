//! The security manager (SMP, Core 5.x Vol 3 Part H): LE Secure
//! Connections pairing (bt-smp-1, K219's pairing).
//!
//! Only Secure Connections: P-256 keys exchanged, the link key from
//! their shared secret (ECDH). LE legacy pairing - a key anyone who heard
//! the pairing can work out - is refused, and so is a peer that offers
//! the specification's published debug key, or our own public key back
//! (the reflection of CVE-2020-26558). A key shorter than 16 bytes is
//! refused too.
//!
//! The methods, as the two sides' input and output say (Part H 2.3.5.1,
//! Table 2.8): Just Works, Numeric Comparison, and Passkey Entry - a
//! keyboard's case: the host shows six digits and they are typed on the
//! keyboard being paired. Out of band is not offered.
//!
//! `Pairing` is one link's pairing, either role, with no I/O of its own:
//! a PDU in (`receive`), the user's answers in (`confirm`, `passkey`),
//! the link's encryption in (`encrypted`), time in (`tick`); and out,
//! through `out`, the PDUs to send and what the user must be shown or
//! asked, the key to encrypt with, and at the end a `Bond` or why not.
//! Random bytes come from the caller (`random`), so that the tests can
//! be repeated.
//!
//! Every value is kept as it goes over the air: little-endian. The
//! functions of the crypto toolbox (`f4`, `f5`, `f6`, `g2`, `ah`) take
//! and give them so, and turn them around for AES-CMAC and AES, which
//! the specification defines most significant byte first - as Linux's
//! smp.c does, whose self-tests carry the specification's sample data
//! (Part H Appendix D), checked in tests.rs.

use crypto::aes::Aes;
use crypto::p256;

/// The PDUs' codes (Part H 3.3).
pub mod code {
    pub const PAIRING_REQUEST: u8 = 0x01;
    pub const PAIRING_RESPONSE: u8 = 0x02;
    pub const PAIRING_CONFIRM: u8 = 0x03;
    pub const PAIRING_RANDOM: u8 = 0x04;
    pub const PAIRING_FAILED: u8 = 0x05;
    pub const ENCRYPTION_INFORMATION: u8 = 0x06;
    pub const CENTRAL_IDENTIFICATION: u8 = 0x07;
    pub const IDENTITY_INFORMATION: u8 = 0x08;
    pub const IDENTITY_ADDRESS_INFORMATION: u8 = 0x09;
    pub const SIGNING_INFORMATION: u8 = 0x0A;
    pub const SECURITY_REQUEST: u8 = 0x0B;
    pub const PAIRING_PUBLIC_KEY: u8 = 0x0C;
    pub const PAIRING_DHKEY_CHECK: u8 = 0x0D;
    pub const KEYPRESS_NOTIFICATION: u8 = 0x0E;
}

/// Why a pairing failed (Part H 3.5.5): sent in Pairing Failed, and
/// said in `Out::Failed`.
pub mod reason {
    pub const PASSKEY_ENTRY_FAILED: u8 = 0x01;
    pub const OOB_NOT_AVAILABLE: u8 = 0x02;
    pub const AUTHENTICATION_REQUIREMENTS: u8 = 0x03;
    pub const CONFIRM_VALUE_FAILED: u8 = 0x04;
    pub const PAIRING_NOT_SUPPORTED: u8 = 0x05;
    pub const ENCRYPTION_KEY_SIZE: u8 = 0x06;
    pub const COMMAND_NOT_SUPPORTED: u8 = 0x07;
    pub const UNSPECIFIED: u8 = 0x08;
    pub const REPEATED_ATTEMPTS: u8 = 0x09;
    pub const INVALID_PARAMETERS: u8 = 0x0A;
    pub const DHKEY_CHECK_FAILED: u8 = 0x0B;
    pub const NUMERIC_COMPARISON_FAILED: u8 = 0x0C;
    /// Not on the air: the 30 s without an answer (Part H 3.4). After
    /// it, nothing more is sent on this link's SMP channel.
    pub const TIMEOUT: u8 = 0xF0;
}

/// A side's input and output (Part H 2.3.2).
pub mod io {
    pub const DISPLAY_ONLY: u8 = 0x00;
    pub const DISPLAY_YES_NO: u8 = 0x01;
    pub const KEYBOARD_ONLY: u8 = 0x02;
    pub const NO_INPUT_NO_OUTPUT: u8 = 0x03;
    pub const KEYBOARD_DISPLAY: u8 = 0x04;
}

/// AuthReq's bits (Part H 3.5.1).
pub mod auth {
    pub const BONDING: u8 = 0x01;
    pub const MITM: u8 = 0x04;
    pub const SC: u8 = 0x08;
    pub const KEYPRESS: u8 = 0x10;
}

/// The key distribution bits (Part H 3.6.1).
pub mod dist {
    pub const ENC_KEY: u8 = 0x01;
    pub const ID_KEY: u8 = 0x02;
    pub const SIGN_KEY: u8 = 0x04;
    pub const LINK_KEY: u8 = 0x08;
}

/// The only key size taken: 16 bytes.
pub const KEY_SIZE: u8 = 16;
/// The longest PDU: Pairing Public Key, code and both coordinates.
pub const PDU_MAX: usize = 65;
/// No answer for this long ends the pairing (Part H 3.4), in ms.
pub const TIMEOUT_MS: u64 = 30_000;
/// Passkey Entry's rounds: one for each of the passkey's 20 bits.
const ROUNDS: u8 = 20;
/// The passkey's largest value: six digits.
pub const PASSKEY_MAX: u32 = 999_999;

/// The specification's debug public key (Part H 2.3.5.6.1), as on the
/// air: its private key is published, so a link paired with it is
/// readable by anyone who heard the pairing.
pub const DEBUG_PUBLIC_KEY: [u8; 64] = [
    0xe6, 0x9d, 0x35, 0x0e, 0x48, 0x01, 0x03, 0xcc, 0xdb, 0xfd, 0xf4, 0xac, 0x11, 0x91, 0xf4, 0xef, //
    0xb9, 0xa5, 0xf9, 0xe9, 0xa7, 0x83, 0x2c, 0x5e, 0x2c, 0xbe, 0x97, 0xf2, 0xd2, 0x03, 0xb0, 0x20, //
    0x8b, 0xd2, 0x89, 0x15, 0xd0, 0x8e, 0x1c, 0x74, 0x24, 0x30, 0xed, 0x8f, 0xc2, 0x45, 0x63, 0x76, //
    0x5c, 0x15, 0x52, 0x5a, 0xbf, 0x9a, 0x32, 0x63, 0x6d, 0xeb, 0x2a, 0x65, 0x49, 0x9c, 0x80, 0xdc,
];

// ---------------------------------------------------------------------
// The crypto toolbox (Part H 2.2), on little-endian values.

/// The longest message AES-CMAC is given here: g2's 80 bytes.
const CMAC_MESSAGE_MAX: usize = 80;

fn reversed<const N: usize>(bytes: &[u8; N]) -> [u8; N] {
    let mut out = *bytes;
    out.reverse();
    out
}

/// AES-CMAC with key `k` over `m`, both little-endian, the tag too.
fn aes_cmac(k: &[u8; 16], m: &[u8]) -> [u8; 16] {
    debug_assert!(m.len() <= CMAC_MESSAGE_MAX);
    let mut message = [0u8; CMAC_MESSAGE_MAX];
    let n = m.len().min(CMAC_MESSAGE_MAX);
    for (i, &byte) in m[..n].iter().enumerate() {
        message[n - 1 - i] = byte;
    }
    let mut key = reversed(k);
    // A 16-byte key is always one AES takes.
    let tag = match Aes::new(&key) {
        Ok(aes) => crypto::cmac::cmac(&aes, &message[..n]),
        Err(_) => [0; 16],
    };
    wipe(&mut key);
    wipe(&mut message);
    reversed(&tag)
}

/// e (Part H 2.2.1): AES-128 of `r` under `k`, little-endian.
fn e(k: &[u8; 16], r: &[u8; 16]) -> [u8; 16] {
    let mut key = reversed(k);
    let mut block = reversed(r);
    if let Ok(aes) = Aes::new(&key) {
        aes.encrypt(&mut block);
    }
    wipe(&mut key);
    reversed(&block)
}

/// f4 (Part H 2.2.6): the confirm value of `x` over the public keys'
/// X coordinates `u` and `v`, with `z` (0, or 0x80 and a passkey's bit).
pub fn f4(u: &[u8; 32], v: &[u8; 32], x: &[u8; 16], z: u8) -> [u8; 16] {
    let mut m = [0u8; 65];
    m[0] = z;
    m[1..33].copy_from_slice(v);
    m[33..65].copy_from_slice(u);
    aes_cmac(x, &m)
}

/// f5 (Part H 2.2.7): (MacKey, LTK) from the DHKey `w`, both nonces and
/// both addresses (each its six bytes and its type, 0 public, 1 random).
pub fn f5(w: &[u8; 32], n1: &[u8; 16], n2: &[u8; 16], a1: &[u8; 7], a2: &[u8; 7]) -> ([u8; 16], [u8; 16]) {
    // "btle", the salt and the length 256, as Part H gives them.
    const BTLE: [u8; 4] = [0x65, 0x6c, 0x74, 0x62];
    const SALT: [u8; 16] = [0xbe, 0x83, 0x60, 0x5a, 0xdb, 0x0b, 0x37, 0x60, 0x38, 0xa5, 0xf5, 0xaa, 0x91, 0x83, 0x88, 0x6c];
    let mut t = aes_cmac(&SALT, w);
    let mut m = [0u8; 53];
    m[0..2].copy_from_slice(&[0x00, 0x01]);
    m[2..9].copy_from_slice(a2);
    m[9..16].copy_from_slice(a1);
    m[16..32].copy_from_slice(n2);
    m[32..48].copy_from_slice(n1);
    m[48..52].copy_from_slice(&BTLE);
    m[52] = 0;
    let mac_key = aes_cmac(&t, &m);
    m[52] = 1;
    let ltk = aes_cmac(&t, &m);
    wipe(&mut t);
    (mac_key, ltk)
}

/// f6 (Part H 2.2.8): a DHKey check value.
pub fn f6(w: &[u8; 16], n1: &[u8; 16], n2: &[u8; 16], r: &[u8; 16], io_cap: &[u8; 3], a1: &[u8; 7], a2: &[u8; 7]) -> [u8; 16] {
    let mut m = [0u8; 65];
    m[0..7].copy_from_slice(a2);
    m[7..14].copy_from_slice(a1);
    m[14..17].copy_from_slice(io_cap);
    m[17..33].copy_from_slice(r);
    m[33..49].copy_from_slice(n2);
    m[49..65].copy_from_slice(n1);
    aes_cmac(w, &m)
}

/// g2 (Part H 2.2.9): Numeric Comparison's six digits.
pub fn g2(u: &[u8; 32], v: &[u8; 32], x: &[u8; 16], y: &[u8; 16]) -> u32 {
    let mut m = [0u8; 80];
    m[0..16].copy_from_slice(y);
    m[16..48].copy_from_slice(v);
    m[48..80].copy_from_slice(u);
    let tag = aes_cmac(x, &m);
    u32::from_le_bytes([tag[0], tag[1], tag[2], tag[3]]) % 1_000_000
}

/// ah (Part H 2.2.2): a resolvable private address's hash of `r`.
pub fn ah(irk: &[u8; 16], r: &[u8; 3]) -> [u8; 3] {
    let mut padded = [0u8; 16];
    padded[..3].copy_from_slice(r);
    let out = e(irk, &padded);
    [out[0], out[1], out[2]]
}

/// Whether `address` (as on the air) is a resolvable private address
/// made with `irk` (Core Vol 6 Part B 1.3.2.2): its top two bits 01,
/// its upper half the random part, its lower half that part's hash.
pub fn resolves(irk: &[u8; 16], address: &[u8; 6]) -> bool {
    if address[5] >> 6 != 0b01 {
        return false;
    }
    let hash = ah(irk, &[address[3], address[4], address[5]]);
    // Not a secret's comparison: the address is public, and so is its
    // hash; but the IRK is, and a constant-time compare costs nothing.
    let mut differ = 0u8;
    for i in 0..3 {
        differ |= hash[i] ^ address[i];
    }
    differ == 0
}

/// Zeros over a secret, not taken out as a dead store.
fn wipe(bytes: &mut [u8]) {
    for byte in bytes.iter_mut() {
        // SAFETY: a valid, aligned, exclusive reference to a byte.
        unsafe { core::ptr::write_volatile(byte, 0) };
    }
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}

fn equal(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut differ = 0u8;
    for (x, y) in a.iter().zip(b) {
        differ |= x ^ y;
    }
    core::hint::black_box(differ) == 0
}

/// Our P-256 key pair, as on the air (X and Y each little-endian), from
/// 32 random bytes at a time.
fn key_pair(random: &mut dyn FnMut(&mut [u8])) -> Option<(p256::SecretKey, [u8; 64])> {
    let (secret, public) = p256::keypair(&mut || {
        let mut bytes = [0u8; 32];
        random(&mut bytes);
        bytes
    })?;
    Some((secret, air_key(&public)))
}

/// A public key between SEC 1's big-endian X || Y and the air's
/// little-endian X || Y: the same turn both ways.
fn air_key(key: &[u8; 64]) -> [u8; 64] {
    let mut out = [0u8; 64];
    for i in 0..32 {
        out[i] = key[31 - i];
        out[32 + i] = key[63 - i];
    }
    out
}

/// The DHKey of `secret` and the peer's key as on the air, as on the air.
/// None if the peer's key is not a point on the curve (P-256's own
/// validation: the invalid-curve attack, CVE-2018-5383).
fn dh_key(secret: &p256::SecretKey, peer: &[u8; 64]) -> Option<[u8; 32]> {
    let shared = p256::ecdh(secret.as_bytes(), &air_key(peer))?;
    Some(reversed(&shared))
}

// ---------------------------------------------------------------------
// The PDUs, read strictly.

/// Pairing Request's and Response's six bytes after the code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Features {
    pub io: u8,
    pub oob: u8,
    pub auth: u8,
    pub key_size: u8,
    pub initiator_keys: u8,
    pub responder_keys: u8,
}

impl Features {
    fn bytes(&self) -> [u8; 6] {
        [self.io, self.oob, self.auth, self.key_size, self.initiator_keys, self.responder_keys]
    }

    /// Read from a Pairing Request's or Response's body; None for a value
    /// out of range (an IO capability past 4, OOB not 0 or 1, a key size
    /// outside 7 to 16). Reserved bits are ignored, as Part H asks.
    fn read(body: &[u8]) -> Option<Features> {
        let &[io, oob, auth, key_size, initiator_keys, responder_keys] = body else { return None };
        if io > io::KEYBOARD_DISPLAY || oob > 1 || !(7..=16).contains(&key_size) {
            return None;
        }
        let keys = dist::ENC_KEY | dist::ID_KEY | dist::SIGN_KEY | dist::LINK_KEY;
        Some(Features { io, oob, auth: auth & 0x3F, key_size, initiator_keys: initiator_keys & keys, responder_keys: responder_keys & keys })
    }
}

/// The length each PDU must have, code included; None for a code this
/// host does not know.
pub fn length(code: u8) -> Option<usize> {
    Some(match code {
        code::PAIRING_REQUEST | code::PAIRING_RESPONSE => 7,
        code::PAIRING_CONFIRM | code::PAIRING_RANDOM | code::PAIRING_DHKEY_CHECK => 17,
        code::PAIRING_FAILED | code::SECURITY_REQUEST | code::KEYPRESS_NOTIFICATION => 2,
        code::ENCRYPTION_INFORMATION | code::IDENTITY_INFORMATION | code::SIGNING_INFORMATION => 17,
        code::CENTRAL_IDENTIFICATION => 11,
        code::IDENTITY_ADDRESS_INFORMATION => 8,
        code::PAIRING_PUBLIC_KEY => 65,
        _ => return None,
    })
}

// ---------------------------------------------------------------------
// The pairing.

/// Which side: the initiator is the link's central (this host, pairing
/// a keyboard); the responder its peripheral.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Initiator,
    Responder,
}

/// How the two sides know that no one sits between them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// Nothing shown or typed: no protection against a man in the
    /// middle (Part H 2.3.5.6.2). btd's policy decides whether to take it.
    JustWorks,
    /// Both show six digits; the user says they are the same.
    NumericComparison,
    /// One side shows six digits, the other has them typed; `shows`
    /// says which side shows. (Both typing, the case of two keyboards,
    /// is `typed_by_both`.)
    Passkey { initiator_shows: bool, typed_by_both: bool },
}

impl Method {
    /// Whether it protects against a man in the middle.
    pub fn authenticated(self) -> bool {
        self != Method::JustWorks
    }
}

/// The method two sides' features choose (Part H 2.3.5.1, Table 2.8, the
/// LE Secure Connections column; no out of band): Just Works unless one
/// of them asks for MITM protection.
pub fn method(initiator: &Features, responder: &Features) -> Method {
    use io::*;
    if (initiator.auth | responder.auth) & auth::MITM == 0 {
        return Method::JustWorks;
    }
    let passkey = |initiator_shows| Method::Passkey { initiator_shows, typed_by_both: false };
    match (initiator.io, responder.io) {
        (NO_INPUT_NO_OUTPUT, _) | (_, NO_INPUT_NO_OUTPUT) => Method::JustWorks,
        (KEYBOARD_ONLY, KEYBOARD_ONLY) => Method::Passkey { initiator_shows: false, typed_by_both: true },
        (DISPLAY_YES_NO | KEYBOARD_DISPLAY, DISPLAY_YES_NO | KEYBOARD_DISPLAY) => Method::NumericComparison,
        // The initiator types what the responder shows.
        (KEYBOARD_ONLY | KEYBOARD_DISPLAY, DISPLAY_ONLY | DISPLAY_YES_NO) => passkey(false),
        (KEYBOARD_ONLY, KEYBOARD_DISPLAY) => passkey(false),
        // The responder types what the initiator shows.
        (DISPLAY_ONLY | DISPLAY_YES_NO | KEYBOARD_DISPLAY, KEYBOARD_ONLY | KEYBOARD_DISPLAY) => passkey(true),
        // Two displays and nothing to type with, or one that cannot say yes.
        _ => Method::JustWorks,
    }
}

/// What one side is and asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    /// Its input and output (`io::`).
    pub io: u8,
    /// Whether the keys are to be kept (a bond), not used once.
    pub bonding: bool,
    /// Whether it asks for MITM protection.
    pub mitm: bool,
    /// The initiator's ask, the responder's offer: which keys each side
    /// sends after encryption (`dist::`; only ID_KEY is taken, the rest
    /// cleared).
    pub initiator_keys: u8,
    pub responder_keys: u8,
    /// This side's identity: its IRK and identity address, sent when
    /// ID_KEY is agreed for it.
    pub identity: Option<([u8; 16], Address)>,
}

/// An address as f5 and f6 take it: six bytes as on the air, then its
/// type (0 public, 1 random).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Address {
    pub bytes: [u8; 6],
    pub random: bool,
}

impl Address {
    fn seven(&self) -> [u8; 7] {
        let mut a = [0u8; 7];
        a[..6].copy_from_slice(&self.bytes);
        a[6] = self.random as u8;
        a
    }
}

/// A key: the LTK, an IRK. Its `Debug` does not show it, so that no
/// log line can carry one.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Secret(pub [u8; 16]);

impl core::fmt::Debug for Secret {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// What a pairing leaves: the long-term key and what the peer told of
/// itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bond {
    pub ltk: Secret,
    /// Whether the pairing protected against a man in the middle.
    pub authenticated: bool,
    pub method: Method,
    /// Whether the keys are to be kept (both asked for bonding).
    pub bonding: bool,
    /// The peer's identity resolving key and identity address, if it sent
    /// them.
    pub peer_irk: Option<Secret>,
    pub peer_identity: Option<Address>,
}

/// What `Pairing` asks of its caller.
#[derive(Debug, PartialEq, Eq)]
pub enum Out<'a> {
    /// A PDU to send on the link's SMP channel.
    Send(&'a [u8]),
    /// Show the user these six digits (Passkey Entry, the side that
    /// shows): the peer's user types them.
    ShowPasskey(u32),
    /// Ask the user for the six digits the peer shows; answer `passkey`.
    AskPasskey,
    /// Show these six digits and ask whether the peer shows the same;
    /// answer `confirm`.
    Compare(u32),
    /// The initiator: start encryption with this key (HCI LE Enable
    /// Encryption, EDIV and Rand zero), then call `encrypted`.
    Encrypt(Secret),
    /// The responder: this is the key the controller will be asked for
    /// (HCI LE Long Term Key Request); call `encrypted` once the link is.
    Key(Secret),
    /// The pairing is over, and these are its keys.
    Done(Bond),
    /// The pairing is over without keys. `by_peer`: it was the peer's
    /// Pairing Failed, not ours.
    Failed { reason: u8, by_peer: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// The initiator, Pairing Request sent; the responder, waiting for one.
    Features,
    /// Public keys being exchanged.
    PublicKey,
    /// Just Works and Numeric Comparison: the responder's confirm, then
    /// both nonces. Passkey Entry: round `round` of 20.
    Confirm,
    Random,
    /// Waiting for the user (to compare, or to type the passkey).
    User,
    /// DHKey checks being exchanged.
    Check,
    /// Encryption being started (or awaited), then keys distributed.
    Encrypting,
    Keys,
    Over,
}

/// One link's pairing.
pub struct Pairing {
    role: Role,
    config: Config,
    state: State,
    method: Method,
    local: Address,
    peer: Address,
    /// Pairing Request's and Response's bodies (f6's IOcap is from them).
    request: Features,
    response: Features,
    secret: Option<p256::SecretKey>,
    public: [u8; 64],
    peer_public: [u8; 64],
    dh_key: [u8; 32],
    mac_key: [u8; 16],
    ltk: [u8; 16],
    /// Our nonce and the peer's: in Passkey Entry, this round's.
    nonce: [u8; 16],
    peer_nonce: [u8; 16],
    /// Passkey Entry: the first round's nonces are not f5's; the last
    /// round's are. Kept as they come.
    peer_confirm: [u8; 16],
    have_peer_confirm: bool,
    passkey: Option<u32>,
    round: u8,
    /// The user's answer, before the side's turn to use it.
    user_said: bool,
    /// The peer's DHKey check, if it came before the user answered.
    peer_check: Option<[u8; 16]>,
    /// Keys still to come from the peer, and what came.
    keys_due: u8,
    peer_irk: Option<[u8; 16]>,
    peer_identity: Option<Address>,
    deadline: u64,
}

impl Drop for Pairing {
    fn drop(&mut self) {
        wipe(&mut self.dh_key);
        wipe(&mut self.mac_key);
        wipe(&mut self.ltk);
        wipe(&mut self.nonce);
        if let Some(passkey) = self.passkey.as_mut() {
            // SAFETY: a valid, aligned, exclusive reference.
            unsafe { core::ptr::write_volatile(passkey, 0) };
        }
    }
}

fn send(bytes: &[u8], out: &mut dyn FnMut(Out)) {
    out(Out::Send(bytes));
}

fn pdu(code: u8, body: &[u8], out: &mut dyn FnMut(Out)) {
    let mut buffer = [0u8; PDU_MAX];
    let n = body.len().min(PDU_MAX - 1);
    buffer[0] = code;
    buffer[1..1 + n].copy_from_slice(&body[..n]);
    send(&buffer[..1 + n], out);
}

impl Pairing {
    fn new(role: Role, config: Config, local: Address, peer: Address, now: u64) -> Pairing {
        let none = Features { io: 0, oob: 0, auth: 0, key_size: 0, initiator_keys: 0, responder_keys: 0 };
        Pairing {
            role,
            config,
            state: State::Features,
            method: Method::JustWorks,
            local,
            peer,
            request: none,
            response: none,
            secret: None,
            public: [0; 64],
            peer_public: [0; 64],
            dh_key: [0; 32],
            mac_key: [0; 16],
            ltk: [0; 16],
            nonce: [0; 16],
            peer_nonce: [0; 16],
            peer_confirm: [0; 16],
            have_peer_confirm: false,
            passkey: None,
            round: 0,
            user_said: false,
            peer_check: None,
            keys_due: 0,
            peer_irk: None,
            peer_identity: None,
            deadline: now + TIMEOUT_MS,
        }
    }

    fn features(config: &Config, role: Role) -> Features {
        let mut auth = auth::SC;
        if config.bonding {
            auth |= auth::BONDING;
        }
        if config.mitm {
            auth |= auth::MITM;
        }
        // Only identities are distributed: with Secure Connections the LTK
        // is f5's, not sent (EncKey is ignored, Part H 3.6.1), and neither
        // signing keys nor a classic link key are made here. A bit agreed
        // and never sent would leave the peer waiting.
        let (mut initiator_keys, mut responder_keys) =
            if config.bonding { (config.initiator_keys & dist::ID_KEY, config.responder_keys & dist::ID_KEY) } else { (0, 0) };
        // Our own identity is offered only if we have one: an IRK of
        // zeros is no identity, and a peer would keep it as one.
        if config.identity.is_none() {
            match role {
                Role::Initiator => initiator_keys &= !dist::ID_KEY,
                Role::Responder => responder_keys &= !dist::ID_KEY,
            }
        }
        Features { io: config.io, oob: 0, auth, key_size: KEY_SIZE, initiator_keys, responder_keys }
    }

    /// The initiator's pairing: sends Pairing Request now.
    pub fn initiate(config: Config, local: Address, peer: Address, now: u64, out: &mut dyn FnMut(Out)) -> Pairing {
        let mut pairing = Pairing::new(Role::Initiator, config, local, peer, now);
        pairing.request = Pairing::features(&config, Role::Initiator);
        pdu(code::PAIRING_REQUEST, &pairing.request.bytes(), out);
        pairing
    }

    /// The responder's pairing, waiting for the peer's Pairing Request.
    pub fn respond(config: Config, local: Address, peer: Address, now: u64) -> Pairing {
        Pairing::new(Role::Responder, config, local, peer, now)
    }

    /// Whether it has ended (done, failed or timed out): nothing more is
    /// taken.
    pub fn is_over(&self) -> bool {
        self.state == State::Over
    }

    /// The method chosen, once the features are exchanged.
    pub fn method(&self) -> Method {
        self.method
    }

    fn fail(&mut self, reason: u8, out: &mut dyn FnMut(Out)) {
        if self.state == State::Over {
            return;
        }
        self.state = State::Over;
        if reason != reason::TIMEOUT {
            pdu(code::PAIRING_FAILED, &[reason], out);
        }
        out(Out::Failed { reason, by_peer: false });
    }

    /// The 30 s without the next PDU: the pairing ends, and no more is
    /// sent on the channel (Part H 3.4). A pairing waiting for its user
    /// waits as long, as the specification's timer does.
    pub fn tick(&mut self, now: u64, out: &mut dyn FnMut(Out)) {
        if self.state != State::Over && now >= self.deadline {
            self.fail(reason::TIMEOUT, out);
        }
    }

    /// A PDU from the peer, on the SMP channel.
    pub fn receive(&mut self, pdu: &[u8], now: u64, random: &mut dyn FnMut(&mut [u8]), out: &mut dyn FnMut(Out)) {
        if self.state == State::Over {
            return;
        }
        let Some(&code) = pdu.first() else { return };
        let Some(want) = length(code) else {
            return self.fail(reason::COMMAND_NOT_SUPPORTED, out);
        };
        if pdu.len() != want {
            return self.fail(reason::INVALID_PARAMETERS, out);
        }
        let body = &pdu[1..];
        self.deadline = now + TIMEOUT_MS;
        match code {
            code::PAIRING_FAILED => {
                self.state = State::Over;
                out(Out::Failed { reason: body[0], by_peer: true });
            }
            // The user typing on the peer's keyboard, said: nothing to do.
            code::KEYPRESS_NOTIFICATION => {}
            code::PAIRING_REQUEST if self.role == Role::Responder && self.state == State::Features => self.on_request(body, out),
            code::PAIRING_RESPONSE if self.role == Role::Initiator && self.state == State::Features => self.on_response(body, random, out),
            code::PAIRING_PUBLIC_KEY if self.state == State::PublicKey => self.on_public_key(body, random, out),
            code::PAIRING_CONFIRM if self.state == State::Confirm => self.on_confirm(body, random, out),
            // Passkey Entry: the initiator's first confirm may come while
            // our user still types. Kept until then (`passkey`).
            code::PAIRING_CONFIRM if self.state == State::User && self.role == Role::Responder && matches!(self.method, Method::Passkey { .. }) && !self.have_peer_confirm => {
                self.peer_confirm.copy_from_slice(body);
                self.have_peer_confirm = true;
            }
            code::PAIRING_RANDOM if self.state == State::Random => self.on_random(body, random, out),
            // The responder of Numeric Comparison may have the initiator's
            // check before its own user has answered (`confirm`).
            code::PAIRING_DHKEY_CHECK
                if self.state == State::Check
                    || (self.state == State::User && self.role == Role::Responder && self.method == Method::NumericComparison) =>
            {
                self.on_check(body, out)
            }
            code::IDENTITY_INFORMATION | code::IDENTITY_ADDRESS_INFORMATION if self.state == State::Keys => self.on_key(code, body, out),
            // A Security Request while one pairing goes on is no news.
            code::SECURITY_REQUEST if self.role == Role::Initiator => {}
            _ => self.fail(reason::UNSPECIFIED, out),
        }
    }

    fn check_features(&mut self, peer: &Features, out: &mut dyn FnMut(Out)) -> bool {
        if peer.auth & auth::SC == 0 {
            // LE legacy pairing: not taken.
            self.fail(reason::AUTHENTICATION_REQUIREMENTS, out);
            return false;
        }
        if peer.key_size < KEY_SIZE {
            self.fail(reason::ENCRYPTION_KEY_SIZE, out);
            return false;
        }
        if peer.oob != 0 {
            // The peer says it has our out-of-band data: we never gave
            // any, and with Secure Connections it would choose OOB.
            self.fail(reason::OOB_NOT_AVAILABLE, out);
            return false;
        }
        true
    }

    fn on_request(&mut self, body: &[u8], out: &mut dyn FnMut(Out)) {
        let Some(request) = Features::read(body) else { return self.fail(reason::INVALID_PARAMETERS, out) };
        if !self.check_features(&request, out) {
            return;
        }
        let mut response = Pairing::features(&self.config, Role::Responder);
        // Keys: what the initiator asks, of what we offer.
        let bonding = request.auth & response.auth & auth::BONDING != 0;
        response.initiator_keys = if bonding { request.initiator_keys & response.initiator_keys } else { 0 };
        response.responder_keys = if bonding { request.responder_keys & response.responder_keys } else { 0 };
        self.request = request;
        self.response = response;
        self.method = method(&request, &response);
        pdu(code::PAIRING_RESPONSE, &response.bytes(), out);
        self.state = State::PublicKey;
    }

    fn on_response(&mut self, body: &[u8], random: &mut dyn FnMut(&mut [u8]), out: &mut dyn FnMut(Out)) {
        let Some(response) = Features::read(body) else { return self.fail(reason::INVALID_PARAMETERS, out) };
        if !self.check_features(&response, out) {
            return;
        }
        // The responder may only take away keys we asked for.
        if response.initiator_keys & !self.request.initiator_keys != 0 || response.responder_keys & !self.request.responder_keys != 0 {
            return self.fail(reason::INVALID_PARAMETERS, out);
        }
        self.response = response;
        self.method = method(&self.request, &response);
        let Some((secret, public)) = key_pair(random) else { return self.fail(reason::UNSPECIFIED, out) };
        self.secret = Some(secret);
        self.public = public;
        pdu(code::PAIRING_PUBLIC_KEY, &public, out);
        self.state = State::PublicKey;
    }

    fn on_public_key(&mut self, body: &[u8], random: &mut dyn FnMut(&mut [u8]), out: &mut dyn FnMut(Out)) {
        let peer: [u8; 64] = body.try_into().unwrap_or([0; 64]);
        if self.role == Role::Responder {
            let Some((secret, public)) = key_pair(random) else { return self.fail(reason::UNSPECIFIED, out) };
            self.secret = Some(secret);
            self.public = public;
        }
        // Our own key back (CVE-2020-26558: the passkey learned bit by
        // bit by an attacker reflecting it), and the published debug key.
        if equal(&peer[..32], &self.public[..32]) || equal(&peer, &DEBUG_PUBLIC_KEY) {
            return self.fail(reason::INVALID_PARAMETERS, out);
        }
        let Some(secret) = self.secret.as_ref() else { return self.fail(reason::UNSPECIFIED, out) };
        let Some(dh_key) = dh_key(secret, &peer) else { return self.fail(reason::INVALID_PARAMETERS, out) };
        // The secret has done its work.
        self.secret = None;
        self.dh_key = dh_key;
        self.peer_public = peer;
        if self.role == Role::Responder {
            let public = self.public;
            pdu(code::PAIRING_PUBLIC_KEY, &public, out);
        }
        self.start_stage_one(random, out);
    }

    /// Authentication stage 1 begins (Part H 2.3.5.6.2-3).
    fn start_stage_one(&mut self, random: &mut dyn FnMut(&mut [u8]), out: &mut dyn FnMut(Out)) {
        match self.method {
            Method::JustWorks | Method::NumericComparison => {
                if self.role == Role::Responder {
                    random(&mut self.nonce);
                    let confirm = f4(&self.x(), &self.peer_x(), &self.nonce, 0);
                    pdu(code::PAIRING_CONFIRM, &confirm, out);
                    // The initiator's nonce comes next.
                    self.state = State::Random;
                } else {
                    self.state = State::Confirm;
                }
            }
            Method::Passkey { initiator_shows, typed_by_both } => {
                let shows = !typed_by_both && initiator_shows == (self.role == Role::Initiator);
                if shows {
                    let mut bytes = [0u8; 4];
                    // A uniform passkey in 0 to 999999: 2^32 is not a
                    // multiple of a million, so values past the last whole
                    // run are drawn again.
                    let passkey = loop {
                        random(&mut bytes);
                        let value = u32::from_le_bytes(bytes);
                        if value < u32::MAX - u32::MAX % 1_000_000 {
                            break value % 1_000_000;
                        }
                    };
                    wipe(&mut bytes);
                    self.passkey = Some(passkey);
                    out(Out::ShowPasskey(passkey));
                    self.begin_round(random, out);
                } else {
                    self.state = State::User;
                    out(Out::AskPasskey);
                }
            }
        }
    }

    /// Our X coordinate and the peer's, as f4 and g2 take them.
    fn x(&self) -> [u8; 32] {
        self.public[..32].try_into().unwrap_or([0; 32])
    }

    fn peer_x(&self) -> [u8; 32] {
        self.peer_public[..32].try_into().unwrap_or([0; 32])
    }

    fn passkey_bit(&self) -> u8 {
        0x80 | ((self.passkey.unwrap_or(0) >> self.round) & 1) as u8
    }

    /// A Passkey Entry round: the initiator sends its confirm first; the
    /// responder waits for it.
    fn begin_round(&mut self, random: &mut dyn FnMut(&mut [u8]), out: &mut dyn FnMut(Out)) {
        if self.round > 0 {
            self.have_peer_confirm = false;
        }
        if self.role == Role::Initiator {
            random(&mut self.nonce);
            let confirm = f4(&self.x(), &self.peer_x(), &self.nonce, self.passkey_bit());
            pdu(code::PAIRING_CONFIRM, &confirm, out);
        }
        self.state = State::Confirm;
    }

    fn on_confirm(&mut self, body: &[u8], random: &mut dyn FnMut(&mut [u8]), out: &mut dyn FnMut(Out)) {
        self.peer_confirm.copy_from_slice(body);
        self.have_peer_confirm = true;
        match (self.method, self.role) {
            (Method::Passkey { .. }, Role::Responder) => {
                random(&mut self.nonce);
                let confirm = f4(&self.x(), &self.peer_x(), &self.nonce, self.passkey_bit());
                pdu(code::PAIRING_CONFIRM, &confirm, out);
                self.state = State::Random;
            }
            // The initiator: the responder's confirm in; our nonce out.
            (_, Role::Initiator) => {
                if !matches!(self.method, Method::Passkey { .. }) {
                    random(&mut self.nonce);
                }
                let nonce = self.nonce;
                pdu(code::PAIRING_RANDOM, &nonce, out);
                self.state = State::Random;
            }
            _ => self.fail(reason::UNSPECIFIED, out),
        }
    }

    fn on_random(&mut self, body: &[u8], random: &mut dyn FnMut(&mut [u8]), out: &mut dyn FnMut(Out)) {
        self.peer_nonce.copy_from_slice(body);
        let passkey = matches!(self.method, Method::Passkey { .. });
        let z = if passkey { self.passkey_bit() } else { 0 };
        // The peer's confirm checked against its nonce. The responder of
        // Just Works and Numeric Comparison made no check of its own to
        // make: it sent the only confirm.
        let checks = passkey || self.role == Role::Initiator;
        if checks {
            if !self.have_peer_confirm || !equal(&f4(&self.peer_x(), &self.x(), &self.peer_nonce, z), &self.peer_confirm) {
                return self.fail(reason::CONFIRM_VALUE_FAILED, out);
            }
        }
        if self.role == Role::Responder {
            let nonce = self.nonce;
            pdu(code::PAIRING_RANDOM, &nonce, out);
        }
        if passkey {
            self.round += 1;
            if self.round < ROUNDS {
                return self.begin_round(random, out);
            }
        }
        self.end_stage_one(out);
    }

    /// Stage 1 over: the keys from f5; Numeric Comparison asks the user.
    fn end_stage_one(&mut self, out: &mut dyn FnMut(Out)) {
        let (na, nb) = self.nonces();
        let (a, b) = self.addresses();
        let (mac_key, ltk) = f5(&self.dh_key, &na, &nb, &a, &b);
        self.mac_key = mac_key;
        self.ltk = ltk;
        wipe(&mut self.dh_key);
        if self.method == Method::NumericComparison {
            let (pka, pkb) = match self.role {
                Role::Initiator => (self.x(), self.peer_x()),
                Role::Responder => (self.peer_x(), self.x()),
            };
            self.state = State::User;
            self.user_said = false;
            out(Out::Compare(g2(&pka, &pkb, &na, &nb)));
            return;
        }
        self.state = State::Check;
        if self.role == Role::Initiator {
            self.send_check(out);
        }
    }

    /// (Na, Nb): the initiator's nonce and the responder's.
    fn nonces(&self) -> ([u8; 16], [u8; 16]) {
        match self.role {
            Role::Initiator => (self.nonce, self.peer_nonce),
            Role::Responder => (self.peer_nonce, self.nonce),
        }
    }

    /// (A, B): the initiator's address and the responder's.
    fn addresses(&self) -> ([u8; 7], [u8; 7]) {
        match self.role {
            Role::Initiator => (self.local.seven(), self.peer.seven()),
            Role::Responder => (self.peer.seven(), self.local.seven()),
        }
    }

    /// f6's r: the passkey, for Passkey Entry; zero otherwise.
    fn r(&self) -> [u8; 16] {
        let mut r = [0u8; 16];
        if matches!(self.method, Method::Passkey { .. }) {
            r[..4].copy_from_slice(&self.passkey.unwrap_or(0).to_le_bytes());
        }
        r
    }

    /// IOcap as f6 takes it: AuthReq || OOB || IO capability, the least
    /// significant first - the request's or response's first three bytes.
    fn io_cap(features: &Features) -> [u8; 3] {
        [features.io, features.oob, features.auth]
    }

    /// This side's DHKey check: Ea from the initiator, Eb from the
    /// responder.
    fn own_check(&self) -> [u8; 16] {
        let (na, nb) = self.nonces();
        let (a, b) = self.addresses();
        let r = self.r();
        match self.role {
            Role::Initiator => f6(&self.mac_key, &na, &nb, &r, &Pairing::io_cap(&self.request), &a, &b),
            Role::Responder => f6(&self.mac_key, &nb, &na, &r, &Pairing::io_cap(&self.response), &b, &a),
        }
    }

    /// The check this side must find in the peer's PDU.
    fn peer_check_value(&self) -> [u8; 16] {
        let (na, nb) = self.nonces();
        let (a, b) = self.addresses();
        let r = self.r();
        match self.role {
            Role::Initiator => f6(&self.mac_key, &nb, &na, &r, &Pairing::io_cap(&self.response), &b, &a),
            Role::Responder => f6(&self.mac_key, &na, &nb, &r, &Pairing::io_cap(&self.request), &a, &b),
        }
    }

    fn send_check(&mut self, out: &mut dyn FnMut(Out)) {
        let check = self.own_check();
        pdu(code::PAIRING_DHKEY_CHECK, &check, out);
    }

    fn on_check(&mut self, body: &[u8], out: &mut dyn FnMut(Out)) {
        let mut check = [0u8; 16];
        check.copy_from_slice(body);
        if self.state == State::User {
            // The responder: the initiator's check came before our user
            // answered. Kept until then.
            self.peer_check = Some(check);
            return;
        }
        self.take_check(check, out);
    }

    fn take_check(&mut self, check: [u8; 16], out: &mut dyn FnMut(Out)) {
        if !equal(&check, &self.peer_check_value()) {
            return self.fail(reason::DHKEY_CHECK_FAILED, out);
        }
        self.state = State::Encrypting;
        match self.role {
            Role::Initiator => out(Out::Encrypt(Secret(self.ltk))),
            Role::Responder => {
                self.send_check(out);
                out(Out::Key(Secret(self.ltk)));
            }
        }
    }

    /// The user's answer to `Compare`: whether both sides showed the
    /// same digits.
    pub fn confirm(&mut self, same: bool, out: &mut dyn FnMut(Out)) {
        if self.state != State::User || self.method != Method::NumericComparison {
            return;
        }
        if !same {
            return self.fail(reason::NUMERIC_COMPARISON_FAILED, out);
        }
        self.state = State::Check;
        match self.role {
            Role::Initiator => self.send_check(out),
            Role::Responder => {
                if let Some(check) = self.peer_check.take() {
                    self.take_check(check, out);
                }
            }
        }
    }

    /// The user's answer to `AskPasskey`: the six digits typed, or None
    /// if the user gave up.
    pub fn passkey(&mut self, typed: Option<u32>, random: &mut dyn FnMut(&mut [u8]), out: &mut dyn FnMut(Out)) {
        if self.state != State::User || !matches!(self.method, Method::Passkey { .. }) {
            return;
        }
        match typed {
            Some(value) if value <= PASSKEY_MAX => {
                self.passkey = Some(value);
                self.begin_round(random, out);
                // The responder: the initiator's first confirm, if it came
                // while the user typed, answered now.
                if self.role == Role::Responder && self.have_peer_confirm {
                    let confirm = self.peer_confirm;
                    self.on_confirm(&confirm, random, out);
                }
            }
            _ => self.fail(reason::PASSKEY_ENTRY_FAILED, out),
        }
    }

    /// The link is encrypted with the key (`Encrypt`, or `Key`'s): keys
    /// are distributed - the responder's first, then the initiator's.
    pub fn encrypted(&mut self, out: &mut dyn FnMut(Out)) {
        if self.state != State::Encrypting {
            return;
        }
        let (ours, theirs) = match self.role {
            Role::Initiator => (self.response.initiator_keys, self.response.responder_keys),
            Role::Responder => (self.response.responder_keys, self.response.initiator_keys),
        };
        self.keys_due = theirs & dist::ID_KEY;
        if self.role == Role::Responder {
            self.send_keys(ours, out);
        }
        self.state = State::Keys;
        self.keys_done(out);
    }

    fn send_keys(&mut self, keys: u8, out: &mut dyn FnMut(Out)) {
        // Agreed only when we have an identity (`features`).
        if let (true, Some((irk, address))) = (keys & dist::ID_KEY != 0, self.config.identity) {
            pdu(code::IDENTITY_INFORMATION, &irk, out);
            let mut body = [0u8; 7];
            body[0] = address.random as u8;
            body[1..].copy_from_slice(&address.bytes);
            pdu(code::IDENTITY_ADDRESS_INFORMATION, &body, out);
        }
    }

    fn on_key(&mut self, code: u8, body: &[u8], out: &mut dyn FnMut(Out)) {
        if self.keys_due & dist::ID_KEY == 0 {
            return self.fail(reason::UNSPECIFIED, out);
        }
        match code {
            // The IRK first, then the address it belongs to.
            code::IDENTITY_INFORMATION if self.peer_irk.is_none() => {
                let mut irk = [0u8; 16];
                irk.copy_from_slice(body);
                self.peer_irk = Some(irk);
            }
            code::IDENTITY_ADDRESS_INFORMATION if self.peer_irk.is_some() => {
                if body[0] > 1 {
                    return self.fail(reason::INVALID_PARAMETERS, out);
                }
                let mut bytes = [0u8; 6];
                bytes.copy_from_slice(&body[1..]);
                // An identity address is public, or random static (its
                // top two bits 11) - never a private one.
                if body[0] == 1 && bytes[5] >> 6 != 0b11 {
                    return self.fail(reason::INVALID_PARAMETERS, out);
                }
                self.peer_identity = Some(Address { bytes, random: body[0] == 1 });
                self.keys_due &= !dist::ID_KEY;
            }
            _ => return self.fail(reason::UNSPECIFIED, out),
        }
        self.keys_done(out);
    }

    /// Once the peer's keys are in, the initiator sends its own, and the
    /// pairing is done.
    fn keys_done(&mut self, out: &mut dyn FnMut(Out)) {
        if self.state != State::Keys || self.keys_due != 0 {
            return;
        }
        if self.role == Role::Initiator {
            let ours = self.response.initiator_keys;
            self.send_keys(ours, out);
        }
        self.state = State::Over;
        let bonding = self.request.auth & self.response.auth & auth::BONDING != 0;
        out(Out::Done(Bond {
            ltk: Secret(self.ltk),
            authenticated: self.method.authenticated(),
            method: self.method,
            bonding,
            peer_irk: self.peer_irk.map(Secret),
            peer_identity: self.peer_identity,
        }));
    }
}

#[cfg(test)]
#[path = "smp_tests.rs"]
mod tests;
