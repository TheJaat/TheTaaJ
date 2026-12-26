//! SMP's tests (bt-smp-1): the crypto toolbox against the specification's
//! sample data (Core Vol 3 Part H Appendix D, as Linux's smp.c and
//! selftest.c carry them, little-endian), and whole pairings between an
//! initiator and a responder made here - every method, and each way one
//! must fail.

use super::*;

const PRIV_A: [u8; 32] = [
    0xbd, 0x1a, 0x3c, 0xcd, 0xa6, 0xb8, 0x99, 0x58, 0x99, 0xb7, 0x40, 0xeb, 0x7b, 0x60, 0xff, 0x4a, //
    0x50, 0x3f, 0x10, 0xd2, 0xe3, 0xb3, 0xc9, 0x74, 0x38, 0x5f, 0xc5, 0xa3, 0xd4, 0xf6, 0x49, 0x3f,
];
const PRIV_B: [u8; 32] = [
    0xfd, 0xc5, 0x7f, 0xf4, 0x49, 0xdd, 0x4f, 0x6b, 0xfb, 0x7c, 0x9d, 0xf1, 0xc2, 0x9a, 0xcb, 0x59, //
    0x2a, 0xe7, 0xd4, 0xee, 0xfb, 0xfc, 0x0a, 0x90, 0x9a, 0xbb, 0xf6, 0x32, 0x3d, 0x8b, 0x18, 0x55,
];
const PUB_B: [u8; 64] = [
    0x90, 0xa1, 0xaa, 0x2f, 0xb2, 0x77, 0x90, 0x55, 0x9f, 0xa6, 0x15, 0x86, 0xfd, 0x8a, 0xb5, 0x47, //
    0x00, 0x4c, 0x9e, 0xf1, 0x84, 0x22, 0x59, 0x09, 0x96, 0x1d, 0xaf, 0x1f, 0xf0, 0xf0, 0xa1, 0x1e, //
    0x4a, 0x21, 0xb1, 0x15, 0xf9, 0xaf, 0x89, 0x5f, 0x76, 0x36, 0x8e, 0xe2, 0x30, 0x11, 0x2d, 0x47, //
    0x60, 0x51, 0xb8, 0x9a, 0x3a, 0x70, 0x56, 0x73, 0x37, 0xad, 0x9d, 0x42, 0x3e, 0xf3, 0x55, 0x4c,
];
const DHKEY: [u8; 32] = [
    0x98, 0xa6, 0xbf, 0x73, 0xf3, 0x34, 0x8d, 0x86, 0xf1, 0x66, 0xf8, 0xb4, 0x13, 0x6b, 0x79, 0x99, //
    0x9b, 0x7d, 0x39, 0x0a, 0xa6, 0x10, 0x10, 0x34, 0x05, 0xad, 0xc8, 0x57, 0xa3, 0x34, 0x02, 0xec,
];
const U: [u8; 32] = [
    0xe6, 0x9d, 0x35, 0x0e, 0x48, 0x01, 0x03, 0xcc, 0xdb, 0xfd, 0xf4, 0xac, 0x11, 0x91, 0xf4, 0xef, //
    0xb9, 0xa5, 0xf9, 0xe9, 0xa7, 0x83, 0x2c, 0x5e, 0x2c, 0xbe, 0x97, 0xf2, 0xd2, 0x03, 0xb0, 0x20,
];
const V: [u8; 32] = [
    0xfd, 0xc5, 0x7f, 0xf4, 0x49, 0xdd, 0x4f, 0x6b, 0xfb, 0x7c, 0x9d, 0xf1, 0xc2, 0x9a, 0xcb, 0x59, //
    0x2a, 0xe7, 0xd4, 0xee, 0xfb, 0xfc, 0x0a, 0x90, 0x9a, 0xbb, 0xf6, 0x32, 0x3d, 0x8b, 0x18, 0x55,
];
const X: [u8; 16] = [0xab, 0xae, 0x2b, 0x71, 0xec, 0xb2, 0xff, 0xff, 0x3e, 0x73, 0x77, 0xd1, 0x54, 0x84, 0xcb, 0xd5];
const Y: [u8; 16] = [0xcf, 0xc4, 0x3d, 0xff, 0xf7, 0x83, 0x65, 0x21, 0x6e, 0x5f, 0xa7, 0x25, 0xcc, 0xe7, 0xe8, 0xa6];
const A1: [u8; 7] = [0xce, 0xbf, 0x37, 0x37, 0x12, 0x56, 0x00];
const A2: [u8; 7] = [0xc1, 0xcf, 0x2d, 0x70, 0x13, 0xa7, 0x00];
const MAC_KEY: [u8; 16] = [0x20, 0x6e, 0x63, 0xce, 0x20, 0x6a, 0x3f, 0xfd, 0x02, 0x4a, 0x08, 0xa1, 0x76, 0xf1, 0x65, 0x29];

#[test]
fn f4_is_the_specifications() {
    let expected = [0x2d, 0x87, 0x74, 0xa9, 0xbe, 0xa1, 0xed, 0xf1, 0x1c, 0xbd, 0xa9, 0x07, 0xf1, 0x16, 0xc9, 0xf2];
    assert_eq!(f4(&U, &V, &X, 0), expected);
    assert_ne!(f4(&U, &V, &X, 0x80), expected, "z is in it");
    assert_ne!(f4(&V, &U, &X, 0), expected, "and the keys' order");
}

#[test]
fn f5_is_the_specifications() {
    let ltk = [0x38, 0x0a, 0x75, 0x94, 0xb5, 0x22, 0x05, 0x98, 0x23, 0xcd, 0xd7, 0x69, 0x11, 0x79, 0x86, 0x69];
    assert_eq!(f5(&DHKEY, &X, &Y, &A1, &A2), (MAC_KEY, ltk));
}

#[test]
fn f6_is_the_specifications() {
    let r = [0xc8, 0x0f, 0x2d, 0x0c, 0xd2, 0x42, 0xda, 0x08, 0x54, 0xbb, 0x53, 0xb4, 0x3b, 0x34, 0xa3, 0x12];
    let expected = [0x61, 0x8f, 0x95, 0xda, 0x09, 0x0b, 0x6c, 0xd2, 0xc5, 0xe8, 0xd0, 0x9c, 0x98, 0x73, 0xc4, 0xe3];
    assert_eq!(f6(&MAC_KEY, &X, &Y, &r, &[0x02, 0x01, 0x01], &A1, &A2), expected);
}

#[test]
fn g2_is_the_specifications() {
    assert_eq!(g2(&U, &V, &X, &Y), 0x2f9ed5ba % 1_000_000);
}

#[test]
fn ah_is_the_specifications_and_resolves_an_address() {
    let irk = [0x9b, 0x7d, 0x39, 0x0a, 0xa6, 0x10, 0x10, 0x34, 0x05, 0xad, 0xc8, 0x57, 0xa3, 0x34, 0x02, 0xec];
    assert_eq!(ah(&irk, &[0x94, 0x81, 0x70]), [0xaa, 0xfb, 0x0d]);
    // prand 0x708194 (top bits 01), hash 0x0dfbaa: as on the air.
    let address = [0xaa, 0xfb, 0x0d, 0x94, 0x81, 0x70];
    assert!(resolves(&irk, &address));
    let mut other = address;
    other[0] ^= 1;
    assert!(!resolves(&irk, &other), "another hash");
    let mut not_private = address;
    not_private[5] |= 0xC0;
    assert!(!resolves(&irk, &not_private), "a static address is never resolved");
    let mut other_irk = irk;
    other_irk[0] ^= 1;
    assert!(!resolves(&other_irk, &address));
}

#[test]
fn the_debug_key_pair_and_the_dh_key_are_the_specifications() {
    let mut turned = PRIV_A;
    turned.reverse();
    let (secret_a, public_a) = key_pair(&mut |bytes: &mut [u8]| bytes.copy_from_slice(&turned)).unwrap();
    assert_eq!(public_a, DEBUG_PUBLIC_KEY, "the debug private key's public key, as on the air");
    assert_eq!(dh_key(&secret_a, &PUB_B), Some(DHKEY));
    let mut turned = PRIV_B;
    turned.reverse();
    let (secret_b, public_b) = key_pair(&mut |bytes: &mut [u8]| bytes.copy_from_slice(&turned)).unwrap();
    assert_eq!(public_b, PUB_B);
    assert_eq!(dh_key(&secret_b, &DEBUG_PUBLIC_KEY), Some(DHKEY), "the same from the other side");
    let mut off_curve = PUB_B;
    off_curve[40] ^= 1;
    assert_eq!(dh_key(&secret_b, &off_curve), None, "a point not on the curve");
}

#[test]
fn the_method_table() {
    let side = |io, mitm: bool| Features { io, oob: 0, auth: auth::SC | if mitm { auth::MITM } else { 0 }, key_size: 16, initiator_keys: 0, responder_keys: 0 };
    use io::*;
    // The host (display, yes/no) and a keyboard: the host shows.
    assert_eq!(method(&side(DISPLAY_YES_NO, true), &side(KEYBOARD_ONLY, true)), Method::Passkey { initiator_shows: true, typed_by_both: false });
    assert_eq!(method(&side(KEYBOARD_DISPLAY, true), &side(KEYBOARD_ONLY, false)), Method::Passkey { initiator_shows: true, typed_by_both: false });
    assert_eq!(method(&side(KEYBOARD_ONLY, true), &side(DISPLAY_ONLY, false)), Method::Passkey { initiator_shows: false, typed_by_both: false });
    assert_eq!(method(&side(KEYBOARD_ONLY, true), &side(KEYBOARD_DISPLAY, false)), Method::Passkey { initiator_shows: false, typed_by_both: false });
    assert_eq!(method(&side(KEYBOARD_ONLY, true), &side(KEYBOARD_ONLY, false)), Method::Passkey { initiator_shows: false, typed_by_both: true });
    assert_eq!(method(&side(DISPLAY_YES_NO, true), &side(KEYBOARD_DISPLAY, false)), Method::NumericComparison);
    assert_eq!(method(&side(KEYBOARD_DISPLAY, false), &side(KEYBOARD_DISPLAY, true)), Method::NumericComparison, "either side's MITM");
    assert_eq!(method(&side(DISPLAY_YES_NO, true), &side(DISPLAY_ONLY, true)), Method::JustWorks, "no way to type or compare");
    assert_eq!(method(&side(DISPLAY_YES_NO, true), &side(NO_INPUT_NO_OUTPUT, true)), Method::JustWorks);
    assert_eq!(method(&side(DISPLAY_YES_NO, false), &side(KEYBOARD_ONLY, false)), Method::JustWorks, "neither asks for MITM");
    assert!(!Method::JustWorks.authenticated() && Method::NumericComparison.authenticated());
}

#[test]
fn every_pdu_has_one_length() {
    assert_eq!(length(code::PAIRING_REQUEST), Some(7));
    assert_eq!(length(code::PAIRING_PUBLIC_KEY), Some(65));
    assert_eq!(length(code::CENTRAL_IDENTIFICATION), Some(11));
    assert_eq!(length(code::IDENTITY_ADDRESS_INFORMATION), Some(8));
    assert_eq!(length(0x00), None);
    assert_eq!(length(0x0F), None);
    assert!(Features::read(&[5, 0, 0, 16, 0, 0]).is_none(), "an IO capability past 4");
    assert!(Features::read(&[0, 2, 0, 16, 0, 0]).is_none(), "OOB neither 0 nor 1");
    assert!(Features::read(&[0, 0, 0, 6, 0, 0]).is_none() && Features::read(&[0, 0, 0, 17, 0, 0]).is_none(), "a key size outside 7-16");
    assert_eq!(Features::read(&[0, 0, 0xC9, 16, 0xF2, 0xF3]).unwrap().auth, 0x09, "reserved bits ignored");
    assert_eq!(Features::read(&[0, 0, 0, 16, 0xF2, 0xF3]).unwrap().responder_keys, 0x03);
}

// ---------------------------------------------------------------------
// Two sides paired against each other.

/// Repeatable random bytes: xorshift64*.
struct Random(u64);

impl Random {
    fn fill(&mut self, bytes: &mut [u8]) {
        for byte in bytes {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            *byte = (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 56) as u8;
        }
    }
}

const HOST: Address = Address { bytes: [0x01, 0x02, 0x03, 0x04, 0x05, 0x06], random: false };
const KEYBOARD: Address = Address { bytes: [0x11, 0x12, 0x13, 0x14, 0x15, 0xd6], random: true };
const KEYBOARD_IRK: [u8; 16] = [7; 16];

fn host(io: u8) -> Config {
    Config { io, bonding: true, mitm: true, initiator_keys: 0, responder_keys: dist::ID_KEY, identity: None }
}

fn keyboard(io: u8) -> Config {
    Config { io, bonding: true, mitm: true, initiator_keys: 0, responder_keys: dist::ID_KEY, identity: Some((KEYBOARD_IRK, KEYBOARD)) }
}

/// What one side said, kept for the test.
#[derive(Default)]
struct Seen {
    shown: Option<u32>,
    asked: bool,
    compared: Option<u32>,
    key: Option<Secret>,
    done: Option<Bond>,
    failed: Option<(u8, bool)>,
    sent: Vec<Vec<u8>>,
}

fn take(seen: &mut Seen) -> impl FnMut(Out) + '_ {
    move |out| match out {
        Out::Send(pdu) => seen.sent.push(pdu.to_vec()),
        Out::ShowPasskey(value) => seen.shown = Some(value),
        Out::AskPasskey => seen.asked = true,
        Out::Compare(value) => seen.compared = Some(value),
        Out::Encrypt(key) | Out::Key(key) => seen.key = Some(key),
        Out::Done(bond) => seen.done = Some(bond),
        Out::Failed { reason, by_peer } => seen.failed = Some((reason, by_peer)),
    }
}

/// How a run goes: what the users do, and a hand that may change a PDU
/// on its way (a man in the middle, or a broken peer).
struct Run {
    /// The passkey each typing side types: None types what is shown.
    typed: Option<u32>,
    /// What each user answers to Compare.
    same: bool,
    /// Deliver everything queued before the responder's user answers.
    slow_responder: bool,
    /// The users answer as soon as asked, before anything more arrives.
    quick_users: bool,
    tamper: Box<dyn FnMut(bool, &mut Vec<u8>)>,
}

impl Default for Run {
    fn default() -> Run {
        Run { typed: None, same: true, slow_responder: false, quick_users: false, tamper: Box::new(|_, _| {}) }
    }
}

struct Outcome {
    initiator: Seen,
    responder: Seen,
    /// The two pairings themselves, for the tests that look inside.
    i_pairing: Pairing,
}

fn pair(initiator_config: Config, responder_config: Config, mut run: Run) -> Outcome {
    let mut random = Random(0x1234_5678_9abc_def1);
    let mut fill = |bytes: &mut [u8]| random.fill(bytes);
    let (mut i_seen, mut r_seen) = (Seen::default(), Seen::default());
    let mut initiator = Pairing::initiate(initiator_config, HOST, KEYBOARD, 0, &mut take(&mut i_seen));
    let mut responder = Pairing::respond(responder_config, KEYBOARD, HOST, 0);
    let (mut i_read, mut r_read) = (0, 0);
    let mut answered_i = false;
    let mut answered_r = false;
    let mut encrypted = false;
    for _step in 0..400 {
        let mut moved = false;
        // A quick user answers at once: the keyboard's passkey typed
        // before the host's first confirm has arrived.
        if run.quick_users && r_seen.asked && !answered_r {
            answered_r = true;
            let shown = i_seen.shown.or(r_seen.shown);
            responder.passkey(run.typed.or(shown), &mut fill, &mut take(&mut r_seen));
            continue;
        }
        // Initiator to responder.
        while i_read < i_seen.sent.len() {
            let mut pdu = i_seen.sent[i_read].clone();
            i_read += 1;
            (run.tamper)(true, &mut pdu);
            responder.receive(&pdu, 1, &mut fill, &mut take(&mut r_seen));
            moved = true;
        }
        while r_read < r_seen.sent.len() {
            let mut pdu = r_seen.sent[r_read].clone();
            r_read += 1;
            (run.tamper)(false, &mut pdu);
            initiator.receive(&pdu, 1, &mut fill, &mut take(&mut i_seen));
            moved = true;
        }
        if moved {
            continue;
        }
        // The users, once everything said has arrived.
        let shown = i_seen.shown.or(r_seen.shown);
        if i_seen.asked && !answered_i {
            answered_i = true;
            initiator.passkey(run.typed.or(shown), &mut fill, &mut take(&mut i_seen));
            continue;
        }
        if r_seen.asked && !answered_r && (!run.slow_responder || i_read == i_seen.sent.len()) {
            answered_r = true;
            responder.passkey(run.typed.or(shown), &mut fill, &mut take(&mut r_seen));
            continue;
        }
        if let (Some(_), false) = (i_seen.compared, answered_i) {
            answered_i = true;
            initiator.confirm(run.same, &mut take(&mut i_seen));
            continue;
        }
        if let (Some(_), false) = (r_seen.compared, answered_r) {
            answered_r = true;
            responder.confirm(run.same, &mut take(&mut r_seen));
            continue;
        }
        // The controllers: both keys known, the link encrypted.
        if let (Some(a), Some(b), false) = (i_seen.key, r_seen.key, encrypted) {
            encrypted = true;
            assert_eq!(a, b, "both sides have the same LTK");
            responder.encrypted(&mut take(&mut r_seen));
            initiator.encrypted(&mut take(&mut i_seen));
            continue;
        }
        break;
    }
    Outcome { initiator: i_seen, responder: r_seen, i_pairing: initiator }
}

fn assert_paired(outcome: &Outcome, method: Method) -> Bond {
    let (i, r) = (outcome.initiator.done.expect("the initiator done"), outcome.responder.done.expect("the responder done"));
    assert_eq!((i.method, r.method), (method, method));
    assert_eq!(i.ltk, r.ltk);
    assert_eq!(i.authenticated, method.authenticated());
    assert!(i.bonding && r.bonding);
    assert!(outcome.initiator.failed.is_none() && outcome.responder.failed.is_none());
    i
}

#[test]
fn a_keyboard_types_the_passkey_the_host_shows() {
    let outcome = pair(host(io::DISPLAY_YES_NO), keyboard(io::KEYBOARD_ONLY), Run::default());
    let bond = assert_paired(&outcome, Method::Passkey { initiator_shows: true, typed_by_both: false });
    let shown = outcome.initiator.shown.expect("the host shows the passkey");
    assert!(shown <= PASSKEY_MAX);
    assert!(outcome.responder.asked && outcome.responder.shown.is_none());
    assert_eq!(bond.peer_irk, Some(Secret(KEYBOARD_IRK)), "the keyboard's identity, for its private addresses");
    assert_eq!(bond.peer_identity, Some(KEYBOARD));
    // 20 rounds: a confirm and a random each, each way.
    let confirms = outcome.initiator.sent.iter().filter(|pdu| pdu[0] == code::PAIRING_CONFIRM).count();
    assert_eq!(confirms, 20);
}

#[test]
fn a_slow_typist_s_first_confirm_is_kept() {
    // The host's first confirm reaches the keyboard while its user types.
    let run = Run { slow_responder: true, ..Run::default() };
    let outcome = pair(host(io::DISPLAY_YES_NO), keyboard(io::KEYBOARD_ONLY), run);
    assert_paired(&outcome, Method::Passkey { initiator_shows: true, typed_by_both: false });
}

#[test]
fn a_quick_typist_answers_before_the_first_confirm() {
    let run = Run { quick_users: true, ..Run::default() };
    let outcome = pair(host(io::DISPLAY_YES_NO), keyboard(io::KEYBOARD_ONLY), run);
    assert_paired(&outcome, Method::Passkey { initiator_shows: true, typed_by_both: false });
}

#[test]
fn the_dhkey_check_is_f6_of_the_pdus_as_sent() {
    // Ea worked out apart: IOcap is the Pairing Request's bytes 1 to 3 as
    // they went over the air (Part H 2.3.5.6.5; Linux's preq[1..4]), A and
    // B the addresses with their types, r zero for Numeric Comparison.
    let outcome = pair(host(io::DISPLAY_YES_NO), keyboard(io::KEYBOARD_DISPLAY), Run::default());
    assert_paired(&outcome, Method::NumericComparison);
    let sent = &outcome.initiator.sent;
    let request = sent.iter().find(|pdu| pdu[0] == code::PAIRING_REQUEST).unwrap();
    let check = sent.iter().find(|pdu| pdu[0] == code::PAIRING_DHKEY_CHECK).unwrap();
    let na = sent.iter().find(|pdu| pdu[0] == code::PAIRING_RANDOM).unwrap();
    let nb = outcome.responder.sent.iter().find(|pdu| pdu[0] == code::PAIRING_RANDOM).unwrap();
    let pairing = &outcome.i_pairing;
    let io_cap = [request[1], request[2], request[3]];
    let a = [HOST.bytes[0], HOST.bytes[1], HOST.bytes[2], HOST.bytes[3], HOST.bytes[4], HOST.bytes[5], 0];
    let b = [KEYBOARD.bytes[0], KEYBOARD.bytes[1], KEYBOARD.bytes[2], KEYBOARD.bytes[3], KEYBOARD.bytes[4], KEYBOARD.bytes[5], 1];
    let expected = f6(&pairing.mac_key, na[1..].try_into().unwrap(), nb[1..].try_into().unwrap(), &[0; 16], &io_cap, &a, &b);
    assert_eq!(&check[1..], &expected);
}

#[test]
fn a_passkey_draw_past_the_last_whole_million_is_drawn_again() {
    // 0xFFFFFFFF would be 967295 by `% 1_000_000`, a value the low draws
    // reach once more often than the others: drawn again, it is 5.
    let mut fours = vec![[0xFF, 0xFF, 0xFF, 0xFF], [5, 0, 0, 0]].into_iter();
    let mut random = |bytes: &mut [u8]| {
        if bytes.len() == 4 {
            bytes.copy_from_slice(&fours.next().unwrap());
        } else {
            // A key's secret: any value below the group order.
            bytes.fill(0x11);
        }
    };
    let mut seen = Seen::default();
    let mut host_side = Pairing::initiate(host(io::DISPLAY_YES_NO), HOST, KEYBOARD, 0, &mut take(&mut seen));
    let mut keyboard_side = Pairing::respond(keyboard(io::KEYBOARD_ONLY), KEYBOARD, HOST, 0);
    let mut k_seen = Seen::default();
    let mut other = |bytes: &mut [u8]| bytes.fill(0x22);
    while seen.shown.is_none() {
        let pending: Vec<Vec<u8>> = seen.sent.drain(..).collect();
        assert!(!pending.is_empty(), "the host stopped before showing a passkey");
        for pdu in pending {
            keyboard_side.receive(&pdu, 0, &mut other, &mut take(&mut k_seen));
        }
        let replies: Vec<Vec<u8>> = k_seen.sent.drain(..).collect();
        for pdu in replies {
            host_side.receive(&pdu, 0, &mut random, &mut take(&mut seen));
        }
    }
    assert_eq!(seen.shown, Some(5));
}

#[test]
fn a_wrong_passkey_fails_the_confirm() {
    let mut outcome = None;
    // Any passkey but the one shown: one of its 20 bits differs.
    for typed in [0, 999_999, 123_456] {
        let run = Run { typed: Some(typed), ..Run::default() };
        let o = pair(host(io::DISPLAY_YES_NO), keyboard(io::KEYBOARD_ONLY), run);
        if o.initiator.shown != Some(typed) {
            outcome = Some(o);
            break;
        }
    }
    let outcome = outcome.unwrap();
    assert!(outcome.initiator.done.is_none() && outcome.responder.done.is_none());
    let failures = [outcome.initiator.failed, outcome.responder.failed];
    assert!(failures.contains(&Some((reason::CONFIRM_VALUE_FAILED, false))), "{failures:?}");
    assert!(failures.contains(&Some((reason::CONFIRM_VALUE_FAILED, true))), "the other side told: {failures:?}");
}

#[test]
fn a_passkey_out_of_range_or_given_up_fails() {
    let run = Run { typed: Some(1_000_000), ..Run::default() };
    let outcome = pair(host(io::DISPLAY_YES_NO), keyboard(io::KEYBOARD_ONLY), run);
    assert_eq!(outcome.responder.failed, Some((reason::PASSKEY_ENTRY_FAILED, false)));
    assert_eq!(outcome.initiator.failed, Some((reason::PASSKEY_ENTRY_FAILED, true)));
}

#[test]
fn the_host_types_what_a_display_shows() {
    let outcome = pair(host(io::KEYBOARD_ONLY), keyboard(io::DISPLAY_ONLY), Run::default());
    assert_paired(&outcome, Method::Passkey { initiator_shows: false, typed_by_both: false });
    assert!(outcome.responder.shown.is_some() && outcome.initiator.asked);
}

#[test]
fn two_keyboards_both_type() {
    let run = Run { typed: Some(424_242), ..Run::default() };
    let outcome = pair(host(io::KEYBOARD_ONLY), keyboard(io::KEYBOARD_ONLY), run);
    assert_paired(&outcome, Method::Passkey { initiator_shows: false, typed_by_both: true });
}

#[test]
fn numeric_comparison_shows_the_same_six_digits() {
    let outcome = pair(host(io::DISPLAY_YES_NO), keyboard(io::KEYBOARD_DISPLAY), Run::default());
    assert_paired(&outcome, Method::NumericComparison);
    let (a, b) = (outcome.initiator.compared.unwrap(), outcome.responder.compared.unwrap());
    assert_eq!(a, b);
    assert!(a < 1_000_000);
}

#[test]
fn numeric_comparison_said_different_fails() {
    let run = Run { same: false, ..Run::default() };
    let outcome = pair(host(io::DISPLAY_YES_NO), keyboard(io::KEYBOARD_DISPLAY), run);
    assert_eq!(outcome.initiator.failed, Some((reason::NUMERIC_COMPARISON_FAILED, false)));
    assert!(outcome.responder.done.is_none());
}

#[test]
fn just_works_is_unauthenticated() {
    let outcome = pair(host(io::DISPLAY_YES_NO), keyboard(io::NO_INPUT_NO_OUTPUT), Run::default());
    let bond = assert_paired(&outcome, Method::JustWorks);
    assert!(!bond.authenticated);
    assert!(outcome.initiator.shown.is_none() && outcome.initiator.compared.is_none());
}

#[test]
fn no_identity_is_none_offered() {
    // The host has no identity of its own: it asks for the keyboard's and
    // offers none, even when asked, and the keyboard keeps no zero IRK.
    let config = Config { initiator_keys: dist::ID_KEY, ..host(io::DISPLAY_YES_NO) };
    let keyboard_config = Config { initiator_keys: dist::ID_KEY, ..keyboard(io::KEYBOARD_ONLY) };
    let outcome = pair(config, keyboard_config, Run::default());
    let request = &outcome.initiator.sent[0];
    assert_eq!(request[5], 0, "no initiator key offered");
    assert_eq!(request[6], dist::ID_KEY);
    assert_eq!(outcome.responder.done.unwrap().peer_irk, None);
    assert!(!outcome.initiator.sent.iter().any(|pdu| pdu[0] == code::IDENTITY_INFORMATION));
    // Nor does a keyboard without one.
    let keyboard_config = Config { identity: None, ..keyboard(io::KEYBOARD_ONLY) };
    let outcome = pair(host(io::DISPLAY_YES_NO), keyboard_config, Run::default());
    assert_eq!(outcome.responder.sent.iter().find(|pdu| pdu[0] == code::PAIRING_RESPONSE).unwrap()[6], 0);
    assert_eq!(outcome.initiator.done.unwrap().peer_irk, None);
}

#[test]
fn only_identities_are_distributed() {
    // Signing keys and a link key asked for, by both: neither agreed.
    let config = Config { initiator_keys: 0x0F, responder_keys: 0x0F, ..host(io::DISPLAY_YES_NO) };
    let keyboard_config = Config { initiator_keys: 0x0F, responder_keys: 0x0F, ..keyboard(io::KEYBOARD_ONLY) };
    let outcome = pair(config, keyboard_config, Run::default());
    assert_eq!(outcome.initiator.sent[0][5..], [0, dist::ID_KEY], "the host has no identity to offer");
    let response = outcome.responder.sent.iter().find(|pdu| pdu[0] == code::PAIRING_RESPONSE).unwrap();
    assert_eq!(response[5..], [0, dist::ID_KEY]);
    assert!(outcome.initiator.done.is_some() && outcome.responder.done.is_some());
}

#[test]
fn keys_are_not_in_debug_output() {
    let shown = format!("{:?}", Out::Encrypt(Secret([0xAB; 16])));
    assert!(!shown.contains("171") && !shown.to_lowercase().contains("ab,"), "{shown}");
}

#[test]
fn no_keys_asked_none_sent() {
    let config = Config { bonding: false, ..host(io::DISPLAY_YES_NO) };
    let outcome = pair(config, keyboard(io::KEYBOARD_ONLY), Run::default());
    let bond = outcome.initiator.done.unwrap();
    assert!(!bond.bonding && bond.peer_irk.is_none());
    assert!(!outcome.responder.sent.iter().any(|pdu| pdu[0] == code::IDENTITY_INFORMATION));
}

/// The first PDU of `code` from the responder (`false`) or the
/// initiator, changed by `change`.
fn tamper(from_initiator: bool, code: u8, change: impl Fn(&mut Vec<u8>) + 'static) -> Box<dyn FnMut(bool, &mut Vec<u8>)> {
    let mut done = false;
    Box::new(move |initiator, pdu: &mut Vec<u8>| {
        if !done && initiator == from_initiator && pdu[0] == code {
            done = true;
            change(pdu);
        }
    })
}

fn failed_with(outcome: &Outcome, reason: u8) {
    assert!(outcome.initiator.done.is_none() && outcome.responder.done.is_none(), "no bond");
    let failures = [outcome.initiator.failed, outcome.responder.failed];
    assert!(failures.contains(&Some((reason, false))), "{failures:?}");
}

#[test]
fn a_changed_confirm_or_check_fails() {
    for code in [code::PAIRING_CONFIRM, code::PAIRING_RANDOM, code::PAIRING_DHKEY_CHECK] {
        for from_initiator in [true, false] {
            let run = Run { tamper: tamper(from_initiator, code, |pdu| pdu[5] ^= 1), ..Run::default() };
            let outcome = pair(host(io::DISPLAY_YES_NO), keyboard(io::KEYBOARD_ONLY), run);
            let expected = if code == code::PAIRING_DHKEY_CHECK { reason::DHKEY_CHECK_FAILED } else { reason::CONFIRM_VALUE_FAILED };
            failed_with(&outcome, expected);
        }
    }
    // Just Works: the responder's confirm, changed, found by the initiator.
    let run = Run { tamper: tamper(false, code::PAIRING_CONFIRM, |pdu| pdu[1] ^= 1), ..Run::default() };
    failed_with(&pair(host(io::DISPLAY_YES_NO), keyboard(io::NO_INPUT_NO_OUTPUT), run), reason::CONFIRM_VALUE_FAILED);
}

#[test]
fn a_changed_public_key_is_refused_or_caught() {
    // Off the curve: refused at once.
    let run = Run { tamper: tamper(false, code::PAIRING_PUBLIC_KEY, |pdu| pdu[40] ^= 1), ..Run::default() };
    failed_with(&pair(host(io::DISPLAY_YES_NO), keyboard(io::KEYBOARD_ONLY), run), reason::INVALID_PARAMETERS);
    // The debug key, from either side.
    for from_initiator in [true, false] {
        let run = Run { tamper: tamper(from_initiator, code::PAIRING_PUBLIC_KEY, |pdu| pdu[1..].copy_from_slice(&DEBUG_PUBLIC_KEY)), ..Run::default() };
        failed_with(&pair(host(io::DISPLAY_YES_NO), keyboard(io::KEYBOARD_ONLY), run), reason::INVALID_PARAMETERS);
    }
}

#[test]
fn our_own_key_reflected_is_refused() {
    // The responder's key replaced with the initiator's own.
    let mine = std::rc::Rc::new(std::cell::RefCell::new(None::<Vec<u8>>));
    let (keep, put) = (mine.clone(), mine);
    let run = Run {
        tamper: Box::new(move |initiator, pdu: &mut Vec<u8>| {
            if pdu[0] == code::PAIRING_PUBLIC_KEY {
                if initiator {
                    *keep.borrow_mut() = Some(pdu.clone());
                } else if let Some(key) = put.borrow().as_ref() {
                    pdu.copy_from_slice(key);
                }
            }
        }),
        ..Run::default()
    };
    let outcome = pair(host(io::DISPLAY_YES_NO), keyboard(io::KEYBOARD_ONLY), run);
    assert_eq!(outcome.initiator.failed, Some((reason::INVALID_PARAMETERS, false)));
}

#[test]
fn legacy_pairing_and_short_keys_are_refused() {
    // No SC bit in the response: LE legacy pairing.
    let run = Run { tamper: tamper(false, code::PAIRING_RESPONSE, |pdu| pdu[3] &= !auth::SC), ..Run::default() };
    let outcome = pair(host(io::DISPLAY_YES_NO), keyboard(io::KEYBOARD_ONLY), run);
    assert_eq!(outcome.initiator.failed, Some((reason::AUTHENTICATION_REQUIREMENTS, false)));
    // Nor in the request: the responder refuses.
    let run = Run { tamper: tamper(true, code::PAIRING_REQUEST, |pdu| pdu[3] &= !auth::SC), ..Run::default() };
    let outcome = pair(host(io::DISPLAY_YES_NO), keyboard(io::KEYBOARD_ONLY), run);
    assert_eq!(outcome.responder.failed, Some((reason::AUTHENTICATION_REQUIREMENTS, false)));
    // A 15-byte key.
    let run = Run { tamper: tamper(false, code::PAIRING_RESPONSE, |pdu| pdu[4] = 15), ..Run::default() };
    let outcome = pair(host(io::DISPLAY_YES_NO), keyboard(io::KEYBOARD_ONLY), run);
    assert_eq!(outcome.initiator.failed, Some((reason::ENCRYPTION_KEY_SIZE, false)));
    // Out-of-band data claimed.
    let run = Run { tamper: tamper(false, code::PAIRING_RESPONSE, |pdu| pdu[2] = 1), ..Run::default() };
    let outcome = pair(host(io::DISPLAY_YES_NO), keyboard(io::KEYBOARD_ONLY), run);
    assert_eq!(outcome.initiator.failed, Some((reason::OOB_NOT_AVAILABLE, false)));
    // Keys the initiator did not ask for.
    let run = Run { tamper: tamper(false, code::PAIRING_RESPONSE, |pdu| pdu[6] |= dist::SIGN_KEY), ..Run::default() };
    let outcome = pair(host(io::DISPLAY_YES_NO), keyboard(io::KEYBOARD_ONLY), run);
    assert_eq!(outcome.initiator.failed, Some((reason::INVALID_PARAMETERS, false)));
}

#[test]
fn a_private_identity_address_is_refused() {
    let mut config = keyboard(io::KEYBOARD_ONLY);
    // A random address with top bits 01: resolvable, not an identity.
    config.identity = Some((KEYBOARD_IRK, Address { bytes: [1, 2, 3, 4, 5, 0x46], random: true }));
    let outcome = pair(host(io::DISPLAY_YES_NO), config, Run::default());
    assert_eq!(outcome.initiator.failed, Some((reason::INVALID_PARAMETERS, false)));
}

fn one(pairing: &mut Pairing, pdu: &[u8], now: u64) -> Seen {
    let mut seen = Seen::default();
    pairing.receive(pdu, now, &mut |b: &mut [u8]| b.fill(9), &mut take(&mut seen));
    seen
}

#[test]
fn pdus_of_the_wrong_length_kind_or_moment_end_it() {
    let new = || Pairing::respond(keyboard(io::KEYBOARD_ONLY), KEYBOARD, HOST, 0);
    let request = [code::PAIRING_REQUEST, io::DISPLAY_YES_NO, 0, auth::SC | auth::MITM | auth::BONDING, 16, 0, dist::ID_KEY];
    assert_eq!(one(&mut new(), &request[..6], 0).failed, Some((reason::INVALID_PARAMETERS, false)), "short");
    assert_eq!(one(&mut new(), &[code::PAIRING_REQUEST, 0, 0, 8, 16, 0, 0, 0], 0).failed, Some((reason::INVALID_PARAMETERS, false)), "long");
    assert_eq!(one(&mut new(), &[0x0F, 0], 0).failed, Some((reason::COMMAND_NOT_SUPPORTED, false)), "unknown");
    let seen = one(&mut new(), &[code::PAIRING_RANDOM; 17], 0);
    assert_eq!(seen.failed, Some((reason::UNSPECIFIED, false)), "out of order");
    assert_eq!(seen.sent, vec![vec![code::PAIRING_FAILED, reason::UNSPECIFIED]], "and the peer told");
    // The peer's failure ends it without an answer.
    let seen = one(&mut new(), &[code::PAIRING_FAILED, reason::REPEATED_ATTEMPTS], 0);
    assert_eq!(seen.failed, Some((reason::REPEATED_ATTEMPTS, true)));
    assert!(seen.sent.is_empty());
    // Over: nothing more taken, not even a well-formed request.
    let mut over = new();
    one(&mut over, &[0x0F, 0], 0);
    assert!(over.is_over());
    let seen = one(&mut over, &request, 0);
    assert!(seen.sent.is_empty() && seen.failed.is_none());
    // A keypress notification is no news; an empty PDU is dropped.
    let mut pairing = new();
    assert!(one(&mut pairing, &[code::KEYPRESS_NOTIFICATION, 1], 0).sent.is_empty());
    assert!(one(&mut pairing, &[], 0).sent.is_empty());
    assert!(!pairing.is_over());
}

#[test]
fn thirty_seconds_without_a_pdu_end_it_quietly() {
    let mut pairing = Pairing::respond(keyboard(io::KEYBOARD_ONLY), KEYBOARD, HOST, 1000);
    let mut seen = Seen::default();
    pairing.tick(1000 + TIMEOUT_MS - 1, &mut take(&mut seen));
    assert!(!pairing.is_over());
    // A PDU moves the deadline on.
    let request = [code::PAIRING_REQUEST, io::DISPLAY_YES_NO, 0, auth::SC | auth::MITM | auth::BONDING, 16, 0, dist::ID_KEY];
    one(&mut pairing, &request, 5000);
    pairing.tick(1000 + TIMEOUT_MS, &mut take(&mut seen));
    assert!(!pairing.is_over());
    pairing.tick(5000 + TIMEOUT_MS, &mut take(&mut seen));
    assert_eq!(seen.failed, Some((reason::TIMEOUT, false)));
    assert!(seen.sent.is_empty(), "nothing sent after the timeout, not even Pairing Failed");
}

#[test]
fn passkeys_are_six_digits_and_differ() {
    let mut seen_values = std::collections::BTreeSet::new();
    for seed in 1..200u64 {
        let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut fill = |bytes: &mut [u8]| random.fill(bytes);
        let mut seen = Seen::default();
        let mut host_side = Pairing::initiate(host(io::DISPLAY_YES_NO), HOST, KEYBOARD, 0, &mut take(&mut seen));
        let mut keyboard_side = Pairing::respond(keyboard(io::KEYBOARD_ONLY), KEYBOARD, HOST, 0);
        let (mut k_seen, mut i) = (Seen::default(), 0);
        // Request, response, both keys: then the host shows.
        while seen.shown.is_none() && i < 4 {
            let pending: Vec<Vec<u8>> = seen.sent.drain(..).collect();
            for pdu in pending {
                keyboard_side.receive(&pdu, 0, &mut fill, &mut take(&mut k_seen));
            }
            let replies: Vec<Vec<u8>> = k_seen.sent.drain(..).collect();
            for pdu in replies {
                host_side.receive(&pdu, 0, &mut fill, &mut take(&mut seen));
            }
            i += 1;
        }
        let value = seen.shown.expect("a passkey shown");
        assert!(value <= PASSKEY_MAX);
        seen_values.insert(value);
    }
    assert!(seen_values.len() > 190, "random passkeys: {} different of 199", seen_values.len());
}
