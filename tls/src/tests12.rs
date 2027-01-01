//! TLS 1.2's tests (tls12-1): the PRF and the secrets made with it,
//! record protection, a client and a server of this crate over 1.2, and
//! what each refuses.

use super::*;
use crate::tls12::{self, Hash, KeyBlock};
use crypto::Ours;

fn hex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap()).collect()
}

/// The PRF's published test vectors (the IETF TLS list's, 2009), each
/// confirmed with `openssl kdf TLS1-PRF`.
fn prf_vectors<S: Suite>() {
    let mut out = [0u8; 100];
    tls12::prf::<S>(Hash::Sha256, &hex("9bbe436ba940f017b17652849a71db35"), b"test label", &hex("a0ba9f936cda311827a6f796ffd5198c"), &mut out);
    assert_eq!(
        out.to_vec(),
        hex("e3f229ba727be17b8d122620557cd453c2aab21d07c3d495329b52d4e61edb5a6b301791e90d35c9c9a46b4e14baf9af0fa022f7077def17abfd3797c0564bab4fbc91666e9def9b97fce34f796789baa48082d122ee42c5a72e5a5110fff70187347b66"),
        "P_SHA256, {}",
        S::NAME
    );
    let mut out = [0u8; 148];
    tls12::prf::<S>(Hash::Sha384, &hex("b80b733d6ceefcdc71566ea48e5567df"), b"test label", &hex("cd665cf6a8447dd6ff8b27555edb7465"), &mut out);
    assert_eq!(
        out.to_vec(),
        hex("7b0c18e9ced410ed1804f2cfa34a336a1c14dffb4900bb5fd7942107e81c83cde9ca0faa60be9fe34f82b1233c9146a0e534cb400fed2700884f9dc236f80edd8bfa961144c9e8d792eca722a7b32fc3d416d473ebc2c5fd4abfdad05d9184259b5bf8cd4d90fa0d31e2dec479e4f1a26066f2eea9a69236a3e52655c9e9aee691c8f3a26854308d5eaa3be85e0990703d73e56f"),
        "P_SHA384, {}",
        S::NAME
    );
    // A length that is not a whole number of blocks, and one block.
    let mut short = [0u8; 7];
    tls12::prf::<S>(Hash::Sha256, &hex("9bbe436ba940f017b17652849a71db35"), b"test label", &hex("a0ba9f936cda311827a6f796ffd5198c"), &mut short);
    assert_eq!(short.to_vec(), hex("e3f229ba727be1"));
}

#[test]
fn the_prf_gives_the_published_vectors() {
    prf_vectors::<Ours>();
    #[cfg(feature = "audited")]
    prf_vectors::<crypto::Audited>();
    #[cfg(feature = "audited")]
    prf_vectors::<crypto::Chosen>();
}

/// The extended master secret, a Finished and the key block, each the
/// PRF with its label (RFC 7627, 4; RFC 5246, 7.4.9 and 6.3), checked
/// against the PRF called by hand - and against OpenSSL's, whose own
/// values every interop handshake in tests/openssl.rs must match.
#[test]
fn the_secrets_are_the_prf_with_their_labels() {
    let pre_master = [0x11u8; 32];
    let session_hash = Ours::sha256(b"the handshake");
    let master = tls12::extended_master_secret::<Ours>(Hash::Sha256, &pre_master, &session_hash);
    let mut expected = [0u8; 48];
    tls12::prf::<Ours>(Hash::Sha256, &pre_master, b"extended master secret", &session_hash, &mut expected);
    assert_eq!(master, expected);
    let mut by_openssl = [0u8; 48];
    by_openssl.copy_from_slice(&hex(OPENSSL_EMS));
    assert_eq!(master, by_openssl, "openssl kdf TLS1-PRF, SHA256, label \"extended master secret\"");

    let client = tls12::finished::<Ours>(Hash::Sha256, &master, true, &session_hash);
    let server = tls12::finished::<Ours>(Hash::Sha256, &master, false, &session_hash);
    let mut expected = [0u8; 12];
    tls12::prf::<Ours>(Hash::Sha256, &master, b"client finished", &session_hash, &mut expected);
    assert_eq!(client, expected);
    tls12::prf::<Ours>(Hash::Sha256, &master, b"server finished", &session_hash, &mut expected);
    assert_eq!(server, expected);
    assert_ne!(client, server);

    // The key block: server_random first in its seed; each suite's sizes.
    let (client_random, server_random) = ([1u8; 32], [2u8; 32]);
    for suite in tls12::SUITES {
        let block = KeyBlock::new::<Ours>(&suite, &master, &client_random, &server_random);
        let (key, iv) = (suite.cipher.key_length(), suite.cipher.iv_length12());
        let mut whole = vec![0u8; 2 * (key + iv)];
        tls12::prf::<Ours>(suite.hash, &master, b"key expansion", &[server_random, client_random].concat(), &mut whole);
        assert_eq!([block.client_key(), block.server_key(), block.client_iv(), block.server_iv()].concat(), whole, "{}", suite.name);
        assert_eq!((block.client_key().len(), block.client_iv().len()), (key, iv));
    }
}

/// `openssl kdf -keylen 48 -kdfopt digest:SHA256 -kdfopt hexsecret:11..11
/// (32 bytes) -kdfopt seed:"extended master secret" -kdfopt
/// hexseed:SHA-256("the handshake") TLS1-PRF`.
const OPENSSL_EMS: &str = "17e60e6a8572ba1e7fbf7f749d699baefe4facaaebdc3eafe65219ee97a914ac65154d6e50afb04df2ff7b51598cc598";

// The handshake, between this crate's two ends, and what they refuse.

fn certificate(name: &str) -> Vec<u8> {
    std::fs::read(alloc::format!("{}/tests/certs/{name}.der", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn seed(name: &str) -> [u8; 32] {
    std::fs::read(alloc::format!("{}/tests/certs/{name}.seed", env!("CARGO_MANIFEST_DIR"))).unwrap().try_into().unwrap()
}

/// 2030-01-01, in the test certificates' years.
const NOW: i64 = 1_893_456_000;

fn names(list: &[&str]) -> Vec<Vec<u8>> {
    list.iter().map(|name| name.as_bytes().to_vec()).collect()
}

/// A client offering 1.2 (or, `only12`, a 1.2 client), with `alpn`.
fn client12(only12: bool, alpn: &[&str]) -> Connection<Ours> {
    let mut random = [3u8; CLIENT_RANDOM];
    random[64] ^= 0x55;
    let config = ClientConfig { name: String::from("taaj.test"), trust: Trust::Anchors(Anchors::new(alloc::vec![certificate("root")]).unwrap()), now: NOW, random };
    Connection::client_with(config, None, ClientOptions { tls12: true, alpn: names(alpn) }, only12).unwrap()
}

/// A server taking 1.2 (and 1.3 if `tls13`), Ed25519's test chain.
fn server12(tls13: bool, alpn: &[&str]) -> Connection<Ours> {
    let chain = alloc::vec![certificate("leaf"), certificate("intermediate")];
    let config = ServerConfig { chain, key: ServerKey::Ed25519(seed("leaf")), random: [7; SERVER_RANDOM] };
    Connection::server_with(config, None, ServerOptions { tls12: true, alpn: names(alpn) }, tls13).unwrap()
}

fn talk(client: &mut Connection<Ours>, server: &mut Connection<Ours>) -> (Result<(), Error>, Result<(), Error>) {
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

/// The records in `bytes`, each whole.
fn records(mut bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    while bytes.len() >= 5 {
        let length = 5 + usize::from(u16::from_be_bytes([bytes[3], bytes[4]]));
        out.push(bytes[..length].to_vec());
        bytes = &bytes[length..];
    }
    out
}

/// The ServerHello of a 1.2 server's flight, alone in a record.
fn server_hello_alone(flight: &[u8]) -> Vec<u8> {
    let length = 4 + (usize::from(flight[6]) << 16 | usize::from(flight[7]) << 8 | usize::from(flight[8]));
    let mut record = alloc::vec![HANDSHAKE, 3, 3];
    record.extend_from_slice(&(length as u16).to_be_bytes());
    record.extend_from_slice(&flight[5..5 + length]);
    record
}

fn connected12(alpn_client: &[&str], alpn_server: &[&str]) -> (Connection<Ours>, Connection<Ours>) {
    let (mut client, mut server) = (client12(false, alpn_client), server12(false, alpn_server));
    assert_eq!(talk(&mut client, &mut server), (Ok(()), Ok(())));
    assert!(client.is_connected() && server.is_connected());
    (client, server)
}

#[test]
fn a_conversation_over_tls12() {
    let (mut client, mut server) = connected12(&["http/1.1", "h2"], &["h2", "http/1.1"]);
    assert_eq!((client.version(), server.version()), (Some(Version::Tls12), Some(Version::Tls12)));
    assert_eq!(client.suite_name(), Some("TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256"));
    assert_eq!((client.alpn(), server.alpn()), (Some(&b"h2"[..]), Some(&b"h2"[..])), "the server's preference");
    assert_eq!(client.peer_certificates(), &[certificate("leaf"), certificate("intermediate")][..]);
    assert!(server.peer_certificates().is_empty());
    assert_eq!(client.export(b"x", b"", &mut [0; 8]), Err(Error::Unsupported));
    client.write(b"hello, server").unwrap();
    server.receive(&client.take_output()).unwrap();
    let mut buffer = [0u8; 64];
    let n = server.read(&mut buffer);
    assert_eq!(&buffer[..n], b"hello, server");
    server.write(&[9u8; 40000]).unwrap();
    client.receive(&server.take_output()).unwrap();
    assert_eq!(client.readable(), 40000);
    server.close();
    client.receive(&server.take_output()).unwrap();
    assert!(client.peer_closed());
    // Nothing of the handshake kept.
    assert_eq!(client.master12, [0; 48]);
    assert!(client.transcript.is_empty() && server.transcript.is_empty());
}

#[test]
fn versions_are_chosen_as_the_design_says() {
    // Both speak 1.3: 1.3, with 1.2 offered.
    let (mut client, mut server) = (client12(false, &[]), server12(true, &[]));
    assert_eq!(talk(&mut client, &mut server), (Ok(()), Ok(())));
    assert_eq!(client.version(), Some(Version::Tls13));
    // A 1.2 client and a server that speaks 1.3: 1.2, with the sentinel;
    // the same ServerHello to a client that offered 1.3 is refused.
    let (mut old, mut server) = (client12(true, &[]), server12(true, &[]));
    let hello = old.take_output();
    server.receive(&hello).unwrap();
    let flight = server.take_output();
    assert_eq!(&flight[5 + 4 + 2 + 24..5 + 4 + 2 + 32], b"DOWNGRD\x01");
    old.receive(&flight).unwrap();
    let mut new = client12(false, &[]);
    assert_eq!(new.receive(&flight), Err(Error::Sent(Alert::IllegalParameter)), "the downgrade sentinel");
    // A 1.3-only client given a 1.2 ServerHello.
    let mut only13 = Connection::<Ours>::client(ClientConfig { name: String::from("taaj.test"), trust: Trust::Anchors(Anchors::new(alloc::vec![certificate("root")]).unwrap()), now: NOW, random: [3; CLIENT_RANDOM] }).unwrap();
    assert_eq!(only13.receive(&flight), Err(Error::Sent(Alert::ProtocolVersion)));
    // A 1.3-only server given a 1.2 ClientHello.
    let chain = alloc::vec![certificate("leaf"), certificate("intermediate")];
    let mut server13 = Connection::<Ours>::server(ServerConfig { chain, key: ServerKey::Ed25519(seed("leaf")), random: [7; SERVER_RANDOM] }).unwrap();
    assert_eq!(server13.receive(&hello), Err(Error::Sent(Alert::ProtocolVersion)));
    // Options that are not allowed.
    let config = || ClientConfig { name: String::from("taaj.test"), trust: Trust::Anchors(Anchors::new(alloc::vec![certificate("root")]).unwrap()), now: NOW, random: [3; CLIENT_RANDOM] };
    for alpn in [names(&[""]), names(&["h2", "h2"]), alloc::vec![alloc::vec![b'x'; 256]]] {
        assert!(Connection::<Ours>::client_with_options(config(), ClientOptions { tls12: true, alpn }).is_none());
    }
}

#[test]
fn the_client_hello_without_options_is_unchanged() {
    let config = || ClientConfig { name: String::from("taaj.test"), trust: Trust::Anchors(Anchors::new(alloc::vec![certificate("root")]).unwrap()), now: NOW, random: [3; CLIENT_RANDOM] };
    let mut plain = Connection::<Ours>::client(config()).unwrap();
    let mut with = Connection::<Ours>::client_with_options(config(), ClientOptions::default()).unwrap();
    assert_eq!(plain.take_output(), with.take_output());
}

/// A 1.2 ServerHello: suite `code`, `random`'s end, these extensions.
fn server_hello12(code: u16, tail: &[u8; 8], extensions: Option<&[(u16, &[u8])]>) -> Vec<u8> {
    let mut w = Writer::new();
    w.u16(TLS12);
    w.bytes(&[0x42; 24]);
    w.bytes(tail);
    w.vector(1, |_| {});
    w.u16(code);
    w.u8(0);
    if let Some(extensions) = extensions {
        w.vector(2, |w| {
            for &(kind, data) in extensions {
                w.u16(kind);
                w.vector(2, |w| w.bytes(data));
            }
        });
    }
    let hello = message(SERVER_HELLO, &w.bytes);
    let mut record = alloc::vec![HANDSHAKE, 3, 3];
    record.extend_from_slice(&(hello.len() as u16).to_be_bytes());
    record.extend_from_slice(&hello);
    record
}

#[test]
fn server_hellos_outside_the_safe_subset_are_refused() {
    const EMS: (u16, &[u8]) = (EXTENDED_MASTER_SECRET, &[]);
    const RI: (u16, &[u8]) = (RENEGOTIATION_INFO, &[0]);
    let fine = *b"12345678";
    let cases: [(u16, [u8; 8], Option<&[(u16, &[u8])]>, Alert, &str); 14] = [
        (0xC02B, fine, Some(&[RI]), Alert::HandshakeFailure, "no extended master secret"),
        (0xC02B, fine, Some(&[EMS]), Alert::HandshakeFailure, "no renegotiation indication"),
        (0xC02B, fine, None, Alert::HandshakeFailure, "no extensions at all"),
        (0xC02B, fine, Some(&[EMS, (RENEGOTIATION_INFO, &[1, 7])]), Alert::HandshakeFailure, "a renegotiated_connection"),
        (0xC02B, fine, Some(&[(EXTENDED_MASTER_SECRET, &[0]), RI]), Alert::DecodeError, "an extended master secret with data"),
        (0xC013, fine, Some(&[EMS, RI]), Alert::IllegalParameter, "ECDHE with CBC"),
        (0x009C, fine, Some(&[EMS, RI]), Alert::IllegalParameter, "RSA key transport"),
        (0x1301, fine, Some(&[EMS, RI]), Alert::IllegalParameter, "a 1.3 suite in 1.2"),
        (0xC02B, *b"DOWNGRD\x01", Some(&[EMS, RI]), Alert::IllegalParameter, "the 1.2 sentinel"),
        (0xC02B, *b"DOWNGRD\x00", Some(&[EMS, RI]), Alert::IllegalParameter, "the 1.1 sentinel"),
        (0xC02B, fine, Some(&[EMS, RI, (ALPN, &[0, 3, 2, b'h', b'3'])]), Alert::IllegalParameter, "a protocol not offered"),
        (0xC02B, fine, Some(&[EMS, RI, (ALPN, &[0, 6, 2, b'h', b'2', 2, b'h', b'2'])]), Alert::IllegalParameter, "two protocols"),
        (0xC02B, fine, Some(&[EMS, RI, (35, &[])]), Alert::UnsupportedExtension, "a session ticket"),
        (0xC02B, fine, Some(&[EMS, RI, (SUPPORTED_VERSIONS, &[3, 3])]), Alert::IllegalParameter, "supported_versions 1.2"),
    ];
    for (code, tail, extensions, alert, what) in cases {
        let mut client = client12(false, &["h2"]);
        let _ = client.take_output();
        assert_eq!(client.receive(&server_hello12(code, &tail, extensions)), Err(Error::Sent(alert)), "{what}");
    }
    // After a HelloRetryRequest, a 1.2 ServerHello.
    let mut client = client12(false, &[]);
    let _ = client.take_output();
    client.state = State::WaitSecondServerHello;
    assert_eq!(client.receive(&server_hello12(0xC02B, &fine, Some(&[EMS, RI]))), Err(Error::Sent(Alert::IllegalParameter)));
    // A 1.3 ServerHello with a 1.2 extension.
    let mut server = server12(true, &[]);
    let mut client = client12(false, &[]);
    server.receive(&client.take_output()).unwrap();
    let hello = records(&server.take_output()).remove(0);
    let mut changed = hello[..5 + 4].to_vec();
    let body = &hello[9..];
    // The hello's extensions are its last bytes: add the EMS, empty.
    let mut w = body[..body.len()].to_vec();
    let ext_at = 2 + 32 + 1 + usize::from(body[34]) + 2 + 1;
    let ext_len = u16::from_be_bytes([w[ext_at], w[ext_at + 1]]) + 4;
    w[ext_at..ext_at + 2].copy_from_slice(&ext_len.to_be_bytes());
    w.extend_from_slice(&[0, 23, 0, 0]);
    changed.truncate(5);
    changed[3..5].copy_from_slice(&((w.len() + 4) as u16).to_be_bytes());
    changed.extend_from_slice(&message(SERVER_HELLO, &w));
    assert_eq!(client.receive(&changed), Err(Error::Sent(Alert::IllegalParameter)), "EMS in a 1.3 ServerHello");
}

#[test]
fn a_1_3_encrypted_extensions_with_a_1_2_extension_is_refused() {
    for (kind, data) in [(EXTENDED_MASTER_SECRET, &[][..]), (RENEGOTIATION_INFO, &[0][..]), (EC_POINT_FORMATS, &[1, 0][..])] {
        let mut server = server12(true, &[]);
        let mut client = client12(false, &[]);
        server.receive(&client.take_output()).unwrap();
        let hello = records(&server.take_output()).remove(0);
        client.receive(&hello).unwrap();
        // The server's handshake keys again, from the start: an
        // EncryptedExtensions of our own.
        server.write = Some(Protection::new::<Ours>(server.cipher, &server.server_handshake));
        let mut w = Writer::new();
        w.vector(2, |w| {
            w.u16(kind);
            w.vector(2, |w| w.bytes(data));
        });
        server.seal(HANDSHAKE, &message(ENCRYPTED_EXTENSIONS, &w.bytes)).unwrap();
        assert_eq!(client.receive(&server.take_output()), Err(Error::Sent(Alert::IllegalParameter)), "{kind}");
    }
}

#[test]
fn client_hellos_outside_the_safe_subset_are_refused() {
    // Each made from a 1.2 client's, one thing changed.
    let hello = {
        let mut client = client12(true, &["h2"]);
        client.take_output()
    };
    let without = |drop: u16| -> Vec<u8> {
        let body = &hello[9..];
        let mut reader = Reader::new(body);
        let mut w = Writer::new();
        w.bytes(reader.take(34).unwrap());
        w.vector(1, |w| w.bytes(reader.vec8().unwrap().rest()));
        w.vector(2, |w| w.bytes(reader.vec16().unwrap().rest()));
        w.vector(1, |w| w.bytes(reader.vec8().unwrap().rest()));
        let extensions = codec::extensions(&mut reader).unwrap();
        w.vector(2, |w| {
            for (kind, data) in extensions {
                if kind != drop {
                    w.u16(kind);
                    w.vector(2, |w| w.bytes(data));
                }
            }
        });
        let message = message(CLIENT_HELLO, &w.bytes);
        let mut record = alloc::vec![HANDSHAKE, 3, 1];
        record.extend_from_slice(&(message.len() as u16).to_be_bytes());
        record.extend_from_slice(&message);
        record
    };
    for (drop, alert) in [(EXTENDED_MASTER_SECRET, Alert::HandshakeFailure), (RENEGOTIATION_INFO, Alert::HandshakeFailure), (SIGNATURE_ALGORITHMS, Alert::HandshakeFailure), (SUPPORTED_GROUPS, Alert::HandshakeFailure)] {
        let mut server = server12(true, &[]);
        assert_eq!(server.receive(&without(drop)), Err(Error::Sent(alert)), "without {drop}");
    }
    // ALPN, nothing in common.
    let mut server = server12(true, &["http/1.1"]);
    assert_eq!(server.receive(&hello), Err(Error::Sent(Alert::NoApplicationProtocol)));
    // The unchanged one is taken.
    let mut server = server12(true, &[]);
    server.receive(&without(0xFFFF)).unwrap();
    assert_eq!(server.state, State::WaitClientKeyExchange12);
}

#[test]
fn renegotiation_is_refused_and_the_connection_goes_on() {
    let (mut client, mut server) = connected12(&[], &[]);
    // A HelloRequest: a warning no_renegotiation back, nothing else.
    server.seal(HANDSHAKE, &message(HELLO_REQUEST, &[])).unwrap();
    client.receive(&server.take_output()).unwrap();
    let warning = client.take_output();
    assert!(client.is_connected(), "the client goes on");
    // Our own server takes no warning but the two passed over: the
    // warning reached it as no_renegotiation.
    assert_eq!(server.receive(&warning), Err(Error::Received(Alert::NoRenegotiation as u8)));
    // A ClientHello after the handshake: the same from the server.
    let (mut client, mut server) = connected12(&[], &[]);
    client.seal(HANDSHAKE, &message(CLIENT_HELLO, &[3, 3])).unwrap();
    server.receive(&client.take_output()).unwrap();
    assert_eq!(client.receive(&server.take_output()), Err(Error::Received(Alert::NoRenegotiation as u8)));
    assert!(server.is_connected(), "the server goes on");
    server.write(b"still here").unwrap();
    let (mut client, mut server) = connected12(&[], &[]);
    client.write(b"still here").unwrap();
    server.receive(&client.take_output()).unwrap();
    assert_eq!(server.readable(), 10);
    // A HelloRequest during the handshake.
    let (mut client, mut server) = (client12(false, &[]), server12(false, &[]));
    server.receive(&client.take_output()).unwrap();
    let mut flight = server_hello_alone(&server.take_output());
    flight.extend_from_slice(&[HANDSHAKE, 3, 3, 0, 4, HELLO_REQUEST, 0, 0, 0]);
    assert_eq!(client.receive(&flight), Err(Error::Sent(Alert::UnexpectedMessage)));
}

#[test]
fn change_cipher_spec_only_where_it_is_due() {
    // Right after the ServerHello.
    let (mut client, mut server) = (client12(false, &[]), server12(false, &[]));
    server.receive(&client.take_output()).unwrap();
    let mut flight = server_hello_alone(&server.take_output());
    flight.extend_from_slice(&[CHANGE_CIPHER_SPEC, 3, 3, 0, 1, 1]);
    assert_eq!(client.receive(&flight), Err(Error::Sent(Alert::UnexpectedMessage)));
    // A client's before its ClientKeyExchange.
    let (mut client, mut server) = (client12(false, &[]), server12(false, &[]));
    server.receive(&client.take_output()).unwrap();
    client.receive(&server.take_output()).unwrap();
    let _ = client.take_output();
    assert_eq!(server.receive(&[CHANGE_CIPHER_SPEC, 3, 3, 0, 1, 1]), Err(Error::Sent(Alert::UnexpectedMessage)));
    // A second one, and one with handshake bytes waiting.
    let (mut client, mut server) = (client12(false, &[]), server12(false, &[]));
    server.receive(&client.take_output()).unwrap();
    client.receive(&server.take_output()).unwrap();
    let pieces = records(&client.take_output());
    assert_eq!(pieces[1], [CHANGE_CIPHER_SPEC, 3, 3, 0, 1, 1]);
    server.receive(&pieces[0]).unwrap();
    server.receive(&pieces[1]).unwrap();
    assert_eq!(server.receive(&pieces[1]), Err(Error::Sent(Alert::UnexpectedMessage)), "a second");
    let (mut client, mut server) = (client12(false, &[]), server12(false, &[]));
    server.receive(&client.take_output()).unwrap();
    client.receive(&server.take_output()).unwrap();
    let pieces = records(&client.take_output());
    let mut cke = pieces[0].clone();
    cke.extend_from_slice(&[HANDSHAKE, 3, 3, 0, 2, 20, 0]);
    server.receive(&cke).unwrap();
    assert_eq!(server.receive(&pieces[1]), Err(Error::Sent(Alert::UnexpectedMessage)), "mid-message");
    // A record in the clear after it: it does not open.
    let (mut client, mut server) = (client12(false, &[]), server12(false, &[]));
    server.receive(&client.take_output()).unwrap();
    client.receive(&server.take_output()).unwrap();
    let pieces = records(&client.take_output());
    server.receive(&pieces[0]).unwrap();
    server.receive(&pieces[1]).unwrap();
    assert_eq!(server.receive(&[ALERT, 3, 3, 0, 2, 2, 40]), Err(Error::Sent(Alert::BadRecordMac)));
}

#[test]
fn a_bad_finished_a_changed_record_and_a_short_one_are_refused() {
    // The client's Finished checked against a master secret changed.
    let (mut client, mut server) = (client12(false, &[]), server12(false, &[]));
    server.receive(&client.take_output()).unwrap();
    client.receive(&server.take_output()).unwrap();
    let pieces = records(&client.take_output());
    server.receive(&pieces[0]).unwrap();
    server.receive(&pieces[1]).unwrap();
    server.master12[0] ^= 1;
    assert_eq!(server.receive(&pieces[2]), Err(Error::Sent(Alert::DecryptError)));
    // The server's, the same way.
    let (mut client, mut server) = (client12(false, &[]), server12(false, &[]));
    server.receive(&client.take_output()).unwrap();
    client.receive(&server.take_output()).unwrap();
    server.receive(&client.take_output()).unwrap();
    client.master12[5] ^= 1;
    assert_eq!(client.receive(&server.take_output()), Err(Error::Sent(Alert::DecryptError)));
    // A record changed, and one too short for its nonce and tag.
    let (mut client, mut server) = connected12(&[], &[]);
    server.write(b"data").unwrap();
    let mut record = server.take_output();
    let last = record.len() - 1;
    record[last] ^= 1;
    assert_eq!(client.receive(&record), Err(Error::Sent(Alert::BadRecordMac)));
    let (mut client, _server) = connected12(&[], &[]);
    assert_eq!(client.receive(&[APPLICATION_DATA, 3, 3, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]), Err(Error::Sent(Alert::BadRecordMac)));
    // A message out of turn: a Finished for a ServerKeyExchange.
    let (mut client, mut server) = (client12(false, &[]), server12(false, &[]));
    server.receive(&client.take_output()).unwrap();
    let mut hello = server_hello_alone(&server.take_output());
    hello.extend_from_slice(&[HANDSHAKE, 3, 3, 0, 16, 20, 0, 0, 12, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(client.receive(&hello), Err(Error::Sent(Alert::UnexpectedMessage)), "a Finished for a Certificate");
}

#[test]
fn gcm_nonces_are_the_record_numbers() {
    let (mut client, mut server) = connected12(&[], &[]);
    // The client's Finished was record 0: these are 1 and 2.
    for n in 1u64..3 {
        client.write(b"x").unwrap();
        let record = client.take_output();
        assert_eq!(&record[5..13], &n.to_be_bytes(), "the explicit nonce of record {n}");
        assert_eq!(record.len(), 5 + 8 + 1 + 16);
        server.receive(&record).unwrap();
    }
}

#[test]
fn warnings_passed_over_at_most_four_in_a_row() {
    let (mut client, mut server) = connected12(&[], &[]);
    for _ in 0..4 {
        server.seal(ALERT, &[1, 112]).unwrap();
        client.receive(&server.take_output()).unwrap();
    }
    server.write(b"x").unwrap();
    client.receive(&server.take_output()).unwrap();
    for _ in 0..4 {
        server.seal(ALERT, &[1, 112]).unwrap();
        client.receive(&server.take_output()).unwrap();
    }
    server.seal(ALERT, &[1, 112]).unwrap();
    assert_eq!(client.receive(&server.take_output()), Err(Error::Sent(Alert::UnexpectedMessage)), "the fifth in a row");
    // At level 2 it ends the connection.
    let (mut client, mut server) = connected12(&[], &[]);
    server.seal(ALERT, &[2, 112]).unwrap();
    let _ = client.receive(&server.take_output());
    assert_eq!(client.error(), Some(Error::Received(112)));
}

#[test]
fn an_aes_gcm_key_worn_out_ends_the_writing_side_only() {
    let (mut client, mut server) = connected12(&[], &[]);
    client.blocks12 = BLOCKS_PER_KEY12 - 2;
    assert_eq!(client.write(&[0; 17]), Err(Error::Closed), "two blocks and the tag's: one too many");
    assert!(client.worn_out());
    server.receive(&client.take_output()).unwrap();
    assert!(server.peer_closed(), "close_notify sent");
    server.write(b"the reply").unwrap();
    client.receive(&server.take_output()).unwrap();
    assert_eq!(client.readable(), 9, "reading goes on");
    assert_eq!(client.write(b"x"), Err(Error::Closed));
}

#[test]
fn every_suite_and_group_between_our_two_ends() {
    // Our server has ECDSA suites (Ed25519 and P-256 keys); each suite and
    // group by narrowing what a 1.2 client offers.
    for suite in tls12::SUITES.iter().filter(|suite| suite.auth == tls12::Auth::Ecdsa) {
        for group in [X25519, SECP256R1] {
            let (mut client, mut server) = (client12(true, &[]), server12(false, &[]));
            let hello = client.take_output();
            // Rewritten by hand: one suite, one group.
            let body = &hello[9..];
            let mut reader = Reader::new(body);
            let mut w = Writer::new();
            w.bytes(reader.take(34).unwrap());
            w.vector(1, |w| w.bytes(reader.vec8().unwrap().rest()));
            reader.vec16().unwrap();
            w.vector(2, |w| w.u16(suite.code));
            w.vector(1, |w| w.bytes(reader.vec8().unwrap().rest()));
            let extensions = codec::extensions(&mut reader).unwrap();
            w.vector(2, |w| {
                for (kind, data) in extensions {
                    w.u16(kind);
                    if kind == SUPPORTED_GROUPS {
                        w.vector(2, |w| w.vector(2, |w| w.u16(group)));
                    } else {
                        w.vector(2, |w| w.bytes(data));
                    }
                }
            });
            let rewritten = message(CLIENT_HELLO, &w.bytes);
            client.transcript = rewritten.clone();
            let mut record = alloc::vec![HANDSHAKE, 3, 1];
            record.extend_from_slice(&(rewritten.len() as u16).to_be_bytes());
            record.extend_from_slice(&rewritten);
            server.receive(&record).unwrap();
            assert_eq!(talk(&mut client, &mut server), (Ok(()), Ok(())), "{}", suite.name);
            assert_eq!(client.suite_name(), Some(suite.name));
            client.write(b"ping").unwrap();
            server.receive(&client.take_output()).unwrap();
            assert_eq!(server.readable(), 4, "{} {group:#x}", suite.name);
        }
    }
}

/// taaj/tls.h over TLS 1.2 (the `c` feature), in memory: a 1.2-only
/// server is this crate's private switch, so this is here and not in
/// tests/c.rs. The calls that say what was agreed, and the worn-out
/// key's words.
#[cfg(feature = "c")]
#[test]
fn the_c_calls_over_tls12() {
    use crate::c::*;
    use core::ffi::CStr;
    let trust = taaj_tls_trust_new();
    let root = certificate("root");
    let offered = [c"http/1.1".as_ptr(), c"h2".as_ptr()];
    let options = TaajTlsOptions { size: core::mem::size_of::<TaajTlsOptions>(), min_version: TLS_1_2, alpn: offered.as_ptr(), alpn_count: 2 };
    let random = [9u8; CLIENT_RANDOM];
    let chain = alloc::vec![certificate("leaf"), certificate("intermediate")];
    let config = ServerConfig { chain: chain.clone(), key: ServerKey::Ed25519(seed("leaf")), random: [7; SERVER_RANDOM] };
    let mut server = Connection::<crypto::Chosen>::server_with(config, None, ServerOptions { tls12: true, alpn: names(&["h2", "http/1.1"]) }, false).unwrap();
    unsafe {
        assert_eq!(taaj_tls_trust_add(trust, root.as_ptr(), root.len()), 0);
        let tls = taaj_tls_client_options_with(c"taaj.test".as_ptr(), trust, &options, NOW, random.as_ptr());
        assert!(!tls.is_null());
        taaj_tls_trust_free(trust);
        let mut buffer = alloc::vec![0u8; 1 << 16];
        let mut pump = |tls: *mut TaajTls, server: &mut Connection<crypto::Chosen>| {
            for _ in 0..16 {
                let n = taaj_tls_output(tls, buffer.as_mut_ptr(), buffer.len());
                let to_client = server.take_output();
                if n == 0 && to_client.is_empty() {
                    break;
                }
                if n > 0 {
                    server.receive(&buffer[..n]).unwrap();
                }
                if !to_client.is_empty() {
                    assert_eq!(taaj_tls_receive(tls, to_client.as_ptr(), to_client.len()), 0);
                }
            }
        };
        assert_eq!(taaj_tls_version(tls), 0, "not before");
        assert!(taaj_tls_cipher_name(tls).is_null() && taaj_tls_alpn(tls).is_null());
        pump(tls, &mut server);
        assert_eq!(taaj_tls_connected(tls), 1);
        assert_eq!(taaj_tls_version(tls), TLS_1_2);
        assert_eq!(CStr::from_ptr(taaj_tls_cipher_name(tls)), c"TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256");
        assert_eq!(CStr::from_ptr(taaj_tls_alpn(tls)), c"h2", "the server's preference");
        assert_eq!(taaj_tls_peer_certificate_count(tls), 2);
        let mut length = 99usize;
        let leaf = taaj_tls_peer_certificate(tls, 0, &mut length);
        assert_eq!(core::slice::from_raw_parts(leaf, length), &chain[0][..]);
        assert!(taaj_tls_peer_certificate(tls, 2, &mut length).is_null() && length == 0, "past the last");

        // The AES-GCM key near its bound: the write that would pass it is
        // refused, close_notify goes out, the words say why; reading goes on.
        (*tls).connection.blocks12 = BLOCKS_PER_KEY12 - 2;
        assert_eq!(taaj_tls_write(tls, [0u8; 17].as_ptr(), 17), -1);
        assert_eq!(CStr::from_ptr(taaj_tls_error(tls)), WORN_OUT);
        assert_eq!(taaj_tls_certificate_refused(tls), 0);
        server.write(b"the reply").unwrap();
        pump(tls, &mut server);
        assert!(server.peer_closed(), "close_notify sent");
        let mut got = [0u8; 16];
        assert_eq!(taaj_tls_read(tls, got.as_mut_ptr(), got.len()), 9, "reading goes on");
        assert_eq!(taaj_tls_write(tls, b"x".as_ptr(), 1), -1);
        // A fault after it is said in its place; what was said before is
        // still there to read (it is static).
        let before = taaj_tls_error(tls);
        let junk = [23u8, 3, 3, 0, 30, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30];
        assert_eq!(taaj_tls_receive(tls, junk.as_ptr(), junk.len()), -1);
        assert!(CStr::from_ptr(taaj_tls_error(tls)).to_str().unwrap().starts_with("the connection was refused: "));
        assert_eq!(CStr::from_ptr(before), WORN_OUT);
        // What was agreed stays, for as long as the connection, ended or not.
        assert_eq!(taaj_tls_version(tls), TLS_1_2);
        assert_eq!(CStr::from_ptr(taaj_tls_alpn(tls)), c"h2");
        taaj_tls_free(tls);
    }
}

#[test]
fn unrecognized_name_in_front_of_the_server_hello() {
    // A client that offered 1.2 passes the warning over, at most 4 in a
    // row, and the handshake goes on.
    let warning = [ALERT, 3, 3, 0, 2, 1, 112];
    let (mut client, mut server) = (client12(false, &[]), server12(false, &[]));
    server.receive(&client.take_output()).unwrap();
    let mut flight = warning.repeat(4);
    flight.extend_from_slice(&server.take_output());
    client.receive(&flight).unwrap();
    assert_eq!(talk(&mut client, &mut server), (Ok(()), Ok(())));
    assert!(client.is_connected());
    let (mut client, mut server) = (client12(false, &[]), server12(false, &[]));
    server.receive(&client.take_output()).unwrap();
    assert_eq!(client.receive(&warning.repeat(5)), Err(Error::Sent(Alert::UnexpectedMessage)), "the fifth in a row");
    // After a HelloRetryRequest only 1.3 can follow: it ends the handshake.
    let mut client = client12(false, &[]);
    let _ = client.take_output();
    client.state = State::WaitSecondServerHello;
    let _ = client.receive(&warning);
    assert_eq!(client.error(), Some(Error::Received(112)), "after a HelloRetryRequest");
    // At level 2, or from a client of 1.3 alone, it ends the handshake.
    let mut client = client12(false, &[]);
    let _ = client.take_output();
    let _ = client.receive(&[ALERT, 3, 3, 0, 2, 2, 112]);
    assert_eq!(client.error(), Some(Error::Received(112)));
    let config = ClientConfig { name: String::from("taaj.test"), trust: Trust::Anchors(Anchors::new(alloc::vec![certificate("root")]).unwrap()), now: NOW, random: [3; CLIENT_RANDOM] };
    let mut client = Connection::<Ours>::client(config).unwrap();
    let _ = client.take_output();
    let _ = client.receive(&warning);
    assert_eq!(client.error(), Some(Error::Received(112)), "1.3 alone: as before");
}

#[test]
fn no_renegotiation_warning_after_close_notify() {
    let (mut client, mut server) = connected12(&[], &[]);
    server.seal(HANDSHAKE, &[HELLO_REQUEST, 0, 0, 0]).unwrap();
    client.receive(&server.take_output()).unwrap();
    assert!(!client.take_output().is_empty(), "the warning, while open");
    client.close();
    let _ = client.take_output();
    server.seal(HANDSHAKE, &[HELLO_REQUEST, 0, 0, 0]).unwrap();
    client.receive(&server.take_output()).unwrap();
    assert!(client.take_output().is_empty(), "nothing sealed after close_notify");
    assert!(client.error().is_none());
}
