//! TLS 1.3 (tls/, K37) and TLS 1.2 (tls12-1): everything a server sends a client is hostile
//! until its Finished checks, and everything a client sends a server
//! before then is anyone's. The first byte picks what the rest is:
//!
//!   0  a client's peer, from its first byte: records in the clear, a
//!      ServerHello or HelloRetryRequest, alerts
//!   1  a server's peer, from its first byte: the ClientHello and what
//!      follows it
//!   2  a client's peer after a good ServerHello (X25519, AES-128-GCM)
//!      made here: each piece, its first byte the inner content type,
//!      sealed under the server's handshake keys - EncryptedExtensions,
//!      CertificateRequest, Certificate (the chain checked against the
//!      test root), CertificateVerify, Finished
//!   3  a client's peer after a whole good handshake made here (the test
//!      chain, CertificateVerify signed with the leaf's key, Finished):
//!      each piece sealed under the server's application keys -
//!      NewSessionTicket, KeyUpdate, alerts, application data
//!   4  certificates (X.509, DER): one parsed, as a root, and a chain
//!      (pieces of a 2-byte length each) checked against the test
//!      roots; a server's key file
//!   5  extensions, as every hello and EncryptedExtensions read them
//!   6  a peer of a client offering TLS 1.2 beside 1.3, and ALPN, from
//!      its first byte: 1.2 ServerHellos, the sentinel, records in the
//!      clear
//!   7  a peer of a server taking TLS 1.2, and ALPN, from its first
//!      byte: a 1.2 ClientHello and what follows it
//!   8  a 1.2 client's peer after a good ServerHello (X25519,
//!      TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256), Certificate and
//!      ServerKeyExchange (signed with the leaf's key) made here: records
//!      in the clear - ServerHelloDone, CertificateRequest, the
//!      ChangeCipherSpec out of turn, HelloRequest, alerts
//!   9  a 1.2 client's peer after a whole good 1.2 handshake made here:
//!      each piece, its first byte the record's type, sealed under the
//!      server's 1.2 keys - HelloRequest, warnings, application data
//!  10  a 1.2 server's peer after a whole good 1.2 handshake made here:
//!      each piece sealed under the client's 1.2 keys
//!
//! The client's randomness and clock are fixed; so is the server's
//! share here, so the keys can be worked out as the client will.
#![no_main]
use crypto::{Ours, Suite};
use tls::codec::{Reader, Writer};
use tls::keys::{self, Cipher, Protection};
use tls::tls12::{self, Hash, KeyBlock};
use tls::x509::{Anchors, Certificate};
use tls::{ClientConfig, ClientOptions, Connection, ServerConfig, ServerKey, ServerOptions, Trust, CLIENT_RANDOM, SERVER_RANDOM};

macro_rules! cert {
    ($name:literal) => {
        include_bytes!(concat!("../../../tls/tests/certs/", $name, ".der"))
    };
}

const ROOT: &[u8] = cert!("root");
const INTERMEDIATE: &[u8] = cert!("intermediate");
const LEAF: &[u8] = cert!("leaf");
const LEAF_SEED: &[u8; 32] = include_bytes!("../../../tls/tests/certs/leaf.seed");
const EC_ROOT: &[u8] = cert!("ec-root");
const RSA_ROOT: &[u8] = cert!("rsa-root");
/// 2030-01-01, in the test certificates' years.
const NOW: i64 = 1_893_456_000;
const NAME: &str = "taaj.test";
const SERVER_SECRET: [u8; 32] = [9; 32];
/// The 1.2 client's X25519 secret, for the server's peer (10).
const CLIENT_SECRET: [u8; 32] = [5; 32];
/// TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256: the 1.2 suite made here.
const SUITE12: u16 = 0xC02B;

fn random() -> [u8; CLIENT_RANDOM] {
    let mut random = [0u8; CLIENT_RANDOM];
    for (n, byte) in random.iter_mut().enumerate() {
        *byte = (n as u8).wrapping_mul(37).wrapping_add(11);
    }
    random
}

fn client() -> Connection<Ours> {
    let anchors = Anchors::new(vec![ROOT.to_vec()]).expect("the test root");
    Connection::client(ClientConfig { name: String::from(NAME), trust: Trust::Anchors(anchors), now: NOW, random: random() }).expect("a client")
}

fn alpn() -> Vec<Vec<u8>> {
    vec![b"h2".to_vec(), b"http/1.1".to_vec()]
}

/// A client offering TLS 1.2 beside 1.3, and ALPN.
fn client12() -> Connection<Ours> {
    let anchors = Anchors::new(vec![ROOT.to_vec()]).expect("the test root");
    let config = ClientConfig { name: String::from(NAME), trust: Trust::Anchors(anchors), now: NOW, random: random() };
    Connection::client_with_options(config, ClientOptions { tls12: true, alpn: alpn() }).expect("a client")
}

/// A server taking TLS 1.2, and ALPN: the Ed25519 test chain.
fn server12() -> Connection<Ours> {
    let chain = vec![LEAF.to_vec(), INTERMEDIATE.to_vec()];
    let config = ServerConfig { chain, key: ServerKey::Ed25519(*LEAF_SEED), random: [7; SERVER_RANDOM] };
    Connection::<Ours>::server_with_options(config, ServerOptions { tls12: true, alpn: alpn() }).expect("the test server")
}

/// The handshake messages in records in the clear (type 22), whole.
fn handshake_messages(mut bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut stream = Vec::new();
    while bytes.len() >= 5 {
        let length = usize::from(u16::from_be_bytes([bytes[3], bytes[4]])).min(bytes.len() - 5);
        let body = &bytes[5..5 + length];
        if bytes[0] == 22 {
            stream.extend_from_slice(body);
        }
        bytes = &bytes[5 + length..];
    }
    let mut messages = Vec::new();
    let mut at = &stream[..];
    // (A sealed record of type 22 reads as nonsense: only the messages
    // before it are used.)
    while at.len() >= 4 {
        let length = u32::from_be_bytes([0, at[1], at[2], at[3]]) as usize;
        if at.len() < 4 + length {
            break;
        }
        messages.push(at[..4 + length].to_vec());
        at = &at[4 + length..];
    }
    messages
}

/// A 1.2 ServerHello for the client's hello (session id echoed), the
/// Certificate and the ServerKeyExchange: the messages, the server's
/// random.
fn server_flight12(client_hello: &[u8]) -> (Vec<u8>, Vec<u8>, Vec<u8>, [u8; 32]) {
    let client_random = &client_hello[6..38];
    let session = &client_hello[39..39 + usize::from(client_hello[38])];
    let server_random = [0x42u8; 32];
    let mut w = Writer::new();
    w.u16(0x0303);
    w.bytes(&server_random);
    w.vector(1, |w| w.bytes(session));
    w.u16(SUITE12);
    w.u8(0);
    w.vector(2, |w| {
        w.u16(23);
        w.vector(2, |_| {});
        w.u16(0xFF01);
        w.vector(2, |w| w.u8(0));
    });
    let hello = message(2, &w.bytes);
    let mut w = Writer::new();
    w.vector(3, |w| {
        w.vector(3, |w| w.bytes(LEAF));
        w.vector(3, |w| w.bytes(INTERMEDIATE));
    });
    let certificate = message(11, &w.bytes);
    let mut params = vec![3u8, 0x00, 0x1D, 32];
    params.extend_from_slice(&Ours::x25519_public(&SERVER_SECRET));
    let mut signed = client_random.to_vec();
    signed.extend_from_slice(&server_random);
    signed.extend_from_slice(&params);
    let mut body = params;
    body.extend_from_slice(&0x0807u16.to_be_bytes());
    body.extend_from_slice(&64u16.to_be_bytes());
    body.extend_from_slice(&Ours::ed25519_sign(LEAF_SEED, &signed));
    (hello, certificate, message(12, &body), server_random)
}

/// A 1.2 client given a good ServerHello, Certificate and
/// ServerKeyExchange: it, and the transcript so far.
fn after_key_exchange12() -> (Connection<Ours>, Vec<u8>, [u8; 32], [u8; 32]) {
    let mut client = client12();
    let hello = handshake_messages(&client.take_output()).remove(0);
    let (server_hello, certificate, key_exchange, server_random) = server_flight12(&hello);
    let mut flight = server_hello;
    flight.extend_from_slice(&certificate);
    flight.extend_from_slice(&key_exchange);
    client.receive(&record(22, &flight)).expect("the 1.2 flight made here");
    let client_random: [u8; 32] = hello[6..38].try_into().unwrap();
    let mut transcript = hello;
    transcript.extend_from_slice(&flight);
    (client, transcript, client_random, server_random)
}

/// The 1.2 keys of a handshake whose messages through the
/// ClientKeyExchange are `transcript`, with `pre_master`: the master
/// secret and the key block.
fn keys12(pre_master: &[u8], transcript: &[u8], client_random: &[u8; 32], server_random: &[u8; 32]) -> ([u8; tls12::MASTER], KeyBlock) {
    let suite = tls12::suite(SUITE12).expect("a 1.2 suite");
    let master = tls12::extended_master_secret::<Ours>(Hash::Sha256, pre_master, &Ours::sha256(transcript));
    let block = KeyBlock::new::<Ours>(&suite, &master, client_random, server_random);
    (master, block)
}

/// Each piece sealed with 1.2's `protection` into a record of the
/// piece's first byte, given to `connection`.
fn feed_sealed12(connection: &mut Connection<Ours>, protection: &mut Protection, data: &[u8]) {
    for piece in fuzz::pieces(data) {
        let Some((&kind, content)) = piece.split_first() else { continue };
        let mut out = Vec::new();
        if protection.seal::<Ours>(kind, content, &mut out).is_err() || connection.receive(&out).is_err() {
            break;
        }
        let _ = connection.take_output();
        let mut buffer = [0u8; 256];
        while connection.read(&mut buffer) > 0 {}
    }
}

/// A handshake message: its type, its length (3 bytes) and `body`.
fn message(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![kind];
    out.extend_from_slice(&(body.len() as u32).to_be_bytes()[1..]);
    out.extend_from_slice(body);
    out
}

fn record(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![kind, 3, 3];
    out.extend_from_slice(&(body.len() as u16).to_be_bytes());
    out.extend_from_slice(body);
    out
}

/// A client given a good ServerHello: it, the transcript so far, and
/// the handshake secret and the server's handshake traffic secret.
fn after_server_hello() -> (Connection<Ours>, Vec<u8>, [u8; 32], [u8; 32]) {
    let mut client = client();
    let hello_record = client.take_output();
    let client_hello = hello_record[5..].to_vec();
    let random = random();
    let client_secret: [u8; 32] = random[64..96].try_into().unwrap();
    let mut w = Writer::new();
    w.u16(0x0303);
    w.bytes(&[0x42; 32]);
    w.vector(1, |w| w.bytes(&random[32..64]));
    w.u16(Cipher::Aes128Gcm.code());
    w.u8(0);
    w.vector(2, |w| {
        w.u16(43);
        w.vector(2, |w| w.u16(0x0304));
        w.u16(51);
        w.vector(2, |w| {
            w.u16(0x001D);
            w.vector(2, |w| w.bytes(&Ours::x25519_public(&SERVER_SECRET)));
        });
    });
    let server_hello = message(2, &w.bytes);
    client.receive(&record(22, &server_hello)).expect("the ServerHello made here");
    let shared = Ours::x25519_shared(&SERVER_SECRET, &Ours::x25519_public(&client_secret)).expect("a shared secret");
    let mut transcript = client_hello;
    transcript.extend_from_slice(&server_hello);
    let handshake = keys::handshake_secret::<Ours>(&shared);
    let server = keys::derive_secret::<Ours>(&handshake, b"s hs traffic", &Ours::sha256(&transcript));
    (client, transcript, handshake, server)
}

/// Each piece sealed with `protection`: its first byte the inner type.
fn feed_sealed(client: &mut Connection<Ours>, protection: &mut Protection, data: &[u8]) {
    for piece in fuzz::pieces(data) {
        let Some((&kind, content)) = piece.split_first() else { continue };
        let mut out = Vec::new();
        if protection.seal::<Ours>(kind, content, &mut out).is_err() || client.receive(&out).is_err() {
            break;
        }
        // A KeyUpdate the client took: the server's keys move on too, so
        // what follows still opens.
        if kind == 22 && content.first() == Some(&24) && client.is_connected() {
            protection.update::<Ours>();
        }
        let _ = client.take_output();
        let mut buffer = [0u8; 256];
        while client.read(&mut buffer) > 0 {}
    }
}

/// Pieces with a 2-byte length each (big-endian): a certificate is
/// longer than `fuzz::pieces` allows.
fn long_pieces(mut data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    while data.len() >= 2 {
        let length = usize::from(u16::from_be_bytes([data[0], data[1]])).min(data.len() - 2);
        out.push(&data[2..2 + length]);
        data = &data[2 + length..];
    }
    out
}

fn certificate_body(chain: &[&[u8]]) -> Vec<u8> {
    let mut w = Writer::new();
    w.vector(1, |_| {});
    w.vector(3, |w| {
        for der in chain {
            w.vector(3, |w| w.bytes(der));
            w.vector(2, |_| {});
        }
    });
    w.bytes
}

fuzz::fuzz_target!(|data: &[u8]| {
    let Some((&chooser, data)) = data.split_first() else { return 0 };
    match chooser % 11 {
        0 => {
            let mut client = client();
            let _ = client.take_output();
            for piece in fuzz::pieces(data) {
                if client.receive(piece).is_err() {
                    break;
                }
                let _ = client.take_output();
            }
        }
        1 => {
            let chain = vec![LEAF.to_vec(), INTERMEDIATE.to_vec()];
            let config = ServerConfig { chain, key: ServerKey::Ed25519(*LEAF_SEED), random: [7; SERVER_RANDOM] };
            let mut server = Connection::<Ours>::server(config).expect("the test server");
            for piece in fuzz::pieces(data) {
                if server.receive(piece).is_err() {
                    break;
                }
                let _ = server.take_output();
            }
        }
        2 => {
            let (mut client, _, _, server) = after_server_hello();
            let mut protection = Protection::new::<Ours>(Cipher::Aes128Gcm, &server);
            feed_sealed(&mut client, &mut protection, data);
        }
        3 => {
            let (mut client, mut transcript, handshake, server) = after_server_hello();
            let mut protection = Protection::new::<Ours>(Cipher::Aes128Gcm, &server);
            let mut flight = message(8, &[0, 0]);
            flight.extend_from_slice(&message(11, &certificate_body(&[LEAF, INTERMEDIATE])));
            transcript.extend_from_slice(&flight);
            let mut content = vec![0x20u8; 64];
            content.extend_from_slice(b"TLS 1.3, server CertificateVerify\0");
            content.extend_from_slice(&Ours::sha256(&transcript));
            let mut verify = 0x0807u16.to_be_bytes().to_vec();
            verify.extend_from_slice(&64u16.to_be_bytes());
            verify.extend_from_slice(&Ours::ed25519_sign(LEAF_SEED, &content));
            let verify = message(15, &verify);
            transcript.extend_from_slice(&verify);
            flight.extend_from_slice(&verify);
            let finished = message(20, &keys::finished::<Ours>(&server, &Ours::sha256(&transcript)));
            transcript.extend_from_slice(&finished);
            flight.extend_from_slice(&finished);
            let mut out = Vec::new();
            protection.seal::<Ours>(22, &flight, &mut out).expect("the server's flight");
            client.receive(&out).expect("the handshake made here");
            assert!(client.is_connected(), "the handshake made here is good");
            let _ = client.take_output();
            let master = keys::master_secret::<Ours>(&handshake);
            let traffic = keys::derive_secret::<Ours>(&master, b"s ap traffic", &Ours::sha256(&transcript));
            let mut protection = Protection::new::<Ours>(Cipher::Aes128Gcm, &traffic);
            feed_sealed(&mut client, &mut protection, data);
            let _ = client.write(b"after");
            client.close();
        }
        4 => {
            if let Ok(certificate) = Certificate::parse(data) {
                let _ = certificate.names_host(NAME);
                let _ = certificate.names_host("10.0.2.15");
                let _ = certificate.names_host("x.taaj.test");
            }
            if let Ok(anchors) = Anchors::new(vec![data.to_vec()]) {
                let _ = anchors.check::<Ours>(&[data], NAME, NOW);
            }
            let anchors = Anchors::new(vec![ROOT.to_vec(), EC_ROOT.to_vec(), RSA_ROOT.to_vec()]).expect("the test roots");
            let chain = long_pieces(data);
            if !chain.is_empty() {
                let _ = anchors.check::<Ours>(&chain, NAME, NOW);
            }
            let _ = tls::keyfile::read(data);
        }
        5 => {
            let mut reader = Reader::new(data);
            let _ = tls::codec::extensions(&mut reader);
        }
        6 | 7 => {
            let mut connection = if chooser % 11 == 6 { client12() } else { server12() };
            let _ = connection.take_output();
            for piece in fuzz::pieces(data) {
                if connection.receive(piece).is_err() {
                    break;
                }
                let _ = connection.take_output();
                let mut buffer = [0u8; 256];
                while connection.read(&mut buffer) > 0 {}
            }
        }
        8 => {
            let (mut client, ..) = after_key_exchange12();
            for piece in fuzz::pieces(data) {
                if client.receive(piece).is_err() {
                    break;
                }
                let _ = client.take_output();
            }
        }
        9 => {
            // The rest of a good 1.2 handshake: ServerHelloDone; the
            // client's ClientKeyExchange, ChangeCipherSpec and Finished;
            // the server's ChangeCipherSpec and Finished.
            let (mut client, mut transcript, client_random, server_random) = after_key_exchange12();
            let done = message(14, &[]);
            transcript.extend_from_slice(&done);
            client.receive(&record(22, &done)).expect("ServerHelloDone");
            let key_exchange = handshake_messages(&client.take_output()).remove(0);
            assert_eq!(key_exchange[0], 16, "the client's ClientKeyExchange");
            let point: [u8; 32] = key_exchange[5..37].try_into().unwrap();
            let pre_master = Ours::x25519_shared(&SERVER_SECRET, &point).expect("a shared secret");
            transcript.extend_from_slice(&key_exchange);
            let (master, block) = keys12(&pre_master, &transcript, &client_random, &server_random);
            let verify = tls12::finished::<Ours>(Hash::Sha256, &master, true, &Ours::sha256(&transcript));
            transcript.extend_from_slice(&message(20, &verify));
            let verify = tls12::finished::<Ours>(Hash::Sha256, &master, false, &Ours::sha256(&transcript));
            let mut protection = Protection::new12(Cipher::Aes128Gcm, block.server_key(), block.server_iv()).expect("the server's keys");
            let mut out = record(20, &[1]);
            protection.seal::<Ours>(22, &message(20, &verify), &mut out).expect("the server's Finished");
            client.receive(&out).expect("the handshake made here");
            assert!(client.is_connected(), "the 1.2 handshake made here is good");
            let _ = client.take_output();
            feed_sealed12(&mut client, &mut protection, data);
            let _ = client.write(b"after");
            client.close();
        }
        _ => {
            // A 1.2 ClientHello made here, the server's flight, then the
            // client's ClientKeyExchange, ChangeCipherSpec and Finished.
            let mut server = server12();
            let client_random = [0x24u8; 32];
            let mut w = Writer::new();
            w.u16(0x0303);
            w.bytes(&client_random);
            w.vector(1, |_| {});
            w.vector(2, |w| w.u16(SUITE12));
            w.vector(1, |w| w.u8(0));
            w.vector(2, |w| {
                w.u16(10);
                w.vector(2, |w| w.vector(2, |w| w.u16(0x001D)));
                w.u16(13);
                w.vector(2, |w| w.vector(2, |w| w.u16(0x0807)));
                w.u16(23);
                w.vector(2, |_| {});
                w.u16(0xFF01);
                w.vector(2, |w| w.u8(0));
            });
            let hello = message(1, &w.bytes);
            server.receive(&record(22, &hello)).expect("the 1.2 ClientHello made here");
            let flight = handshake_messages(&server.take_output());
            assert_eq!(flight.iter().map(|m| m[0]).collect::<Vec<_>>(), [2, 11, 12, 14], "the server's 1.2 flight");
            let server_random: [u8; 32] = flight[0][6..38].try_into().unwrap();
            let point: [u8; 32] = flight[2][8..40].try_into().unwrap();
            let pre_master = Ours::x25519_shared(&CLIENT_SECRET, &point).expect("a shared secret");
            let mut transcript = hello;
            flight.iter().for_each(|m| transcript.extend_from_slice(m));
            let mut key_exchange = vec![32u8];
            key_exchange.extend_from_slice(&Ours::x25519_public(&CLIENT_SECRET));
            let key_exchange = message(16, &key_exchange);
            transcript.extend_from_slice(&key_exchange);
            let (master, block) = keys12(&pre_master, &transcript, &client_random, &server_random);
            let finished = message(20, &tls12::finished::<Ours>(Hash::Sha256, &master, true, &Ours::sha256(&transcript)));
            let mut protection = Protection::new12(Cipher::Aes128Gcm, block.client_key(), block.client_iv()).expect("the client's keys");
            let mut out = record(22, &key_exchange);
            out.extend_from_slice(&record(20, &[1]));
            protection.seal::<Ours>(22, &finished, &mut out).expect("the client's Finished");
            server.receive(&out).expect("the handshake made here");
            assert!(server.is_connected(), "the 1.2 handshake made here is good");
            let _ = server.take_output();
            feed_sealed12(&mut server, &mut protection, data);
            let _ = server.write(b"after");
            server.close();
        }
    }
});
