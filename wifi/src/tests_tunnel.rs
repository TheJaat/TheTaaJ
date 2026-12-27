//! PEAP and EAP-TTLS end to end (k218-auth-1): the EAP peer against the
//! simulated network's server, TLS 1.3 underneath - both ends' MSKs, the
//! password asked for only once the server was checked, never in a frame,
//! refused for the wrong CA, name or password, and methods not set
//! answered Nak.

use crate::eap::server::{self, Server};
use crate::eap::{self, Credentials, Enterprise, Method, Password, Peer, Step, Why};
use crate::sim::eap_test;
use crate::tests_eap::{random, run, WALL};
use crate::tunnel;
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::Cell;
use crypto::Ours;

/// A password user: no certificate; the password given when asked, and
/// how many times it was.
struct Bob {
    password: Vec<u8>,
    asked: Rc<Cell<usize>>,
}

impl Credentials for Bob {
    fn identity(&mut self) -> Option<tls::ClientIdentity> {
        panic!("PEAP and TTLS ask for no client certificate");
    }

    fn now(&self) -> i64 {
        WALL
    }

    fn password(&mut self) -> Option<Password> {
        self.asked.set(self.asked.get() + 1);
        (!self.password.is_empty()).then(|| Password::new(self.password.clone()))
    }
}

fn settings(method: Method, ca: &[u8], name: &str, password: &[u8]) -> (Enterprise, Rc<Cell<usize>>) {
    let asked = Rc::new(Cell::new(0));
    let enterprise = Enterprise {
        identity: eap_test::USER.to_vec(),
        ca: alloc::vec![ca.to_vec()],
        server_name: String::from(name),
        credentials: Box::new(Bob { password: password.to_vec(), asked: asked.clone() }),
        connect: eap::connect::<Ours>,
        method,
    };
    (enterprise, asked)
}

const METHODS: [Method; 3] = [Method::Peap, Method::TtlsPap, Method::TtlsMschapv2];

/// Every frame between them, as the air would carry it, and how each
/// ended.
fn exchange(peer: &mut Peer, server: &mut Server) -> (Option<Step>, Option<server::Step>, Vec<Vec<u8>>) {
    let mut frames = Vec::new();
    let mut to_peer = match server.start() {
        server::Step::Send(frame) => frame,
        other => return (None, Some(other), frames),
    };
    for _ in 0..200 {
        frames.push(to_peer.clone());
        let answer = match peer.receive(&to_peer) {
            Ok(Step::Send(frame)) => frame,
            Ok(Step::Failed(why, frame)) => {
                let last = frame.map(|frame| {
                    frames.push(frame.clone());
                    server.receive(&frame)
                });
                return (Some(Step::Failed(why, None)), last.and_then(Result::ok), frames);
            }
            Ok(step) => return (Some(step), None, frames),
            Err(error) => panic!("the peer dropped a frame: {error:?}"),
        };
        frames.push(answer.clone());
        match server.receive(&answer) {
            Ok(server::Step::Send(frame)) => to_peer = frame,
            Ok(server::Step::Success(msk, frame)) => {
                frames.push(frame.clone());
                return (peer.receive(&frame).ok(), Some(server::Step::Success(msk, Vec::new())), frames);
            }
            Ok(server::Step::Failure(frame)) => {
                frames.push(frame.clone());
                return (peer.receive(&frame).ok(), Some(server::Step::Failure(Vec::new())), frames);
            }
            Err(error) => panic!("the server dropped a frame: {error:?}"),
        }
    }
    panic!("no end");
}

fn contains(frames: &[Vec<u8>], needle: &[u8]) -> bool {
    frames.iter().any(|frame| frame.windows(needle.len()).any(|w| w == needle))
}

#[test]
fn each_method_gives_both_sides_one_msk() {
    let mut msks = Vec::new();
    for method in METHODS {
        let (made, asked) = settings(method, eap_test::CA, eap_test::SERVER_NAME, eap_test::PASSWORD);
        let mut peer = Peer::new(made, random);
        let mut server = Server::new(eap_test::password_server(WALL), random);
        let (peer_end, server_end, frames) = exchange(&mut peer, &mut server);
        let Some(Step::Success(peer_msk)) = peer_end else { panic!("{method:?}: {peer_end:?} {:?}", server.log) };
        let Some(server::Step::Success(server_msk, _)) = server_end else { panic!("{method:?}: {server_end:?}") };
        assert_eq!(peer_msk, server_msk, "{method:?}");
        assert_eq!(asked.get(), 1, "{method:?}: the password asked for once");
        assert!(peer.password_sent());
        // Neither the password nor its NT hash is in any frame on the air.
        assert!(!contains(&frames, eap_test::PASSWORD), "{method:?}");
        assert!(!contains(&frames, &crypto::legacy::mschapv2::nt_password_hash(eap_test::PASSWORD)), "{method:?}");
        let log = server.log.join("\n");
        assert!(log.contains("the tunnel is up"), "{log}");
        assert!(log.contains("inner identity bob@taaj.test"), "{log}");
        assert!(log.contains(if method == Method::TtlsPap { "PAP password checked for bob@taaj.test" } else { "MS-CHAPv2 answer checked for bob@taaj.test" }), "{log}");
        // TTLS came by a Nak to PEAP, which the server offers first.
        assert_eq!(log.contains("TTLS started"), method != Method::Peap, "{log}");
        assert!(!log.contains(core::str::from_utf8(eap_test::PASSWORD).unwrap()));
        msks.push(peer_msk.pmk());
    }
    assert_ne!(msks[0], msks[1]);
}

/// A server not the one pinned - another CA, another name - never has the
/// password asked for, let alone sent: TLS ends first, and the server's
/// log has nothing from inside.
#[test]
fn no_password_for_a_server_not_pinned() {
    for method in METHODS {
        for (ca, name, why) in [(eap_test::OTHER_CA, eap_test::SERVER_NAME, Why::ServerCa), (eap_test::CA, "other.test", Why::ServerName)] {
            let (made, asked) = settings(method, ca, name, eap_test::PASSWORD);
            let mut peer = Peer::new(made, random);
            let mut server = Server::new(eap_test::password_server(WALL), random);
            let (peer_end, server_end, frames) = exchange(&mut peer, &mut server);
            assert_eq!(peer_end, Some(Step::Failed(why, None)), "{method:?}");
            assert!(matches!(server_end, Some(server::Step::Failure(_))), "{method:?}: {server_end:?}");
            assert_eq!(asked.get(), 0, "{method:?}: the password was asked for");
            assert!(!peer.password_sent());
            assert!(!contains(&frames, eap_test::PASSWORD));
            let log = server.log.join("\n");
            assert!(log.contains("TLS refused by the peer"), "{log}");
            assert!(!log.contains("tunnel is up") && !log.contains("inner identity"), "{log}");
        }
    }
}

#[test]
fn a_wrong_password_is_said_as_one() {
    for method in METHODS {
        let (made, asked) = settings(method, eap_test::CA, eap_test::SERVER_NAME, b"not-the-password");
        let mut peer = Peer::new(made, random);
        let mut server = Server::new(eap_test::password_server(WALL), random);
        let (peer_end, server_end, _) = exchange(&mut peer, &mut server);
        assert_eq!(peer_end, Some(Step::Failed(Why::Password, None)), "{method:?}");
        assert!(matches!(server_end, Some(server::Step::Failure(_))));
        assert_eq!(asked.get(), 1);
        assert!(server.log.join("\n").contains("wrong for bob@taaj.test"), "{:?}", server.log);
    }
    // And none at all: the join ends at the tunnel, nothing sent.
    for method in METHODS {
        let (made, _) = settings(method, eap_test::CA, eap_test::SERVER_NAME, b"");
        let mut peer = Peer::new(made, random);
        let mut server = Server::new(eap_test::password_server(WALL), random);
        let (peer_end, _, _) = exchange(&mut peer, &mut server);
        assert_eq!(peer_end, Some(Step::Failed(Why::NoPassword, None)), "{method:?}");
        assert!(!peer.password_sent());
    }
}

/// A method not set is answered Nak, never done: EAP-MSCHAPv2 asked in the
/// clear has no answer from the password; a server of EAP-TLS alone ends
/// the exchange.
#[test]
fn methods_not_set_are_answered_nak() {
    let (made, asked) = settings(Method::Peap, eap_test::CA, eap_test::SERVER_NAME, eap_test::PASSWORD);
    let mut peer = Peer::new(made, random);
    let identity = eap::eapol(eap::EAPOL_PACKET, &eap::packet(eap::REQUEST, 1, Some(eap::IDENTITY), &[]));
    assert!(matches!(peer.receive(&identity), Ok(Step::Send(_))));
    let challenge = [&[tunnel::CHALLENGE, 7, 0, 25, 16][..], &[5; 16], b"evil"].concat();
    let clear = eap::eapol(eap::EAPOL_PACKET, &eap::packet(eap::REQUEST, 2, Some(tunnel::MSCHAPV2), &challenge));
    let Ok(Step::Send(nak)) = peer.receive(&clear) else { panic!() };
    assert_eq!(nak, eap::eapol(eap::EAPOL_PACKET, &eap::packet(eap::RESPONSE, 2, Some(eap::NAK), &[tunnel::PEAP])));
    // EAP-TLS asked of a PEAP peer: Nak as well. GTC (6): the same.
    for (id, kind) in [(3, eap::TLS), (4, 6)] {
        let Ok(Step::Send(nak)) = peer.receive(&eap::eapol(eap::EAPOL_PACKET, &eap::packet(eap::REQUEST, id, Some(kind), &[eap::FLAG_START]))) else { panic!() };
        assert_eq!(nak, eap::eapol(eap::EAPOL_PACKET, &eap::packet(eap::RESPONSE, id, Some(eap::NAK), &[tunnel::PEAP])));
    }
    assert_eq!(asked.get(), 0);
    // A server of EAP-TLS alone: the Nak ends it, the method's failure.
    let (made, asked) = settings(Method::TtlsPap, eap_test::CA, eap_test::SERVER_NAME, eap_test::PASSWORD);
    let mut peer = Peer::new(made, random);
    let mut server = Server::new(eap_test::server(WALL), random);
    let (peer_end, server_end, _) = run(&mut peer, &mut server);
    assert_eq!(peer_end, Some(Step::Failed(Why::Method, None)));
    assert!(matches!(server_end, Some(server::Step::Failure(_))));
    assert_eq!(asked.get(), 0);
}

/// EAP-Success is clear text: believed only once the inner method is done.
#[test]
fn success_before_the_inner_method_is_not_believed() {
    let success = eap::eapol(eap::EAPOL_PACKET, &eap::packet(eap::SUCCESS, 9, None, &[]));
    for method in METHODS {
        let (made, _) = settings(method, eap_test::CA, eap_test::SERVER_NAME, eap_test::PASSWORD);
        let mut peer = Peer::new(made, random);
        let mut server = Server::new(eap_test::password_server(WALL), random);
        let mut to_peer = match server.start() {
            server::Step::Send(frame) => frame,
            _ => panic!(),
        };
        // Step by step; before each answer, a forged Success is dropped.
        let mut ended = false;
        for _ in 0..40 {
            assert_eq!(peer.receive(&success), Err(crate::Error::Unexpected), "{method:?}");
            let answer = match peer.receive(&to_peer) {
                Ok(Step::Send(frame)) => frame,
                other => panic!("{method:?}: {other:?}"),
            };
            match server.receive(&answer) {
                Ok(server::Step::Send(frame)) => to_peer = frame,
                Ok(server::Step::Success(_, frame)) => {
                    assert!(matches!(peer.receive(&frame), Ok(Step::Success(_))));
                    ended = true;
                    break;
                }
                other => panic!("{method:?}: {other:?}"),
            }
        }
        assert!(ended);
    }
}
