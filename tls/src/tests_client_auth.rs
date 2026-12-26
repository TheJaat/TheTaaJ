//! Client certificates and the exporter (k218-eap-1): a client of this
//! crate with an Ed25519 or ECDSA P-256 certificate, signing through a
//! `Signer`, to a server of this crate that asks; what such a server
//! refuses; and the exporter, the same at both ends and nowhere else.

use super::*;
use alloc::boxed::Box;
use alloc::rc::Rc;
use core::cell::RefCell;

/// Both ends' anchors: the Ed25519 root and the ECDSA root.
fn client_anchors() -> Anchors {
    Anchors::new(alloc::vec![certificate("root"), certificate("ec-root")]).unwrap()
}

fn ed_identity<S: Suite + 'static>() -> ClientIdentity {
    ClientIdentity { chain: alloc::vec![certificate("ed-client"), certificate("intermediate")], signer: Box::new(KeySigner::<S>::new(ServerKey::Ed25519(seed("ed-client")))) }
}

fn ec_identity<S: Suite + 'static>() -> ClientIdentity {
    let key = keyfile::read(&key_file("ec-client.pk8.der")).unwrap();
    ClientIdentity { chain: alloc::vec![certificate("ec-client"), certificate("ec-intermediate")], signer: Box::new(KeySigner::<S>::new(key)) }
}

fn client_with<S: Suite>(identity: Option<ClientIdentity>, salt: u8) -> Connection<S> {
    let mut random = [salt; CLIENT_RANDOM];
    random[64] ^= 0x55;
    let config = ClientConfig { name: String::from("taaj.test"), trust: Trust::Anchors(anchors()), now: NOW, random };
    match identity {
        Some(identity) => Connection::client_with_identity(config, identity).unwrap(),
        None => Connection::client(config).unwrap(),
    }
}

fn asking_server<S: Suite>(required: bool) -> Connection<S> {
    let chain = alloc::vec![certificate("leaf"), certificate("intermediate")];
    let config = ServerConfig { chain, key: ServerKey::Ed25519(seed("leaf")), random: [7; SERVER_RANDOM] };
    Connection::server_asking_client(config, ClientCheck { anchors: client_anchors(), now: NOW, required }).unwrap()
}

fn authenticated<S: Suite + 'static>() {
    for (identity, leaf) in [(ed_identity::<S>(), "ed-client"), (ec_identity::<S>(), "ec-client")] {
        let mut client = client_with::<S>(Some(identity), 21);
        let mut server = asking_server::<S>(true);
        assert_eq!(talk(&mut client, &mut server), (Ok(()), Ok(())), "{leaf}");
        assert!(client.is_connected() && server.is_connected());
        assert_eq!(server.client_certificate().first(), Some(&certificate(leaf)), "the server knows who");
        assert_eq!(server.client_certificate().len(), 2);
        assert!(client.client_certificate().is_empty(), "a client's is not asked of it");
        // Application data both ways after.
        client.write(b"from the client").unwrap();
        server.write(&[0]).unwrap();
        let _ = talk(&mut client, &mut server);
        let mut buffer = [0u8; 32];
        let n = server.read(&mut buffer);
        assert_eq!(&buffer[..n], b"from the client");
        assert_eq!(client.read(&mut buffer), 1);
        // The exporter: the same at both ends.
        let (mut a, mut b) = ([0u8; 100], [0u8; 100]);
        client.export(b"label", b"context", &mut a).unwrap();
        server.export(b"label", b"context", &mut b).unwrap();
        assert_eq!(a, b);
        let mut other = [0u8; 100];
        client.export(b"label", b"", &mut other).unwrap();
        assert_ne!(a, other, "another context, another output");
        client.export(b"labe1", b"context", &mut other).unwrap();
        assert_ne!(a, other, "another label, another output");
        let mut short = [0u8; 32];
        client.export(b"label", b"context", &mut short).unwrap();
        assert_ne!(short, a[..32], "the length is in what is derived");
        assert_eq!(client.eap_tls_key_material().unwrap(), server.eap_tls_key_material().unwrap());
        assert_eq!(client.eap_tls_method_id().unwrap(), server.eap_tls_method_id().unwrap());
        assert_ne!(client.eap_tls_key_material().unwrap()[..64], client.eap_tls_method_id().unwrap()[..]);
    }
}

#[test]
fn a_client_with_a_certificate() {
    authenticated::<Ours>();
    #[cfg(feature = "audited")]
    authenticated::<crypto::Audited>();
}

#[test]
fn another_connection_exports_another_secret() {
    let mut first = client_with::<Ours>(Some(ed_identity::<Ours>()), 1);
    let mut server = asking_server::<Ours>(true);
    let _ = talk(&mut first, &mut server);
    let mut second = client_with::<Ours>(Some(ed_identity::<Ours>()), 2);
    let mut server2 = asking_server::<Ours>(true);
    let _ = talk(&mut second, &mut server2);
    assert_ne!(first.eap_tls_key_material().unwrap(), second.eap_tls_key_material().unwrap());
}

#[test]
fn the_exporter_only_once_connected() {
    let mut client = client_with::<Ours>(None, 3);
    let mut out = [0u8; 16];
    assert_eq!(client.export(b"label", b"", &mut out), Err(Error::NotReady));
    assert_eq!(client.eap_tls_key_material(), Err(Error::NotReady));
    let mut server = asking_server::<Ours>(true);
    let _ = talk(&mut client, &mut server);
    assert_eq!(server.export(b"label", b"", &mut out), Err(Error::Sent(Alert::CertificateRequired)), "failed, it says why");
}

#[test]
fn no_certificate_for_a_server_that_requires_one() {
    let mut client = client_with::<Ours>(None, 4);
    let mut server = asking_server::<Ours>(true);
    let (a, b) = talk(&mut client, &mut server);
    assert_eq!(b, Err(Error::Sent(Alert::CertificateRequired)));
    assert_eq!(a, Err(Error::Received(116)), "the client is told");
    assert_eq!(Alert::CertificateRequired.describe(), "no certificate from a client that must have one");
}

#[test]
fn no_certificate_for_a_server_that_only_asks() {
    let mut client = client_with::<Ours>(None, 5);
    let mut server = asking_server::<Ours>(false);
    assert_eq!(talk(&mut client, &mut server), (Ok(()), Ok(())));
    assert!(server.is_connected() && server.client_certificate().is_empty());
}

#[test]
fn a_certificate_not_asked_for_is_not_sent() {
    let mut client = client_with::<Ours>(Some(ed_identity::<Ours>()), 6);
    let mut server = new_server::<Ours>(&["leaf", "intermediate"], "leaf");
    assert_eq!(talk(&mut client, &mut server), (Ok(()), Ok(())));
    assert!(server.client_certificate().is_empty());
}

/// A signer whose keeper says no, or signs with the wrong key.
struct Refusing(u16, Option<[u8; 32]>);

impl Signer for Refusing {
    fn scheme(&self) -> u16 {
        self.0
    }

    fn sign(&mut self, content: &[u8]) -> Option<Vec<u8>> {
        self.1.map(|seed| Ours::ed25519_sign(&seed, content).to_vec())
    }
}

#[test]
fn clients_a_server_refuses() {
    let refused = |identity: ClientIdentity| {
        let mut client = client_with::<Ours>(Some(identity), 7);
        let mut server = asking_server::<Ours>(true);
        talk(&mut client, &mut server)
    };
    // Signed with another key than the leaf's.
    let wrong = ClientIdentity { chain: alloc::vec![certificate("ed-client"), certificate("intermediate")], signer: Box::new(Refusing(ED25519, Some(seed("leaf")))) };
    assert_eq!(refused(wrong).1, Err(Error::Sent(Alert::DecryptError)));
    // Someone else's server certificate: what it is for is looked at
    // before whom it chains to.
    let stranger = ClientIdentity { chain: alloc::vec![certificate("other-leaf")], signer: Box::new(KeySigner::<Ours>::new(ServerKey::Ed25519(seed("other-leaf")))) };
    assert_eq!(refused(stranger).1, Err(Error::Sent(Alert::UnsupportedCertificate)));
    // A client certificate whose CA the server does not trust.
    let untrusted = || {
        let mut client = client_with::<Ours>(Some(ec_identity::<Ours>()), 12);
        let chain = alloc::vec![certificate("leaf"), certificate("intermediate")];
        let config = ServerConfig { chain, key: ServerKey::Ed25519(seed("leaf")), random: [7; SERVER_RANDOM] };
        let check = ClientCheck { anchors: anchors(), now: NOW, required: true };
        let mut server = Connection::<Ours>::server_asking_client(config, check).unwrap();
        talk(&mut client, &mut server)
    };
    assert_eq!(untrusted().1, Err(Error::Sent(Alert::UnknownCa)), "an ECDSA client, the Ed25519 root alone trusted");
    // A chain without its intermediate.
    let alone = ClientIdentity { chain: alloc::vec![certificate("ed-client")], signer: Box::new(KeySigner::<Ours>::new(ServerKey::Ed25519(seed("ed-client")))) };
    assert_eq!(refused(alone).1, Err(Error::Sent(Alert::UnknownCa)));
    // A certificate for a server only.
    let server_only = ClientIdentity { chain: alloc::vec![certificate("leaf"), certificate("intermediate")], signer: Box::new(KeySigner::<Ours>::new(ServerKey::Ed25519(seed("leaf")))) };
    assert_eq!(refused(server_only).1, Err(Error::Sent(Alert::UnsupportedCertificate)));
    // The keeper refuses to sign: the client ends it.
    let mut client = client_with::<Ours>(Some(ClientIdentity { chain: alloc::vec![certificate("ed-client"), certificate("intermediate")], signer: Box::new(Refusing(ED25519, None)) }), 8);
    let mut server = asking_server::<Ours>(true);
    let (a, b) = talk(&mut client, &mut server);
    assert_eq!(a, Err(Error::Sent(Alert::InternalError)));
    assert_eq!(b, Err(Error::Received(80)));
    assert!(client.signer_refused(), "the signer's refusal told from TLS's own faults (k218-eap-2)");
}

/// A signer that keeps what it was asked to sign.
struct Recording(Rc<RefCell<Vec<Vec<u8>>>>);

impl Signer for Recording {
    fn scheme(&self) -> u16 {
        ED25519
    }

    fn sign(&mut self, content: &[u8]) -> Option<Vec<u8>> {
        self.0.borrow_mut().push(content.to_vec());
        Some(Ours::ed25519_sign(&seed("ed-client"), content).to_vec())
    }
}

/// k218-eap-2: what a client's signer is asked to sign is RFC 8446
/// 4.4.3's content and nothing else - 64 spaces, the client's role, a
/// zero byte, the transcript hash - the one form keyd signs with an
/// Enterprise network's key (keyring's `is_client_certificate_verify`);
/// once a handshake; and a handshake that went well is no signer's
/// refusal.
#[test]
fn a_signer_is_asked_to_sign_the_client_certificate_verify_content_alone() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let identity = ClientIdentity { chain: alloc::vec![certificate("ed-client"), certificate("intermediate")], signer: Box::new(Recording(seen.clone())) };
    let mut client = client_with::<Ours>(Some(identity), 9);
    let mut server = asking_server::<Ours>(true);
    assert_eq!(talk(&mut client, &mut server), (Ok(()), Ok(())));
    assert!(!client.signer_refused());
    let seen = seen.borrow();
    assert_eq!(seen.len(), 1, "one signature a handshake");
    let content = &seen[0];
    assert_eq!(content.len(), 64 + 33 + 1 + 32);
    assert!(content[..64].iter().all(|&b| b == b' '));
    assert_eq!(&content[64..97], b"TLS 1.3, client CertificateVerify");
    assert_eq!(content[97], 0);
}

#[test]
fn identities_that_cannot_be() {
    let config = || ClientConfig { name: String::from("taaj.test"), trust: Trust::Anchors(anchors()), now: NOW, random: [1; CLIENT_RANDOM] };
    let mismatched = ClientIdentity { chain: alloc::vec![certificate("ec-client")], signer: Box::new(KeySigner::<Ours>::new(ServerKey::Ed25519(seed("ed-client")))) };
    assert!(Connection::<Ours>::client_with_identity(config(), mismatched).is_none(), "an Ed25519 signer for a P-256 leaf");
    let empty = ClientIdentity { chain: alloc::vec![], signer: Box::new(Refusing(ED25519, None)) };
    assert!(Connection::<Ours>::client_with_identity(config(), empty).is_none());
    let garbage = ClientIdentity { chain: alloc::vec![alloc::vec![1, 2, 3]], signer: Box::new(Refusing(ED25519, None)) };
    assert!(Connection::<Ours>::client_with_identity(config(), garbage).is_none());
    let rsa = ClientIdentity { chain: alloc::vec![certificate("rsa")], signer: Box::new(Refusing(RSA_PSS_RSAE_SHA256, None)) };
    assert!(Connection::<Ours>::client_with_identity(config(), rsa).is_none(), "no RSA client keys");
    let bad_name = ClientConfig { name: String::from(""), ..config() };
    assert!(Connection::<Ours>::client_with_identity(bad_name, ed_identity::<Ours>()).is_none());
}

/// The server's flight with its CertificateRequest, then a client's
/// messages forged under the client's handshake keys.
fn forged_to_server(client_flight: &[u8]) -> Result<(), Error> {
    let mut client = client_with::<Ours>(Some(ed_identity::<Ours>()), 9);
    let mut server = asking_server::<Ours>(true);
    server.receive(&client.take_output()).unwrap();
    client.receive(&server.take_output()).unwrap();
    let mut record = Vec::new();
    let mut write = Protection::new::<Ours>(server.cipher, &server.client_handshake);
    write.seal::<Ours>(HANDSHAKE, client_flight, &mut record).unwrap();
    server.receive(&record)
}

#[test]
fn client_messages_a_server_refuses() {
    let mut entry = Writer::new();
    entry.vector(1, |_| {});
    entry.vector(3, |w| {
        for der in [certificate("ed-client"), certificate("intermediate")] {
            w.vector(3, |w| w.bytes(&der));
            w.vector(2, |_| {});
        }
    });
    // A context that is not the request's.
    let mut with_context = Writer::new();
    with_context.vector(1, |w| w.u8(1));
    with_context.vector(3, |_| {});
    assert_eq!(forged_to_server(&message(CERTIFICATE, &with_context.bytes)), Err(Error::Sent(Alert::IllegalParameter)));
    // An empty certificate in the list.
    assert_eq!(forged_to_server(&message(CERTIFICATE, &[0, 0, 0, 5, 0, 0, 0, 0, 0])), Err(Error::Sent(Alert::DecodeError)));
    // Finished before the Certificate asked for.
    assert_eq!(forged_to_server(&message(FINISHED, &[0; 32])), Err(Error::Sent(Alert::UnexpectedMessage)));
    // A Certificate then a CertificateVerify with a scheme not asked for,
    // and with one that is not the key's.
    let mut flight = message(CERTIFICATE, &entry.bytes);
    flight.extend_from_slice(&message(CERTIFICATE_VERIFY, &[0x04, 0x01, 0, 0]));
    assert_eq!(forged_to_server(&flight), Err(Error::Sent(Alert::IllegalParameter)), "PKCS #1 v1.5");
    let mut flight = message(CERTIFICATE, &entry.bytes);
    flight.extend_from_slice(&message(CERTIFICATE_VERIFY, &[0x04, 0x03, 0, 0]));
    assert_eq!(forged_to_server(&flight), Err(Error::Sent(Alert::IllegalParameter)), "ECDSA for an Ed25519 key");
    // A Finished after the Certificate, its CertificateVerify left out.
    let mut flight = message(CERTIFICATE, &entry.bytes);
    flight.extend_from_slice(&message(FINISHED, &[0; 32]));
    assert_eq!(forged_to_server(&flight), Err(Error::Sent(Alert::UnexpectedMessage)));
}

/// A CertificateRequest naming no scheme the client's key signs with: an
/// empty Certificate, which an asking server that does not require one
/// takes.
#[test]
fn a_request_for_schemes_the_key_has_not() {
    let mut client = client_with::<Ours>(Some(ec_identity::<Ours>()), 10);
    let mut server = new_server::<Ours>(&["leaf", "intermediate"], "leaf");
    server.receive(&client.take_output()).unwrap();
    let flight = server.take_output();
    let hello_length = 5 + usize::from(u16::from_be_bytes([flight[3], flight[4]]));
    client.receive(&flight[..hello_length]).unwrap();
    // The server's protected flight, forged: EncryptedExtensions, then a
    // CertificateRequest for Ed25519 only.
    let mut forged = message(ENCRYPTED_EXTENSIONS, &[0, 0]);
    forged.extend_from_slice(&message(CERTIFICATE_REQUEST, &[0, 0, 8, 0, 13, 0, 4, 0, 2, 0x08, 0x07]));
    let mut record = Vec::new();
    let mut write = Protection::new::<Ours>(client.cipher, &client.server_handshake);
    write.seal::<Ours>(HANDSHAKE, &forged, &mut record).unwrap();
    client.receive(&record).unwrap();
    let Side::Client(side) = &client.side else { panic!() };
    assert_eq!(side.schemes, alloc::vec![ED25519]);
    assert!(side.identity.is_some());
    // An empty list of schemes is not a list.
    let mut client = client_with::<Ours>(Some(ec_identity::<Ours>()), 11);
    let mut server = new_server::<Ours>(&["leaf", "intermediate"], "leaf");
    server.receive(&client.take_output()).unwrap();
    let flight = server.take_output();
    client.receive(&flight[..hello_length]).unwrap();
    let mut forged = message(ENCRYPTED_EXTENSIONS, &[0, 0]);
    forged.extend_from_slice(&message(CERTIFICATE_REQUEST, &[0, 0, 6, 0, 13, 0, 2, 0, 0]));
    let mut record = Vec::new();
    let mut write = Protection::new::<Ours>(client.cipher, &client.server_handshake);
    write.seal::<Ours>(HANDSHAKE, &forged, &mut record).unwrap();
    assert_eq!(client.receive(&record), Err(Error::Sent(Alert::DecodeError)));
}

/// HKDF-Expand-Label beyond one block: each block HMAC of the one before,
/// RFC 5869's T(n), against a plain HKDF-Expand written out here.
#[test]
fn expand_label_past_one_block() {
    let secret = [0x42u8; HASH];
    let mut out = [0u8; 100];
    keys::expand_label::<Ours>(&secret, b"EXPORTER_EAP_TLS_Key_Material", &[1, 2, 3], &mut out);
    let mut info = alloc::vec![0, 100, 6 + 29];
    info.extend_from_slice(b"tls13 EXPORTER_EAP_TLS_Key_Material");
    info.extend_from_slice(&[3, 1, 2, 3]);
    let mut expected = Vec::new();
    let mut previous: Vec<u8> = Vec::new();
    for n in 1..=4u8 {
        let block = Ours::hmac_sha256(&secret, &[previous.as_slice(), &info, &[n]].concat());
        expected.extend_from_slice(&block);
        previous = block.to_vec();
    }
    assert_eq!(out[..], expected[..100]);
}
