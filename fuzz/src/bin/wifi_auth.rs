//! Enterprise Wi-Fi's PEAP and EAP-TTLS (wifi/src/tunnel.rs, k218-auth-1),
//! and 802.11r's elements (wifi/src/ft.rs). The first byte chooses:
//!   bit 7 set: the rest read by the parsers of what comes over the air -
//!     TTLS's AVPs, PEAP's Result TLV, the MDE and FTE, the FTE's wrapped
//!     GTK and IGTK, and PeerInner's PEAP and TTLS sides given it as the
//!     server's word inside the tunnel;
//!   else its low two bits the method (PEAP, TTLS-PAP, TTLS-MSCHAPv2, and
//!     PEAP again) of a whole exchange between the station's EAP peer and
//!     the access point's server, users table and all, the fuzzer between
//!     them with the steps of `wifi_eap` (0 to the peer, 1 changed, 2 the
//!     fuzzer's own to the peer, 3 to the server, 4 the peer's to the
//!     server, 5 changed, 6 dropped, 7 EAPOL-Start).
//! After both ends succeed, the server starts again (the network's
//! reauthentication) with the same peer, once.
//! Nothing may panic. The peer's frames are EAP responses no longer than
//! a fragment; it ends once at most; a success's MSK is the server's.
#![no_main]
use crypto::Ours;
use std::collections::VecDeque;
use wifi::eap::server::{self, Server};
use wifi::eap::{self, Credentials, Enterprise, Password, Peer, Step};
use wifi::{ft, tunnel};

macro_rules! cert {
    ($name:literal) => {
        include_bytes!(concat!("../../../tls/tests/certs/", $name))
    };
}

/// 2030-01-01, in the test certificates' years.
const NOW: i64 = 1_893_456_000;

fn dice() -> [u8; 32] {
    use std::cell::Cell;
    std::thread_local!(static N: Cell<u8> = const { Cell::new(0) });
    N.with(|n| {
        n.set(n.get().wrapping_add(1));
        [n.get(); 32]
    })
}

struct Bob;

impl Credentials for Bob {
    fn identity(&mut self) -> Option<tls::ClientIdentity> {
        None
    }

    fn now(&self) -> i64 {
        NOW
    }

    fn password(&mut self) -> Option<Password> {
        Some(Password::new(b"taaj-radius-test".to_vec()))
    }
}

/// What comes over the air, read: nothing may panic.
fn parsers(data: &[u8]) {
    let _ = tunnel::avps(data);
    let _ = tunnel::result_of(data);
    let _ = ft::Mde::parse(data);
    if let Ok(fte) = ft::Fte::parse(data) {
        // Written again, it reads the same.
        if let Ok(element) = fte.to_element() {
            assert!(ft::Fte::parse(&element[2..]).is_ok(), "an FTE written does not read");
        }
    }
    let kek = [7u8; 16];
    let _ = ft::read_gtk(&kek, data);
    let _ = ft::read_igtk(&kek, data);
    let mut peer = tunnel::PeerInner::default();
    let _ = peer.ttls(data);
    let mut asked = || Some(Password::new(b"taaj-radius-test".to_vec()));
    let mut peer = tunnel::PeerInner::default();
    for piece in data.split(|&b| b == 0xfe).take(8) {
        let _ = peer.peap(piece, b"bob@taaj.test", &mut asked, [3; 32]);
    }
}

fn changed(mut frame: Vec<u8>, steps: &mut std::slice::Iter<u8>) -> Vec<u8> {
    let (at, xor) = (*steps.next().unwrap_or(&0), *steps.next().unwrap_or(&1));
    if !frame.is_empty() {
        let at = usize::from(at) % frame.len();
        frame[at] ^= xor.max(1);
    }
    frame
}

fn own(steps: &mut std::slice::Iter<u8>) -> Vec<u8> {
    let length = usize::from(*steps.next().unwrap_or(&0));
    steps.by_ref().take(length).copied().collect()
}

fuzz::fuzz_target!(|data: &[u8]| {
    one(data);
});

fn one(data: &[u8]) {
    let Some((&first, data)) = data.split_first() else { return };
    if first & 0x80 != 0 {
        return parsers(data);
    }
    let method = [eap::Method::Peap, eap::Method::TtlsPap, eap::Method::TtlsMschapv2, eap::Method::Peap][usize::from(first & 3)];
    let enterprise = Enterprise { identity: b"bob@taaj.test".to_vec(), ca: vec![cert!("root.der").to_vec()], server_name: String::from("taaj.test"), credentials: Box::new(Bob), connect: eap::connect::<Ours>, method };
    let mut peer = Peer::new(enterprise, dice);
    let users = vec![tunnel::User { identity: b"bob@taaj.test".to_vec(), password: b"taaj-radius-test".to_vec() }];
    let config = server::Config { chain: vec![cert!("leaf.der").to_vec(), cert!("intermediate.der").to_vec()], key: tls::ServerKey::Ed25519(*cert!("leaf.seed")), client_ca: vec![cert!("root.der").to_vec()], now: NOW, required: false, methods: vec![tunnel::PEAP, tunnel::TTLS], users, name: b"taaj.test".to_vec() };
    let mut server = Server::new(config.clone(), dice);
    let (mut to_peer, mut to_server) = (VecDeque::new(), VecDeque::new());
    if let server::Step::Send(frame) = server.start() {
        to_peer.push_back(frame);
    }
    let (peer_ended, mut server_msk) = (std::cell::Cell::new(false), None::<eap::Msk>);
    let peer_msk = std::cell::RefCell::new(None::<eap::Msk>);
    let mut reauthenticated = false;
    let mut steps = data.iter();
    let to_the_peer = |frame: Vec<u8>, peer: &mut Peer, to_server: &mut VecDeque<Vec<u8>>, server_msk: &Option<eap::Msk>| {
        if peer_ended.get() {
            return;
        }
        match peer.receive(&frame) {
            Ok(Step::Send(answer)) => {
                let (kind, body) = eap::parse_eapol(&answer).expect("the peer's frames read");
                assert_eq!(kind, eap::EAPOL_PACKET);
                let packet = eap::Packet::parse(body).expect("the peer's packets read");
                assert_eq!(packet.code, eap::RESPONSE);
                assert!(packet.data.len() <= 5 + eap::FRAGMENT, "a response longer than a fragment");
                to_server.push_back(answer);
            }
            Ok(Step::Success(msk)) => {
                peer_ended.set(true);
                assert_ne!(msk.pmk(), [0; 32]);
                if let Some(theirs) = server_msk {
                    assert_eq!(&msk, theirs, "the peer's MSK is not the server's");
                }
                *peer_msk.borrow_mut() = Some(msk);
            }
            Ok(Step::Failed(_, frame)) => {
                peer_ended.set(true);
                to_server.extend(frame);
            }
            Err(_) => {}
        }
    };
    while let Some(&step) = steps.next() {
        // Both ends succeeded: the network's reauthentication, once - a
        // new server's exchange with the same peer (k218-auth-1).
        if !reauthenticated && server_msk.is_some() && peer_msk.borrow().is_some() {
            reauthenticated = true;
            server = Server::new(config.clone(), dice);
            (server_msk, *peer_msk.borrow_mut()) = (None, None);
            peer_ended.set(false);
            to_peer.clear();
            to_server.clear();
            if let server::Step::Send(frame) = server.start() {
                to_peer.push_back(frame);
            }
        }
        match step & 7 {
            0 | 1 => {
                let Some(frame) = to_peer.pop_front() else { continue };
                let frame = if step & 7 == 1 { changed(frame, &mut steps) } else { frame };
                to_the_peer(frame, &mut peer, &mut to_server, &server_msk);
            }
            2 => to_the_peer(own(&mut steps), &mut peer, &mut to_server, &server_msk),
            3 | 4 | 5 | 7 => {
                let frame = match step & 7 {
                    3 => own(&mut steps),
                    7 => peer.start(),
                    _ => match to_server.pop_front() {
                        Some(frame) if step & 7 == 5 => changed(frame, &mut steps),
                        Some(frame) => frame,
                        None => continue,
                    },
                };
                match server.receive(&frame) {
                    Ok(server::Step::Send(frame)) => to_peer.push_back(frame),
                    Ok(server::Step::Success(msk, frame)) => {
                        if let Some(ours) = peer_msk.borrow().as_ref() {
                            assert_eq!(ours, &msk, "the server's MSK is not the peer's");
                        }
                        server_msk = Some(msk);
                        to_peer.push_back(frame);
                    }
                    Ok(server::Step::Failure(frame)) => to_peer.push_back(frame),
                    Err(_) => {}
                }
            }
            _ => {
                to_peer.pop_front();
            }
        }
    }
}
