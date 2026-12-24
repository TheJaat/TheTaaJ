//! TLS 1.3 (tls/, K37): everything a server sends a client is hostile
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
//!
//! The client's randomness and clock are fixed; so is the server's
//! share here, so the keys can be worked out as the client will.
#![no_main]
use crypto::{Ours, Suite};
use tls::codec::{Reader, Writer};
use tls::keys::{self, Cipher, Protection};
use tls::x509::{Anchors, Certificate};
use tls::{ClientConfig, Connection, ServerConfig, ServerKey, Trust, CLIENT_RANDOM, SERVER_RANDOM};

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
    match chooser % 6 {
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
        _ => {
            let mut reader = Reader::new(data);
            let _ = tls::codec::extensions(&mut reader);
        }
    }
});
