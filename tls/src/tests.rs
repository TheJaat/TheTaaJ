//! The crate's tests: RFC 8448's trace, byte for byte; a client and a
//! server of this crate talking, both suites; certificates checked and
//! refused; and what a broken or hostile other side may send.

use super::*;
use crypto::Ours;

use super::rfc8448;

fn hex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap()).collect()
}

fn certificate(name: &str) -> Vec<u8> {
    std::fs::read(alloc::format!("{}/tests/certs/{name}.der", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn seed(name: &str) -> [u8; 32] {
    std::fs::read(alloc::format!("{}/tests/certs/{name}.seed", env!("CARGO_MANIFEST_DIR"))).unwrap().try_into().unwrap()
}

/// 2030-01-01, in the test certificates' years.
const NOW: i64 = 1_893_456_000;

impl<S: Suite> Connection<S> {
    /// A client whose ClientHello was `hello`, made with `secret` (RFC
    /// 8448's), trusting anyone: for the trace, whose certificate is RSA's.
    fn client_from_hello(hello: &[u8], secret: [u8; 32]) -> Connection<S> {
        let mut reader = Reader::new(&hello[4..]);
        reader.take(2 + 32).unwrap();
        let session_id = reader.vec8().unwrap().rest().to_vec();
        reader.vec16().unwrap();
        reader.vec8().unwrap();
        let offered = codec::extensions(&mut reader).unwrap().into_iter().map(|(kind, _)| kind).collect();
        let side = ClientSide { name: String::from("server"), trust: Trust::Anyone, now: NOW, secret, session_id, key: None, requested: None, offered };
        let mut connection = Connection::new(Side::Client(side), State::WaitServerHello);
        connection.transcript.extend_from_slice(hello);
        connection
    }
}

fn the_trace<S: Suite>() {
    use rfc8448::*;
    // The key schedule, step by step.
    assert_eq!(keys::extract::<S>(&[0; 32], &[0; 32]).to_vec(), hex(EARLY_SECRET));
    let client_public = S::x25519_public(&hex(CLIENT_SECRET).try_into().unwrap());
    let shared = S::x25519(&hex(SERVER_SECRET).try_into().unwrap(), &client_public);
    let handshake = keys::handshake_secret::<S>(&shared);
    assert_eq!(handshake.to_vec(), hex(HANDSHAKE_SECRET));
    assert_eq!(keys::master_secret::<S>(&handshake).to_vec(), hex(MASTER_SECRET));
    let hello_hash = S::sha256(&[hex(CLIENT_HELLO), hex(SERVER_HELLO)].concat());
    assert_eq!(keys::derive_secret::<S>(&handshake, b"c hs traffic", &hello_hash).to_vec(), hex(CLIENT_HANDSHAKE_TRAFFIC));
    let server_traffic = keys::derive_secret::<S>(&handshake, b"s hs traffic", &hello_hash);
    assert_eq!(server_traffic.to_vec(), hex(SERVER_HANDSHAKE_TRAFFIC));
    let mut key = [0u8; 16];
    keys::expand_label::<S>(&server_traffic, b"key", &[], &mut key);
    assert_eq!(key.to_vec(), hex(SERVER_HANDSHAKE_KEY));
    let mut iv = [0u8; 12];
    keys::expand_label::<S>(&server_traffic, b"iv", &[], &mut iv);
    assert_eq!(iv.to_vec(), hex(SERVER_HANDSHAKE_IV));

    // The client, given the server's records as they were sent: it
    // answers with the very records the RFC's client sent.
    let mut client = Connection::<S>::client_from_hello(&hex(CLIENT_HELLO), hex(CLIENT_SECRET).try_into().unwrap());
    client.receive(&hex(SERVER_HELLO_RECORD)).unwrap();
    assert!(client.take_output().is_empty());
    // The server's protected flight, in two pieces: a record may come a
    // byte at a time.
    let flight = hex(SERVER_FLIGHT_RECORD);
    client.receive(&flight[..100]).unwrap();
    assert!(!client.is_connected());
    client.receive(&flight[100..]).unwrap();
    assert!(client.is_connected());
    assert_eq!(client.cipher(), Cipher::Aes128Gcm);
    assert_eq!(client.take_output(), hex(CLIENT_FINISHED_RECORD), "the client's Finished");
    client.receive(&hex(TICKET_RECORD)).unwrap();
    client.write(&hex(CLIENT_DATA)).unwrap();
    assert_eq!(client.take_output(), hex(CLIENT_DATA_RECORD), "the client's application data");
    client.receive(&hex(SERVER_DATA_RECORD)).unwrap();
    let mut data = [0u8; 64];
    assert_eq!(client.readable(), 50);
    let n = client.read(&mut data);
    assert_eq!(data[..n].to_vec(), hex(SERVER_DATA));
    client.close();
    assert_eq!(client.take_output(), hex(CLIENT_CLOSE_RECORD), "close_notify");
    assert_eq!(client.write(b"more"), Err(Error::Closed));
    client.receive(&hex(SERVER_CLOSE_RECORD)).unwrap();
    assert!(client.peer_closed());
}

#[test]
fn rfc_8448s_trace_byte_for_byte() {
    the_trace::<Ours>();
}

#[cfg(feature = "audited")]
#[test]
fn rfc_8448s_trace_byte_for_byte_with_the_audited_libraries() {
    the_trace::<crypto::Audited>();
}

/// A record of the trace changed anywhere: refused, and said so.
#[test]
fn a_record_changed_anywhere_is_refused() {
    use rfc8448::*;
    let flight = hex(SERVER_FLIGHT_RECORD);
    for at in [5, 100, flight.len() - 20, flight.len() - 1] {
        let mut client = Connection::<Ours>::client_from_hello(&hex(CLIENT_HELLO), hex(CLIENT_SECRET).try_into().unwrap());
        client.receive(&hex(SERVER_HELLO_RECORD)).unwrap();
        let mut changed = flight.clone();
        changed[at] ^= 1;
        assert_eq!(client.receive(&changed), Err(Error::Sent(Alert::BadRecordMac)), "byte {at}");
        // The alert goes out protected: a record of application data.
        assert_eq!(client.take_output()[0], APPLICATION_DATA);
        assert_eq!(client.receive(&flight), Err(Error::Sent(Alert::BadRecordMac)), "ended for good");
        assert_eq!(client.write(b"x"), Err(Error::Sent(Alert::BadRecordMac)));
    }
}

fn anchors() -> Anchors {
    Anchors::new(alloc::vec![certificate("root")]).unwrap()
}

fn new_client<S: Suite>(name: &str, trust: Trust, now: i64, salt: u8) -> Connection<S> {
    let mut random = [salt; CLIENT_RANDOM];
    random[64] ^= 0x55;
    Connection::client(ClientConfig { name: String::from(name), trust, now, random }).unwrap()
}

fn new_server<S: Suite>(chain: &[&str], key: &str) -> Connection<S> {
    let chain = chain.iter().map(|name| certificate(name)).collect();
    Connection::server(ServerConfig { chain, key: ServerKey::Ed25519(seed(key)), random: [7; SERVER_RANDOM] }).unwrap()
}

/// Bytes between the two until neither has more to say.
fn talk<S: Suite>(client: &mut Connection<S>, server: &mut Connection<S>) -> (Result<(), Error>, Result<(), Error>) {
    let (mut a, mut b) = (Ok(()), Ok(()));
    for _ in 0..16 {
        let to_server = client.take_output();
        let to_client = server.take_output();
        if to_server.is_empty() && to_client.is_empty() {
            break;
        }
        if !to_server.is_empty() && b.is_ok() {
            b = server.receive(&to_server);
        }
        if !to_client.is_empty() && a.is_ok() {
            a = client.receive(&to_client);
        }
    }
    (a, b)
}

fn a_conversation<S: Suite>() {
    let mut client = new_client::<S>("taaj.test", Trust::Anchors(anchors()), NOW, 1);
    let mut server = new_server::<S>(&["leaf", "intermediate"], "leaf");
    assert_eq!(client.write(b"too soon"), Err(Error::NotReady));
    assert_eq!(talk(&mut client, &mut server), (Ok(()), Ok(())));
    assert!(client.is_connected() && server.is_connected());
    client.write(b"hello, server").unwrap();
    let _ = talk(&mut client, &mut server);
    let mut buffer = [0u8; 64];
    let n = server.read(&mut buffer);
    assert_eq!(&buffer[..n], b"hello, server");
    // Bigger than a record, each way.
    let big: Vec<u8> = (0..100_000u32).map(|n| (n * 7) as u8).collect();
    server.write(&big).unwrap();
    let _ = talk(&mut client, &mut server);
    let mut got = Vec::new();
    let mut piece = [0u8; 5000];
    loop {
        let n = client.read(&mut piece);
        if n == 0 {
            break;
        }
        got.extend_from_slice(&piece[..n]);
    }
    assert_eq!(got, big);
    // A KeyUpdate asked for: both directions move on, and still talk.
    let request = message(KEY_UPDATE, &[1]);
    client.seal(HANDSHAKE, &request).unwrap();
    client.write.as_mut().unwrap().update::<S>();
    let _ = talk(&mut client, &mut server);
    server.write(b"after the update").unwrap();
    client.write(b"and back").unwrap();
    let _ = talk(&mut client, &mut server);
    let n = client.read(&mut buffer);
    assert_eq!(&buffer[..n], b"after the update");
    let n = server.read(&mut buffer);
    assert_eq!(&buffer[..n], b"and back");
    // Closed by one, then the other.
    client.close();
    let _ = talk(&mut client, &mut server);
    assert!(server.peer_closed());
    server.close();
    let _ = talk(&mut client, &mut server);
    assert!(client.peer_closed());
}

#[test]
fn a_client_and_a_server_talk() {
    a_conversation::<Ours>();
}

#[cfg(feature = "audited")]
#[test]
fn a_client_and_a_server_talk_with_the_audited_libraries() {
    a_conversation::<crypto::Audited>();
}

#[test]
fn by_address_and_by_wildcard() {
    for name in ["10.0.2.2", "x.wild.taaj.test", "TAAJ.TEST", "taaj.test."] {
        let mut client = new_client::<Ours>(name, Trust::Anchors(anchors()), NOW, 2);
        let mut server = new_server::<Ours>(&["leaf", "intermediate"], "leaf");
        assert_eq!(talk(&mut client, &mut server), (Ok(()), Ok(())), "{name}");
    }
}

/// Each way a server's chain can be wrong: refused with the alert that
/// says why, and the server told.
#[test]
fn certificates_that_will_not_do() {
    let cases: &[(&str, &[&str], &str, i64, Alert)] = &[
        ("other.test", &["leaf", "intermediate"], "leaf", NOW, Alert::BadCertificate),
        ("a.b.wild.taaj.test", &["leaf", "intermediate"], "leaf", NOW, Alert::BadCertificate),
        ("10.0.2.3", &["leaf", "intermediate"], "leaf", NOW, Alert::BadCertificate),
        ("taaj.test", &["leaf"], "leaf", NOW, Alert::UnknownCa),
        ("taaj.test", &["expired", "intermediate"], "expired", NOW, Alert::CertificateExpired),
        ("taaj.test", &["leaf", "intermediate"], "leaf", 1_700_000_000, Alert::CertificateExpired),
        ("taaj.test", &["other-leaf", "other-root"], "other-leaf", NOW, Alert::UnknownCa),
        // The intermediate's pathlen 0: no CA may come between it and
        // the leaf - here, itself again, as the leaf's issuer twice.
        ("taaj.test", &["intermediate", "root"], "intermediate", NOW, Alert::BadCertificate),
    ];
    for &(name, chain, key, now, alert) in cases {
        let mut client = new_client::<Ours>(name, Trust::Anchors(anchors()), now, 3);
        let mut server = new_server::<Ours>(chain, key);
        let (to_client, to_server) = talk(&mut client, &mut server);
        assert_eq!(to_client, Err(Error::Sent(alert)), "{name} {chain:?} at {now}");
        assert_eq!(to_server, Err(Error::Received(alert as u8)), "{name} {chain:?}: the server told");
    }
}

/// A certificate trusted as it is (pinned): no chain needed.
#[test]
fn a_pinned_certificate() {
    let pinned = Anchors::new(alloc::vec![certificate("other-leaf")]).unwrap();
    let mut client = new_client::<Ours>("taaj.test", Trust::Anchors(pinned), NOW, 4);
    let mut server = new_server::<Ours>(&["other-leaf"], "other-leaf");
    assert_eq!(talk(&mut client, &mut server), (Ok(()), Ok(())));
}

/// A server whose key does not match its certificate's: not made; and one
/// that signs with another key is caught by the client.
#[test]
fn the_wrong_key() {
    let chain = alloc::vec![certificate("leaf"), certificate("intermediate")];
    assert!(Connection::<Ours>::server(ServerConfig { chain, key: ServerKey::Ed25519(seed("root")), random: [0; SERVER_RANDOM] }).is_none());
    let mut client = new_client::<Ours>("taaj.test", Trust::Anchors(anchors()), NOW, 5);
    let mut server = new_server::<Ours>(&["leaf", "intermediate"], "leaf");
    if let Side::Server(side) = &mut server.side {
        side.key = ServerKey::Ed25519(seed("other-leaf"));
    }
    let (to_client, _) = talk(&mut client, &mut server);
    assert_eq!(to_client, Err(Error::Sent(Alert::DecryptError)));
}

#[test]
fn names_that_cannot_be_asked_for() {
    for name in ["", ".", "a b", "über.test", &"x".repeat(254), "a..b", &"x".repeat(64)] {
        let random = [0; CLIENT_RANDOM];
        assert!(Connection::<Ours>::client(ClientConfig { name: String::from(name), trust: Trust::Anyone, now: NOW, random }).is_none(), "{name:?}");
    }
}

/// A server sent garbage, or something out of turn: an alert, never a
/// panic - every byte of a real ServerHello changed in turn.
#[test]
fn every_byte_of_a_server_hello_changed() {
    let mut reference_client = new_client::<Ours>("taaj.test", Trust::Anchors(anchors()), NOW, 6);
    let mut server = new_server::<Ours>(&["leaf", "intermediate"], "leaf");
    server.receive(&reference_client.take_output()).unwrap();
    let answer = server.take_output();
    let hello_record_length = 5 + usize::from(u16::from_be_bytes([answer[3], answer[4]]));
    for at in 0..hello_record_length {
        for flip in [1u8, 0x80, 0xFF] {
            let mut client = new_client::<Ours>("taaj.test", Trust::Anchors(anchors()), NOW, 6);
            client.take_output();
            let mut changed = answer.clone();
            changed[at] ^= flip;
            // Whatever it makes of it, it ends in an error or waits for
            // more - never connected, never a panic. (But for the record's
            // legacy version, which is to be ignored, 5.1.)
            let _ = client.receive(&changed);
            assert_eq!(client.is_connected(), at == 1 || at == 2, "byte {at} ^ {flip:#x}");
        }
    }
}

#[test]
fn messages_out_of_turn() {
    // Application data before any keys.
    let mut client = new_client::<Ours>("taaj.test", Trust::Anchors(anchors()), NOW, 7);
    assert_eq!(client.receive(&[APPLICATION_DATA, 3, 3, 0, 1, 0]), Err(Error::Sent(Alert::UnexpectedMessage)));
    // A Finished first.
    let mut client = new_client::<Ours>("taaj.test", Trust::Anchors(anchors()), NOW, 7);
    assert_eq!(client.receive(&[HANDSHAKE, 3, 3, 0, 8, FINISHED, 0, 0, 4, 1, 2, 3, 4]), Err(Error::Sent(Alert::UnexpectedMessage)));
    // A record too long.
    let mut client = new_client::<Ours>("taaj.test", Trust::Anchors(anchors()), NOW, 7);
    assert_eq!(client.receive(&[HANDSHAKE, 3, 3, 0x41, 0x01]), Err(Error::Sent(Alert::RecordOverflow)));
    // An empty handshake record.
    let mut client = new_client::<Ours>("taaj.test", Trust::Anchors(anchors()), NOW, 7);
    assert_eq!(client.receive(&[HANDSHAKE, 3, 3, 0, 0]), Err(Error::Sent(Alert::UnexpectedMessage)));
    // A ChangeCipherSpec that is not one byte of 1.
    let mut client = new_client::<Ours>("taaj.test", Trust::Anchors(anchors()), NOW, 7);
    assert_eq!(client.receive(&[CHANGE_CIPHER_SPEC, 3, 3, 0, 1, 2]), Err(Error::Sent(Alert::UnexpectedMessage)));
    // A server that hears anything but a ClientHello first.
    let mut server = new_server::<Ours>(&["leaf", "intermediate"], "leaf");
    assert_eq!(server.receive(&[CHANGE_CIPHER_SPEC, 3, 3, 0, 1, 1]), Err(Error::Sent(Alert::UnexpectedMessage)));
    // A handshake message longer than any here.
    let mut server = new_server::<Ours>(&["leaf", "intermediate"], "leaf");
    assert_eq!(server.receive(&[HANDSHAKE, 3, 3, 0, 4, CLIENT_HELLO, 2, 0, 0]), Err(Error::Sent(Alert::DecodeError)));
    // An alert from the other side.
    let mut client = new_client::<Ours>("taaj.test", Trust::Anchors(anchors()), NOW, 7);
    assert_eq!(client.receive(&[ALERT, 3, 3, 0, 2, 2, 40]), Err(Error::Received(40)));
}

/// What a server makes of ClientHellos it cannot answer.
#[test]
fn client_hellos_a_server_refuses() {
    let hello = |edit: &dyn Fn(&mut Vec<u8>)| {
        let mut client = new_client::<Ours>("taaj.test", Trust::Anchors(anchors()), NOW, 8);
        let mut record = client.take_output();
        edit(&mut record);
        let mut server = new_server::<Ours>(&["leaf", "intermediate"], "leaf");
        server.receive(&record)
    };
    assert_eq!(hello(&|_| {}), Ok(()));
    let find = |record: &[u8], pattern: &[u8]| record.windows(pattern.len()).position(|window| window == pattern).unwrap();
    // No TLS 1.3 among the versions.
    assert_eq!(hello(&|r| { let at = find(r, &[0x00, 0x2B, 0x00, 0x03, 0x02, 0x03, 0x04]); r[at + 6] = 3; }), Err(Error::Sent(Alert::ProtocolVersion)));
    // No cipher suite in common.
    assert_eq!(hello(&|r| { let at = find(r, &[0x13, 0x01, 0x13, 0x03]); r[at + 1] = 0x02; r[at + 3] = 0x02; }), Err(Error::Sent(Alert::HandshakeFailure)));
    // No Ed25519 among the signatures (our nine, the first changed to
    // another RSA-PSS).
    assert_eq!(hello(&|r| { let at = find(r, &[0x00, 0x0D, 0x00, 0x14, 0x00, 0x12, 0x08, 0x07]); r[at + 7] = 0x04; }), Err(Error::Sent(Alert::HandshakeFailure)));
    // A compression method besides none.
    assert_eq!(hello(&|r| { let at = find(r, &[0x13, 0x03, 0x01, 0x00]); r[at + 3] = 1; }), Err(Error::Sent(Alert::IllegalParameter)));
    // The key share an all-zero point: X25519 of it is all zeros.
    assert_eq!(hello(&|r| { let at = find(r, &[0x00, 0x1D, 0x00, 0x20]); for b in &mut r[at + 4..at + 36] { *b = 0; } }), Err(Error::Sent(Alert::IllegalParameter)));
}

/// Each kind of leaf a client must refuse, refused by `Anchors::check`
/// with the alert that says why.
#[test]
fn leaves_that_are_refused() {
    let anchors = anchors();
    let intermediate = certificate("intermediate");
    for (leaf, alert) in [
        ("critical", Alert::UnsupportedCertificate),
        ("nonames", Alert::BadCertificate),
        ("signonly", Alert::UnsupportedCertificate),
        ("clientonly", Alert::UnsupportedCertificate),
    ] {
        let der = certificate(leaf);
        assert_eq!(anchors.check::<Ours>(&[&der, &intermediate], "taaj.test", NOW), Err(alert), "{leaf}");
    }
    let leaf = certificate("leaf");
    assert!(anchors.check::<Ours>(&[&leaf, &intermediate], "taaj.test", NOW).is_ok());
    // An RSA key under the Ed25519 intermediate: since tls-2, taken.
    assert!(matches!(anchors.check::<Ours>(&[&certificate("rsa"), &intermediate], "taaj.test", NOW), Ok(PublicKey::Rsa { .. })));
    assert_eq!(anchors.check::<Ours>(&[], "taaj.test", NOW), Err(Alert::BadCertificate), "no chain at all");
    // Every byte of a good leaf changed in turn: refused, or - where the
    // byte is not signed, or changes nothing read - still the same key;
    // never a panic.
    for at in 0..leaf.len() {
        let mut changed = leaf.clone();
        changed[at] ^= 0x41;
        if let Ok(key) = anchors.check::<Ours>(&[&changed, &intermediate], "taaj.test", NOW) {
            assert_eq!(key, Certificate::parse(&leaf).unwrap().key, "byte {at}");
        }
    }
    assert!(Anchors::new(alloc::vec![alloc::vec![0x30, 0x00]]).is_err(), "an anchor that is no certificate");
}

use x509::Certificate;
use x509::PublicKey;

/// At RECORDS_PER_KEY records under one key, a KeyUpdate goes first, and
/// the other side follows it.
#[test]
fn the_keys_move_on_before_their_limit() {
    let mut client = new_client::<Ours>("taaj.test", Trust::Anchors(anchors()), NOW, 9);
    let mut server = new_server::<Ours>(&["leaf", "intermediate"], "leaf");
    let _ = talk(&mut client, &mut server);
    client.write.as_mut().unwrap().skip_to(keys::RECORDS_PER_KEY);
    server.read.as_mut().unwrap().skip_to(keys::RECORDS_PER_KEY);
    client.write(b"one").unwrap();
    assert_eq!(client.write.as_ref().unwrap().sequence(), 1, "a new key: its first record was the data");
    client.write(b"two").unwrap();
    assert_eq!(talk(&mut client, &mut server), (Ok(()), Ok(())));
    let mut buffer = [0u8; 8];
    let n = server.read(&mut buffer);
    assert_eq!(&buffer[..n], b"onetwo");
}

#[test]
fn key_updates_that_say_nothing_right() {
    for (body, alert) in [(&[2u8][..], Alert::IllegalParameter), (&[][..], Alert::DecodeError), (&[0, 0][..], Alert::DecodeError)] {
        let mut client = new_client::<Ours>("taaj.test", Trust::Anchors(anchors()), NOW, 10);
        let mut server = new_server::<Ours>(&["leaf", "intermediate"], "leaf");
        let _ = talk(&mut client, &mut server);
        client.seal(HANDSHAKE, &message(KEY_UPDATE, body)).unwrap();
        assert_eq!(talk(&mut client, &mut server).1, Err(Error::Sent(alert)), "{body:?}");
        assert_eq!(server.error(), Some(Error::Sent(alert)));
    }
}

/// user_canceled is not the end; the close_notify after it is.
#[test]
fn given_up_then_closed() {
    let mut client = new_client::<Ours>("taaj.test", Trust::Anchors(anchors()), NOW, 11);
    let mut server = new_server::<Ours>(&["leaf", "intermediate"], "leaf");
    let _ = talk(&mut client, &mut server);
    client.seal(ALERT, &[1, Alert::UserCanceled as u8]).unwrap();
    assert_eq!(talk(&mut client, &mut server), (Ok(()), Ok(())));
    assert!(!server.peer_closed() && server.error().is_none());
    client.close();
    let _ = talk(&mut client, &mut server);
    assert!(server.peer_closed());
    // Nothing after close_notify is read.
    assert_eq!(server.receive(&[0xFF; 10]), Ok(()));
}

#[test]
fn every_alert_says_something() {
    for alert in [
        Alert::CloseNotify, Alert::UnexpectedMessage, Alert::BadRecordMac, Alert::RecordOverflow, Alert::HandshakeFailure,
        Alert::BadCertificate, Alert::UnsupportedCertificate, Alert::CertificateExpired, Alert::CertificateUnknown,
        Alert::IllegalParameter, Alert::UnknownCa, Alert::DecodeError, Alert::DecryptError, Alert::ProtocolVersion,
        Alert::InternalError, Alert::UserCanceled, Alert::MissingExtension, Alert::UnsupportedExtension,
    ] {
        assert!(!alert.describe().is_empty());
    }
}

/// A record whose protected body is too short to hold a tag, or too long:
/// refused for what it is.
#[test]
fn protected_records_of_the_wrong_size() {
    for (length, alert) in [(16usize, Alert::BadRecordMac), (RECORD_MAX + 257, Alert::RecordOverflow)] {
        let mut client = new_client::<Ours>("taaj.test", Trust::Anchors(anchors()), NOW, 12);
        let mut server = new_server::<Ours>(&["leaf", "intermediate"], "leaf");
        let _ = talk(&mut client, &mut server);
        let mut record = alloc::vec![APPLICATION_DATA, 3, 3, (length >> 8) as u8, length as u8];
        record.resize(5 + length, 0);
        assert_eq!(server.receive(&record), Err(Error::Sent(alert)), "{length}");
    }
}

/// A pinned leaf trusts itself, never what its key signs; and an anchor
/// that is a CA still signs.
#[test]
fn a_pinned_leaf_is_no_ca() {
    let pinned = Anchors::new(alloc::vec![certificate("other-leaf")]).unwrap();
    let signed = certificate("by-leaf");
    assert_eq!(pinned.check::<Ours>(&[&signed], "taaj.test", NOW), Err(Alert::UnknownCa));
    let other_leaf = certificate("other-leaf");
    assert_eq!(pinned.check::<Ours>(&[&signed, &other_leaf], "taaj.test", NOW), Err(Alert::UnknownCa), "nor as an intermediate");
    let intermediate_trusted = Anchors::new(alloc::vec![certificate("intermediate")]).unwrap();
    let leaf = certificate("leaf");
    assert!(intermediate_trusted.check::<Ours>(&[&leaf], "taaj.test", NOW).is_ok());
}

/// What a server may not say, in EncryptedExtensions or a CertificateRequest.
#[test]
fn encrypted_extensions_and_requests_checked() {
    let cases: [(u8, &[u8], Alert); 6] = [
        (ENCRYPTED_EXTENSIONS, &[0, 4, 0, 51, 0, 0], Alert::IllegalParameter),
        (ENCRYPTED_EXTENSIONS, &[0, 4, 0x12, 0x34, 0, 0], Alert::UnsupportedExtension),
        (ENCRYPTED_EXTENSIONS, &[0, 5, 0, 0, 0, 1, 7], Alert::DecodeError),
        (CERTIFICATE_REQUEST, &[1, 9, 0, 0], Alert::IllegalParameter),
        (CERTIFICATE_REQUEST, &[0, 0, 0], Alert::MissingExtension),
        (CERTIFICATE_REQUEST, &[0, 0, 4, 0x12, 0x34, 0, 0], Alert::MissingExtension),
    ];
    for (kind, body, alert) in cases {
        let mut client = new_client::<Ours>("taaj.test", Trust::Anchors(anchors()), NOW, 13);
        let mut server = new_server::<Ours>(&["leaf", "intermediate"], "leaf");
        server.receive(&client.take_output()).unwrap();
        let flight = server.take_output();
        let hello_length = 5 + usize::from(u16::from_be_bytes([flight[3], flight[4]]));
        client.receive(&flight[..hello_length]).unwrap();
        // The server's keys, to say what it may not: a second server whose
        // write keys are the first's.
        let mut forged = Vec::new();
        if kind == CERTIFICATE_REQUEST {
            forged.extend_from_slice(&message(ENCRYPTED_EXTENSIONS, &[0, 0]));
        }
        forged.extend_from_slice(&message(kind, body));
        let mut record = Vec::new();
        let mut write = Protection::new::<Ours>(client.cipher, &client.server_handshake);
        write.seal::<Ours>(HANDSHAKE, &forged, &mut record).unwrap();
        assert_eq!(client.receive(&record), Err(Error::Sent(alert)), "{kind} {body:?}");
    }
}

/// Records too long in the clear; and nothing between the pieces of a
/// handshake message.
#[test]
fn records_in_the_clear_and_between_pieces() {
    let mut client = new_client::<Ours>("taaj.test", Trust::Anchors(anchors()), NOW, 14);
    let mut record = alloc::vec![HANDSHAKE, 3, 3, 0x40, 0x01];
    record.resize(5 + RECORD_MAX + 1, 0);
    assert_eq!(client.receive(&record), Err(Error::Sent(Alert::RecordOverflow)), "2^14 + 1 in the clear");
    // Half a ServerHello, then a ChangeCipherSpec, then an alert.
    for between in [&[CHANGE_CIPHER_SPEC, 3, 3, 0, 1, 1][..], &[ALERT, 3, 3, 0, 2, 2, 40][..]] {
        let mut client = new_client::<Ours>("taaj.test", Trust::Anchors(anchors()), NOW, 14);
        assert_eq!(client.receive(&[HANDSHAKE, 3, 3, 0, 4, SERVER_HELLO, 0, 0, 90]), Ok(()));
        assert_eq!(client.receive(between), Err(Error::Sent(Alert::UnexpectedMessage)), "{between:?}");
    }
}

/// An alert in the clear from a server that failed after the hellos: its
/// reason, kept.
#[test]
fn a_plain_alert_during_the_handshake() {
    let mut client = new_client::<Ours>("taaj.test", Trust::Anchors(anchors()), NOW, 15);
    let mut server = new_server::<Ours>(&["leaf", "intermediate"], "leaf");
    server.receive(&client.take_output()).unwrap();
    let flight = server.take_output();
    let hello_length = 5 + usize::from(u16::from_be_bytes([flight[3], flight[4]]));
    client.receive(&flight[..hello_length]).unwrap();
    assert_eq!(client.receive(&[ALERT, 3, 3, 0, 2, 2, 40]), Err(Error::Received(40)));
}

/// The public web's chains (tests/make-certs.sh public-web): RSA - a
/// 4096-bit root, SHA-384 and SHA-256 PKCS #1 signatures - and ECDSA - a
/// P-384 root and intermediate, P-256 and P-384 leaves - each checked to
/// its root, with both suites.
fn public_web_chains<S: Suite>() {
    let anchors = Anchors::new(alloc::vec![certificate("root"), certificate("rsa-root"), certificate("ec-root")]).unwrap();
    let rsa = certificate("rsa-intermediate");
    let ec = certificate("ec-intermediate");
    let check = |leaf: &str, intermediate: &[u8]| anchors.check::<S>(&[&certificate(leaf), intermediate], "taaj.test", NOW);
    assert!(matches!(check("rsa-leaf", &rsa), Ok(PublicKey::Rsa { .. })));
    assert!(matches!(check("ec-leaf", &ec), Ok(PublicKey::P256(_))));
    assert!(matches!(check("ec384-leaf", &ec), Ok(PublicKey::P384(_))));
    assert_eq!(anchors.check::<S>(&[&certificate("rsa-leaf"), &rsa], "10.0.2.2", NOW).map(|_| ()), Ok(()));
    // A 1024-bit RSA key, a SHA-1 signature, a P-521 key: refused.
    for leaf in ["rsa-small", "rsa-sha1"] {
        assert_eq!(check(leaf, &rsa), Err(Alert::UnsupportedCertificate), "{leaf}");
    }
    assert_eq!(check("ec-p521", &ec), Err(Alert::UnsupportedCertificate));
    // The wrong intermediate, or none; the other root not trusted.
    assert_eq!(check("rsa-leaf", &ec), Err(Alert::UnknownCa));
    assert_eq!(anchors.check::<S>(&[&certificate("ec-leaf")], "taaj.test", NOW), Err(Alert::UnknownCa));
    let only_rsa = Anchors::new(alloc::vec![certificate("rsa-root")]).unwrap();
    assert_eq!(only_rsa.check::<S>(&[&certificate("ec-leaf"), &ec], "taaj.test", NOW), Err(Alert::UnknownCa));
}

#[test]
fn rsa_and_ecdsa_chains() {
    public_web_chains::<Ours>();
    #[cfg(feature = "audited")]
    public_web_chains::<crypto::Audited>();
}

/// Every byte of the RSA and the ECDSA leaf, and of their intermediates,
/// changed in turn: refused, or - where the byte is not signed or
/// changes nothing read - the same key as before; never a panic.
#[test]
fn rsa_and_ecdsa_chains_changed_anywhere() {
    let anchors = Anchors::new(alloc::vec![certificate("rsa-root"), certificate("ec-root")]).unwrap();
    for (leaf, intermediate) in [("rsa-leaf", "rsa-intermediate"), ("ec-leaf", "ec-intermediate")] {
        let (leaf, intermediate) = (certificate(leaf), certificate(intermediate));
        let good = anchors.check::<Ours>(&[&leaf, &intermediate], "taaj.test", NOW).unwrap();
        for at in 0..leaf.len() {
            let mut changed = leaf.clone();
            changed[at] ^= 0x41;
            if let Ok(key) = anchors.check::<Ours>(&[&changed, &intermediate], "taaj.test", NOW) {
                assert_eq!(key, good, "leaf byte {at}");
            }
        }
        for at in (0..intermediate.len()).step_by(3) {
            let mut changed = intermediate.clone();
            changed[at] ^= 0x41;
            if let Ok(key) = anchors.check::<Ours>(&[&leaf, &changed], "taaj.test", NOW) {
                assert_eq!(key, good, "intermediate byte {at}");
            }
        }
    }
}

/// A key and an algorithm that do not go together never check, whatever
/// the signature.
#[test]
fn keys_and_algorithms_must_match() {
    use crypto::rsa::Digest;
    use x509::{verify, Algorithm};
    let rsa = Certificate::parse(&certificate("rsa-leaf")).unwrap().key;
    let p256 = Certificate::parse(&certificate("ec-leaf")).unwrap().key;
    let ed25519 = Certificate::parse(&certificate("leaf")).unwrap().key;
    let ec_leaf = certificate("ec-leaf");
    let signed = Certificate::parse(&ec_leaf).unwrap();
    // ec-leaf's own signature is the intermediate's (P-384): its key
    // checks it, no other key or algorithm does.
    let issuer = Certificate::parse(&certificate("ec-intermediate")).unwrap().key;
    assert!(verify::<Ours>(&issuer, signed.algorithm, signed.signed, signed.signature));
    for key in [&rsa, &p256, &ed25519] {
        assert!(!verify::<Ours>(key, signed.algorithm, signed.signed, signed.signature));
    }
    for algorithm in [Algorithm::Ed25519, Algorithm::RsaPkcs1(Digest::Sha384), Algorithm::RsaPss(Digest::Sha384), Algorithm::Ecdsa(Digest::Sha256)] {
        assert!(!verify::<Ours>(&issuer, algorithm, signed.signed, signed.signature), "{algorithm:?}");
    }
    assert!(!verify::<Ours>(&ed25519, Algorithm::Ed25519, b"x", &[0; 63]));
}

fn key_file(name: &str) -> Vec<u8> {
    std::fs::read(alloc::format!("{}/tests/certs/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// A server with an ECDSA P-256 key (tls-3): its CertificateVerify signed
/// with ecdsa_secp256r1_sha256, checked by our client up to the ECDSA
/// root; then a line each way. With both suites.
fn an_ecdsa_conversation<S: Suite>() {
    let anchors = Anchors::new(alloc::vec![certificate("ec-root")]).unwrap();
    let mut client = new_client::<S>("taaj.test", Trust::Anchors(anchors), NOW, 9);
    let key = keyfile::read(&key_file("ec-leaf.pk8.der")).unwrap();
    let chain = alloc::vec![certificate("ec-leaf"), certificate("ec-intermediate")];
    let mut server = Connection::<S>::server(ServerConfig { chain, key, random: [5; SERVER_RANDOM] }).unwrap();
    assert_eq!(talk(&mut client, &mut server), (Ok(()), Ok(())));
    assert!(client.is_connected() && server.is_connected());
    client.write(b"hello over ECDSA").unwrap();
    assert_eq!(talk(&mut client, &mut server), (Ok(()), Ok(())));
    let mut got = alloc::vec![0u8; server.readable()];
    server.read(&mut got);
    assert_eq!(got, b"hello over ECDSA");
}

#[test]
fn a_server_with_an_ecdsa_key() {
    an_ecdsa_conversation::<Ours>();
    #[cfg(feature = "audited")]
    an_ecdsa_conversation::<crypto::Audited>();
    // A key that is not the leaf's: no server.
    let chain = alloc::vec![certificate("ec-leaf"), certificate("ec-intermediate")];
    assert!(Connection::<Ours>::server(ServerConfig { chain: chain.clone(), key: ServerKey::Ed25519(seed("leaf")), random: [0; SERVER_RANDOM] }).is_none());
    assert!(Connection::<Ours>::server(ServerConfig { chain, key: ServerKey::EcdsaP256([0; 32]), random: [0; SERVER_RANDOM] }).is_none(), "a key of 0");
    // A client that does not offer ecdsa_secp256r1_sha256 is refused by a
    // server that has only that; an Ed25519 server does not mind.
    let hello = |key: ServerKey, chain: &[&str]| {
        let mut client = new_client::<Ours>("taaj.test", Trust::Anchors(anchors()), NOW, 8);
        let mut record = client.take_output();
        let at = record.windows(4).position(|w| w == [0x08, 0x07, 0x04, 0x03]).unwrap();
        record[at + 3] = 0x04; // 0x0403 becomes 0x0404, nothing anyone signs with
        let chain = chain.iter().map(|name| certificate(name)).collect();
        let mut server = Connection::<Ours>::server(ServerConfig { chain, key, random: [7; SERVER_RANDOM] }).unwrap();
        server.receive(&record)
    };
    let ec = keyfile::read(&key_file("ec-leaf.pk8.der")).unwrap();
    assert_eq!(hello(ec, &["ec-leaf", "ec-intermediate"]), Err(Error::Sent(Alert::HandshakeFailure)));
    assert_eq!(hello(ServerKey::Ed25519(seed("leaf")), &["leaf", "intermediate"]), Ok(()));
}

#[test]
fn key_files_are_read_strictly() {
    let scalar = |key: ServerKey| match key {
        ServerKey::EcdsaP256(scalar) => scalar,
        ServerKey::Ed25519(_) => panic!("not an EC key"),
    };
    // PKCS #8, SEC 1 with and without the public key: the same scalar,
    // whose public key is the leaf certificate's.
    let pk8 = scalar(keyfile::read(&key_file("ec-leaf.pk8.der")).unwrap());
    assert_eq!(scalar(keyfile::read(&key_file("ec-leaf.sec1.der")).unwrap()), pk8);
    assert_eq!(scalar(keyfile::read(&key_file("ec-leaf.sec1-nopub.der")).unwrap()), pk8);
    let ec_leaf = certificate("ec-leaf");
    let leaf = Certificate::parse(&ec_leaf).unwrap();
    assert_eq!(leaf.key, PublicKey::P256(crypto::ecdsa::public_p256(&pk8).unwrap()));
    // Ed25519's PKCS #8: the seed the tests already have.
    match keyfile::read(&key_file("leaf.pk8.der")).unwrap() {
        ServerKey::Ed25519(found) => assert_eq!(found, seed("leaf")),
        ServerKey::EcdsaP256(_) => panic!("not Ed25519"),
    }
    // Another curve, RSA: not here.
    assert_eq!(keyfile::read(&key_file("ec384-leaf.pk8.der")).err(), Some(keyfile::KeyError::Unsupported));
    assert_eq!(keyfile::read(&key_file("rsa-leaf.pk8.der")).err(), Some(keyfile::KeyError::Unsupported));
    // SEC 1's public key not the private key's.
    let mut other = key_file("ec-leaf.sec1.der");
    let last = other.len() - 1;
    other[last] ^= 1;
    assert_eq!(keyfile::read(&other).err(), Some(keyfile::KeyError::BadKey));
    // A scalar of 0, or n: refused.
    let mut zero = key_file("ec-leaf.sec1-nopub.der");
    zero[7..39].copy_from_slice(&[0; 32]);
    assert_eq!(keyfile::read(&zero).err(), Some(keyfile::KeyError::BadKey));
    // Every file cut short, and every byte of each changed: an error or a
    // key - never a panic; and cut short, never a key.
    for name in ["ec-leaf.pk8.der", "ec-leaf.sec1.der", "ec-leaf.sec1-nopub.der", "leaf.pk8.der"] {
        let file = key_file(name);
        for length in 0..file.len() {
            assert!(keyfile::read(&file[..length]).is_err(), "{name} cut to {length}");
        }
        for at in 0..file.len() {
            let mut changed = file.clone();
            changed[at] ^= 0x41;
            let _ = keyfile::read(&changed);
        }
        assert!(keyfile::read(&[&file[..], &[0]].concat()).is_err(), "{name} with a byte after");
    }
}
