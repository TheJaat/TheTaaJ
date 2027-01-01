//! Two devices of this crate talking to each other through a fake network
//! with a fake clock: the handshake, data both ways, rekeying, the
//! timers, replays, cryptokey routing, cookies under load, roaming and a
//! stranger refused.

use super::*;

const A_PORT: u16 = 51820;
const B_PORT: u16 = 51821;

fn a_end() -> Endpoint {
    Endpoint { address: Address::V4([192, 0, 2, 1]), port: A_PORT }
}

fn b_end() -> Endpoint {
    Endpoint { address: Address::V4([192, 0, 2, 2]), port: B_PORT }
}

fn net(a: [u8; 4], prefix: u8) -> Network {
    Network::new(Address::V4(a), prefix).unwrap()
}

/// Deterministic "random" bytes.
struct Dice(u64);

impl Dice {
    fn fill(&mut self, out: &mut [u8]) {
        for byte in out {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            *byte = self.0 as u8;
        }
    }
}

/// An IPv4 packet from `from` to `to` with `payload` (UDP, port 9).
fn packet(from: [u8; 4], to: [u8; 4], payload: &[u8]) -> Vec<u8> {
    let length = 28 + payload.len();
    let mut p = vec![0u8; length];
    p[0] = 0x45;
    p[2..4].copy_from_slice(&(length as u16).to_be_bytes());
    p[8] = 64;
    p[9] = 17;
    p[12..16].copy_from_slice(&from);
    p[16..20].copy_from_slice(&to);
    p[20..22].copy_from_slice(&1234u16.to_be_bytes());
    p[22..24].copy_from_slice(&9u16.to_be_bytes());
    p[24..26].copy_from_slice(&((8 + payload.len()) as u16).to_be_bytes());
    p[28..].copy_from_slice(payload);
    p
}

const A_IN: [u8; 4] = [10, 99, 0, 1];
const B_IN: [u8; 4] = [10, 99, 0, 2];

struct World {
    a: Device,
    b: Device,
    dice: Dice,
    now: u64,
    /// Datagrams in flight: (to A?, from, bytes).
    wire: Vec<(bool, Endpoint, Vec<u8>)>,
    /// Packets each side handed on.
    a_got: Vec<Vec<u8>>,
    b_got: Vec<Vec<u8>>,
    a_events: Vec<Event>,
    b_events: Vec<Event>,
}

impl World {
    fn new(psk: Option<[u8; 32]>) -> World {
        let a_key = [0x11; 32];
        let b_key = [0x22; 32];
        let mut a = Device::new(a_key, A_PORT);
        let mut b = Device::new(b_key, B_PORT);
        let (a_public, b_public) = (a.public(), b.public());
        a.add_peer(PeerConfig { public: b_public, preshared: psk, endpoint: Some(b_end()), allowed: vec![net(B_IN, 32), net([10, 98, 0, 0], 16)], keepalive: 0 }).unwrap();
        b.add_peer(PeerConfig { public: a_public, preshared: psk, endpoint: None, allowed: vec![net(A_IN, 32)], keepalive: 0 }).unwrap();
        World { a, b, dice: Dice(0x5eed), now: 1_000_000, wire: Vec::new(), a_got: Vec::new(), b_got: Vec::new(), a_events: Vec::new(), b_events: Vec::new() }
    }

    fn time(&self) -> Time {
        Time { ms: self.now, wall_ns: 1_700_000_000_000_000_000 + self.now * 1_000_000 }
    }

    fn take(&mut self, out: Output, from_a: bool) {
        let from = if from_a { a_end() } else { b_end() };
        for (to, bytes) in out.datagrams {
            assert_eq!(to, if from_a { b_end() } else { a_end() }, "sent to the peer's endpoint");
            self.wire.push((!from_a, from, bytes));
        }
        if from_a {
            self.a_got.extend(out.packets);
            self.a_events.extend(out.events);
        } else {
            self.b_got.extend(out.packets);
            self.b_events.extend(out.events);
        }
    }

    fn a_sends(&mut self, p: &[u8]) {
        let mut out = Output::default();
        let time = self.time();
        let dice = &mut self.dice;
        self.a.send(p, time, &mut |o| dice.fill(o), &mut out);
        self.take(out, true);
    }

    fn b_sends(&mut self, p: &[u8]) {
        let mut out = Output::default();
        let time = self.time();
        let dice = &mut self.dice;
        self.b.send(p, time, &mut |o| dice.fill(o), &mut out);
        self.take(out, false);
    }

    /// Every datagram in flight delivered, and their answers, until none.
    fn run(&mut self) {
        let mut rounds = 0;
        while !self.wire.is_empty() {
            rounds += 1;
            assert!(rounds < 100);
            for (to_a, from, bytes) in core::mem::take(&mut self.wire) {
                self.deliver(to_a, from, &bytes);
            }
        }
    }

    fn deliver(&mut self, to_a: bool, from: Endpoint, bytes: &[u8]) {
        let mut out = Output::default();
        let time = self.time();
        let dice = &mut self.dice;
        let device = if to_a { &mut self.a } else { &mut self.b };
        device.receive(bytes, from, time, &mut |o| dice.fill(o), &mut out);
        self.take(out, to_a);
    }

    fn tick(&mut self, ms: u64) {
        self.now += ms;
        let time = self.time();
        let mut out = Output::default();
        let dice = &mut self.dice;
        self.a.tick(time, &mut |o| dice.fill(o), &mut out);
        self.take(out, true);
        let mut out = Output::default();
        let dice = &mut self.dice;
        self.b.tick(time, &mut |o| dice.fill(o), &mut out);
        self.take(out, false);
    }

    fn sessions(events: &[Event]) -> usize {
        events.iter().filter(|e| matches!(e, Event::Session(..))).count()
    }
}

#[test]
fn handshake_then_data_both_ways() {
    for psk in [None, Some([0x33; 32])] {
        let mut w = World::new(psk);
        let first = packet(A_IN, B_IN, b"hello");
        w.a_sends(&first);
        // Held, an initiation sent.
        assert_eq!(w.wire.len(), 1);
        assert_eq!(w.wire[0].2.len(), noise::INITIATION_LENGTH);
        w.run();
        assert_eq!(w.b_got, vec![first.clone()], "the staged packet went once the session was made");
        assert!(w.a_events.contains(&Event::Session(0, true)));
        assert!(w.b_events.contains(&Event::Session(0, false)));
        assert!(w.b_events.contains(&Event::Confirmed(0)), "the responder's keypair confirmed by the data");
        assert!(w.b_events.contains(&Event::Roamed(0, a_end())), "B learnt A's endpoint from the initiation");
        let back = packet(B_IN, A_IN, b"and back");
        w.b_sends(&back);
        w.run();
        assert_eq!(w.a_got, vec![back]);
        // A packet of 0 bytes' payload pads to 16; the far end cuts it to
        // its IP length.
        let odd = packet(A_IN, B_IN, &[7; 3]);
        w.a_sends(&odd);
        assert_eq!(w.wire[0].2.len(), noise::DATA_HEADER + 32 + TAG, "31 bytes padded to 32");
        w.run();
        assert_eq!(w.b_got.last().unwrap(), &odd);
    }
}

#[test]
fn a_wrong_preshared_key_makes_no_session() {
    let mut w = World::new(Some([1; 32]));
    // B's copy differs.
    let a_public = w.a.public();
    let mut b = Device::new([0x22; 32], B_PORT);
    b.add_peer(PeerConfig { public: a_public, preshared: Some([2; 32]), endpoint: None, allowed: vec![net(A_IN, 32)], keepalive: 0 }).unwrap();
    w.b = b;
    w.a_sends(&packet(A_IN, B_IN, b"x"));
    w.run();
    assert!(w.b_got.is_empty());
    assert!(w.a.counters().get(&Dropped::BadHandshake).copied().unwrap_or(0) >= 1, "the response did not open at A");
}

#[test]
fn a_stranger_is_refused() {
    let mut w = World::new(None);
    // C knows B's public key, but B does not know C.
    let mut c = Device::new([0x44; 32], 4444);
    c.add_peer(PeerConfig { public: w.b.public(), preshared: None, endpoint: Some(b_end()), allowed: vec![net(B_IN, 32)], keepalive: 0 }).unwrap();
    let mut out = Output::default();
    let mut dice = Dice(9);
    c.send(&packet([10, 99, 0, 3], B_IN, b"let me in"), w.time(), &mut |o| dice.fill(o), &mut out);
    let (_, initiation) = out.datagrams.pop().unwrap();
    w.deliver(false, Endpoint { address: Address::V4([198, 51, 100, 7]), port: 4444 }, &initiation);
    assert!(w.wire.is_empty(), "no answer to a stranger");
    assert_eq!(w.b.counters().get(&Dropped::UnknownPeer), Some(&1));
    // And an initiation to the wrong public key fails MAC1 first.
    let mut d = Device::new([0x55; 32], 5555);
    d.add_peer(PeerConfig { public: [9; 32], preshared: None, endpoint: Some(b_end()), allowed: vec![net(B_IN, 32)], keepalive: 0 }).unwrap();
    let mut out = Output::default();
    d.send(&packet([10, 99, 0, 3], B_IN, b"x"), w.time(), &mut |o| dice.fill(o), &mut out);
    let (_, initiation) = out.datagrams.pop().unwrap();
    w.deliver(false, a_end(), &initiation);
    assert_eq!(w.b.counters().get(&Dropped::BadMac1), Some(&1));
}

#[test]
fn replays_are_refused() {
    let mut w = World::new(None);
    w.a_sends(&packet(A_IN, B_IN, b"one"));
    w.run();
    w.a_sends(&packet(A_IN, B_IN, b"two"));
    let data = w.wire[0].2.clone();
    w.run();
    let got = w.b_got.len();
    // The same data packet again.
    w.deliver(false, a_end(), &data);
    assert_eq!(w.b_got.len(), got);
    assert_eq!(w.b.counters().get(&Dropped::ReplayedCounter), Some(&1));
    // A changed data packet: its tag is wrong, and it does not move the
    // window (the next real packet still arrives).
    let mut forged = data.clone();
    forged[8] = 200; // a counter far ahead
    w.deliver(false, a_end(), &forged);
    assert_eq!(w.b.counters().get(&Dropped::BadTag), Some(&1));
    w.a_sends(&packet(A_IN, B_IN, b"three"));
    w.run();
    assert_eq!(w.b_got.len(), got + 1);
    // A replayed initiation (same timestamp) is refused.
    let mut w = World::new(None);
    w.a_sends(&packet(A_IN, B_IN, b"one"));
    let initiation = w.wire[0].2.clone();
    w.run();
    w.now += 1000;
    w.deliver(false, a_end(), &initiation);
    assert_eq!(w.b.counters().get(&Dropped::Replayed), Some(&1));
}

#[test]
fn cryptokey_routing() {
    let mut w = World::new(None);
    w.a_sends(&packet(A_IN, B_IN, b"hi"));
    w.run();
    // B sends as a source outside its AllowedIPs at A: dropped at A after
    // decryption.
    let spoofed = packet([10, 99, 0, 77], A_IN, b"spoof");
    // (B's own table routes A_IN to A; the source is what A checks.)
    w.b_sends(&spoofed);
    w.run();
    assert!(w.a_got.is_empty());
    assert_eq!(w.a.counters().get(&Dropped::NotAllowed), Some(&1));
    // A packet to an address that is no peer's is dropped at A.
    w.a_sends(&packet(A_IN, [172, 16, 0, 1], b"nowhere"));
    assert!(w.wire.is_empty());
    assert_eq!(w.a.counters().get(&Dropped::NoPeer), Some(&1));
    // The /16 reaches B too.
    w.a_sends(&packet(A_IN, [10, 98, 3, 4], b"far"));
    assert_eq!(w.wire.len(), 1);
    // A's own encrypted datagram routed back into the tunnel: a loop.
    let mut w = World::new(None);
    let mut a = Device::new([0x11; 32], A_PORT);
    a.add_peer(PeerConfig { public: w.b.public(), preshared: None, endpoint: Some(b_end()), allowed: vec![net([0, 0, 0, 0], 0)], keepalive: 0 }).unwrap();
    w.a = a;
    let mut looped = packet(A_IN, [192, 0, 2, 2], b"xx");
    looped[20..22].copy_from_slice(&A_PORT.to_be_bytes());
    looped[22..24].copy_from_slice(&B_PORT.to_be_bytes());
    w.a_sends(&looped);
    assert!(w.wire.is_empty());
    assert_eq!(w.a.counters().get(&Dropped::Loop), Some(&1));
    // A peer with 0.0.0.0/0 - any source passes the AllowedIPs check -
    // still cannot send as loopback (review 2, finding 2; to loopback is
    // ip.rs's test: B's own table routes no such packet).
    w.a_sends(&packet(A_IN, B_IN, b"start"));
    w.run();
    w.a_got.clear();
    w.b_sends(&packet([127, 0, 0, 1], A_IN, b"as loopback"));
    w.run();
    assert!(w.a_got.is_empty());
    assert_eq!(w.a.counters().get(&Dropped::NotAllowed), Some(&1));
    w.b_sends(&packet([198, 51, 100, 7], A_IN, b"from anywhere"));
    w.run();
    assert_eq!(w.a_got.len(), 1);
}

#[test]
fn the_initiator_rekeys_after_rekey_after_time() {
    let mut w = World::new(None);
    w.a_sends(&packet(A_IN, B_IN, b"start"));
    w.run();
    assert_eq!(World::sessions(&w.a_events), 1);
    // Traffic every 10 s: A (the initiator) starts a new handshake once
    // the keypair is REKEY_AFTER_TIME old; B never does by time.
    for _ in 0..11 {
        w.tick(10_000);
        w.run();
        w.a_sends(&packet(A_IN, B_IN, b"tick"));
        w.b_sends(&packet(B_IN, A_IN, b"tock"));
        w.run();
    }
    assert_eq!(World::sessions(&w.a_events), 1, "not yet at 110 s");
    w.tick(10_000);
    w.a_sends(&packet(A_IN, B_IN, b"now"));
    w.run();
    assert_eq!(World::sessions(&w.a_events), 2, "rekeyed at 120 s");
    assert!(!w.b_events.iter().any(|e| matches!(e, Event::Initiated(..))), "the responder did not initiate");
    // Data still flows both ways under the new keys.
    let before = (w.a_got.len(), w.b_got.len());
    w.a_sends(&packet(A_IN, B_IN, b"after"));
    w.b_sends(&packet(B_IN, A_IN, b"after"));
    w.run();
    assert_eq!((w.a_got.len(), w.b_got.len()), (before.0 + 1, before.1 + 1));
    // Shortened: 10 s.
    let mut w = World::new(None);
    w.a.set_rekey_after(10_000);
    w.a_sends(&packet(A_IN, B_IN, b"start"));
    w.run();
    w.tick(10_000);
    w.a_sends(&packet(A_IN, B_IN, b"now"));
    w.run();
    assert_eq!(World::sessions(&w.a_events), 2);
    // Never lengthened.
    w.a.set_rekey_after(1_000_000);
    assert_eq!(w.a.rekey_after(), REKEY_AFTER_TIME);
}

#[test]
fn passive_keepalive_and_new_handshake_timers() {
    let mut w = World::new(None);
    w.a_sends(&packet(A_IN, B_IN, b"start"));
    w.run();
    // B received data and sends nothing: after KEEPALIVE_TIMEOUT it sends
    // an empty packet.
    w.tick(KEEPALIVE_TIMEOUT);
    let keepalives: Vec<_> = w.wire.iter().filter(|(to_a, _, bytes)| *to_a && bytes.len() == noise::DATA_MIN).collect();
    assert_eq!(keepalives.len(), 1, "B's keepalive");
    w.run();
    assert!(w.a_got.is_empty(), "a keepalive is not handed on");
    // A sends and hears nothing back (B is gone): after 15 s A starts a
    // new handshake.
    let mut w = World::new(None);
    w.a_sends(&packet(A_IN, B_IN, b"start"));
    w.run();
    w.a_sends(&packet(A_IN, B_IN, b"into the void"));
    w.wire.clear();
    w.tick(KEEPALIVE_TIMEOUT + REKEY_TIMEOUT + REKEY_TIMEOUT_JITTER);
    assert!(w.a_events.iter().filter(|e| matches!(e, Event::Initiated(_, false))).count() >= 2, "{:?}", w.a_events);
}

#[test]
fn retries_then_give_up_then_keys_zeroed() {
    let mut w = World::new(None);
    w.a_sends(&packet(A_IN, B_IN, b"hello?"));
    w.wire.clear();
    // Nothing answers: a fresh initiation every ~5 s, each with a new
    // index.
    let mut indices = std::collections::BTreeSet::new();
    let mut t = 0;
    while !w.a_events.contains(&Event::GaveUp(0)) {
        w.tick(100);
        t += 100;
        for (_, _, bytes) in w.wire.drain(..) {
            assert_eq!(bytes.len(), noise::INITIATION_LENGTH);
            assert!(indices.insert(noise::read_u32(&bytes, 4)), "a fresh index each retry");
        }
        assert!(t < 200_000);
    }
    // Linux's count: the first and MAX_TIMER_HANDSHAKES + 1 retries, then
    // given up at the next expiry ("did not complete after 20 attempts").
    let retries = w.a_events.iter().filter(|e| matches!(e, Event::Initiated(_, true))).count();
    assert_eq!(retries as u32, MAX_TIMER_HANDSHAKES + 1);
    assert!((100_000..=100_000 + 20 * (REKEY_TIMEOUT_JITTER + 100)).contains(&t), "gave up after {t} ms");
    assert_eq!(w.a.counters().get(&Dropped::Unsent), Some(&1), "the staged packet dropped");

    // Keys are zeroed 3 × REJECT_AFTER_TIME after the last session.
    let mut w = World::new(None);
    w.a_sends(&packet(A_IN, B_IN, b"hi"));
    w.run();
    w.tick(3 * REJECT_AFTER_TIME);
    assert!(w.a_events.contains(&Event::Zeroed(0)));
    assert!(w.b_events.contains(&Event::Zeroed(0)));
    assert!(!w.a.peer(0).unwrap().session);
}

#[test]
fn expired_keys_are_not_used() {
    let mut w = World::new(None);
    w.a_sends(&packet(A_IN, B_IN, b"hi"));
    w.run();
    w.b_sends(&packet(B_IN, A_IN, b"back"));
    let old = w.wire[0].2.clone();
    w.run();
    // After REJECT_AFTER_TIME no packet under those keys is taken, and
    // none is sent under them: A makes a new session instead.
    w.now += REJECT_AFTER_TIME;
    w.deliver(true, b_end(), &old);
    assert!(w.a.counters().get(&Dropped::ExpiredKey).is_some() || w.a.counters().get(&Dropped::ReplayedCounter).is_some());
    w.a_sends(&packet(A_IN, B_IN, b"later"));
    assert_eq!(w.wire[0].2.len(), noise::INITIATION_LENGTH);
    w.run();
    assert_eq!(w.b_got.last().unwrap(), &packet(A_IN, B_IN, b"later"));
}

#[test]
fn roaming_follows_authenticated_packets_only() {
    let mut w = World::new(None);
    w.a_sends(&packet(A_IN, B_IN, b"hi"));
    w.run();
    w.a_sends(&packet(A_IN, B_IN, b"from elsewhere"));
    let (_, _, data) = w.wire.pop().unwrap();
    let moved = Endpoint { address: Address::V4([203, 0, 113, 9]), port: 40000 };
    // A forged copy from another address moves nothing.
    let mut forged = data.clone();
    forged[20] ^= 1;
    w.deliver(false, Endpoint { address: Address::V4([6, 6, 6, 6]), port: 666 }, &forged);
    assert_eq!(w.b.peer(0).unwrap().endpoint, Some(a_end()));
    w.deliver(false, moved, &data);
    assert_eq!(w.b.peer(0).unwrap().endpoint, Some(moved));
    assert!(w.b_events.contains(&Event::Roamed(0, moved)));
}

#[test]
fn under_load_a_cookie_is_needed() {
    let mut w = World::new(None);
    w.b.set_under_load(0);
    w.a_sends(&packet(A_IN, B_IN, b"busy?"));
    // B is under load: the initiation is answered with a cookie reply.
    let (to_b, from, initiation) = w.wire.remove(0);
    assert!(!to_b);
    w.deliver(false, from, &initiation);
    assert_eq!(w.wire.len(), 1);
    assert_eq!(w.wire[0].2.len(), noise::COOKIE_REPLY_LENGTH);
    assert!(w.b_events.contains(&Event::CookieSent));
    w.run();
    assert!(w.a_events.contains(&Event::CookieTaken(0)));
    // A's retry carries MAC2: taken.
    w.tick(REKEY_TIMEOUT + REKEY_TIMEOUT_JITTER);
    w.run();
    assert!(w.b_events.contains(&Event::Session(0, false)), "{:?}", w.b_events);
    assert_eq!(w.b_got, vec![packet(A_IN, B_IN, b"busy?")]);
}

#[test]
fn a_flood_of_initiations_costs_no_handshakes() {
    let mut w = World::new(None);
    w.b.set_under_load(4);
    // 100 initiations with valid MAC1s from strangers' addresses.
    let mut c = Device::new([0x44; 32], 4444);
    c.add_peer(PeerConfig { public: w.b.public(), preshared: None, endpoint: Some(b_end()), allowed: vec![net(B_IN, 32)], keepalive: 0 }).unwrap();
    let mut dice = Dice(3);
    let mut replies = 0;
    for n in 0..100u8 {
        let mut out = Output::default();
        let mut time = w.time();
        time.wall_ns += u64::from(n) * 1_000_000_000;
        c.clear();
        c.send(&packet([10, 99, 0, 3], B_IN, b"x"), Time { ms: time.ms + u64::from(n) * 6000, ..time }, &mut |o| dice.fill(o), &mut out);
        let (_, initiation) = out.datagrams.pop().unwrap();
        let mut out = Output::default();
        w.b.receive(&initiation, Endpoint { address: Address::V4([198, 51, 100, n]), port: 1 }, w.time(), &mut |o| dice.fill(o), &mut out);
        replies += out.datagrams.iter().filter(|(_, d)| d.len() == noise::COOKIE_REPLY_LENGTH).count();
    }
    let unknown = w.b.counters().get(&Dropped::UnknownPeer).copied().unwrap_or(0);
    assert!(unknown <= 5, "only the ones before the load: {unknown}");
    assert!(replies >= 95, "{replies}");
}

#[test]
fn a_peer_with_our_key_or_twice_is_refused() {
    let mut d = Device::new([0x11; 32], 1);
    let public = d.public();
    assert_eq!(d.add_peer(PeerConfig { public, preshared: None, endpoint: None, allowed: vec![], keepalive: 0 }).err(), Some(Refused::OurOwnKey));
    d.add_peer(PeerConfig { public: [5; 32], preshared: None, endpoint: None, allowed: vec![], keepalive: 0 }).unwrap();
    assert_eq!(d.add_peer(PeerConfig { public: [5; 32], preshared: None, endpoint: None, allowed: vec![], keepalive: 0 }).err(), Some(Refused::TwoPeersOneKey));
}

#[test]
fn persistent_keepalive() {
    let mut w = World::new(None);
    let b_public = w.b.public();
    let mut a = Device::new([0x11; 32], A_PORT);
    a.add_peer(PeerConfig { public: b_public, preshared: None, endpoint: Some(b_end()), allowed: vec![net(B_IN, 32)], keepalive: 25 }).unwrap();
    w.a = a;
    // Up: A's persistent keepalive starts the handshake at once.
    let mut out = Output::default();
    let time = w.time();
    let dice = &mut w.dice;
    w.a.up(time, &mut |o| dice.fill(o), &mut out);
    w.take(out, true);
    assert_eq!(w.wire.len(), 1);
    assert_eq!(w.wire[0].2.len(), noise::INITIATION_LENGTH);
    w.run();
    assert!(w.a_events.contains(&Event::Session(0, true)));
    w.a_sends(&packet(A_IN, B_IN, b"hi"));
    w.run();
    // Second by second, each datagram delivered: B's passive keepalive
    // (10 s) keeps A from a new handshake, and - an authenticated packet
    // either way moves the persistent keepalive on (Linux's
    // `any_authenticated_packet_traversal`) - A's goes 25 s after it.
    // (A gets no data, so no keepalive of A's is passive.)
    let mut at = Vec::new();
    for second in 1..=40 {
        w.tick(1000);
        if w.wire.iter().any(|(to_a, _, bytes)| !to_a && bytes.len() == noise::DATA_MIN) {
            at.push(second);
        }
        w.run();
    }
    assert_eq!(at, vec![35], "A's persistent keepalive");
    assert_eq!(w.a_events.iter().filter(|e| matches!(e, Event::Initiated(..))).count(), 1, "no new handshake: B's keepalive answered");
}

/// Whatever bytes arrive, nothing panics - short, long, each type.
#[test]
fn nothing_panics_on_any_datagram() {
    let mut w = World::new(None);
    w.a_sends(&packet(A_IN, B_IN, b"hi"));
    w.run();
    let mut dice = Dice(77);
    for n in 0..20_000 {
        let mut bytes = [0u8; 200];
        dice.fill(&mut bytes);
        let length = match n % 5 {
            0 => noise::INITIATION_LENGTH,
            1 => noise::RESPONSE_LENGTH,
            2 => noise::COOKIE_REPLY_LENGTH,
            _ => (bytes[0] as usize) % 200,
        };
        if length > 0 {
            bytes[0] = (n % 5) as u8;
            bytes[1..4].fill(0);
        }
        let mut out = Output::default();
        w.b.receive(&bytes[..length], a_end(), w.time(), &mut |o| dice.fill(o), &mut out);
        w.b.send(&bytes[..length], w.time(), &mut |o| dice.fill(o), &mut out);
    }
}

/// Both sides initiate at once (both have the other's endpoint; code
/// review, finding 1): each drops its own handshake for the other's and
/// refuses the other's response - the retransmit timer then makes a
/// session, and the staged packets go.
#[test]
fn both_initiate_at_once() {
    let mut w = World::new(None);
    let mut b = Device::new([0x22; 32], B_PORT);
    b.add_peer(PeerConfig { public: w.a.public(), preshared: None, endpoint: Some(a_end()), allowed: vec![net(A_IN, 32)], keepalive: 0 }).unwrap();
    w.b = b;
    let (to_b, to_a) = (packet(A_IN, B_IN, b"one way"), packet(B_IN, A_IN, b"the other"));
    w.a_sends(&to_b);
    w.b_sends(&to_a);
    assert_eq!(w.wire.len(), 2, "two initiations crossing");
    w.run();
    // (Retries that cross again in one 100 ms step cross again; the
    // jitter parts them in a few rounds at most.)
    for _ in 0..300 {
        if !w.a_got.is_empty() && !w.b_got.is_empty() {
            break;
        }
        w.tick(100);
        w.run();
    }
    assert_eq!(w.b_got, vec![to_b]);
    assert_eq!(w.a_got, vec![to_a]);
}

/// Data packets are padded to 16 bytes, up to the tunnel's MTU at most
/// (code review, finding 6): 1420 unless told.
#[test]
fn padding_stops_at_the_mtu() {
    let mut w = World::new(None);
    w.a_sends(&packet(A_IN, B_IN, b"start"));
    w.run();
    let overhead = noise::DATA_HEADER + 16;
    for (length, padded) in [(28, 32), (1417, 1420), (1420, 1420), (1409, 1420), (1300, 1312)] {
        w.a_sends(&packet(A_IN, B_IN, &vec![7; length - 28]));
        let (_, _, datagram) = w.wire.pop().unwrap();
        w.wire.clear();
        assert_eq!(datagram.len() - overhead, padded, "{length}");
    }
    w.a.set_mtu(1500);
    w.a_sends(&packet(A_IN, B_IN, &vec![7; 1417 - 28]));
    let (_, _, datagram) = w.wire.pop().unwrap();
    assert_eq!(datagram.len() - overhead, 1424);
}
