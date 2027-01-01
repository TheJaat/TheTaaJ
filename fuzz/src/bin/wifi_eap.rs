//! Enterprise Wi-Fi's EAP (wifi/src/eap.rs, k218-eap-1): the station's
//! EAP peer and the access point's EAP server, EAP-TLS with TLS 1.3 and a
//! client certificate underneath, with the fuzzer between them. What
//! comes over the air before TLS's keys is anyone's. Steps, each's first
//! byte choosing (low three bits):
//!   0  the server's next frame to the peer, as it is;
//!   1  the same with one byte changed: its place, the XOR (two bytes);
//!   2  a frame of the fuzzer's own to the peer: a length byte, bytes;
//!   3  the same to the server;
//!   4  the peer's next frame to the server, as it is;
//!   5  the peer's next frame changed, as 1;
//!   6  the server's next frame dropped;
//!   7  the peer's EAPOL-Start to the server.
//! Nothing may panic. The peer's frames are EAP responses no longer than
//! a fragment and its headers; it ends once at most; a success's MSK is
//! the server's, when the server succeeded.
#![no_main]
use crypto::Ours;
use std::collections::VecDeque;
use wifi::eap::server::{self, Server};
use wifi::eap::{self, Credentials, Enterprise, Peer, Step};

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

struct Ann;

impl Credentials for Ann {
    fn identity(&mut self) -> Option<tls::ClientIdentity> {
        let chain = vec![cert!("ed-client.der").to_vec(), cert!("intermediate.der").to_vec()];
        let signer = Box::new(tls::KeySigner::<Ours>::new(tls::ServerKey::Ed25519(*cert!("ed-client.seed"))));
        Some(tls::ClientIdentity { chain, signer })
    }

    fn now(&self) -> i64 {
        NOW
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
    let enterprise = Enterprise { identity: b"ann@taaj.test".to_vec(), ca: vec![cert!("root.der").to_vec()], server_name: String::from("taaj.test"), credentials: Box::new(Ann), connect: eap::connect::<Ours>, method: eap::Method::Tls };
    let mut peer = Peer::new(enterprise, dice);
    let config = server::Config { chain: vec![cert!("leaf.der").to_vec(), cert!("intermediate.der").to_vec()], key: tls::ServerKey::Ed25519(*cert!("leaf.seed")), client_ca: vec![cert!("root.der").to_vec()], now: NOW, required: true, methods: vec![eap::TLS], users: Vec::new(), name: b"taaj.test".to_vec() };
    let mut server = Server::new(config, dice);
    let (mut to_peer, mut to_server) = (VecDeque::new(), VecDeque::new());
    if let server::Step::Send(frame) = server.start() {
        to_peer.push_back(frame);
    }
    let (mut peer_ended, mut server_msk) = (false, None::<eap::Msk>);
    let peer_msk = std::cell::RefCell::new(None::<eap::Msk>);
    let mut steps = data.iter();
    let mut to_the_peer = |frame: Vec<u8>, peer: &mut Peer, to_server: &mut VecDeque<Vec<u8>>, server_msk: &Option<eap::Msk>| {
        if peer_ended {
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
                peer_ended = true;
                assert_ne!(msk.pmk(), [0; 32]);
                if let Some(theirs) = server_msk {
                    assert_eq!(&msk, theirs, "the peer's MSK is not the server's");
                }
                *peer_msk.borrow_mut() = Some(msk);
            }
            Ok(Step::Failed(_, frame)) => {
                peer_ended = true;
                to_server.extend(frame);
            }
            Err(_) => {}
        }
    };
    while let Some(&step) = steps.next() {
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
});
