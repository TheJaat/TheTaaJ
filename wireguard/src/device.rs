//! A WireGuard interface: our key, the peers, their sessions and timers,
//! and what to do with each datagram received, each packet to send and
//! each turn of the clock. No I/O: `Output` says what to send where and
//! what to hand on.
//!
//! Sessions (Linux's `add_new_keypair`, noise.c): each peer has up to
//! three keypairs - current, previous and next. The initiator's new one
//! is current at once; the responder's waits as next until the first
//! data packet under it arrives, which confirms it.
//!
//! Timers (the whitepaper's 6.2-6.5, Linux's timers.c and send.c), each a
//! deadline per peer in ms:
//!   - retransmit: an initiation unanswered after REKEY_TIMEOUT plus
//!     jitter is made again, fresh, up to MAX_TIMER_HANDSHAKES times,
//!     then given up - staged packets dropped, keys zeroed later;
//!   - keepalive: data received and nothing sent for KEEPALIVE_TIMEOUT:
//!     an empty packet;
//!   - new handshake: data sent and nothing received for
//!     KEEPALIVE_TIMEOUT + REKEY_TIMEOUT;
//!   - zero keys: 3 × REJECT_AFTER_TIME after the last session was made;
//!   - persistent keepalive, if configured, after every authenticated
//!     packet either way.
//!
//! And rekeying: on sending, by the initiator of the current keypair when
//! it is `rekey_after` old, or by either side after REKEY_AFTER_MESSAGES;
//! on receiving, by the initiator when it is REJECT_AFTER_TIME -
//! KEEPALIVE_TIMEOUT - REKEY_TIMEOUT old (once).

use alloc::collections::{BTreeMap, VecDeque};
use alloc::vec;
use alloc::vec::Vec;

use crate::allowedips::{Address, AllowedIps, Network};
use crate::cookie::{self, Checker, Held, Keys, Macs};
use crate::limits::*;
use crate::noise::{self, Identity, Initiator, Responder, CONSTRUCTION, IDENTIFIER, TAG};
use crate::primitives::{self, Secret};
use crate::ratelimit::Limiter;
use crate::replay::Replay;
use crate::{ip, Dropped, KEY};

/// Handshake messages a second above which the device is under load
/// (Linux's: a queue of MAX_QUEUED_INCOMING_HANDSHAKES / 8 waiting; here
/// every message is handled as it comes, so they are counted instead).
/// Under load it stays for a second after the last such message.
pub const UNDER_LOAD: u32 = 64;
/// The padding multiple of data packets.
const PADDING: usize = 16;
/// The tunnel's MTU unless told (`set_mtu`): data packets are padded up
/// to it at most, as Linux pads to its interface's (wg-quick's 1420).
pub const MTU: usize = 1420;

/// Time as the device is told it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Time {
    /// A monotonic clock, in ms.
    pub ms: u64,
    /// The wall clock, in ns since 1970 (for the initiation's TAI64N).
    pub wall_ns: u64,
}

/// An endpoint: an address and a UDP port.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub address: Address,
    pub port: u16,
}

impl Endpoint {
    fn bytes(&self, out: &mut [u8; 18]) -> usize {
        match &self.address {
            Address::V4(a) => cookie::source_bytes(a, self.port, out),
            Address::V6(a) => cookie::source_bytes(a, self.port, out),
        }
    }
}

/// A peer as configured.
#[derive(Clone)]
pub struct PeerConfig {
    pub public: [u8; KEY],
    pub preshared: Option<[u8; KEY]>,
    pub endpoint: Option<Endpoint>,
    pub allowed: Vec<Network>,
    /// Persistent keepalive, in seconds (0: off).
    pub keepalive: u16,
}

impl Drop for PeerConfig {
    fn drop(&mut self) {
        if let Some(psk) = self.preshared.as_mut() {
            crypto::ct::wipe(psk);
        }
    }
}

/// What happened that the service may say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Dropped(Dropped),
    /// An initiation sent to peer `0` (true: a retry).
    Initiated(usize, bool),
    /// A session made with peer `0`; true if we initiated it.
    Session(usize, bool),
    /// A responder's session confirmed by the peer's first data packet.
    Confirmed(usize),
    /// Peer `0`'s handshake given up after MAX_TIMER_HANDSHAKES + 2
    /// tries (REKEY_ATTEMPT_TIME and a little more, as Linux).
    GaveUp(usize),
    /// Peer `0`'s keys zeroed (3 × REJECT_AFTER_TIME after its last
    /// session).
    Zeroed(usize),
    /// Peer `0` was heard from a new endpoint.
    Roamed(usize, Endpoint),
    /// A cookie reply sent (under load).
    CookieSent,
    /// A cookie taken from peer `0`'s reply.
    CookieTaken(usize),
}

/// What to do after a call.
#[derive(Default)]
pub struct Output {
    /// Datagrams to send.
    pub datagrams: Vec<(Endpoint, Vec<u8>)>,
    /// IP packets received, checked, to hand on.
    pub packets: Vec<Vec<u8>>,
    pub events: Vec<Event>,
}

impl Output {
    pub fn clear(&mut self) {
        self.datagrams.clear();
        self.packets.clear();
        self.events.clear();
    }
}

struct Keypair {
    send: Secret,
    receive: Secret,
    local: u32,
    remote: u32,
    /// The next counter to send with.
    sent: u64,
    replay: Replay,
    born: u64,
    initiator: bool,
}

impl Keypair {
    fn can_send(&self, now: u64) -> bool {
        now.saturating_sub(self.born) < REJECT_AFTER_TIME && self.sent < REJECT_AFTER_MESSAGES
    }

    fn can_receive(&self, now: u64) -> bool {
        now.saturating_sub(self.born) < REJECT_AFTER_TIME
    }
}

/// Each timer's deadline, if set.
#[derive(Default, Clone, Copy, Debug)]
struct Timers {
    retransmit: Option<u64>,
    keepalive: Option<u64>,
    new_handshake: Option<u64>,
    zero: Option<u64>,
    persistent: Option<u64>,
}

struct Peer {
    config: PeerConfig,
    /// The static-static DH, computed once (None: their key is of small
    /// order - no handshake can be made with it).
    ss: Option<Secret>,
    psk: Secret,
    keys: Keys,
    cookie: Held,
    /// Our initiation waiting for its response, and its index.
    handshake: Option<(Initiator, u32)>,
    /// The greatest timestamp of the peer's initiations, and when the
    /// last was taken.
    timestamp: [u8; noise::TIMESTAMP],
    initiation_at: Option<u64>,
    current: Option<Keypair>,
    previous: Option<Keypair>,
    next: Option<Keypair>,
    staged: VecDeque<Vec<u8>>,
    endpoint: Option<Endpoint>,
    timers: Timers,
    attempts: u32,
    last_initiation_sent: Option<u64>,
    lastminute: bool,
    another_keepalive: bool,
    /// Bytes of datagrams received and sent, and the wall time of the
    /// last session made (ns; 0 for none).
    rx: u64,
    tx: u64,
    handshake_wall: u64,
}

/// What `Device::peer` tells of a peer (for `wg show`: no key but its
/// public one).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerStatus {
    pub public: [u8; KEY],
    pub endpoint: Option<Endpoint>,
    pub allowed: Vec<Network>,
    pub rx: u64,
    pub tx: u64,
    /// Wall ns of the last session made, 0 for none.
    pub handshake_wall: u64,
    pub keepalive: u16,
    pub has_preshared: bool,
    pub session: bool,
}

/// Why a peer is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// A peer with our own public key.
    OurOwnKey,
    /// Two peers with one public key.
    TwoPeersOneKey,
}

pub struct Device {
    identity: Identity,
    checker: Checker,
    limiter: Limiter,
    peers: Vec<Peer>,
    allowed: AllowedIps<usize>,
    /// Our indices, each a peer's handshake or keypair.
    indices: BTreeMap<u32, usize>,
    listen_port: u16,
    rekey_after: u64,
    /// Data packets are padded up to this at most.
    mtu: usize,
    /// Handshake messages in the current second, which second, and until
    /// when the device is under load.
    load: (u64, u32, u64),
    last_timestamp: [u8; noise::TIMESTAMP],
    counters: BTreeMap<Dropped, u64>,
    under_load: u32,
}

type Random<'a> = &'a mut dyn FnMut(&mut [u8]);

fn jitter(random: Random<'_>) -> u64 {
    let mut bytes = [0u8; 2];
    random(&mut bytes);
    u64::from(u16::from_le_bytes(bytes)) % (REKEY_TIMEOUT_JITTER + 1)
}

fn ephemeral(random: Random<'_>) -> [u8; KEY] {
    let mut key = [0u8; KEY];
    random(&mut key);
    key
}

#[derive(PartialEq, Clone, Copy)]
enum Which {
    Current,
    Previous,
    Next,
}

impl Device {
    pub fn new(private: [u8; KEY], listen_port: u16) -> Device {
        let identity = Identity::new(private);
        let checker = Checker::new(&identity.public);
        Device {
            identity,
            checker,
            limiter: Limiter::new(),
            peers: Vec::new(),
            allowed: AllowedIps::new(),
            indices: BTreeMap::new(),
            listen_port,
            rekey_after: REKEY_AFTER_TIME,
            mtu: MTU,
            load: (0, 0, 0),
            last_timestamp: [0; noise::TIMESTAMP],
            counters: BTreeMap::new(),
            under_load: UNDER_LOAD,
        }
    }

    pub fn public(&self) -> [u8; KEY] {
        self.identity.public
    }

    pub fn listen_port(&self) -> u16 {
        self.listen_port
    }

    /// The tunnel's MTU (the configuration's): what padding stops at
    /// (code review, finding 6).
    pub fn set_mtu(&mut self, mtu: u16) {
        self.mtu = usize::from(mtu);
    }

    /// REKEY_AFTER_TIME shortened to `ms` (the boot test's); never
    /// lengthened: a longer value is taken as REKEY_AFTER_TIME, and it is
    /// at least a second.
    pub fn set_rekey_after(&mut self, ms: u64) {
        self.rekey_after = ms.clamp(1000, REKEY_AFTER_TIME);
    }

    pub fn rekey_after(&self) -> u64 {
        self.rekey_after
    }

    /// The handshakes a second above which it is under load (tests).
    pub fn set_under_load(&mut self, per_second: u32) {
        self.under_load = per_second;
    }

    /// A peer added: its number.
    pub fn add_peer(&mut self, config: PeerConfig) -> Result<usize, Refused> {
        if crypto::ct::equal(&config.public, &self.identity.public) {
            return Err(Refused::OurOwnKey);
        }
        if self.peers.iter().any(|peer| peer.config.public == config.public) {
            return Err(Refused::TwoPeersOneKey);
        }
        let n = self.peers.len();
        for network in &config.allowed {
            self.allowed.insert(*network, n);
        }
        self.peers.push(Peer {
            ss: primitives::dh(&self.identity.private.0, &config.public),
            psk: Secret(config.preshared.unwrap_or([0; KEY])),
            keys: Keys::of(&config.public),
            cookie: Held::default(),
            handshake: None,
            timestamp: [0; noise::TIMESTAMP],
            initiation_at: None,
            current: None,
            previous: None,
            next: None,
            staged: VecDeque::new(),
            endpoint: config.endpoint,
            timers: Timers::default(),
            attempts: 0,
            last_initiation_sent: None,
            lastminute: false,
            another_keepalive: false,
            rx: 0,
            tx: 0,
            handshake_wall: 0,
            config,
        });
        Ok(n)
    }

    pub fn peers(&self) -> usize {
        self.peers.len()
    }

    pub fn peer(&self, n: usize) -> Option<PeerStatus> {
        let peer = self.peers.get(n)?;
        Some(PeerStatus {
            public: peer.config.public,
            endpoint: peer.endpoint,
            allowed: self.allowed.of(n).collect(),
            rx: peer.rx,
            tx: peer.tx,
            handshake_wall: peer.handshake_wall,
            keepalive: peer.config.keepalive,
            has_preshared: peer.config.preshared.is_some(),
            session: peer.current.is_some(),
        })
    }

    /// Whose `address` is (cryptokey routing).
    pub fn peer_for(&self, address: &Address) -> Option<usize> {
        self.allowed.lookup(address)
    }

    pub fn counters(&self) -> &BTreeMap<Dropped, u64> {
        &self.counters
    }

    /// The earliest timer of any peer, if one is set: when `tick` has
    /// something to do.
    pub fn next_deadline(&self) -> Option<u64> {
        self.peers.iter().flat_map(|p| [p.timers.retransmit, p.timers.keepalive, p.timers.new_handshake, p.timers.zero, p.timers.persistent]).flatten().min()
    }

    fn drop_for(&mut self, why: Dropped, out: &mut Output) {
        *self.counters.entry(why).or_insert(0) += 1;
        out.events.push(Event::Dropped(why));
    }

    fn new_index(&mut self, peer: usize, random: Random<'_>) -> u32 {
        loop {
            let mut bytes = [0u8; 4];
            random(&mut bytes);
            let index = u32::from_le_bytes(bytes);
            if let alloc::collections::btree_map::Entry::Vacant(entry) = self.indices.entry(index) {
                entry.insert(peer);
                return index;
            }
        }
    }

    fn forget_keypair(indices: &mut BTreeMap<u32, usize>, keypair: Option<Keypair>) {
        if let Some(keypair) = keypair {
            indices.remove(&keypair.local);
        }
    }

    /// A handshake message counted; whether the device is under load.
    fn count_handshake(&mut self, now: u64) -> bool {
        let second = now / 1000;
        if self.load.0 != second {
            self.load = (second, 0, self.load.2);
        }
        self.load.1 = self.load.1.saturating_add(1);
        if self.load.1 > self.under_load {
            self.load.2 = now + 1000;
        }
        now < self.load.2
    }

    // ---- sending ----

    /// An initiation to peer `n`: made and sent, unless one went less
    /// than REKEY_TIMEOUT ago and this is not a retry, or the peer has no
    /// endpoint or no usable key.
    fn initiate(&mut self, n: usize, retry: bool, time: Time, random: Random<'_>, out: &mut Output) {
        let now = time.ms;
        {
            let peer = &self.peers[n];
            if !retry && peer.last_initiation_sent.is_some_and(|at| now.saturating_sub(at) < REKEY_TIMEOUT) {
                return;
            }
            if peer.endpoint.is_none() || peer.ss.is_none() {
                return;
            }
        }
        // A new handshake, not a retry, gets its own MAX_TIMER_HANDSHAKES
        // (Linux's `if (!is_retry) attempts = 0`; code review, finding 2).
        if !retry {
            self.peers[n].attempts = 0;
        }
        // A new stamp, later than every one sent (the clock may not have
        // moved on, or moved back).
        let mut stamp = noise::tai64n(time.wall_ns);
        if stamp <= self.last_timestamp {
            stamp = self.last_timestamp;
            for byte in stamp.iter_mut().rev() {
                *byte = byte.wrapping_add(1);
                if *byte != 0 {
                    break;
                }
            }
        }
        self.last_timestamp = stamp;
        if let Some((_, old)) = self.peers[n].handshake.take() {
            self.indices.remove(&old);
        }
        let local = self.new_index(n, random);
        let mut message = [0u8; noise::INITIATION_LENGTH];
        message[0] = noise::INITIATION;
        message[4..8].copy_from_slice(&local.to_le_bytes());
        let peer = &mut self.peers[n];
        let made = Initiator::first(CONSTRUCTION, IDENTIFIER, &self.identity, &peer.config.public, ephemeral(random), peer.ss.as_ref(), &stamp, &mut message[8..8 + noise::first_length(noise::TIMESTAMP)]);
        let Ok(initiator) = made else {
            self.indices.remove(&local);
            return;
        };
        let mac1 = cookie::stamp(&mut message, &peer.keys.mac1, peer.cookie.fresh(now));
        peer.cookie.sent(mac1);
        peer.handshake = Some((initiator, local));
        peer.last_initiation_sent = Some(now);
        peer.timers.retransmit = Some(now + REKEY_TIMEOUT + jitter(random));
        Self::authenticated_sent(peer, now);
        let endpoint = peer.endpoint.expect("checked above");
        peer.tx += message.len() as u64;
        out.datagrams.push((endpoint, message.to_vec()));
        out.events.push(Event::Initiated(n, retry));
    }

    /// Any authenticated packet sent: no passive keepalive needed; the
    /// persistent one moved on.
    fn authenticated_sent(peer: &mut Peer, now: u64) {
        peer.timers.keepalive = None;
        if peer.config.keepalive > 0 {
            peer.timers.persistent = Some(now + u64::from(peer.config.keepalive) * 1000);
        }
    }

    fn authenticated_received(peer: &mut Peer, now: u64) {
        peer.timers.new_handshake = None;
        if peer.config.keepalive > 0 {
            peer.timers.persistent = Some(now + u64::from(peer.config.keepalive) * 1000);
        }
    }

    /// `packet` (possibly empty: a keepalive) sealed to peer `n` under its
    /// current keypair and sent; false if there is no keypair it may be
    /// sent under.
    fn seal_and_send(&mut self, n: usize, packet: &[u8], time: Time, random: Random<'_>, out: &mut Output) -> bool {
        let now = time.ms;
        let rekey_after = self.rekey_after;
        let mtu = self.mtu;
        let peer = &mut self.peers[n];
        let (Some(endpoint), Some(keypair)) = (peer.endpoint, peer.current.as_mut()) else { return false };
        if !keypair.can_send(now) {
            return false;
        }
        let counter = keypair.sent;
        keypair.sent += 1;
        let padded = packet.len().next_multiple_of(PADDING).min(mtu.max(packet.len()));
        let mut message = vec![0u8; noise::DATA_HEADER + padded + TAG];
        message[0] = noise::DATA;
        message[4..8].copy_from_slice(&keypair.remote.to_le_bytes());
        message[8..16].copy_from_slice(&counter.to_le_bytes());
        message[16..16 + packet.len()].copy_from_slice(packet);
        let tag = primitives::seal(&keypair.send.0, counter, &[], &mut message[16..16 + padded]);
        message[16 + padded..].copy_from_slice(&tag);
        // Keep the key fresh: the initiator rekeys by time; either side
        // after REKEY_AFTER_MESSAGES.
        let stale = keypair.sent > REKEY_AFTER_MESSAGES || (keypair.initiator && now.saturating_sub(keypair.born) >= rekey_after);
        if !packet.is_empty() && peer.timers.new_handshake.is_none() {
            peer.timers.new_handshake = Some(now + KEEPALIVE_TIMEOUT + REKEY_TIMEOUT + jitter(random));
        }
        Self::authenticated_sent(peer, now);
        peer.tx += message.len() as u64;
        out.datagrams.push((endpoint, message));
        if stale {
            self.initiate(n, false, time, random, out);
        }
        true
    }

    /// The staged packets sent, or a keepalive if there are none (what
    /// the initiator does once its session is made - the responder's
    /// confirmation).
    fn send_staged(&mut self, n: usize, time: Time, random: Random<'_>, out: &mut Output) {
        if self.peers[n].staged.is_empty() {
            self.seal_and_send(n, &[], time, random, out);
            return;
        }
        while let Some(packet) = self.peers[n].staged.pop_front() {
            if !self.seal_and_send(n, &packet, time, random, out) {
                self.peers[n].staged.push_front(packet);
                self.initiate(n, false, time, random, out);
                return;
            }
        }
    }

    fn stage(&mut self, n: usize, packet: Vec<u8>, out: &mut Output) {
        let peer = &mut self.peers[n];
        peer.staged.push_back(packet);
        if peer.staged.len() > STAGED_PACKETS {
            peer.staged.pop_front();
            self.drop_for(Dropped::Unsent, out);
        }
    }

    /// An IP packet net handed the card: sealed to its peer, or held
    /// while a handshake is made.
    pub fn send(&mut self, packet: &[u8], time: Time, random: Random<'_>, out: &mut Output) {
        let Some(read) = ip::read(packet) else {
            return self.drop_for(Dropped::Malformed, out);
        };
        let packet = &packet[..read.length];
        let Some(n) = self.allowed.lookup(&read.destination) else {
            return self.drop_for(Dropped::NoPeer, out);
        };
        // Our own datagrams routed back into the tunnel.
        if let Some((from_port, to_port)) = ip::udp_ports(packet) {
            if from_port == self.listen_port && self.peers.iter().any(|p| p.endpoint == Some(Endpoint { address: read.destination, port: to_port })) {
                return self.drop_for(Dropped::Loop, out);
            }
        }
        if !self.seal_and_send(n, packet, time, random, out) {
            self.stage(n, packet.to_vec(), out);
            self.initiate(n, false, time, random, out);
        }
    }

    /// A keepalive to peer `n`, or an initiation if it has no session.
    fn keepalive(&mut self, n: usize, time: Time, random: Random<'_>, out: &mut Output) {
        if !self.seal_and_send(n, &[], time, random, out) {
            self.initiate(n, false, time, random, out);
        }
    }

    // ---- receiving ----

    /// A datagram from `from`.
    pub fn receive(&mut self, datagram: &[u8], from: Endpoint, time: Time, random: Random<'_>, out: &mut Output) {
        match noise::kind(datagram) {
            Some(noise::DATA) => self.receive_data(datagram, from, time, random, out),
            Some(noise::COOKIE_REPLY) => self.receive_cookie(datagram, time, out),
            Some(kind @ (noise::INITIATION | noise::RESPONSE)) => {
                let under_load = self.count_handshake(time.ms);
                let mut source = [0u8; 18];
                let length = from.bytes(&mut source);
                match self.checker.check(datagram, &source[..length], under_load, time.ms, random) {
                    Macs::Bad => return self.drop_for(Dropped::BadMac1, out),
                    Macs::NoCookie if under_load => {
                        let sender = noise::read_u32(datagram, 4);
                        let reply = self.checker.reply(datagram, sender, &source[..length], time.ms, random);
                        out.datagrams.push((from, reply.to_vec()));
                        out.events.push(Event::CookieSent);
                        return self.drop_for(Dropped::NeedsCookie, out);
                    }
                    // (The address alone: the port is the sender's to
                    // choose.)
                    Macs::WithCookie if !self.limiter.allow(&source[..length - 2], time.ms) => return self.drop_for(Dropped::RateLimited, out),
                    _ => {}
                }
                if kind == noise::INITIATION {
                    self.receive_initiation(datagram, from, time, random, out);
                } else {
                    self.receive_response(datagram, from, time, random, out);
                }
            }
            _ => self.drop_for(Dropped::Malformed, out),
        }
    }

    fn roam(&mut self, n: usize, from: Endpoint, out: &mut Output) {
        let peer = &mut self.peers[n];
        if peer.endpoint != Some(from) {
            peer.endpoint = Some(from);
            out.events.push(Event::Roamed(n, from));
        }
    }

    fn receive_initiation(&mut self, message: &[u8], from: Endpoint, time: Time, random: Random<'_>, out: &mut Output) {
        let now = time.ms;
        let mut found = None;
        let peers = &self.peers;
        let mut stamp = [0u8; noise::TIMESTAMP];
        let read = Responder::first(
            CONSTRUCTION,
            IDENTIFIER,
            &self.identity,
            &message[8..8 + noise::first_length(noise::TIMESTAMP)],
            &mut |public| {
                found = peers.iter().position(|peer| peer.config.public == *public);
                // A known peer's kept DH (none kept: its key is of small
                // order - refused); no peer: refused with no DH at all.
                match found {
                    Some(n) => peers[n].ss.clone().map(Some).ok_or(noise::Refused::ZeroDh),
                    None => Err(noise::Refused::UnknownStatic),
                }
            },
            &mut stamp,
        );
        let (responder, n) = match (read, found) {
            (Ok((responder, noise::TIMESTAMP)), Some(n)) if self.peers[n].ss.is_some() => (responder, n),
            (Err(noise::Refused::UnknownStatic), _) | (Ok(_), None) | (Err(noise::Refused::Decrypt), None) => return self.drop_for(Dropped::UnknownPeer, out),
            _ => return self.drop_for(Dropped::BadHandshake, out),
        };
        {
            let peer = &self.peers[n];
            let flood = peer.initiation_at.is_some_and(|at| now.saturating_sub(at) < 1000 / INITIATIONS_PER_SECOND);
            if stamp <= peer.timestamp || flood {
                return self.drop_for(Dropped::Replayed, out);
            }
        }
        let sender = noise::read_u32(message, 4);
        let local = self.new_index(n, random);
        let mut response = [0u8; noise::RESPONSE_LENGTH];
        response[0] = noise::RESPONSE;
        response[4..8].copy_from_slice(&local.to_le_bytes());
        response[8..12].copy_from_slice(&sender.to_le_bytes());
        let psk = self.peers[n].psk.clone();
        let Ok(state) = responder.second(&psk.0, ephemeral(random), &[], &mut response[12..12 + noise::second_length(0)]) else {
            self.indices.remove(&local);
            return self.drop_for(Dropped::BadHandshake, out);
        };
        let (first, second) = state.split();
        let peer = &mut self.peers[n];
        peer.timestamp = stamp;
        peer.initiation_at = Some(now);
        // Our own initiation, if one was waiting, is over (Linux's: the
        // handshake is now the one consumed).
        if let Some((_, old)) = peer.handshake.take() {
            self.indices.remove(&old);
        }
        // (The retransmit timer stays, as Linux's: if both sides initiated
        // at once, each has just dropped its own handshake for the other's,
        // and each refuses the other's response - the retry is what makes
        // a session then. Code review, finding 1.)
        let keypair = Keypair { send: second, receive: first, local, remote: sender, sent: 0, replay: Replay::new(), born: now, initiator: false };
        // The responder's keypair waits as next; previous and any older
        // next go.
        Self::forget_keypair(&mut self.indices, peer.next.replace(keypair));
        Self::forget_keypair(&mut self.indices, peer.previous.take());
        let mac1 = cookie::stamp(&mut response, &peer.keys.mac1, peer.cookie.fresh(now));
        peer.cookie.sent(mac1);
        peer.timers.zero = Some(now + 3 * REJECT_AFTER_TIME);
        peer.handshake_wall = time.wall_ns;
        peer.rx += message.len() as u64;
        peer.tx += response.len() as u64;
        Self::authenticated_received(peer, now);
        Self::authenticated_sent(peer, now);
        self.roam(n, from, out);
        out.datagrams.push((from, response.to_vec()));
        out.events.push(Event::Session(n, false));
    }

    fn receive_response(&mut self, message: &[u8], from: Endpoint, time: Time, random: Random<'_>, out: &mut Output) {
        let now = time.ms;
        let receiver = noise::read_u32(message, 8);
        let Some(&n) = self.indices.get(&receiver) else {
            return self.drop_for(Dropped::UnknownIndex, out);
        };
        let peer = &self.peers[n];
        let Some((initiator, _)) = peer.handshake.as_ref().filter(|(_, local)| *local == receiver) else {
            return self.drop_for(Dropped::UnknownIndex, out);
        };
        let Ok((state, 0)) = initiator.second(&self.identity, &peer.psk.0, &message[12..12 + noise::second_length(0)], &mut []) else {
            return self.drop_for(Dropped::BadHandshake, out);
        };
        let (first, second) = state.split();
        let sender = noise::read_u32(message, 4);
        let peer = &mut self.peers[n];
        peer.handshake = None;
        let keypair = Keypair { send: first, receive: second, local: receiver, remote: sender, sent: 0, replay: Replay::new(), born: now, initiator: true };
        // The initiator's keypair is current at once: a next still
        // pending becomes previous (and the current goes), else the
        // current does.
        let old_previous = match peer.next.take() {
            Some(next) => {
                Self::forget_keypair(&mut self.indices, peer.current.take());
                peer.previous.replace(next)
            }
            None => {
                let current = peer.current.take();
                core::mem::replace(&mut peer.previous, current)
            }
        };
        Self::forget_keypair(&mut self.indices, old_previous);
        peer.current = Some(keypair);
        peer.timers.retransmit = None;
        peer.attempts = 0;
        peer.lastminute = false;
        peer.timers.zero = Some(now + 3 * REJECT_AFTER_TIME);
        peer.handshake_wall = time.wall_ns;
        peer.rx += message.len() as u64;
        Self::authenticated_received(peer, now);
        self.roam(n, from, out);
        out.events.push(Event::Session(n, true));
        self.send_staged(n, time, random, out);
    }

    fn receive_cookie(&mut self, message: &[u8], time: Time, out: &mut Output) {
        let receiver = noise::read_u32(message, 4);
        let Some(&n) = self.indices.get(&receiver) else {
            return self.drop_for(Dropped::UnknownIndex, out);
        };
        let peer = &mut self.peers[n];
        if peer.cookie.consume(message, &peer.keys.cookie, time.ms) {
            out.events.push(Event::CookieTaken(n));
        } else {
            self.drop_for(Dropped::BadCookie, out);
        }
    }

    fn receive_data(&mut self, message: &[u8], from: Endpoint, time: Time, random: Random<'_>, out: &mut Output) {
        let now = time.ms;
        let receiver = noise::read_u32(message, 4);
        let counter = u64::from_le_bytes(message[8..16].try_into().expect("8 bytes"));
        let Some(&n) = self.indices.get(&receiver) else {
            return self.drop_for(Dropped::UnknownIndex, out);
        };
        let peer = &mut self.peers[n];
        let which = if peer.current.as_ref().is_some_and(|k| k.local == receiver) {
            Which::Current
        } else if peer.previous.as_ref().is_some_and(|k| k.local == receiver) {
            Which::Previous
        } else if peer.next.as_ref().is_some_and(|k| k.local == receiver) {
            Which::Next
        } else {
            // The index is a handshake's: no data comes under it.
            return self.drop_for(Dropped::UnknownIndex, out);
        };
        let keypair = match which {
            Which::Current => peer.current.as_mut(),
            Which::Previous => peer.previous.as_mut(),
            Which::Next => peer.next.as_mut(),
        }
        .expect("found above");
        if !keypair.can_receive(now) {
            return self.drop_for(Dropped::ExpiredKey, out);
        }
        let sealed = message.len() - noise::DATA_HEADER - TAG;
        let mut data = message[noise::DATA_HEADER..noise::DATA_HEADER + sealed].to_vec();
        let tag: [u8; TAG] = message[message.len() - TAG..].try_into().expect("16 bytes");
        if !primitives::open(&keypair.receive.0, counter, &[], &mut data, &tag) {
            return self.drop_for(Dropped::BadTag, out);
        }
        // The window only after the tag: a forged packet never moves it.
        if !keypair.replay.take(counter) {
            crypto::ct::wipe(&mut data);
            return self.drop_for(Dropped::ReplayedCounter, out);
        }
        if which == Which::Next {
            // Confirmed: next becomes current, current previous.
            let next = peer.next.take();
            let current = core::mem::replace(&mut peer.current, next);
            let old = core::mem::replace(&mut peer.previous, current);
            Self::forget_keypair(&mut self.indices, old);
            let peer = &mut self.peers[n];
            peer.timers.retransmit = None;
            peer.attempts = 0;
            peer.lastminute = false;
            out.events.push(Event::Confirmed(n));
        }
        let peer = &mut self.peers[n];
        peer.rx += message.len() as u64;
        Self::authenticated_received(peer, now);
        // Keep the key fresh from this side: the initiator, near the end.
        let rekey = !peer.lastminute && peer.current.as_ref().is_some_and(|k| k.initiator && now.saturating_sub(k.born) >= REJECT_AFTER_TIME - KEEPALIVE_TIMEOUT - REKEY_TIMEOUT);
        if rekey {
            peer.lastminute = true;
        }
        self.roam(n, from, out);
        if rekey {
            self.initiate(n, false, time, random, out);
        }
        // Confirmed: what waited here goes now, as Linux's receive path
        // sends the staged packets once a next keypair is confirmed (the
        // responder had packets of its own to send - both sides
        // initiating at once leaves them here; code review, finding 1).
        if which == Which::Next && !self.peers[n].staged.is_empty() {
            self.send_staged(n, time, random, out);
        }
        if data.is_empty() {
            return;
        }
        let Some(read) = ip::read(&data) else {
            crypto::ct::wipe(&mut data);
            return self.drop_for(Dropped::NotAllowed, out);
        };
        if self.allowed.lookup(&read.source) != Some(n) || ip::martian(&read) {
            crypto::ct::wipe(&mut data);
            return self.drop_for(Dropped::NotAllowed, out);
        }
        data.truncate(read.length);
        let peer = &mut self.peers[n];
        match peer.timers.keepalive {
            None => peer.timers.keepalive = Some(now + KEEPALIVE_TIMEOUT),
            Some(_) => peer.another_keepalive = true,
        }
        out.packets.push(data);
    }

    // ---- the clock ----

    /// Every timer due by `time` run.
    pub fn tick(&mut self, time: Time, random: Random<'_>, out: &mut Output) {
        let now = time.ms;
        let due = |at: Option<u64>| at.is_some_and(|at| now >= at);
        for n in 0..self.peers.len() {
            if due(self.peers[n].timers.retransmit) {
                let peer = &mut self.peers[n];
                peer.timers.retransmit = None;
                if peer.attempts > MAX_TIMER_HANDSHAKES {
                    // Given up: nothing more is tried until a packet is
                    // sent to the peer again.
                    peer.timers.keepalive = None;
                    let staged = peer.staged.len();
                    peer.staged.clear();
                    if peer.timers.zero.is_none() {
                        peer.timers.zero = Some(now + 3 * REJECT_AFTER_TIME);
                    }
                    if let Some((_, old)) = peer.handshake.take() {
                        self.indices.remove(&old);
                    }
                    peer.attempts = 0;
                    for _ in 0..staged {
                        self.drop_for(Dropped::Unsent, out);
                    }
                    out.events.push(Event::GaveUp(n));
                } else {
                    peer.attempts += 1;
                    self.initiate(n, true, time, random, out);
                }
            }
            if due(self.peers[n].timers.keepalive) {
                self.peers[n].timers.keepalive = None;
                self.keepalive(n, time, random, out);
                let peer = &mut self.peers[n];
                if peer.another_keepalive {
                    peer.another_keepalive = false;
                    peer.timers.keepalive = Some(now + KEEPALIVE_TIMEOUT);
                }
            }
            if due(self.peers[n].timers.new_handshake) {
                self.peers[n].timers.new_handshake = None;
                self.initiate(n, false, time, random, out);
            }
            if due(self.peers[n].timers.zero) {
                let peer = &mut self.peers[n];
                peer.timers.zero = None;
                let (current, previous, next) = (peer.current.take(), peer.previous.take(), peer.next.take());
                let handshake = peer.handshake.take();
                for keypair in [current, previous, next] {
                    Self::forget_keypair(&mut self.indices, keypair);
                }
                if let Some((_, old)) = handshake {
                    self.indices.remove(&old);
                }
                out.events.push(Event::Zeroed(n));
            }
            if due(self.peers[n].timers.persistent) {
                self.peers[n].timers.persistent = None;
                self.keepalive(n, time, random, out);
            }
        }
    }

    /// The interface up: each peer with a persistent keepalive and an
    /// endpoint is sent one - a handshake first, as it has no session -
    /// as Linux does when the setting is made on an interface that is up
    /// (`wg_packet_send_keepalive` from `set_peer`). The others wait for
    /// something to send.
    pub fn up(&mut self, time: Time, random: Random<'_>, out: &mut Output) {
        for n in 0..self.peers.len() {
            if self.peers[n].config.keepalive > 0 && self.peers[n].endpoint.is_some() {
                self.keepalive(n, time, random, out);
            }
        }
    }

    /// Every packet waiting and every key let go of (the tunnel taken
    /// down); the keys are wiped as they go (`Secret`'s drop).
    pub fn clear(&mut self) {
        for peer in &mut self.peers {
            peer.current = None;
            peer.previous = None;
            peer.next = None;
            peer.handshake = None;
            peer.staged.clear();
            peer.timers = Timers::default();
        }
        self.indices.clear();
    }
}

#[cfg(test)]
#[path = "device_tests.rs"]
mod tests;
