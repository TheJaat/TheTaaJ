//! Bluetooth's security manager (bluetooth/src/smp.rs, `Pairing`;
//! bt-smp-1): a pairing between this host and a peer, with the fuzzer
//! between them. The first byte chooses this host's role (bit 0, 1 the
//! responder), its IO capability and the peer's (bits 1-3, 4-6), MITM
//! asked (bit 7). Then steps, each's first byte choosing (low three bits):
//!   0  the peer's next PDU, delivered as it is;
//!   1  the peer's next PDU with one byte changed: its place, the XOR;
//!   2  a PDU of the fuzzer's own: a length byte and that many bytes;
//!   3  the users answer: this host's, then the peer's (a passkey, or
//!      the comparison's yes or no, from the next byte);
//!   4  the link encrypted, on both sides;
//!   5  time passes: that many seconds;
//!   6  the peer's next PDU dropped;
//!   7  this host's next PDU delivered to the peer, so that a pairing
//!      can get further.
//! Nothing may panic. Every PDU sent has its code's one length, nothing
//! is sent once a pairing is over, it ends once at most, and a passkey
//! shown has six digits.
#![no_main]
use bluetooth::smp::{self, Address, Config, Out, Pairing};
use std::collections::VecDeque;

struct Side {
    queue: VecDeque<Vec<u8>>,
    ended: bool,
    shown: Option<u32>,
    asked: bool,
    compared: bool,
}

impl Side {
    fn new() -> Side {
        Side { queue: VecDeque::new(), ended: false, shown: None, asked: false, compared: false }
    }

    fn out(&mut self) -> impl FnMut(Out) + '_ {
        move |out| {
            assert!(!self.ended, "{out:?} after the end");
            match out {
                Out::Send(pdu) => {
                    assert_eq!(smp::length(pdu[0]), Some(pdu.len()), "{pdu:02x?}");
                    self.queue.push_back(pdu.to_vec());
                }
                Out::ShowPasskey(value) => {
                    assert!(value <= smp::PASSKEY_MAX);
                    self.shown = Some(value);
                }
                Out::AskPasskey => self.asked = true,
                Out::Compare(value) => {
                    assert!(value < 1_000_000);
                    self.compared = true;
                }
                Out::Encrypt(_) | Out::Key(_) => {}
                Out::Done(_) | Out::Failed { .. } => self.ended = true,
            }
        }
    }
}

fuzz::fuzz_target!(|data: &[u8]| {
    let Some((&setup, mut at)) = data.split_first() else { return 0 };
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut random = |bytes: &mut [u8]| {
        for byte in bytes {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *byte = (state >> 24) as u8;
        }
    };
    let host_address = Address { bytes: [1, 2, 3, 4, 5, 6], random: false };
    let peer_address = Address { bytes: [6, 5, 4, 3, 2, 0xC1], random: true };
    let config = |io: u8, identity| Config {
        io: io % 5,
        bonding: true,
        mitm: setup & 0x80 != 0,
        initiator_keys: smp::dist::ID_KEY,
        responder_keys: smp::dist::ID_KEY,
        identity,
    };
    let host_config = config(setup >> 1 & 7, None);
    let peer_config = config(setup >> 4 & 7, Some(([3; 16], peer_address)));
    let (mut host, mut peer) = (Side::new(), Side::new());
    let host_initiates = setup & 1 == 0;
    let (mut ours, mut theirs) = if host_initiates {
        (Pairing::initiate(host_config, host_address, peer_address, 0, &mut host.out()), Pairing::respond(peer_config, peer_address, host_address, 0))
    } else {
        let theirs = Pairing::initiate(peer_config, peer_address, host_address, 0, &mut peer.out());
        (Pairing::respond(host_config, host_address, peer_address, 0), theirs)
    };
    let mut now = 0u64;
    let mut take = |n: usize| -> Option<&[u8]> {
        let (head, rest) = (at.get(..n)?, at.get(n..)?);
        at = rest;
        Some(head)
    };
    for _ in 0..4096 {
        let Some(&[step]) = take(1) else { break };
        match step & 7 {
            0 => {
                if let Some(pdu) = peer.queue.pop_front() {
                    ours.receive(&pdu, now, &mut random, &mut host.out());
                }
            }
            1 => {
                let Some(&[place, xor]) = take(2) else { break };
                if let Some(mut pdu) = peer.queue.pop_front() {
                    let i = usize::from(place) % pdu.len();
                    pdu[i] ^= xor;
                    ours.receive(&pdu, now, &mut random, &mut host.out());
                }
            }
            2 => {
                let Some(&[length]) = take(1) else { break };
                let Some(pdu) = take(usize::from(length) % (smp::PDU_MAX + 2)) else { break };
                let pdu = pdu.to_vec();
                ours.receive(&pdu, now, &mut random, &mut host.out());
            }
            3 => {
                let Some(&[answer]) = take(1) else { break };
                let shown = host.shown.or(peer.shown);
                // A right answer most of the time; a wrong one when the
                // byte's top bit says so.
                let typed = if answer & 0x80 != 0 { Some(u32::from(answer) * 7919) } else { shown };
                if host.asked {
                    host.asked = false;
                    ours.passkey(typed, &mut random, &mut host.out());
                }
                if host.compared {
                    host.compared = false;
                    ours.confirm(answer & 0x80 == 0, &mut host.out());
                }
                if peer.asked {
                    peer.asked = false;
                    theirs.passkey(typed, &mut random, &mut peer.out());
                }
                if peer.compared {
                    peer.compared = false;
                    theirs.confirm(answer & 0x40 == 0, &mut peer.out());
                }
            }
            4 => {
                ours.encrypted(&mut host.out());
                theirs.encrypted(&mut peer.out());
            }
            5 => {
                let Some(&[seconds]) = take(1) else { break };
                now += u64::from(seconds) * 1000;
                ours.tick(now, &mut host.out());
                theirs.tick(now, &mut peer.out());
            }
            6 => {
                peer.queue.pop_front();
            }
            _ => {
                if let Some(pdu) = host.queue.pop_front() {
                    theirs.receive(&pdu, now, &mut random, &mut peer.out());
                }
            }
        }
        assert_eq!(ours.is_over(), host.ended, "the host's pairing over exactly when it said so");
    }
});
