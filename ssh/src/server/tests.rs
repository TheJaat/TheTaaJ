//! The server's side (sshd-1): its rules one message at a time, with
//! plain packets (no exchange has made keys: `at`); a new exchange the
//! client asks for, done by hand as a client would; and this crate's
//! client against it, in memory. tests/openssh_server.rs has OpenSSH's
//! client against it.

use alloc::vec;

use super::*;
use crate::kex::Ephemeral;
use crate::{Client, Config, Exit};
use crypto::Ours;

const HOST_SEED: [u8; 32] = [0x21; 32];
const USER_SEED: [u8; 32] = [0x31; 32];
const OTHER_SEED: [u8; 32] = [0x41; 32];
const SESSION: [u8; 32] = [0x5a; 32];

fn identity(seed: [u8; 32]) -> keys::Identity {
    keys::Identity { seed, public: Ours::ed25519_public(&seed), comment: String::new() }
}

fn server() -> Server<Ours> {
    Server::new(ServerConfig { hosts: vec![identity(HOST_SEED).into()], random: [9; 32] })
}

/// A server past the key exchange, at `state`: no exchange made keys,
/// so its packets both ways are plain.
fn at(state: State) -> Server<Ours> {
    let mut server = server();
    server.output.clear();
    server.state = state;
    server.session_id = Some(SESSION);
    server
}

/// What it sent, as payloads (plain).
fn sent(server: &mut Server<Ours>) -> Vec<Vec<u8>> {
    let output = server.take_output();
    let mut from = Direction::<Ours>::default();
    let (mut at, mut payloads) = (0, Vec::new());
    while let Some((payload, used)) = from.open(&output[at..]).unwrap() {
        payloads.push(payload);
        at += used;
    }
    assert_eq!(at, output.len());
    payloads
}

/// One plain packet to it.
fn feed(server: &mut Server<Ours>, payload: &[u8]) -> Result<(), Error> {
    let mut wire = Vec::new();
    Direction::<Ours>::default().seal(payload, &mut Random::new([1; 32]), &mut wire);
    server.receive(&wire)
}

fn message(kind: u8, fields: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let mut out = vec![kind];
    fields(&mut out);
    out
}

/// A publickey request for `seed`'s key; signed with `signer` (over
/// `session`), or only asking.
fn publickey(user: &str, seed: [u8; 32], signer: Option<([u8; 32], [u8; 32])>) -> Vec<u8> {
    let mut request = message(USERAUTH_REQUEST, |out| {
        wire::string(out, user.as_bytes());
        wire::string(out, b"ssh-connection");
        wire::string(out, b"publickey");
        wire::boolean(out, signer.is_some());
        wire::string(out, keys::ED25519.as_bytes());
        wire::string(out, &keys::blob(&Ours::ed25519_public(&seed)));
    });
    if let Some((signer, session)) = signer {
        let mut data = Vec::new();
        wire::string(&mut data, &session);
        data.extend_from_slice(&request);
        let mut blob = Vec::new();
        wire::string(&mut blob, keys::ED25519.as_bytes());
        wire::string(&mut blob, &Ours::ed25519_sign(&signer, &data));
        wire::string(&mut request, &blob);
    }
    request
}

/// A publickey request with its fields given: `signed`'s flag, and the
/// signature's blob as it is (none: the field left out).
fn publickey_raw(signed: bool, signature: Option<&[u8]>) -> Vec<u8> {
    message(USERAUTH_REQUEST, |out| {
        for field in ["bob", "ssh-connection", "publickey"] {
            wire::string(out, field.as_bytes());
        }
        wire::boolean(out, signed);
        wire::string(out, keys::ED25519.as_bytes());
        wire::string(out, &keys::blob(&Ours::ed25519_public(&USER_SEED)));
        if let Some(signature) = signature {
            wire::string(out, signature);
        }
    })
}

fn none(user: &str) -> Vec<u8> {
    message(USERAUTH_REQUEST, |out| {
        wire::string(out, user.as_bytes());
        wire::string(out, b"ssh-connection");
        wire::string(out, b"none");
    })
}

fn failure() -> Vec<u8> {
    message(USERAUTH_FAILURE, |out| {
        wire::string(out, b"publickey");
        wire::boolean(out, false);
    })
}

fn disconnect_reason(payload: &[u8]) -> u32 {
    assert_eq!(payload[0], DISCONNECT);
    Reader::new(&payload[1..]).u32().unwrap()
}

#[test]
fn a_signed_key_is_asked_about_then_let_in() {
    let mut server = at(State::Auth);
    feed(&mut server, &publickey("bob", USER_SEED, Some((USER_SEED, SESSION)))).unwrap();
    // The proof (sshd-4): exactly what the client signed - the session
    // id as a string, then the request up to its signature - and the
    // signature, which is the key's over those bytes.
    let request = publickey("bob", USER_SEED, Some((USER_SEED, SESSION)));
    let mut signed = Vec::new();
    wire::string(&mut signed, &SESSION);
    let mut r = Reader::new(&request[1..]);
    for _ in 0..3 {
        r.string().unwrap();
    }
    r.boolean().unwrap();
    r.string().unwrap();
    r.string().unwrap();
    signed.extend_from_slice(&request[..1 + r.position()]);
    let signature = Ours::ed25519_sign(&USER_SEED, &signed);
    let proof = Proof { signed: signed.clone(), signature };
    assert_eq!(server.question(), Some(&Question::Login { user: String::from("bob"), key: PublicKey::Ed25519(Ours::ed25519_public(&USER_SEED)), proof: Some(proof) }));
    assert!(server.question().unwrap().signed());
    assert!(Ours::ed25519_verify(&Ours::ed25519_public(&USER_SEED), &signed, &signature).is_ok());
    assert!(sent(&mut server).is_empty());
    assert_eq!(server.user(), None);
    server.answer(true).unwrap();
    assert_eq!(sent(&mut server), vec![vec![USERAUTH_SUCCESS]]);
    assert_eq!(server.user(), Some("bob"));
    assert_eq!(server.question(), None);
}

#[test]
fn a_key_only_asked_about_gets_pk_ok_then_is_asked_about_signed() {
    let mut server = at(State::Auth);
    feed(&mut server, &publickey("bob", USER_SEED, None)).unwrap();
    assert!(matches!(server.question(), Some(Question::Login { proof: None, .. })));
    assert!(!server.question().unwrap().signed());
    server.answer(true).unwrap();
    let ok = message(USERAUTH_PK_OK, |out| {
        wire::string(out, keys::ED25519.as_bytes());
        wire::string(out, &keys::blob(&Ours::ed25519_public(&USER_SEED)));
    });
    assert_eq!(sent(&mut server), vec![ok]);
    assert_eq!(server.user(), None);
    feed(&mut server, &publickey("bob", USER_SEED, Some((USER_SEED, SESSION)))).unwrap();
    assert!(matches!(server.question(), Some(Question::Login { proof: Some(_), .. })));
}

#[test]
fn a_bad_signature_is_refused_without_asking() {
    // Signed by another key; over another session's id; a signature
    // blob of another type, and one with a byte more.
    let mut other_type = Vec::new();
    wire::string(&mut other_type, b"ssh-rsa");
    wire::string(&mut other_type, &[0; 64]);
    let good = publickey("bob", USER_SEED, Some((USER_SEED, SESSION)));
    let mut r = Reader::new(&good[1..]);
    for _ in 0..3 {
        r.string().unwrap();
    }
    r.boolean().unwrap();
    r.string().unwrap();
    r.string().unwrap();
    let mut longer = r.string().unwrap().to_vec();
    longer.push(0);
    for request in [
        publickey("bob", USER_SEED, Some((OTHER_SEED, SESSION))),
        publickey("bob", USER_SEED, Some((USER_SEED, [0x5b; 32]))),
        publickey_raw(true, Some(&other_type)),
        publickey_raw(true, Some(&longer)),
    ] {
        let mut server = at(State::Auth);
        feed(&mut server, &request).unwrap();
        assert_eq!(server.question(), None);
        assert_eq!(sent(&mut server), vec![failure()]);
    }
    // Said to be signed, with no signature.
    let mut server = at(State::Auth);
    assert_eq!(feed(&mut server, &publickey_raw(true, None)), Err(Error::Malformed));
}

#[test]
fn other_methods_and_key_types_are_refused() {
    let mut server = at(State::Auth);
    let password = message(USERAUTH_REQUEST, |out| {
        for field in ["bob", "ssh-connection", "password"] {
            wire::string(out, field.as_bytes());
        }
        wire::boolean(out, false);
        wire::string(out, b"secret");
    });
    feed(&mut server, &password).unwrap();
    let rsa = message(USERAUTH_REQUEST, |out| {
        for field in ["bob", "ssh-connection", "publickey"] {
            wire::string(out, field.as_bytes());
        }
        wire::boolean(out, false);
        wire::string(out, b"rsa-sha2-512");
        wire::string(out, b"not a key");
    });
    feed(&mut server, &rsa).unwrap();
    assert_eq!(sent(&mut server), vec![failure(), failure()]);
    assert_eq!(server.question(), None);
}

#[test]
fn the_sixth_refusal_ends_it_and_none_is_not_one() {
    let mut server = at(State::Auth);
    for _ in 0..10 {
        feed(&mut server, &none("bob")).unwrap();
    }
    assert_eq!(sent(&mut server).len(), 10);
    for _ in 1..AUTH_TRIES_MAX {
        feed(&mut server, &publickey("bob", USER_SEED, None)).unwrap();
        server.answer(false).unwrap();
        assert_eq!(sent(&mut server), vec![failure()]);
    }
    feed(&mut server, &publickey("bob", USER_SEED, None)).unwrap();
    assert_eq!(server.answer(false), Err(Error::TooManyAttempts));
    let sent = sent(&mut server);
    assert_eq!(disconnect_reason(sent.last().unwrap()), NO_MORE_AUTH_METHODS_AVAILABLE);
    assert!(server.is_finished());
    assert_eq!(feed(&mut server, &none("bob")), Err(Error::TooManyAttempts));
}

#[test]
fn the_user_and_the_service_may_not_change() {
    let mut server = at(State::Auth);
    feed(&mut server, &none("bob")).unwrap();
    assert_eq!(feed(&mut server, &none("alice")), Err(Error::Unexpected(USERAUTH_REQUEST)));

    let mut server = at(State::Auth);
    let other = message(USERAUTH_REQUEST, |out| {
        for field in ["bob", "ssh-agent", "none"] {
            wire::string(out, field.as_bytes());
        }
    });
    assert_eq!(feed(&mut server, &other), Err(Error::ServiceRefused));
    assert_eq!(disconnect_reason(sent(&mut server).last().unwrap()), SERVICE_NOT_AVAILABLE);

    let mut server = at(State::Service);
    let request = message(SERVICE_REQUEST, |out| wire::string(out, b"ssh-connection"));
    assert_eq!(feed(&mut server, &request), Err(Error::ServiceRefused));
    let mut server = at(State::Service);
    feed(&mut server, &message(SERVICE_REQUEST, |out| wire::string(out, b"ssh-userauth"))).unwrap();
    assert_eq!(sent(&mut server), vec![message(SERVICE_ACCEPT, |out| wire::string(out, b"ssh-userauth"))]);
}

#[test]
fn nothing_but_authentication_before_it() {
    for kind in [CHANNEL_OPEN, CHANNEL_DATA, GLOBAL_REQUEST] {
        let mut server = at(State::Auth);
        assert_eq!(feed(&mut server, &[kind, 0, 0, 0, 0]), Err(Error::Unexpected(kind)));
    }
    let mut server = at(State::Service);
    assert_eq!(feed(&mut server, &none("bob")), Err(Error::Unexpected(USERAUTH_REQUEST)));
}

fn open(kind: &str, theirs: u32, window: u32, max: u32) -> Vec<u8> {
    message(CHANNEL_OPEN, |out| {
        wire::string(out, kind.as_bytes());
        wire::u32(out, theirs);
        wire::u32(out, window);
        wire::u32(out, max);
    })
}

fn request(name: &str, want_reply: bool, more: &[u8]) -> Vec<u8> {
    message(CHANNEL_REQUEST, |out| {
        wire::u32(out, 0);
        wire::string(out, name.as_bytes());
        wire::boolean(out, want_reply);
        out.extend_from_slice(more);
    })
}

fn exec(command: &str) -> Vec<u8> {
    let mut more = Vec::new();
    wire::string(&mut more, command.as_bytes());
    request("exec", true, &more)
}

fn to_them(kind: u8, theirs: u32, fields: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    message(kind, |out| {
        wire::u32(out, theirs);
        fields(out);
    })
}

fn data(theirs: u32, bytes: &[u8]) -> Vec<u8> {
    to_them(CHANNEL_DATA, theirs, |out| wire::string(out, bytes))
}

/// Logged in, a session open as the client's channel 7 with `window`
/// and `max`, and `command` let run.
fn running(command: &str, window: u32, max: u32) -> Server<Ours> {
    let mut server = at(State::Connected);
    feed(&mut server, &open("session", 7, window, max)).unwrap();
    feed(&mut server, &exec(command)).unwrap();
    assert_eq!(server.question(), Some(&Question::Run { command: command.as_bytes().to_vec() }));
    server.answer(true).unwrap();
    let sent = sent(&mut server);
    assert_eq!(sent.last().unwrap(), &to_them(CHANNEL_SUCCESS, 7, |_| {}));
    server
}

#[test]
fn one_session_and_nothing_else() {
    let mut server = at(State::Connected);
    feed(&mut server, &open("session", 7, 100, 50)).unwrap();
    let confirmed = to_them(CHANNEL_OPEN_CONFIRMATION, 7, |out| {
        wire::u32(out, 0);
        wire::u32(out, WINDOW);
        wire::u32(out, MAX_DATA);
    });
    assert_eq!(sent(&mut server), vec![confirmed]);
    for (kind, reason) in [("session", ADMINISTRATIVELY_PROHIBITED), ("direct-tcpip", UNKNOWN_CHANNEL_TYPE), ("x11", UNKNOWN_CHANNEL_TYPE)] {
        feed(&mut server, &open(kind, 8, 100, 50)).unwrap();
        let sent = sent(&mut server);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0][0], CHANNEL_OPEN_FAILURE);
        let mut r = Reader::new(&sent[0][1..]);
        assert_eq!((r.u32().unwrap(), r.u32().unwrap()), (8, reason));
    }
    // A channel of ours other than 0, and a message before one is open.
    assert_eq!(feed(&mut server, &to_them(CHANNEL_EOF, 1, |_| {})), Err(Error::Unexpected(CHANNEL_EOF)));
    let mut server = at(State::Connected);
    assert_eq!(feed(&mut server, &data(0, b"x")), Err(Error::Unexpected(CHANNEL_DATA)));
}

#[test]
fn only_exec_once_and_the_rest_refused() {
    let mut server = at(State::Connected);
    feed(&mut server, &open("session", 7, 100, 50)).unwrap();
    sent(&mut server);
    let mut env = Vec::new();
    wire::string(&mut env, b"LANG");
    wire::string(&mut env, b"C");
    feed(&mut server, &request("env", false, &env)).unwrap();
    assert!(sent(&mut server).is_empty());
    feed(&mut server, &request("env", true, &env)).unwrap();
    // A pty-req not in its form (sshd-3: refused, nothing asked).
    feed(&mut server, &request("pty-req", true, b"")).unwrap();
    let mut sftp = Vec::new();
    wire::string(&mut sftp, b"sftp");
    feed(&mut server, &request("subsystem", true, &sftp)).unwrap();
    assert_eq!(server.question(), None);
    assert_eq!(sent(&mut server), vec![to_them(CHANNEL_FAILURE, 7, |_| {}); 3]);
    feed(&mut server, &exec("date")).unwrap();
    server.answer(true).unwrap();
    feed(&mut server, &exec("date again")).unwrap();
    assert_eq!(server.question(), None);
    assert_eq!(sent(&mut server), vec![to_them(CHANNEL_SUCCESS, 7, |_| {}), to_them(CHANNEL_FAILURE, 7, |_| {})]);
}

#[test]
fn a_command_refused_closes_the_channel() {
    for want_reply in [true, false] {
        let mut server = at(State::Connected);
        feed(&mut server, &open("session", 7, 100, 50)).unwrap();
        sent(&mut server);
        let mut more = Vec::new();
        wire::string(&mut more, b"rm -rf /");
        feed(&mut server, &request("exec", want_reply, &more)).unwrap();
        server.answer(false).unwrap();
        let mut expected = vec![to_them(CHANNEL_CLOSE, 7, |_| {})];
        if want_reply {
            expected.insert(0, to_them(CHANNEL_FAILURE, 7, |_| {}));
        }
        assert_eq!(sent(&mut server), expected);
        server.write(b"never");
        server.exit(0);
        assert!(sent(&mut server).is_empty());
        feed(&mut server, &to_them(CHANNEL_CLOSE, 0, |_| {})).unwrap();
        assert!(server.is_finished());
        assert!(sent(&mut server).is_empty());
    }
}

#[test]
fn output_as_the_window_allows_then_eof_status_and_close() {
    let mut server = running("count", 5, 3);
    server.write(b"abcd");
    server.write_error(b"EF");
    server.write(b"gh");
    let err = |bytes: &[u8]| {
        to_them(CHANNEL_EXTENDED_DATA, 7, |out| {
            wire::u32(out, 1);
            wire::string(out, bytes);
        })
    };
    assert_eq!(sent(&mut server), vec![data(7, b"abc"), data(7, b"d"), err(b"E")]);
    assert_eq!(server.pending(), 3);
    server.exit(4);
    assert!(sent(&mut server).is_empty());
    feed(&mut server, &to_them(CHANNEL_WINDOW_ADJUST, 0, |out| wire::u32(out, 10))).unwrap();
    let status = to_them(CHANNEL_REQUEST, 7, |out| {
        wire::string(out, b"exit-status");
        wire::boolean(out, false);
        wire::u32(out, 4);
    });
    assert_eq!(sent(&mut server), vec![err(b"F"), data(7, b"gh"), to_them(CHANNEL_EOF, 7, |_| {}), status, to_them(CHANNEL_CLOSE, 7, |_| {})]);
    assert!(!server.is_finished());
    feed(&mut server, &to_them(CHANNEL_CLOSE, 0, |_| {})).unwrap();
    assert!(server.is_finished());
    // A window that would pass 2^32 is the client's error.
    let mut server = running("count", u32::MAX, 3);
    assert_eq!(feed(&mut server, &to_them(CHANNEL_WINDOW_ADJUST, 0, |out| wire::u32(out, 1))), Err(Error::Window));
}

#[test]
fn no_more_than_ahead_sealed_before_it_is_taken() {
    let mut server = running("count", WINDOW, MAX_DATA);
    let big = vec![0x63u8; 4 * AHEAD];
    server.write(&big);
    let mut taken = 0;
    for _ in 0..4 {
        let packets = sent(&mut server);
        let bytes: usize = packets.iter().map(|p| p.len() - 9).sum();
        assert!(bytes > 0 && bytes <= AHEAD, "{bytes} bytes sealed at once");
        taken += bytes;
        assert_eq!(server.pending(), big.len() - taken);
    }
    assert_eq!(taken, big.len());
}

#[test]
fn input_within_our_window_given_back_as_it_is_taken() {
    let mut server = running("cat", 100, 50);
    let piece = vec![0x61u8; MAX_DATA as usize];
    let pieces = (WINDOW / MAX_DATA / 2) as usize;
    for _ in 0..pieces {
        feed(&mut server, &data(0, &piece)).unwrap();
    }
    assert!(sent(&mut server).is_empty());
    assert_eq!(server.take_input().len(), pieces * piece.len());
    assert_eq!(sent(&mut server), vec![to_them(CHANNEL_WINDOW_ADJUST, 7, |out| wire::u32(out, (pieces * piece.len()) as u32))]);
    // More than a packet may hold; more than the window has room for.
    assert_eq!(feed(&mut server, &data(0, &vec![0; MAX_DATA as usize + 1])), Err(Error::Window));
    let mut server = running("cat", 100, 50);
    for _ in 0..WINDOW / MAX_DATA {
        feed(&mut server, &data(0, &piece)).unwrap();
    }
    assert_eq!(feed(&mut server, &data(0, b"x")), Err(Error::Window));
    // Nothing after EOF.
    let mut server = running("cat", 100, 50);
    feed(&mut server, &to_them(CHANNEL_EOF, 0, |_| {})).unwrap();
    assert!(server.input_closed());
    assert_eq!(feed(&mut server, &data(0, b"x")), Err(Error::Unexpected(CHANNEL_DATA)));
}

#[test]
fn the_client_closing_first_drops_the_output() {
    let mut server = running("sleep", 2, 50);
    server.write(b"abcdef");
    sent(&mut server);
    feed(&mut server, &to_them(CHANNEL_CLOSE, 0, |_| {})).unwrap();
    assert!(server.is_closed() && server.is_finished());
    assert_eq!(server.pending(), 0);
    assert_eq!(sent(&mut server), vec![to_them(CHANNEL_CLOSE, 7, |_| {})]);
    server.write(b"more");
    server.exit(0);
    assert!(sent(&mut server).is_empty());
}

#[test]
fn global_requests_refused_and_disconnect_ends_it_quietly() {
    let mut server = at(State::Connected);
    let keepalive = message(GLOBAL_REQUEST, |out| {
        wire::string(out, b"keepalive@openssh.com");
        wire::boolean(out, true);
    });
    feed(&mut server, &keepalive).unwrap();
    let no_more = message(GLOBAL_REQUEST, |out| {
        wire::string(out, b"no-more-sessions@openssh.com");
        wire::boolean(out, false);
    });
    feed(&mut server, &no_more).unwrap();
    assert_eq!(sent(&mut server), vec![vec![REQUEST_FAILURE]]);
    // Unknown kinds: UNIMPLEMENTED with their sequence number.
    feed(&mut server, &[200]).unwrap();
    let sent_now = sent(&mut server);
    assert_eq!(sent_now[0][0], UNIMPLEMENTED);
    let bye = message(DISCONNECT, |out| {
        wire::u32(out, BY_APPLICATION);
        wire::string(out, b"bye");
        wire::string(out, b"");
    });
    feed(&mut server, &bye).unwrap();
    assert!(server.is_finished() && server.is_closed());
    assert!(sent(&mut server).is_empty());
}

/// The client's KEXINIT, strict or not, from `kex::kexinit`'s lists.
fn client_init(strict: bool) -> Vec<u8> {
    let init = kex::kexinit(&[3; 16]);
    if strict {
        return init;
    }
    let mut r = Reader::new(&init[17..]);
    let methods = r.names().unwrap();
    let rest = r.rest();
    let mut out = init[..17].to_vec();
    wire::string(&mut out, methods.replace(&alloc::format!(",{}", kex::STRICT_CLIENT), "").as_bytes());
    out.extend_from_slice(rest);
    out
}

#[test]
fn a_stray_message_before_a_strict_kexinit_ends_it() {
    for (strict, ends) in [(true, true), (false, false)] {
        let mut server = server();
        let mut bytes = b"SSH-2.0-Test_client\r\n".to_vec();
        let mut wire = Direction::<Ours>::default();
        let mut random = Random::<Ours>::new([2; 32]);
        wire.seal(&[IGNORE, 0, 0, 0, 0], &mut random, &mut bytes);
        wire.seal(&client_init(strict), &mut random, &mut bytes);
        let result = server.receive(&bytes);
        assert_eq!(result.is_err(), ends, "strict: {strict}");
        assert_eq!(server.client_version(), "SSH-2.0-Test_client");
    }
    // In the strict exchange, nothing but its own messages.
    let mut server = server();
    let mut bytes = b"SSH-2.0-Test_client\r\n".to_vec();
    let mut wire = Direction::<Ours>::default();
    let mut random = Random::<Ours>::new([2; 32]);
    wire.seal(&client_init(true), &mut random, &mut bytes);
    wire.seal(&[IGNORE, 0, 0, 0, 0], &mut random, &mut bytes);
    assert_eq!(server.receive(&bytes), Err(Error::Unexpected(IGNORE)));
}

/// The first exchange by hand (ssh-pq-tests-1): a client's hybrid
/// half, its C_INIT as `change` leaves it; what the server said to it,
/// its KEXINIT and what it sent after (plain), and the client's half.
struct FirstExchange {
    result: Result<(), Error>,
    server_init: Vec<u8>,
    sent: Vec<Vec<u8>>,
    ephemeral: Ephemeral,
    share: Vec<u8>,
}

fn first_exchange(change: impl FnOnce(&mut Vec<u8>)) -> FirstExchange {
    let mut server = server();
    let ephemeral = Ephemeral::new::<Ours>(kex::Method::MlKem768X25519, [0x77; 32], &[0x78; 64]);
    let mut share = ephemeral.share();
    change(&mut share);
    let mut bytes = b"SSH-2.0-Test_client\r\n".to_vec();
    let mut plain = Direction::<Ours>::default();
    let mut random = Random::<Ours>::new([2; 32]);
    plain.seal(&client_init(true), &mut random, &mut bytes);
    plain.seal(&message(KEX_ECDH_INIT, |out| wire::string(out, &share)), &mut random, &mut bytes);
    let result = server.receive(&bytes);
    let output = server.take_output();
    let version = output.windows(2).position(|pair| pair == b"\r\n").expect("our version line") + 2;
    let mut from = Direction::<Ours>::default();
    let (mut at, mut payloads) = (version, Vec::new());
    while let Some((payload, used)) = from.open(&output[at..]).unwrap() {
        payloads.push(payload);
        at += used;
    }
    assert_eq!(at, output.len());
    let server_init = payloads.remove(0);
    assert_eq!(server_init[0], KEXINIT);
    FirstExchange { result, server_init, sent: payloads, ephemeral, share }
}

/// A C_INIT of mlkem768x25519-sha256 that is not one - a byte short, a
/// byte long, empty, an X25519 key of zero or of a low-order point, an
/// encapsulation key failing FIPS 203's modulus check - is refused:
/// no reply, the client told the exchange failed.
#[test]
fn a_hybrid_share_that_is_not_one_is_refused() {
    let FirstExchange { result, sent, .. } = first_exchange(|_| {});
    assert_eq!(result, Ok(()));
    assert_eq!((sent.len(), sent[0][0], sent[1][0]), (2, KEX_ECDH_REPLY, NEWKEYS));
    let changes: [fn(&mut Vec<u8>); 6] = [
        |share| {
            share.pop();
        },
        |share| share.push(0),
        |share| share.clear(),
        |share| {
            let at = share.len() - 32;
            share[at..].fill(0);
        },
        |share| {
            let at = share.len() - 32;
            share[at..].fill(0);
            share[at] = 1;
        },
        // The first coefficient 4095.
        |share| {
            share[0] = 0xff;
            share[1] |= 0x0f;
        },
    ];
    for (at, change) in changes.into_iter().enumerate() {
        let FirstExchange { result, sent, .. } = first_exchange(change);
        assert_eq!(result, Err(Error::BadShare), "change {at}");
        assert_eq!(sent.len(), 1, "change {at}: DISCONNECT alone");
        assert_eq!(disconnect_reason(&sent[0]), KEY_EXCHANGE_FAILED, "change {at}");
    }
}

/// An encapsulation key changed on the way, but still a key: the server
/// answers it, and its K is not the client's - so even over the share
/// as the server saw it, the host key's signature is not on the H the
/// client makes. Unchanged, it is.
#[test]
fn a_changed_encapsulation_key_gives_the_client_another_k() {
    let signed = |change: fn(&mut Vec<u8>)| {
        let FirstExchange { result, server_init, sent, ephemeral, share } = first_exchange(change);
        assert_eq!(result, Ok(()));
        assert_eq!(sent[0][0], KEX_ECDH_REPLY);
        let mut r = Reader::new(&sent[0][1..]);
        let host_blob = r.string().unwrap();
        let server_share = r.string().unwrap();
        let mut s = Reader::new(r.string().unwrap());
        assert_eq!(s.string().unwrap(), keys::ED25519.as_bytes());
        let signature = s.fixed::<64>().unwrap();
        let mut k = ephemeral.shared::<Ours>(server_share).expect("implicit rejection, not an error");
        let h = kex::exchange_hash::<Ours>(b"SSH-2.0-Test_client", VERSION.as_bytes(), &client_init(true), &server_init, host_blob, &share, server_share, &k);
        ct::wipe(&mut k);
        Ours::ed25519_verify(&Ours::ed25519_public(&HOST_SEED), &h, &signature).is_ok()
    };
    assert!(signed(|_| {}));
    // t's last coefficient one more (mod q, so still a key), and a bit
    // of rho.
    assert!(!signed(|share| {
        let at = 2 * 384 + 127 * 3;
        let c = (u16::from(share[at + 1]) >> 4) | (u16::from(share[at + 2]) << 4);
        let c = (c + 1) % 3329;
        share[at + 1] = (share[at + 1] & 0x0f) | ((c & 0x0f) << 4) as u8;
        share[at + 2] = (c >> 4) as u8;
    }));
    assert!(!signed(|share| share[crypto::mlkem::EK - 1] ^= 1));
}

#[test]
fn a_client_version_that_is_not_ssh_2_ends_it() {
    for line in [&b"SSH-1.5-old\r\n"[..], b"hello\r\nSSH-2.0-x\r\n", &[b'a'; 300]] {
        let mut server = server();
        assert_eq!(server.receive(line), Err(Error::Version));
        assert_eq!(describe(&Error::Version), "not an SSH 2 client");
    }
}

/// The client's half of a new exchange, done by hand: its KEXINIT, the
/// server's answer, its share; the server's reply checked and its keys
/// made as the client makes them. `strict`: the first exchange's.
#[test]
fn a_new_exchange_the_client_asks_for_holds_our_output_until_newkeys() {
    for strict in [true, false] {
        let mut server = running("count", 1000, 100);
        server.negotiated = Some(kex::negotiate_server(&client_init(strict), keys::ED25519).unwrap());
        assert_eq!(server.strict(), strict);
        // Input enough that taking it owes the client half the window.
        let piece = vec![0x62u8; MAX_DATA as usize];
        let pieces = (WINDOW / MAX_DATA / 2) as usize;
        for _ in 0..pieces {
            feed(&mut server, &data(0, &piece)).unwrap();
        }
        assert!(sent(&mut server).is_empty());
        server.receive.sequence = 9;
        server.send.sequence = 9;
        let init = client_init(false);
        feed(&mut server, &init).unwrap();
        let answered = sent(&mut server);
        assert_eq!(answered.len(), 1);
        assert_eq!(answered[0][0], KEXINIT);
        // Strictness stays the first exchange's, whatever this one says.
        assert_eq!(server.strict(), strict);
        // Held until our NEWKEYS - the output, and the room owed for the
        // input taken; and nothing but the exchange from the client.
        server.write(b"held");
        assert_eq!(server.take_input().len(), pieces * piece.len());
        assert!(sent(&mut server).is_empty());
        let mut early = running("count", 1000, 100);
        early.negotiated = server.negotiated;
        feed(&mut early, &init).unwrap();
        assert_eq!(feed(&mut early, &data(0, b"x")), Err(Error::Unexpected(CHANNEL_DATA)));

        let ephemeral = Ephemeral::new::<Ours>(kex::Method::MlKem768X25519, [0x77; 32], &[0x78; 64]);
        let share = ephemeral.share();
        feed(&mut server, &message(KEX_ECDH_INIT, |out| wire::string(out, &share))).unwrap();
        let output = server.take_output();
        let mut plain = Direction::<Ours>::default();
        let (reply, used) = plain.open(&output).unwrap().unwrap();
        let (newkeys, used2) = plain.open(&output[used..]).unwrap().unwrap();
        assert_eq!(newkeys, vec![NEWKEYS]);
        let mut r = Reader::new(&reply[1..]);
        let host_blob = r.string().unwrap();
        assert_eq!(keys::from_blob(host_blob), Some(Ours::ed25519_public(&HOST_SEED)));
        let server_share = r.string().unwrap();
        let mut k = ephemeral.shared::<Ours>(server_share).unwrap();
        let h = kex::exchange_hash::<Ours>(b"", VERSION.as_bytes(), &init, &answered[0], host_blob, &share, server_share, &k);
        let mut s = Reader::new(r.string().unwrap());
        s.string().unwrap();
        Ours::ed25519_verify(&Ours::ed25519_public(&HOST_SEED), &h, &s.fixed::<64>().unwrap()).unwrap();
        // Keys from the first exchange's session id, not this H.
        let make = |letters: [u8; 2]| {
            let mut key = [0u8; 64];
            kex::derive::<Ours>(&k, &h, letters[1], &SESSION, &mut key);
            Keys::chacha(&key)
        };
        // Our KEXINIT, the reply and NEWKEYS went as 9, 10 and 11.
        let mut theirs = Direction::<Ours>::default();
        theirs.keys = make(*b"BD");
        theirs.sequence = if strict { 0 } else { 12 };
        let (adjust, used3) = theirs.open(&output[used + used2..]).unwrap().unwrap();
        assert_eq!(adjust, to_them(CHANNEL_WINDOW_ADJUST, 7, |out| wire::u32(out, (pieces * piece.len()) as u32)));
        let held = theirs.open(&output[used + used2 + used3..]).unwrap().unwrap();
        assert_eq!(held.0, data(7, b"held"));
        assert_eq!(used + used2 + used3 + held.1, output.len());
        // Their NEWKEYS, still plain; then their packets in their new keys.
        feed(&mut server, &[NEWKEYS]).unwrap();
        assert_eq!(server.rekeys(), 1);
        let mut ours = Direction::<Ours>::default();
        ours.keys = make(*b"AC");
        ours.sequence = if strict { 0 } else { 12 };
        let mut wire = Vec::new();
        ours.seal(&data(0, b"in new keys"), &mut Random::new([4; 32]), &mut wire);
        server.receive(&wire).unwrap();
        assert_eq!(server.take_input(), b"in new keys");
        ct::wipe(&mut k);
    }
}

/// This crate's client against this server, in memory, until the
/// client is done: the server lets in `USER_SEED`'s key and runs what
/// `run` does with the command and the input so far.
fn talk<C: Suite, S: Suite>(user: [u8; 32], command: &str, input: &[u8], run: impl FnMut(&mut Server<S>, &[u8])) -> (Client<C>, Server<S>, Vec<u8>) {
    talk_with(identity(HOST_SEED).into(), user, command, input, run)
}

/// `talk`, with the host key given: a seed or a signer (sshd-k7).
fn talk_with<C: Suite, S: Suite>(host: HostKey, user: [u8; 32], command: &str, input: &[u8], run: impl FnMut(&mut Server<S>, &[u8])) -> (Client<C>, Server<S>, Vec<u8>) {
    let ours = PublicKey::Ed25519(Ours::ed25519_public(&HOST_SEED));
    talk_keys(vec![host], ours, identity(user).into(), PublicKey::Ed25519(Ours::ed25519_public(&USER_SEED)), command, input, run)
}

/// `talk`, with every key given (ssh-ecdsa-1): the server's host keys,
/// the one the client must be shown, the client's key, and the one key
/// the server lets in.
fn talk_keys<C: Suite, S: Suite>(
    hosts: Vec<HostKey>,
    shown: PublicKey,
    user: keys::Signing,
    allowed: PublicKey,
    command: &str,
    input: &[u8],
    mut run: impl FnMut(&mut Server<S>, &[u8]),
) -> (Client<C>, Server<S>, Vec<u8>) {
    let mut client = Client::<C>::new(Config { user: String::from("bob"), command: String::from(command), identity: user, random: [0x61; 32], host_keys: String::from(crate::kex::HOST_KEYS) });
    let mut server = Server::<S>::new(ServerConfig { hosts, random: [0x62; 32] });
    client.write(input);
    client.close_input();
    let mut stdout = Vec::new();
    for _ in 0..100_000 {
        if client.receive(&server.take_output()).is_err() {
            break;
        }
        if let Some(key) = client.host_key() {
            assert_eq!(key, shown);
            let _ = client.trust_host_key();
        }
        stdout.extend_from_slice(&client.take_stdout());
        if client.is_finished() || client.error().is_some() {
            break;
        }
        let _ = server.receive(&client.take_output());
        match server.question().cloned() {
            Some(Question::Login { key, user, proof }) => {
                // A real client's proof begins with this connection's
                // session id, and its signature is the key's (sshd-4).
                if let Some(proof) = &proof {
                    let mut id = Vec::new();
                    wire::string(&mut id, &server.session_id.unwrap());
                    assert!(proof.signed.starts_with(&id));
                    assert_eq!(proof.signed[id.len()], USERAUTH_REQUEST);
                    assert!(key.verify::<S>(&proof.signed, &proof.signature));
                }
                let _ = server.answer(user == "bob" && key == allowed);
            }
            Some(Question::Run { command: asked }) => {
                assert_eq!(asked, command.as_bytes());
                let _ = server.answer(command != "refused");
            }
            // Our client asks for a command only.
            Some(other @ (Question::Terminal { .. } | Question::Shell)) => panic!("our client asked {other:?}"),
            None => {}
        }
        if server.user().is_some() && server.question().is_none() && !server.is_closed() {
            run(&mut server, command.as_bytes());
        }
    }
    // The client's last word (its CLOSE, its DISCONNECT) to the server.
    let _ = server.receive(&client.take_output());
    (client, server, stdout)
}

fn session<C: Suite, S: Suite>() {
    // Output, errors and the status.
    let mut done = false;
    let (mut client, server, stdout) = talk::<C, S>(USER_SEED, "greet", b"", |server, _| {
        if !done {
            server.write(b"hello\n");
            server.write_error(b"to stderr\n");
            server.exit(3);
            done = true;
        }
    });
    assert_eq!(client.error(), None);
    assert_eq!(client.exit(), Some(&Exit::Status(3)));
    assert_eq!(stdout, b"hello\n");
    assert_eq!(client.take_stderr(), b"to stderr\n");
    assert!(server.is_finished());
    assert_eq!(server.user(), Some("bob"));

    // More output than the window, and more input than the server's: all of it, in order.
    let big: Vec<u8> = (0..3 * WINDOW as usize + 17).map(|i| (i % 251) as u8).collect();
    let input: Vec<u8> = (0..WINDOW as usize + 5).map(|i| (i % 241) as u8).collect();
    let mut taken = Vec::new();
    let mut written = 0;
    let (client, _server, stdout) = talk::<C, S>(USER_SEED, "copy", &input, |server, _| {
        taken.extend_from_slice(&server.take_input());
        while written < big.len() && server.pending() < 65536 {
            let n = (big.len() - written).min(10_000);
            server.write(&big[written..written + n]);
            written += n;
        }
        if written == big.len() && server.input_closed() {
            server.exit(0);
        }
    });
    assert_eq!(client.error(), None);
    assert_eq!(client.exit(), Some(&Exit::Status(0)));
    assert_eq!(taken, input);
    assert!(stdout == big, "the output came whole and in order");

    // A key the server does not let in; a command it will not run.
    let (client, server, _) = talk::<C, S>(OTHER_SEED, "greet", b"", |_, _| {});
    assert_eq!(client.error(), Some(&Error::Refused(String::from("publickey"))));
    assert_eq!(server.user(), None);
    let (client, _, _) = talk::<C, S>(USER_SEED, "refused", b"", |_, _| {});
    assert_eq!(client.error(), Some(&Error::ExecRefused));
    // A client whose signature is not its key's: refused before asking.
    let mut liar = identity(OTHER_SEED);
    liar.public = Ours::ed25519_public(&USER_SEED);
    let mut client = Client::<C>::new(Config { user: String::from("bob"), command: String::from("x"), identity: liar.into(), random: [0x63; 32], host_keys: String::from(crate::kex::HOST_KEYS) });
    let mut server = Server::<S>::new(ServerConfig { hosts: vec![identity(HOST_SEED).into()], random: [0x64; 32] });
    for _ in 0..20 {
        let _ = client.receive(&server.take_output());
        if client.host_key().is_some() {
            let _ = client.trust_host_key();
        }
        let _ = server.receive(&client.take_output());
        assert_eq!(server.question(), None);
    }
    assert_eq!(client.error(), Some(&Error::Refused(String::from("publickey"))));
}

#[test]
fn our_client_and_server() {
    session::<Ours, Ours>();
}

#[cfg(feature = "audited")]
#[test]
fn our_client_and_server_with_the_audited_suite_on_either_side() {
    session::<crypto::Audited, Ours>();
    session::<Ours, crypto::Audited>();
}

/// pty-req's fields after want-reply: TERM, the size, the modes.
fn pty_fields(term: &str, columns: u32, rows: u32, modes: &[u8]) -> Vec<u8> {
    let mut more = Vec::new();
    wire::string(&mut more, term.as_bytes());
    for n in [columns, rows, 640, 480] {
        wire::u32(&mut more, n);
    }
    wire::string(&mut more, modes);
    more
}

/// OpenSSH's kind of modes: VINTR 3, ECHO 1, the end.
const MODES: [u8; 11] = [1, 0, 0, 0, 3, 53, 0, 0, 0, 1, 0];

fn window_change(columns: u32, rows: u32, want_reply: bool) -> Vec<u8> {
    let mut more = Vec::new();
    for n in [columns, rows, 0, 0] {
        wire::u32(&mut more, n);
    }
    request("window-change", want_reply, &more)
}

/// `ssh -t host`: a terminal, then the shell; its size changed twice
/// and only the last kept; output as a command's.
#[test]
fn a_terminal_then_a_shell() {
    let mut server = at(State::Connected);
    feed(&mut server, &open("session", 7, 1000, 100)).unwrap();
    sent(&mut server);
    feed(&mut server, &request("pty-req", true, &pty_fields("xterm-256color", 100, 30, &MODES))).unwrap();
    assert_eq!(
        server.question(),
        Some(&Question::Terminal { term: String::from("xterm-256color"), columns: 100, rows: 30, width: 640, height: 480, modes: MODES.to_vec() })
    );
    // Nothing more is read until it is answered.
    feed(&mut server, &request("shell", true, b"")).unwrap();
    assert!(!server.terminal());
    server.answer(true).unwrap();
    assert!(server.terminal());
    assert_eq!(server.question(), Some(&Question::Shell));
    server.answer(true).unwrap();
    assert_eq!(sent(&mut server), vec![to_them(CHANNEL_SUCCESS, 7, |_| {}); 2]);
    assert_eq!(server.take_resize(), None);
    feed(&mut server, &window_change(120, 40, false)).unwrap();
    feed(&mut server, &window_change(132, 43, false)).unwrap();
    assert!(sent(&mut server).is_empty(), "window-change wants no reply");
    assert_eq!(server.take_resize(), Some((132, 43, 0, 0)));
    assert_eq!(server.take_resize(), None);
    feed(&mut server, &window_change(80, 24, true)).unwrap();
    assert_eq!(sent(&mut server), vec![to_them(CHANNEL_SUCCESS, 7, |_| {})]);
    assert_eq!(server.take_resize(), Some((80, 24, 0, 0)));
    server.write(b"taaj:/> ");
    assert_eq!(sent(&mut server), vec![data(7, b"taaj:/> ")]);
    server.exit(0);
    let sent = sent(&mut server);
    assert_eq!(sent.first().unwrap(), &to_them(CHANNEL_EOF, 7, |_| {}));
    assert_eq!(sent.last().unwrap(), &to_them(CHANNEL_CLOSE, 7, |_| {}));
}

/// A terminal refused: the client is told, nothing is closed, and a
/// command still runs; its size changes are then refused, not kept.
#[test]
fn a_terminal_refused_and_the_session_goes_on() {
    let mut server = at(State::Connected);
    feed(&mut server, &open("session", 7, 1000, 100)).unwrap();
    sent(&mut server);
    feed(&mut server, &request("pty-req", true, &pty_fields("vt100", 80, 24, &[]))).unwrap();
    assert!(matches!(server.question(), Some(Question::Terminal { .. })));
    server.answer(false).unwrap();
    assert!(!server.terminal());
    assert_eq!(sent(&mut server), vec![to_them(CHANNEL_FAILURE, 7, |_| {})]);
    feed(&mut server, &window_change(100, 30, true)).unwrap();
    feed(&mut server, &window_change(100, 30, false)).unwrap();
    assert_eq!(sent(&mut server), vec![to_them(CHANNEL_FAILURE, 7, |_| {})]);
    assert_eq!(server.take_resize(), None);
    feed(&mut server, &exec("date")).unwrap();
    server.answer(true).unwrap();
    assert_eq!(sent(&mut server), vec![to_them(CHANNEL_SUCCESS, 7, |_| {})]);
}

/// pty-req refused without asking: a second one, one after the shell or
/// a command, a TERM too long or not UTF-8, modes too long or not in
/// their form. And `shell` refused closes the channel, as `exec` does.
#[test]
fn terminal_requests_out_of_place_or_form_and_a_shell_refused() {
    let refused = |more: Vec<u8>| {
        let mut server = at(State::Connected);
        feed(&mut server, &open("session", 7, 1000, 100)).unwrap();
        sent(&mut server);
        feed(&mut server, &request("pty-req", true, &more)).unwrap();
        assert_eq!(server.question(), None, "{more:?}");
        assert_eq!(sent(&mut server), vec![to_them(CHANNEL_FAILURE, 7, |_| {})]);
    };
    refused(pty_fields(&"x".repeat(TERM_MAX + 1), 80, 24, &MODES));
    refused(pty_fields("vt100", 80, 24, &[1, 0, 0]));
    refused(pty_fields("vt100", 80, 24, &[1, 0, 0, 0, 1]));
    refused(pty_fields("vt100", 80, 24, &vec![0; MODES_MAX + 1]));
    let mut bad = Vec::new();
    wire::string(&mut bad, &[0xff, 0xfe]);
    bad.extend_from_slice(&pty_fields("", 80, 24, &MODES)[4..]);
    refused(bad);

    let mut server = at(State::Connected);
    feed(&mut server, &open("session", 7, 1000, 100)).unwrap();
    sent(&mut server);
    feed(&mut server, &request("pty-req", false, &pty_fields("vt100", 80, 24, &MODES))).unwrap();
    server.answer(true).unwrap();
    assert!(sent(&mut server).is_empty(), "no reply wanted");
    feed(&mut server, &request("pty-req", true, &pty_fields("vt100", 80, 24, &MODES))).unwrap();
    assert_eq!(server.question(), None, "a second pty-req");
    feed(&mut server, &request("shell", true, b"")).unwrap();
    server.answer(false).unwrap();
    assert_eq!(sent(&mut server), vec![to_them(CHANNEL_FAILURE, 7, |_| {}), to_them(CHANNEL_FAILURE, 7, |_| {}), to_them(CHANNEL_CLOSE, 7, |_| {})]);
    feed(&mut server, &request("pty-req", true, &pty_fields("vt100", 80, 24, &MODES))).unwrap();
    assert_eq!(server.question(), None, "a pty-req after the shell");
}

#[test]
fn modes_and_their_form() {
    assert!(modes_well_formed(&[]));
    assert!(modes_well_formed(&[0]));
    assert!(modes_well_formed(&MODES));
    assert!(modes_well_formed(&[1, 0, 0, 0, 3, 160, 9]), "160 and up end what can be read");
    assert!(!modes_well_formed(&[1, 0, 0, 0, 3]), "no end");
    assert!(!modes_well_formed(&[53, 0, 0]), "an argument cut short");
}

/// A host key kept elsewhere, as keyd keeps the machine's (sshd-k7): it
/// signs with `seed`, says `public`, and writes down every message it
/// was asked to sign. `works` false: it signs nothing (keyd stopped).
struct Keeper {
    seed: [u8; 32],
    public: Option<[u8; 32]>,
    works: bool,
    signed: std::sync::Arc<std::sync::Mutex<Vec<Vec<u8>>>>,
}

impl HostSigner for Keeper {
    fn algorithm(&self) -> &'static str {
        keys::ED25519
    }

    fn public(&mut self) -> Option<PublicKey> {
        self.public.map(PublicKey::Ed25519)
    }

    fn sign(&mut self, h: &[u8]) -> Option<[u8; 64]> {
        self.signed.lock().unwrap().push(h.to_vec());
        self.works.then(|| Ours::ed25519_sign(&self.seed, h))
    }
}

fn keeper(seed: [u8; 32], public: Option<[u8; 32]>, works: bool) -> (HostKey, std::sync::Arc<std::sync::Mutex<Vec<Vec<u8>>>>) {
    let signed = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let keeper = Keeper { seed, public, works, signed: std::sync::Arc::clone(&signed) };
    (HostKey::Signer(Box::new(keeper)), signed)
}

/// A signer in place of the seed: the client logs in and runs its
/// command as with a seed, trusting the signer's key; the signer was
/// asked to sign exactly once, exactly the exchange hash - which is the
/// session id, what logind asks keyd about (keyhost-1's Fresh).
#[test]
fn a_signer_signs_the_exchange_hash_and_nothing_else() {
    let (host, signed) = keeper(HOST_SEED, Some(Ours::ed25519_public(&HOST_SEED)), true);
    let mut done = false;
    let (client, server, stdout) = talk_with::<Ours, Ours>(host, USER_SEED, "greet", b"", |server, _| {
        if !done {
            server.write(b"signed elsewhere\n");
            server.exit(0);
            done = true;
        }
    });
    assert_eq!(client.error(), None);
    assert_eq!(client.exit(), Some(&Exit::Status(0)));
    assert_eq!(stdout, b"signed elsewhere\n");
    assert_eq!(*signed.lock().unwrap(), vec![server.session_id.unwrap().to_vec()]);
}

/// A signer that cannot sign, says no key, or signs with another key
/// than the one it named: the exchange ends with a DISCONNECT the
/// client reads ("key exchange failed"), never a panic, and the server
/// has no session id - nothing for logind to find fresh.
#[test]
fn a_signer_that_cannot_sign_ends_the_exchange() {
    let cases = [
        // keyd stopped: no signature.
        (HOST_SEED, Some(Ours::ed25519_public(&HOST_SEED)), true, false),
        // No public key: not even asked to sign.
        (HOST_SEED, None, false, true),
        // Signed by another key than the one named.
        (OTHER_SEED, Some(Ours::ed25519_public(&HOST_SEED)), true, true),
    ];
    for (seed, public, asked, works) in cases {
        let (host, signed) = keeper(seed, public, works);
        let (client, server, _) = talk_with::<Ours, Ours>(host, USER_SEED, "greet", b"", |_, _| panic!("no session"));
        assert_eq!(server.error(), Some(&Error::HostKeyFailed));
        assert_eq!(server.session_id, None);
        assert!(server.is_closed());
        match client.error() {
            Some(Error::Disconnected { reason, text }) => {
                assert_eq!(*reason, KEY_EXCHANGE_FAILED);
                assert_eq!(text, "the host key could not sign");
            }
            other => panic!("the client saw {other:?}"),
        }
        assert_eq!(signed.lock().unwrap().len(), usize::from(asked));
    }
}

/// P-256 keys for the ssh-ecdsa-1 tests.
fn p256(byte: u8) -> keys::P256Identity {
    keys::P256Identity::new([byte; 32], String::new()).unwrap()
}

/// A P-256 host key kept elsewhere, as keyd keeps it (ssh-ecdsa-1):
/// signs with `private`, says `public`.
struct P256Keeper {
    private: [u8; 32],
    public: PublicKey,
    signed: std::sync::Arc<std::sync::Mutex<Vec<Vec<u8>>>>,
}

impl HostSigner for P256Keeper {
    fn algorithm(&self) -> &'static str {
        keys::ECDSA_P256
    }

    fn public(&mut self) -> Option<PublicKey> {
        Some(self.public)
    }

    fn sign(&mut self, h: &[u8]) -> Option<[u8; 64]> {
        self.signed.lock().unwrap().push(h.to_vec());
        Ours::ecdsa_p256_sign(&self.private, &Ours::sha256(h), crypto::rsa::Digest::Sha256).ok()
    }
}

fn ecdsa_sessions<C: Suite, S: Suite>() {
    let host = p256(0x21);
    let (host_public, user_public) = (PublicKey::P256(host.public), PublicKey::P256(p256(0x31).public));
    let ed_host = PublicKey::Ed25519(Ours::ed25519_public(&HOST_SEED));
    let ed_user = PublicKey::Ed25519(Ours::ed25519_public(&USER_SEED));
    let greet = |done: &mut bool| {
        let done = core::cell::Cell::new(*done);
        move |server: &mut Server<S>, _: &[u8]| {
            if !done.get() {
                server.write(b"p256\n");
                server.exit(0);
                done.set(true);
            }
        }
    };
    // The ECDSA host key alone, and an ECDSA user key.
    let (client, server, stdout) = talk_keys::<C, S>(vec![p256(0x21).into()], host_public, p256(0x31).into(), user_public, "greet", b"", greet(&mut false));
    assert_eq!((client.error(), client.exit()), (None, Some(&Exit::Status(0))));
    assert_eq!(stdout, b"p256\n");
    assert_eq!(server.negotiated().unwrap().host_key, keys::ECDSA_P256);
    // Both host keys: our client takes Ed25519, its first; an Ed25519
    // user key with it.
    let (client, server, _) = talk_keys::<C, S>(vec![p256(0x21).into(), identity(HOST_SEED).into()], ed_host, identity(USER_SEED).into(), ed_user, "greet", b"", greet(&mut false));
    assert_eq!(client.error(), None);
    assert_eq!(server.negotiated().unwrap().host_key, keys::ED25519);
    // The ECDSA host key signing elsewhere: asked once, for H.
    let signed = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let keeper = P256Keeper { private: host.private, public: host_public, signed: std::sync::Arc::clone(&signed) };
    let (client, server, _) = talk_keys::<C, S>(vec![HostKey::Signer(Box::new(keeper))], host_public, p256(0x31).into(), user_public, "greet", b"", greet(&mut false));
    assert_eq!(client.error(), None);
    assert_eq!(*signed.lock().unwrap(), vec![server.session_id.unwrap().to_vec()]);
    // One that signs with another key than it names: no reply is sent.
    let keeper = P256Keeper { private: p256(0x22).private, public: host_public, signed: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())) };
    let (client, server, _) = talk_keys::<C, S>(vec![HostKey::Signer(Box::new(keeper))], host_public, p256(0x31).into(), user_public, "greet", b"", |_, _| panic!("no session"));
    assert_eq!(server.error(), Some(&Error::HostKeyFailed));
    assert!(matches!(client.error(), Some(Error::Disconnected { .. })));
    // An ECDSA user key the server does not let in.
    let (client, server, _) = talk_keys::<C, S>(vec![p256(0x21).into()], host_public, p256(0x41).into(), user_public, "greet", b"", |_, _| {});
    assert_eq!(client.error(), Some(&Error::Refused(String::from("publickey"))));
    assert_eq!(server.user(), None);
}

#[test]
fn ecdsa_host_and_user_keys_between_our_client_and_server() {
    ecdsa_sessions::<Ours, Ours>();
    #[cfg(feature = "audited")]
    {
        ecdsa_sessions::<crypto::Audited, Ours>();
        ecdsa_sessions::<Ours, crypto::Audited>();
    }
}

/// The host key type our client gets from a server with both kinds,
/// its list made from `known_hosts` (ssh-ecdsa-1, as OpenSSH does it:
/// the types already known for the host first), and what known_hosts
/// then says of the key it was shown.
fn chosen_for(known_hosts: &str) -> (&'static str, keys::Known) {
    chosen_with(crate::kex::host_key_order(&keys::known_types(known_hosts, "example", 22)), known_hosts)
}

/// `chosen_for`, the client's list given as is.
fn chosen_with(order: String, known_hosts: &str) -> (&'static str, keys::Known) {
    let host = p256(0x41);
    let mut client = Client::<Ours>::new(Config { user: String::from("bob"), command: String::from("x"), identity: identity(USER_SEED).into(), random: [0x65; 32], host_keys: order });
    let mut server = Server::<Ours>::new(ServerConfig { hosts: vec![identity(HOST_SEED).into(), host.into()], random: [0x66; 32] });
    for _ in 0..100 {
        client.receive(&server.take_output()).expect("the client goes on");
        if let Some(key) = client.host_key() {
            return (client.negotiated().unwrap().host_key, keys::known(known_hosts, "example", 22, &key));
        }
        server.receive(&client.take_output()).expect("the server goes on");
    }
    panic!("no host key shown");
}

/// ssh-ecdsa-1: the client asks first for the host key types known_hosts
/// holds for the host, so a host known by its ECDSA key alone is not
/// refused as changed.
#[test]
fn the_host_key_type_known_is_asked_for_first() {
    let ed25519 = keys::known_line("example", 22, &PublicKey::Ed25519(Ours::ed25519_public(&HOST_SEED)));
    let ecdsa = keys::known_line("example", 22, &PublicKey::P256(p256(0x41).public));
    let elsewhere = keys::known_line("other", 22, &PublicKey::P256(p256(0x41).public));
    // ECDSA alone known: ECDSA chosen, and it is the known one.
    assert_eq!(chosen_for(&ecdsa), (keys::ECDSA_P256, keys::Known::Yes));
    // Ed25519 alone known: Ed25519.
    assert_eq!(chosen_for(&ed25519), (keys::ED25519, keys::Known::Yes));
    // Both: the default order, Ed25519 first.
    assert_eq!(chosen_for(&(ed25519.clone() + &ecdsa)), (keys::ED25519, keys::Known::Yes));
    assert_eq!(chosen_for(&(ecdsa.clone() + &ed25519)), (keys::ED25519, keys::Known::Yes));
    // None for this host (another host's ECDSA line, a revoked line):
    // the default order, and the key unknown - accept-new adds it, and
    // the next connection asks for that type first and knows it.
    for none in [String::new(), elsewhere, alloc::format!("@revoked {ecdsa}")] {
        assert_eq!(chosen_for(&none), (keys::ED25519, keys::Known::Unknown), "{none}");
    }
    // accept-new's line (ssh's: known_line of the key shown), then known.
    let added = keys::known_line("example", 22, &PublicKey::Ed25519(Ours::ed25519_public(&HOST_SEED)));
    assert_eq!(chosen_for(&added), (keys::ED25519, keys::Known::Yes));
    // A list given with names this ssh does not know: those dropped, or
    // the default when none is left.
    assert_eq!(chosen_with(String::from("ssh-rsa"), ""), (keys::ED25519, keys::Known::Unknown));
    assert_eq!(chosen_with(String::from("ssh-rsa,ecdsa-sha2-nistp256,ecdsa-sha2-nistp256"), &ecdsa), (keys::ECDSA_P256, keys::Known::Yes));
    // The order's own rules.
    assert_eq!(crate::kex::host_key_order(&[]), crate::kex::HOST_KEYS);
    assert_eq!(crate::kex::host_key_order(&[keys::ECDSA_P256]), "ecdsa-sha2-nistp256,ssh-ed25519");
    assert_eq!(crate::kex::host_key_order(&[keys::ED25519, keys::ECDSA_P256]), crate::kex::HOST_KEYS);
    assert_eq!(crate::kex::host_key_order(&["ssh-rsa"]), crate::kex::HOST_KEYS);
    assert_eq!(keys::known_types(&(ecdsa.clone() + &ed25519 + &ecdsa), "example", 22), vec![keys::ECDSA_P256, keys::ED25519]);
    assert_eq!(keys::known_types("example ssh-rsa AAAA\n# example ecdsa-sha2-nistp256 AAAA\n", "example", 22), Vec::<&str>::new());
    assert_eq!(keys::known_types(&ecdsa, "example", 2222), Vec::<&str>::new());
}

/// ssh-ecdsa-1: a USERAUTH_REQUEST whose algorithm is not its blob's
/// type, or whose ECDSA signature is malformed, is refused without
/// asking the caller.
#[test]
fn an_ecdsa_request_that_does_not_hold_together_is_refused() {
    let user = p256(0x31);
    let key = PublicKey::P256(user.public);
    let request = |algorithm: &str, blob: &[u8], signature: Option<Vec<u8>>| {
        message(USERAUTH_REQUEST, |out| {
            wire::string(out, b"bob");
            wire::string(out, b"ssh-connection");
            wire::string(out, b"publickey");
            wire::boolean(out, signature.is_some());
            wire::string(out, algorithm.as_bytes());
            wire::string(out, blob);
            if let Some(signature) = &signature {
                wire::string(out, signature);
            }
        })
    };
    // Signed as the server checks it: the session id, then the request.
    let signed_request = |algorithm: &str, mangle: &dyn Fn([u8; 64]) -> Vec<u8>| {
        let unsigned = request(algorithm, &key.blob(), None);
        let mut head = unsigned.clone();
        // Its boolean, before the algorithm and blob, made TRUE.
        let flag = head.len() - 1 - (4 + key.blob().len()) - (4 + algorithm.len());
        head[flag] = 1;
        let mut data = Vec::new();
        wire::string(&mut data, &SESSION);
        data.extend_from_slice(&head);
        let mut identity = keys::Signing::from(p256(0x31));
        let raw = identity.sign::<Ours>(&key, &data).unwrap();
        request(algorithm, &key.blob(), Some(mangle(raw)))
    };
    // A good one is asked about.
    let mut server = at(State::Auth);
    feed(&mut server, &signed_request(keys::ECDSA_P256, &|raw| key.signature_blob(&raw))).unwrap();
    assert!(matches!(server.question(), Some(Question::Login { proof: Some(_), .. })), "{:?}", server.question());
    // The rest are refused, never asked.
    let n_s = |raw: [u8; 64]| {
        let mut inner = Vec::new();
        wire::mpint(&mut inner, &raw[..32]);
        let n = [0xffu8, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xbc, 0xe6, 0xfa, 0xad, 0xa7, 0x17, 0x9e, 0x84, 0xf3, 0xb9, 0xca, 0xc2, 0xfc, 0x63, 0x25, 0x51];
        wire::mpint(&mut inner, &n);
        let mut out = Vec::new();
        wire::string(&mut out, keys::ECDSA_P256.as_bytes());
        wire::string(&mut out, &inner);
        out
    };
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("an ECDSA blob named ssh-ed25519", request(keys::ED25519, &key.blob(), None)),
        ("an Ed25519 blob named ecdsa", request(keys::ECDSA_P256, &keys::blob(&Ours::ed25519_public(&USER_SEED)), None)),
        ("another curve's name", request("ecdsa-sha2-nistp384", &key.blob(), None)),
        ("s is n", signed_request(keys::ECDSA_P256, &n_s)),
        ("a signature of another key", signed_request(keys::ECDSA_P256, &|raw| {
            let mut changed = raw;
            changed[5] ^= 1;
            key.signature_blob(&changed)
        })),
        ("an Ed25519 signature blob", signed_request(keys::ECDSA_P256, &|raw| PublicKey::Ed25519([0; 32]).signature_blob(&raw))),
    ];
    for (why, bad) in cases {
        let mut server = at(State::Auth);
        feed(&mut server, &bad).unwrap();
        assert_eq!(server.question(), None, "{why}");
        assert_eq!(sent(&mut server), vec![failure()], "{why}");
    }
}
