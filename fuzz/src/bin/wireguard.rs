//! WireGuard (wireguard/; wireguard-1): what an attacker may send it.
//! The first byte picks:
//!
//!   0  a wg-quick file (`config::Config::parse`, both modes) - an
//!      administrator's import, but copied from anywhere;
//!   1  datagrams at the listening port (`device::Device::receive`),
//!      each a piece (`fuzz::pieces`), the first byte of each its type
//!      made 1-4 half the time so the messages' own checks are reached -
//!      to a device with one peer and a session made first, so that data
//!      packets reach the window and the tag;
//!   2  frames from net (`card::from_net`) and packets out of the tunnel
//!      (`card::to_net`, `ip::clamp_mss`).
//!
//! Nothing may panic; an error may never show a key.
#![no_main]
use wireguard::allowedips::{Address, Network};
use wireguard::card::{self, Lease};
use wireguard::config::{Config, Mode};
use wireguard::device::{Device, Endpoint, Output, PeerConfig, Time};

fn random_from(seed: &mut u64) -> impl FnMut(&mut [u8]) + '_ {
    move |out: &mut [u8]| {
        for byte in out {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 7;
            *seed ^= *seed << 17;
            *byte = *seed as u8;
        }
    }
}

fuzz::fuzz_target!(|data: &[u8]| {
    if let Some((&how, body)) = data.split_first() {
        one(how, body);
    }
});

fn one(how: u8, body: &[u8]) {
    match how % 3 {
        0 => {
            if let Ok(text) = core::str::from_utf8(body) {
                for mode in [Mode::Import, Mode::Stored] {
                    if let Err(error) = Config::parse(text, mode) {
                        let _ = format!("{error}");
                    }
                }
            }
        }
        1 => {
            let mut seed = 0x5eed_u64;
            let mut a = Device::new([1; 32], 51820);
            let mut b = Device::new([2; 32], 51821);
            let (pa, pb) = (a.public(), b.public());
            let net = |x: u8| Network::new(Address::V4([10, 0, 0, x]), 32).unwrap();
            let a_end = Endpoint { address: Address::V4([192, 0, 2, 1]), port: 51820 };
            let b_end = Endpoint { address: Address::V4([192, 0, 2, 2]), port: 51821 };
            a.add_peer(PeerConfig { public: pb, preshared: None, endpoint: Some(b_end), allowed: vec![net(2)], keepalive: 0 }).unwrap();
            b.add_peer(PeerConfig { public: pa, preshared: None, endpoint: None, allowed: vec![net(1)], keepalive: 0 }).unwrap();
            let time = Time { ms: 1000, wall_ns: 1_700_000_000_000_000_000 };
            // A session: A's packet to B, its handshake delivered both ways.
            let mut packet = vec![0x45u8, 0, 0, 28, 0, 0, 0, 0, 64, 17, 0, 0, 10, 0, 0, 1, 10, 0, 0, 2, 0, 1, 0, 2, 0, 8, 0, 0];
            let mut out = Output::default();
            a.send(&packet, time, &mut random_from(&mut seed), &mut out);
            for _ in 0..3 {
                let mut next = Output::default();
                for (to, datagram) in out.datagrams.drain(..) {
                    if to == b_end {
                        b.receive(&datagram, a_end, time, &mut random_from(&mut seed), &mut next);
                    } else {
                        a.receive(&datagram, b_end, time, &mut random_from(&mut seed), &mut next);
                    }
                }
                out = next;
            }
            for piece in fuzz::pieces(body) {
                let mut datagram = piece.to_vec();
                if datagram.len() >= 4 && datagram[0] & 0x80 != 0 {
                    datagram[0] = 1 + datagram[0] % 4;
                    datagram[1..4].fill(0);
                }
                let mut out = Output::default();
                b.receive(&datagram, a_end, time, &mut random_from(&mut seed), &mut out);
                b.tick(time, &mut random_from(&mut seed), &mut out);
            }
            packet.clear();
        }
        _ => {
            let lease = Lease::new([10, 99, 0, 2], 24).unwrap();
            for piece in fuzz::pieces(body) {
                let mut frame = piece.to_vec();
                let _ = card::from_net(&mut frame, Some(&lease), 1380);
                let mut packet = piece.to_vec();
                let _ = card::to_net(&mut packet, 1380);
            }
        }
    }
}
