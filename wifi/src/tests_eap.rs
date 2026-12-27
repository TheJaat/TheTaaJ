//! Enterprise networks (k218-eap-1): the EAP peer against the EAP server
//! (both of this crate, TLS 1.3 with client certificates underneath),
//! what each refuses, the framing and its fragments; then the station
//! against the simulated Enterprise access point, end to end - joined
//! with the right CA, name and certificate, refused with any of them
//! wrong or missing.

use crate::eap::server::{self, Server};
use crate::eap::{self, Credentials, Enterprise, Msk, Packet, Peer, Step, Why};
use crate::sim::{eap_test, AccessPoint, SimRadio};
use crate::station::{Failure, Phase, Station};
use crate::Mac;
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use crypto::Ours;
use std::cell::Cell;

std::thread_local! {
    pub(crate) static NOW: Cell<u64> = const { Cell::new(0) };
    static DICE: Cell<u8> = const { Cell::new(0) };
}

pub(crate) fn clock() -> u64 {
    NOW.with(Cell::get)
}

pub(crate) fn random() -> [u8; 32] {
    DICE.with(|dice| {
        dice.set(dice.get().wrapping_add(1));
        [dice.get(); 32]
    })
}

/// 2030-01-01, in the test certificates' years.
pub(crate) const WALL: i64 = 1_893_456_000;
const IDENTITY: &[u8] = b"ann@taaj.test";

fn certs(name: &str) -> Vec<u8> {
    std::fs::read(alloc::format!("{}/../tls/tests/certs/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// The station's certificate: the tls crate's Ed25519 client under the
/// test intermediate (a test key), or none.
struct Ann {
    certificate: bool,
    /// Asked for an identity this many times.
    asked: usize,
}

impl Credentials for Ann {
    fn identity(&mut self) -> Option<tls::ClientIdentity> {
        self.asked += 1;
        if !self.certificate {
            return None;
        }
        let seed: [u8; 32] = certs("ed-client.seed").try_into().unwrap();
        Some(tls::ClientIdentity { chain: alloc::vec![certs("ed-client.der"), certs("intermediate.der")], signer: Box::new(tls::KeySigner::<Ours>::new(tls::ServerKey::Ed25519(seed))) })
    }

    fn now(&self) -> i64 {
        WALL
    }
}

fn enterprise(ca: &[u8], name: &str, certificate: bool) -> Enterprise {
    Enterprise { identity: IDENTITY.to_vec(), ca: alloc::vec![ca.to_vec()], server_name: String::from(name), credentials: Box::new(Ann { certificate, asked: 0 }), connect: eap::connect::<Ours>, method: eap::Method::Tls }
}

pub(crate) fn good() -> Enterprise {
    enterprise(eap_test::CA, eap_test::SERVER_NAME, true)
}

/// The peer and the server, frames between them until one ends: what
/// each ended with.
pub(crate) fn run(peer: &mut Peer, server: &mut Server) -> (Option<Step>, Option<server::Step>, usize) {
    let mut to_peer = match server.start() {
        server::Step::Send(frame) => frame,
        other => return (None, Some(other), 0),
    };
    // The station's EAPOL-Start, answered with the same request.
    assert_eq!(server.receive(&peer.start()), Ok(server::Step::Send(to_peer.clone())));
    let mut exchanges = 0;
    for _ in 0..200 {
        exchanges += 1;
        let answer = match peer.receive(&to_peer) {
            Ok(Step::Send(frame)) => frame,
            Ok(Step::Failed(why, frame)) => {
                let last = frame.map(|frame| server.receive(&frame));
                return (Some(Step::Failed(why, None)), last.and_then(Result::ok), exchanges);
            }
            Ok(step) => return (Some(step), None, exchanges),
            Err(error) => panic!("the peer dropped a frame: {error:?}"),
        };
        match server.receive(&answer) {
            Ok(server::Step::Send(frame)) => to_peer = frame,
            Ok(server::Step::Success(msk, frame)) => return (peer.receive(&frame).ok(), Some(server::Step::Success(msk, Vec::new())), exchanges),
            Ok(server::Step::Failure(frame)) => return (peer.receive(&frame).ok(), Some(server::Step::Failure(Vec::new())), exchanges),
            Err(error) => panic!("the server dropped a frame: {error:?}"),
        }
    }
    panic!("no end");
}

#[test]
fn eap_tls_gives_both_sides_one_msk() {
    let mut peer = Peer::new(good(), random);
    let mut server = Server::new(eap_test::server(WALL), random);
    let (peer_end, server_end, _) = run(&mut peer, &mut server);
    let Some(Step::Success(peer_msk)) = peer_end else { panic!("{peer_end:?}") };
    let Some(server::Step::Success(server_msk, _)) = server_end else { panic!("{server_end:?}") };
    assert_eq!(peer_msk, server_msk);
    assert_ne!(peer_msk.pmk(), [0; 32]);
    assert_eq!(alloc::format!("{peer_msk:?}"), "Msk(not shown)");
    assert_eq!(server.identity, IDENTITY);
    assert_eq!(server.client_certificate.as_deref(), Some(&certs("ed-client.der")[..]));
}

/// A server whose first flight is longer than a fragment (a chain padded
/// with more certificates): sent in pieces with L and M, each
/// acknowledged, put together by the peer.
#[test]
fn a_flight_longer_than_a_fragment_goes_in_pieces() {
    let mut config = eap_test::server(WALL);
    config.chain.extend([certs("rsa-root.der"), certs("ec-root.der"), certs("rsa-intermediate.der")]);
    let mut peer = Peer::new(good(), random);
    let mut server = Server::new(config, random);
    let (peer_end, server_end, exchanges) = run(&mut peer, &mut server);
    assert!(matches!(peer_end, Some(Step::Success(_))), "{peer_end:?}");
    assert!(matches!(server_end, Some(server::Step::Success(..))));
    // Identity, start, hello, three pieces of the flight (2 acks), the
    // client's flight, the commitment's ack.
    assert!(exchanges >= 6, "{exchanges}");
}

fn refused(enterprise: Enterprise, required: bool) -> (Option<Step>, Option<server::Step>) {
    let mut peer = Peer::new(enterprise, random);
    let mut config = eap_test::server(WALL);
    config.required = required;
    let mut server = Server::new(config, random);
    let (peer_end, server_end, _) = run(&mut peer, &mut server);
    (peer_end, server_end)
}

#[test]
fn a_server_not_pinned_is_refused() {
    // Another CA pinned: the server's chain ends at no anchor of it.
    let (peer_end, server_end) = refused(enterprise(eap_test::OTHER_CA, eap_test::SERVER_NAME, true), true);
    assert_eq!(peer_end, Some(Step::Failed(Why::ServerCa, None)));
    // The server is told (unknown_ca), and fails.
    assert!(matches!(server_end, Some(server::Step::Failure(_))), "{server_end:?}");
    // Another name pinned.
    let (peer_end, _) = refused(enterprise(eap_test::CA, "radius.elsewhere.test", true), true);
    assert_eq!(peer_end, Some(Step::Failed(Why::ServerName, None)));
}

#[test]
fn no_client_certificate_for_a_server_that_requires_one() {
    let (peer_end, server_end) = refused(enterprise(eap_test::CA, eap_test::SERVER_NAME, false), true);
    assert_eq!(peer_end, Some(Step::Failed(Why::ServerSaid(116), None)));
    assert!(matches!(server_end, Some(server::Step::Failure(_))), "{server_end:?}");
    assert_eq!(Why::ServerSaid(116).describe(), "the network requires a client certificate, and none it takes was given");
    // A network that lets anyone in (not EAP-TLS as it should be): joined.
    let (peer_end, _) = refused(enterprise(eap_test::CA, eap_test::SERVER_NAME, false), false);
    assert!(matches!(peer_end, Some(Step::Success(_))));
}

/// A request in the clear, as anyone could send.
fn request(id: u8, kind: u8, data: &[u8]) -> Vec<u8> {
    eap::eapol(eap::EAPOL_PACKET, &eap::packet(eap::REQUEST, id, Some(kind), data))
}

fn response(step: Result<Step, crate::Error>) -> (u8, u8, Option<u8>, Vec<u8>) {
    let Ok(Step::Send(frame)) = step else { panic!("{step:?}") };
    let (kind, body) = eap::parse_eapol(&frame).unwrap();
    assert_eq!(kind, eap::EAPOL_PACKET);
    let packet = Packet::parse(body).unwrap();
    (packet.code, packet.id, packet.kind, packet.data.to_vec())
}

#[test]
fn the_peer_answers_what_it_is_asked() {
    let mut peer = Peer::new(good(), random);
    assert!(!peer.heard());
    assert_eq!(peer.unfinished(), Why::NoAnswer);
    assert_eq!(peer.start(), [2, 1, 0, 0]);
    // Identity.
    assert_eq!(response(peer.receive(&request(7, eap::IDENTITY, b"hello"))), (eap::RESPONSE, 7, Some(eap::IDENTITY), IDENTITY.to_vec()));
    assert!(peer.heard());
    assert_eq!(peer.unfinished(), Why::Unfinished);
    // The same request again (our answer lost): the same answer.
    assert_eq!(response(peer.receive(&request(7, eap::IDENTITY, b"hello"))).3, IDENTITY.to_vec());
    // MD5-Challenge, PEAP, an expanded type: a Nak asking for EAP-TLS.
    for (id, kind) in [(8, 4), (9, 25), (10, 254)] {
        assert_eq!(response(peer.receive(&request(id, kind, &[1, 2, 3]))), (eap::RESPONSE, id, Some(eap::NAK), alloc::vec![eap::TLS]));
    }
    // A notification: acknowledged.
    assert_eq!(response(peer.receive(&request(11, eap::NOTIFICATION, b"welcome"))), (eap::RESPONSE, 11, Some(eap::NOTIFICATION), Vec::new()));
    // EAP-TLS bytes before its start: dropped.
    assert_eq!(peer.receive(&request(12, eap::TLS, &[0, 22, 3, 3])), Err(crate::Error::Unexpected));
    // A success before TLS: anyone's, dropped.
    let success = eap::eapol(eap::EAPOL_PACKET, &eap::packet(eap::SUCCESS, 12, None, &[]));
    assert_eq!(peer.receive(&success), Err(crate::Error::Unexpected));
    // The start: a ClientHello, the server's name and CA pinned.
    // (ML-KEM's share makes it longer than a fragment: its first piece,
    // with L and M.)
    let (_, id, kind, data) = response(peer.receive(&request(13, eap::TLS, &[eap::FLAG_START])));
    assert_eq!((id, kind, data[0], data[5]), (13, Some(eap::TLS), eap::FLAG_LENGTH | eap::FLAG_MORE, 22), "a ClientHello's first piece");
    assert_eq!(data.len(), 5 + eap::FRAGMENT);
    // A success still before TLS is done: dropped.
    assert_eq!(peer.receive(&success), Err(crate::Error::Unexpected));
    // A failure: the network refused.
    let failure = eap::eapol(eap::EAPOL_PACKET, &eap::packet(eap::FAILURE, 14, None, &[]));
    assert_eq!(peer.receive(&failure), Ok(Step::Failed(Why::Refused, None)));
    // Before TLS began, a failure is the method's.
    let mut fresh = Peer::new(good(), random);
    assert_eq!(fresh.receive(&failure), Ok(Step::Failed(Why::Method, None)));
}

#[test]
fn a_success_without_the_commitment_is_not_believed() {
    // At every step of the exchange until the commitment, a forged
    // EAP-Success is dropped; after it, the server's is believed.
    let mut peer = Peer::new(good(), random);
    let mut server = Server::new(eap_test::server(WALL), random);
    let server::Step::Send(mut to_peer) = server.start() else { panic!() };
    let mut steps = 0;
    loop {
        let forged = eap::eapol(eap::EAPOL_PACKET, &eap::packet(eap::SUCCESS, steps, None, &[]));
        assert_eq!(peer.receive(&forged), Err(crate::Error::Unexpected), "step {steps}");
        let Ok(Step::Send(answer)) = peer.receive(&to_peer) else { panic!("step {steps}") };
        match server.receive(&answer) {
            Ok(server::Step::Send(next)) => to_peer = next,
            Ok(server::Step::Success(_, success)) => {
                assert!(matches!(peer.receive(&success), Ok(Step::Success(_))));
                break;
            }
            other => panic!("{other:?}"),
        }
        steps += 1;
    }
    assert!(steps >= 4, "{steps}");
}

#[test]
fn frames_that_do_not_read() {
    let mut peer = Peer::new(good(), random);
    for frame in [
        &[][..],
        &[2, 0, 0],
        &[4, 0, 0, 0],                         // EAPOL version 4
        &[2, 0, 0, 9, 1, 1, 0, 9],             // shorter than it says
        &[2, 0, 0, 4, 1, 1, 0, 3],             // an EAP length under 4
        &[2, 0, 0, 4, 1, 1, 0, 4],             // a request with no type
        &[2, 0, 0, 5, 3, 1, 0, 5, 0],          // a success with data
        &[2, 0, 0, 4, 9, 1, 0, 4],             // code 9
        &[2, 0, 0, 5, 2, 1, 0, 5, 1],          // a response, to the peer
        &[2, 3, 0, 0],                         // EAPOL-Key, to the peer
        &[2, 0, 0, 6, 1, 1, 0, 6, 13, 0x80],   // EAP-TLS L without its length
    ] {
        assert!(peer.receive(frame).is_err(), "{frame:?}");
    }
    assert_eq!(eap::parse_eapol(&[1, 0, 0, 0, 9, 9]), Ok((0, &[][..])), "padding past the length passed over");
}

/// The fragments of a message coming in: L's length kept to, more than
/// is allowed refused.
#[test]
fn fragments_are_counted_and_bounded() {
    let start = |peer: &mut Peer| {
        response(peer.receive(&request(1, eap::TLS, &[eap::FLAG_START])));
    };
    // A length past MESSAGE_MAX.
    let mut peer = Peer::new(good(), random);
    start(&mut peer);
    let mut data = alloc::vec![eap::FLAG_LENGTH | eap::FLAG_MORE];
    data.extend_from_slice(&((eap::MESSAGE_MAX as u32) + 1).to_be_bytes());
    data.extend_from_slice(&[0; 10]);
    assert_eq!(peer.receive(&request(2, eap::TLS, &data)), Err(crate::Error::Malformed));
    // Pieces past the length said; and a last piece short of it.
    for (pieces, sizes) in [("over", [600usize, 600]), ("short", [100, 100])] {
        let mut peer = Peer::new(good(), random);
        start(&mut peer);
        let mut first = alloc::vec![eap::FLAG_LENGTH | eap::FLAG_MORE];
        first.extend_from_slice(&1000u32.to_be_bytes());
        first.extend_from_slice(&alloc::vec![0; sizes[0]]);
        assert_eq!(response(peer.receive(&request(2, eap::TLS, &first))).3, alloc::vec![0], "{pieces}: acknowledged");
        let mut last = alloc::vec![0];
        last.extend_from_slice(&alloc::vec![0; sizes[1]]);
        assert_eq!(peer.receive(&request(3, eap::TLS, &last)), Err(crate::Error::Malformed), "{pieces}");
    }
    // A later piece saying another length.
    let mut peer = Peer::new(good(), random);
    start(&mut peer);
    let mut first = alloc::vec![eap::FLAG_LENGTH | eap::FLAG_MORE];
    first.extend_from_slice(&1000u32.to_be_bytes());
    first.extend_from_slice(&[0; 10]);
    response(peer.receive(&request(2, eap::TLS, &first)));
    let mut second = alloc::vec![eap::FLAG_LENGTH | eap::FLAG_MORE];
    second.extend_from_slice(&999u32.to_be_bytes());
    assert_eq!(peer.receive(&request(3, eap::TLS, &second)), Err(crate::Error::Malformed));
    // Too many pieces, each tiny.
    let mut peer = Peer::new(good(), random);
    start(&mut peer);
    let mut refused = None;
    for n in 0..=eap::FRAGMENTS_MAX + 1 {
        match peer.receive(&request(2 + n as u8, eap::TLS, &[eap::FLAG_MORE, 1])) {
            Ok(_) => {}
            Err(error) => {
                refused = Some((n, error));
                break;
            }
        }
    }
    assert_eq!(refused, Some((eap::FRAGMENTS_MAX, crate::Error::Malformed)));
    // Pieces without a length, each large, past MESSAGE_MAX in all.
    let mut peer = Peer::new(good(), random);
    start(&mut peer);
    let piece = [&[eap::FLAG_MORE][..], &[0; 30_000]].concat();
    assert!(peer.receive(&request(2, eap::TLS, &piece)).is_ok());
    assert!(peer.receive(&request(3, eap::TLS, &piece)).is_ok());
    assert_eq!(peer.receive(&request(4, eap::TLS, &piece)), Err(crate::Error::Malformed), "past MESSAGE_MAX");
}

#[test]
fn a_request_again_is_answered_as_before() {
    // The server did not hear the answer and asks again, the same
    // identifier: the same answer - not a new TLS start (a new
    // ClientHello, another random).
    let mut peer = Peer::new(good(), random);
    let start = request(7, eap::TLS, &[eap::FLAG_START]);
    let first = response(peer.receive(&start));
    let again = response(peer.receive(&start));
    assert_eq!(first, again);
    // A new identifier is a new request.
    let next = response(peer.receive(&request(8, eap::TLS, &[0])));
    assert_ne!(next.3, first.3, "the ClientHello's next piece");
}

#[test]
fn settings_that_pin_nothing() {
    assert!(good().is_pinned());
    let mut no_ca = good();
    no_ca.ca.clear();
    assert!(!no_ca.is_pinned());
    let mut bad_ca = good();
    bad_ca.ca = alloc::vec![alloc::vec![0x30, 0x00]];
    assert!(!bad_ca.is_pinned());
    let mut no_name = good();
    no_name.server_name.clear();
    assert!(!no_name.is_pinned());
    let mut odd_name = good();
    odd_name.server_name = String::from("radius taaj");
    assert!(!odd_name.is_pinned());
    let mut no_identity = good();
    no_identity.identity.clear();
    assert!(!no_identity.is_pinned());
}

#[test]
fn every_why_says_something() {
    for why in [Why::NoAnswer, Why::Unfinished, Why::Method, Why::ServerCa, Why::ServerName, Why::Tls(45), Why::ServerSaid(116), Why::ServerSaid(42), Why::ServerSaid(80), Why::Refused, Why::Certificate, Why::Internal] {
        assert!(why.describe().len() > 20, "{why:?}");
    }
    assert!(Why::ServerCa.describe().contains("CA pinned"));
    assert!(Why::ServerName.describe().contains("server name pinned"));
    assert_ne!(Why::ServerSaid(42).describe(), Why::ServerSaid(80).describe());
}

// The station against the simulated Enterprise access point.

const STA: Mac = [0x02, 0x54, 0x61, 0x61, 0x4a, 0x01];
const BSSID: Mac = [0x02, 0x54, 0x61, 0x61, 0x4a, 0xa5];
const SSID: &[u8] = b"TheTaaJ-eap";

fn setup() -> (Station, SimRadio) {
    let ap = AccessPoint::enterprise(SSID, eap_test::server(WALL), 9, BSSID, random).unwrap();
    (Station::new(STA, random), SimRadio::new(STA, ap, clock))
}

fn settle(station: &mut Station, radio: &mut SimRadio, limit: u64) {
    let end = clock() + limit;
    loop {
        station.run(radio, clock());
        if station.is_settled() || clock() >= end {
            break;
        }
        NOW.with(|now| now.set(now.get() + 10));
    }
}

#[test]
fn the_station_joins_an_enterprise_network() {
    let (mut station, mut radio) = setup();
    station.scan(clock()).unwrap();
    settle(&mut station, &mut radio, 10_000);
    assert_eq!(station.networks()[0].security(), "WPA2-Enterprise");
    station.join_enterprise(SSID, good(), clock()).unwrap();
    settle(&mut station, &mut radio, 30_000);
    assert_eq!((station.phase(), station.failure()), (Phase::Connected, None));
    assert!(station.is_enterprise());
    assert!(radio.access_point().is_connected(STA));
    // 802.1X-SHA256 (AKM 5) chosen over AKM 1, with management frame
    // protection.
    assert_eq!(radio.access_point().last_akm(), Some(crate::keys::Akm::Ieee8021xSha256));
    assert!(station.is_protected());
    let counters = radio.access_point().counters();
    assert_eq!((counters.eap_succeeded, counters.eap_failed, counters.joined), (1, 0, 1));
    let (identity, certificate) = radio.access_point().last_eap().unwrap();
    assert_eq!((identity.as_slice(), certificate.as_slice()), (IDENTITY, &certs("ed-client.der")[..]));
    // Not roamed (EAP again, or PMKSA caching: not done).
    let other = crate::station::Network { bssid: [2, 0, 0, 0, 0, 9], ..station.network().unwrap().clone() };
    assert_eq!(station.roam(&other, clock()), Err(crate::Error::Unsupported));
    // Data through CCMP: DHCP's discover answered.
    let mut message = [0u8; net::dhcp::MESSAGE_MAX];
    let n = net::dhcp::discover(&mut message, STA, 0x1234);
    let ip = crate::sim::ipv4(17, [0; 4], [255; 4], &crate::sim::udp(68, 67, [0; 4], [255; 4], &message[..n]));
    station.send_ethernet(&[&[0xff; 6][..], &STA, &0x0800u16.to_be_bytes(), &ip].concat()).unwrap();
    let mut offered = false;
    for _ in 0..10 {
        station.run(&mut radio, clock());
        offered |= station.take_ethernet().is_some();
        NOW.with(|now| now.set(now.get() + 10));
    }
    assert!(offered, "DHCP answered over the Enterprise network");
}

#[test]
fn the_station_refuses_what_is_not_pinned_or_not_given() {
    for (settings, why) in [
        (enterprise(eap_test::OTHER_CA, eap_test::SERVER_NAME, true), Why::ServerCa),
        (enterprise(eap_test::CA, "radius.elsewhere.test", true), Why::ServerName),
        (enterprise(eap_test::CA, eap_test::SERVER_NAME, false), Why::ServerSaid(116)),
    ] {
        let (mut station, mut radio) = setup();
        station.join_enterprise(SSID, settings, clock()).unwrap();
        settle(&mut station, &mut radio, 30_000);
        assert_eq!(station.failure(), Some(Failure::Eap(why)), "{why:?}");
        assert!(!station.is_connected() && !radio.access_point().is_connected(STA));
        // Run on: the access point's EAP-Failure and deauthentication
        // change nothing.
        settle(&mut station, &mut radio, 1000);
        assert_eq!(station.failure(), Some(Failure::Eap(why)));
    }
    // No CA, no name: refused before anything is sent.
    let (mut station, _) = setup();
    let mut no_ca = good();
    no_ca.ca.clear();
    assert_eq!(station.join_enterprise(SSID, no_ca, clock()), Err(Failure::NotPinned));
    let mut no_name = good();
    no_name.server_name.clear();
    assert_eq!(station.join_enterprise(SSID, no_name, clock()), Err(Failure::NotPinned));
    assert_eq!(station.join_enterprise(b"", good(), clock()), Err(Failure::NotFound));
    assert!(station.take_out().is_none(), "nothing sent");
    assert!(Failure::NotPinned.describe().contains("CA certificate"));
}

#[test]
fn enterprise_and_personal_are_not_mixed_up() {
    // A passphrase for the Enterprise network.
    let (mut station, mut radio) = setup();
    station.join(SSID, b"correct horse battery", clock()).unwrap();
    settle(&mut station, &mut radio, 10_000);
    assert_eq!(station.failure(), Some(Failure::Enterprise));
    // Enterprise settings for a WPA2-Personal network.
    let ap = AccessPoint::new(b"TheTaaJ-sim", b"correct horse battery", 6, [2, 0x54, 0x61, 0x61, 0x4a, 0xa0], random).unwrap();
    let mut radio = SimRadio::new(STA, ap, clock);
    station.join_enterprise(b"TheTaaJ-sim", good(), clock()).unwrap();
    settle(&mut station, &mut radio, 10_000);
    assert_eq!(station.failure(), Some(Failure::NotEnterprise));
    for failure in [Failure::Enterprise, Failure::NotEnterprise, Failure::Eap(Why::Refused)] {
        assert!(!failure.describe().is_empty());
    }
}

#[test]
fn a_network_that_never_starts_eap() {
    // An Enterprise access point with no EAP server: EAPOL-Start sent
    // three times, then the join given up - said so.
    let mut ap = AccessPoint::enterprise(SSID, eap_test::server(WALL), 9, BSSID, random).unwrap();
    ap = ap.without_eap();
    let mut radio = SimRadio::new(STA, ap, clock);
    let mut station = Station::new(STA, random);
    station.join_enterprise(SSID, good(), clock()).unwrap();
    let started = clock();
    settle(&mut station, &mut radio, 60_000);
    assert_eq!(station.failure(), Some(Failure::Eap(Why::NoAnswer)));
    assert!(clock() - started >= eap::EAP_WAIT, "given up after EAP_WAIT");
    assert_eq!(radio.access_point().counters().eap_starts, u64::from(eap::STARTS));
}

#[test]
fn msk_is_wiped_and_never_shown() {
    let msk = Msk::new([7; eap::MSK]);
    assert_eq!(msk, Msk::new([7; eap::MSK]));
    let mut other = [7; eap::MSK];
    other[eap::MSK - 1] = 8;
    assert_ne!(msk, Msk::new(other), "the second half compared too");
    assert_eq!(msk.pmk(), [7; 32]);
    assert_eq!(alloc::format!("{msk:?}"), "Msk(not shown)");
}

/// Credentials whose key cannot sign (the keyring locked, or refusing),
/// or whose certificate and key do not go together.
struct Broken(bool);

struct NoSignature;

impl tls::Signer for NoSignature {
    fn scheme(&self) -> u16 {
        tls::scheme::ED25519
    }

    fn sign(&mut self, _: &[u8]) -> Option<Vec<u8>> {
        None
    }
}

impl Credentials for Broken {
    fn identity(&mut self) -> Option<tls::ClientIdentity> {
        let chain = alloc::vec![certs(if self.0 { "ed-client.der" } else { "ec-client.der" }), certs("intermediate.der")];
        Some(tls::ClientIdentity { chain, signer: Box::new(NoSignature) })
    }

    fn now(&self) -> i64 {
        WALL
    }
}

#[test]
fn a_key_that_cannot_be_used() {
    for refusing in [true, false] {
        let settings = Enterprise { credentials: Box::new(Broken(refusing)), ..good() };
        let (peer_end, _) = refused(settings, true);
        assert_eq!(peer_end, Some(Step::Failed(Why::Certificate, None)), "refusing {refusing}");
    }
}

#[test]
fn a_server_certificate_out_of_its_years() {
    // The station's clock in 2050: the server's certificate has expired.
    struct Late;
    impl Credentials for Late {
        fn identity(&mut self) -> Option<tls::ClientIdentity> {
            None
        }
        fn now(&self) -> i64 {
            2_524_608_000
        }
    }
    let (peer_end, _) = refused(Enterprise { credentials: Box::new(Late), ..good() }, true);
    assert_eq!(peer_end, Some(Step::Failed(Why::Tls(45), None)));
}

#[test]
fn what_the_server_drops_or_ends_on() {
    let mut server = Server::new(eap_test::server(WALL), random);
    let server::Step::Send(identity) = server.start() else { panic!() };
    let id = Packet::parse(eap::parse_eapol(&identity).unwrap().1).unwrap().id;
    let answer = |id: u8, kind: u8, data: &[u8]| eap::eapol(eap::EAPOL_PACKET, &eap::packet(eap::RESPONSE, id, Some(kind), data));
    // Another identifier; a request; EAPOL-Key; EAP-TLS before its start.
    assert_eq!(server.receive(&answer(id.wrapping_add(1), eap::IDENTITY, IDENTITY)), Err(crate::Error::Unexpected));
    assert_eq!(server.receive(&request(id, eap::IDENTITY, b"")), Err(crate::Error::Unexpected));
    assert_eq!(server.receive(&eap::eapol(eap::EAPOL_KEY, &[0; 8])), Err(crate::Error::Unexpected));
    assert_eq!(server.receive(&answer(id, eap::TLS, &[0])), Err(crate::Error::Unexpected));
    // A Nak: the station does not do EAP-TLS - Failure.
    assert!(matches!(server.receive(&answer(id, eap::NAK, &[4])), Ok(server::Step::Failure(_))));
}

#[test]
fn eap_frames_the_station_drops() {
    let (mut station, mut radio) = setup();
    station.join_enterprise(SSID, good(), clock()).unwrap();
    settle(&mut station, &mut radio, 30_000);
    assert!(station.is_connected());
    let before = station.counters().dropped;
    // An EAP request after the network is joined: there is no EAP any
    // more - dropped, counted.
    let eapol = request(9, eap::IDENTITY, b"again?");
    let ethernet = [&STA[..], &BSSID, &crate::eapol::ETHERTYPE.to_be_bytes(), &eapol].concat();
    let frame = crate::llc::to_station(&ethernet, BSSID, None, 77).unwrap();
    station.receive(&frame, crate::station::Rx { channel: 9, signal: -40 }, clock());
    assert_eq!(station.counters().dropped, before + 1);
    assert!(station.is_connected());
    assert_eq!(radio.access_point().security().name(), "WPA2/WPA3-Enterprise (EAP-TLS)");
}

#[test]
fn certificate_files_der_and_pem() {
    let (root, intermediate) = (certs("root.der"), certs("intermediate.der"));
    assert_eq!(eap::certificates(&root), Some(alloc::vec![root.clone()]));
    let both = [&root[..], &intermediate].concat();
    assert_eq!(eap::certificates(&both), Some(alloc::vec![root.clone(), intermediate.clone()]));
    // PEM, as openssl writes it (and text around it, as its -text puts).
    let pem = certs("ec-client-chain.pem");
    let read = eap::certificates(&pem).unwrap();
    assert_eq!(read.len(), 2);
    assert_eq!(read[0], certs("ec-client.der"));
    let with_text = [&b"subject=CN = x\n"[..], &pem, b"\ntrailing\n"].concat();
    assert_eq!(eap::certificates(&with_text), Some(read));
    // What does not read.
    let cut = &root[..root.len() - 1];
    for bad in [&b""[..], cut, &[0x31, 0], &[0x30], &[0x30, 0x84, 0, 0, 0, 1], &[0x30, 0x82, 1], b"-----BEGIN CERTIFICATE-----\nAAAA\n", b"-----BEGIN CERTIFICATE-----\nA*AA\n-----END CERTIFICATE-----", b"-----BEGIN CERTIFICATE-----\nAA=A\n-----END CERTIFICATE-----", b"-----BEGIN CERTIFICATE-----\nAAA\n-----END CERTIFICATE-----", b"-----BEGIN CERTIFICATE-----\nA===\n-----END CERTIFICATE-----", b"-----BEGIN CERTIFICATE-----\n\n-----END CERTIFICATE-----"] {
        assert_eq!(eap::certificates(bad), None, "{bad:?}");
    }
    assert_eq!(eap::certificates(&[0x30, 0x81, 1, 7]), Some(alloc::vec![alloc::vec![0x30, 0x81, 1, 7]]));
    assert_eq!(eap::certificates(b"-----BEGIN CERTIFICATE-----\nAAE=\n-----END CERTIFICATE-----"), Some(alloc::vec![alloc::vec![0, 1]]));
    assert_eq!(eap::certificates(&[0x30, 0].repeat(9)), None, "more than 8");
    assert_eq!(eap::certificates(&[0x30, 0].repeat(8)).map(|c| c.len()), Some(8));
}

/// k218-eap-2: the peer and the server until one ends, from the frame
/// `to_peer` on - `run`'s loop, for a test that has done its own steps
/// first.
fn finish(peer: &mut Peer, server: &mut Server, mut to_peer: Vec<u8>) -> Option<Step> {
    for _ in 0..200 {
        let answer = match peer.receive(&to_peer) {
            Ok(Step::Send(frame)) => frame,
            Ok(step) => return Some(step),
            Err(error) => panic!("the peer dropped a frame: {error:?}"),
        };
        match server.receive(&answer) {
            Ok(server::Step::Send(frame)) => to_peer = frame,
            Ok(server::Step::Success(_, frame)) => return peer.receive(&frame).ok(),
            Ok(server::Step::Failure(frame)) => return peer.receive(&frame).ok(),
            Err(error) => panic!("the server dropped a frame: {error:?}"),
        }
    }
    panic!("no end");
}

/// A spoofed first piece: L says 1000 bytes, M more to come.
fn spoofed_piece(id: u8) -> Vec<u8> {
    let mut data = alloc::vec![eap::FLAG_LENGTH | eap::FLAG_MORE];
    data.extend_from_slice(&1000u32.to_be_bytes());
    data.extend_from_slice(&[0x16; 10]);
    request(id, eap::TLS, &data)
}

/// k218-eap-2: one spoofed fragment - taken, then the server's own
/// first piece refused for its other length - does not spoil the join:
/// the refused piece forgets what had come, and the server's piece sent
/// again (its answer never came) is taken, and the join ends in Success.
#[test]
fn one_spoofed_fragment_does_not_spoil_the_join() {
    let mut peer = Peer::new(good(), random);
    let mut server = Server::new(eap_test::server(WALL), random);
    let server::Step::Send(mut to_peer) = server.start() else { panic!() };
    for _ in 0..200 {
        let (_, body) = eap::parse_eapol(&to_peer).unwrap();
        let packet = Packet::parse(body).unwrap();
        // The server's first flight, not an acknowledgement of ours.
        if packet.kind == Some(eap::TLS) && packet.data.len() > 1 && packet.data[0] & eap::FLAG_START == 0 {
            let spoofed = spoofed_piece(packet.id.wrapping_add(100));
            assert_eq!(response(peer.receive(&spoofed)).3, alloc::vec![0], "a spoofed piece taken: it cannot be told");
            assert_eq!(peer.receive(&to_peer), Err(crate::Error::Malformed), "the server's piece, of another length");
            let end = finish(&mut peer, &mut server, to_peer);
            assert!(matches!(end, Some(Step::Success(_))), "{end:?}");
            return;
        }
        let Ok(Step::Send(answer)) = peer.receive(&to_peer) else { panic!() };
        let Ok(server::Step::Send(next)) = server.receive(&answer) else { panic!() };
        to_peer = next;
    }
    panic!("no flight");
}

/// k218-eap-2: a new EAP-TLS Start forgets the pieces of the exchange
/// before it - one spoofed piece before the server's start spoils
/// nothing.
#[test]
fn a_new_start_forgets_what_came_before() {
    let mut peer = Peer::new(good(), random);
    let mut server = Server::new(eap_test::server(WALL), random);
    let server::Step::Send(mut to_peer) = server.start() else { panic!() };
    // The identity, answered; the server's start comes next.
    let Ok(Step::Send(answer)) = peer.receive(&to_peer) else { panic!() };
    let Ok(server::Step::Send(next)) = server.receive(&answer) else { panic!() };
    to_peer = next;
    let id = Packet::parse(eap::parse_eapol(&to_peer).unwrap().1).unwrap().id;
    // A spoofed start of its own, and a spoofed first piece after it.
    response(peer.receive(&request(id.wrapping_add(50), eap::TLS, &[eap::FLAG_START])));
    assert_eq!(response(peer.receive(&spoofed_piece(id.wrapping_add(51)))).3, alloc::vec![0]);
    let end = finish(&mut peer, &mut server, to_peer);
    assert!(matches!(end, Some(Step::Success(_))), "{end:?}");
}

std::thread_local! {
    /// What `FakeTls` does: 0 internal_error, 1 internal_error from a
    /// signer's refusal, 2 connected with a commitment that is not 0x00.
    static FAKE: Cell<u8> = const { Cell::new(0) };
}

/// A TLS client that ends as `FAKE` says, for what the real one cannot
/// easily be made to do.
struct FakeTls;

impl eap::Tls for FakeTls {
    fn receive(&mut self, _: &[u8]) -> Result<(), tls::Error> {
        match FAKE.with(Cell::get) {
            0 | 1 => Err(tls::Error::Sent(tls::Alert::InternalError)),
            _ => Ok(()),
        }
    }

    fn take_output(&mut self) -> Vec<u8> {
        alloc::vec![22, 3, 3, 0, 1, 1]
    }

    fn is_connected(&self) -> bool {
        FAKE.with(Cell::get) == 2
    }

    fn read(&mut self, out: &mut [u8]) -> usize {
        out[0] = 5;
        1
    }

    fn eap_tls_key_material(&self) -> Result<[u8; 128], tls::Error> {
        Ok([9; 128])
    }

    fn signer_refused(&self) -> bool {
        FAKE.with(Cell::get) == 1
    }

    fn write(&mut self, _: &[u8]) -> Result<(), tls::Error> {
        Ok(())
    }

    fn export(&self, _: &[u8], _: &[u8], out: &mut [u8]) -> Result<(), tls::Error> {
        out.fill(9);
        Ok(())
    }
}

fn fake(_: tls::ClientConfig, _: Option<tls::ClientIdentity>) -> Option<Box<dyn eap::Tls>> {
    Some(Box::new(FakeTls))
}

/// k218-eap-2: an internal_error of TLS's own is not said as the client
/// certificate's key (`Why::Internal`); one its signer caused is
/// (`Why::Certificate`); and a commitment that is not EAP-TLS 1.3's
/// ends TLS - a Failure after it is the method's, an EAP-TLS piece
/// after it dropped.
#[test]
fn tls_failures_said_for_what_they_are() {
    for (mode, why) in [(0, Why::Internal), (1, Why::Certificate), (2, Why::Tls(10))] {
        FAKE.with(|fake| fake.set(mode));
        let mut peer = Peer::new(Enterprise { connect: fake, ..good() }, random);
        response(peer.receive(&request(1, eap::TLS, &[eap::FLAG_START])));
        let Ok(Step::Failed(said, Some(_))) = peer.receive(&request(2, eap::TLS, &[0, 22, 3, 3])) else { panic!("mode {mode}") };
        assert_eq!(said, why, "mode {mode}");
        let failure = eap::eapol(eap::EAPOL_PACKET, &eap::packet(eap::FAILURE, 3, None, &[]));
        assert_eq!(peer.receive(&failure), Ok(Step::Failed(Why::Method, None)), "mode {mode}: no TLS kept");
        assert_eq!(peer.receive(&request(4, eap::TLS, &[0, 22])), Err(crate::Error::Unexpected), "mode {mode}");
    }
    assert_ne!(Why::Internal.describe(), Why::Certificate.describe());
}

/// k218-eap-2: Ann's P-256 certificate (under the test ECDSA root), its
/// key the committed test scalar.
struct AnnP256;

impl Credentials for AnnP256 {
    fn identity(&mut self) -> Option<tls::ClientIdentity> {
        let scalar: [u8; 32] = certs("ec-client.scalar").try_into().unwrap();
        let chain = eap::certificates(&certs("ec-client-chain.pem")).unwrap();
        Some(tls::ClientIdentity { chain, signer: Box::new(tls::KeySigner::<Ours>::new(tls::ServerKey::EcdsaP256(scalar))) })
    }

    fn now(&self) -> i64 {
        WALL
    }
}

/// k218-eap-2: a station with a P-256 client certificate - signing its
/// CertificateVerify by ECDSA - joins as one with an Ed25519 one; the
/// committed scalar is the certificate's key.
#[test]
fn a_p256_client_certificate_joins() {
    let mut peer = Peer::new(Enterprise { credentials: Box::new(AnnP256), ..good() }, random);
    let mut server = Server::new(eap_test::server(WALL), random);
    let (peer_end, server_end, _) = run(&mut peer, &mut server);
    let Some(Step::Success(peer_msk)) = peer_end else { panic!("{peer_end:?}") };
    let Some(server::Step::Success(server_msk, _)) = server_end else { panic!("{server_end:?}") };
    assert_eq!(peer_msk, server_msk);
    assert_eq!(server.client_certificate.as_deref(), Some(&certs("ec-client.der")[..]));
}

/// k218-auth-1: after EAP-Success the peer is ready for the network's
/// reauthentication - a new Request/Identity is answered with the
/// identity, even with the identifier of the last request answered (not
/// that answer sent again), and a second EAP-Success is not believed.
#[test]
fn after_success_a_new_exchange_is_answered_afresh() {
    let mut peer = Peer::new(good(), random);
    let mut server = Server::new(eap_test::server(WALL), random);
    let server::Step::Send(mut to_peer) = server.start() else { panic!() };
    let mut last_id;
    let success = loop {
        last_id = Packet::parse(eap::parse_eapol(&to_peer).unwrap().1).unwrap().id;
        let Ok(Step::Send(answer)) = peer.receive(&to_peer) else { panic!() };
        match server.receive(&answer) {
            Ok(server::Step::Send(frame)) => to_peer = frame,
            Ok(server::Step::Success(_, frame)) => break frame,
            other => panic!("{other:?}"),
        }
    };
    assert!(matches!(peer.receive(&success), Ok(Step::Success(_))));
    assert!(peer.receive(&success).is_err(), "a second success");
    let (code, id, kind, data) = response(peer.receive(&request(last_id, eap::IDENTITY, b"")));
    assert_eq!((code, id, kind, data.as_slice()), (eap::RESPONSE, last_id, Some(eap::IDENTITY), IDENTITY));
    // And the whole exchange again, to a second MSK.
    let mut server = Server::new(eap_test::server(WALL), random);
    let (peer_end, server_end, _) = run(&mut peer, &mut server);
    let (Some(Step::Success(one)), Some(server::Step::Success(two, _))) = (peer_end, server_end) else { panic!() };
    assert_eq!(one, two);
}
