//! What one machine on a network does: the stack.
//!
//! It is handed every frame the card received (`receive`) and the time
//! (`tick`), and is asked to send things (`send_udp`, `send_echo`) and
//! to make connections (`tcp_connect`, `tcp_listen`).
//! Frames to put on the wire go out through a `Wire`; what arrived for
//! the programs above comes back as a `Received`. No card, no clock
//! and no channel in here: a host test plays the whole network.
//!
//! What it does by itself, without anyone above knowing:
//!
//!   - answers "who has my address?" (ARP), and asks that of others
//!     before it sends to them, remembering the answers for a minute;
//!   - holds a packet back while it asks, and sends it when the answer
//!     comes - or drops it after three questions and three seconds;
//!   - answers pings;
//!   - decides where a packet goes (K57): out of which card - an
//!     interface each, with its own address and network - and to whom:
//!     the machine itself if it is on that card's network, else a
//!     router. The routing table: each interface's network, the routes
//!     set (`set_routes`), and a default by way of each interface's
//!     router; the longest match wins;
//!   - keeps the TCP connections (each one is a `tcp::Connection`):
//!     finds the one a segment belongs to, makes a new one when a SYN
//!     arrives for a port that is listened on, says "no such
//!     connection" (a RST) to everything else, and writes the headers
//!     of what the connections have to send.
//!
//! Time is a number of milliseconds from anywhere, only ever compared.

use alloc::collections::{BTreeMap, VecDeque};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

use crate::sync::{Mutex, RwLock};

use crate::tcp::{Buffers, Connection, State};
use crate::wire::{arp, ethernet, icmp, ipv4, ipv6, tcp, udp, Bad};
use crate::{Ip, Ipv4, Ipv6, Mac, EVERYONE};

/// IPv6 (K36): its addresses, Neighbour Discovery, and its packets in
/// and out - the rest of the stack takes either kind of address.
#[path = "stack6.rs"]
mod six;
/// The firewall inside the stack (K305).
#[path = "stack_wall.rs"]
mod wall;
pub use six::{Address6, State6};

/// The longest frame: 14 bytes of Ethernet, 1500 of packet.
pub const FRAME_MAX: usize = 1514;
/// The most TCP data in one segment the card cuts into frames (K58's
/// TSO), and the longest such frame (abi::nic::SEGMENTED_MAX).
pub const SEGMENT_MAX: usize = 16 * 1024;
pub const SEGMENTED_MAX: usize = INNER_AT + tcp::HEADER + SEGMENT_MAX;
/// The longest segment for a card that takes large ones (K228 step 2,
/// `Offloads::large`; abi::nic::SEGMENTED_LARGE): 64 KiB less one,
/// headers and all, under Linux's GSO limit - and the TCP data and
/// options it has room for.
pub const SEGMENTED_LARGE: usize = 64 * 1024 - 1;
pub const SEGMENT_LARGE: usize = SEGMENTED_LARGE - INNER_AT - tcp::HEADER;
const IP_AT: usize = ethernet::HEADER;
const INNER_AT: usize = IP_AT + ipv4::HEADER;
/// Where an IPv6 packet's payload starts (K36): its header is 20 bytes
/// longer.
const INNER6_AT: usize = IP_AT + ipv6::HEADER;

/// Where the payload of a packet to `to` starts in a frame.
fn inner_at(to: Ip) -> usize {
    match to {
        Ip::V4(_) => INNER_AT,
        Ip::V6(_) => INNER6_AT,
    }
}
/// The most payload one frame carries: more is sent in pieces (K34).
pub const PIECE_MAX: usize = FRAME_MAX - INNER_AT;
/// The most data one UDP datagram carries: in one frame if it fits,
/// else in pieces (K34). 16 KiB, as a message to a program does.
pub const UDP_PAYLOAD_MAX: usize = 16 * 1024;
/// The longest packet put together from pieces here: a UDP datagram
/// of UDP_PAYLOAD_MAX. A longer one is not wanted.
pub const WHOLE_MAX: usize = udp::HEADER + UDP_PAYLOAD_MAX;
/// How many packets can be being put together at once, and how long
/// the pieces of one are kept waiting for the rest (RFC 791's 15
/// seconds at least; Linux keeps them 30).
const WHOLES: usize = 4;
pub const PIECES_KEEP_MS: u64 = 30_000;
/// The size of the key the connections' first numbers are made with
/// (`Stack::seed`, K29).
pub const SECRET: usize = 32;
/// The most data in one ping.
pub const ECHO_DATA_MAX: usize = FRAME_MAX - INNER_AT - icmp::HEADER;

/// How often "who has this address?" is asked before giving up, and
/// how long each answer is waited for.
pub const ARP_TRIES: u8 = 3;
pub const ARP_RETRY_MS: u64 = 1000;
/// How long an answer is believed. Cards are replaced and addresses
/// move: after this, the question is asked again.
pub const ARP_KEEP_MS: u64 = 60_000;

/// How many TCP connections there can be at once, for the whole
/// machine (K203: 64 before - CPython's test_manager, a connection per
/// proxy, ran out). Shared out among the shards (`Stack::with_shards`),
/// TCP_CONNECTIONS / shards places each: 256 with one shard, 64 with
/// SHARDS_MAX. A ceiling, not a cost: a connection's buffers grow as it
/// is used. What bounds it is the service's handles (abi::HANDLES_MAX,
/// 1024): net holds a stream channel for each connection, besides its
/// sockets' and listeners' (user/src/bin/net.rs checks the sum), and
/// each connection's rings (K210) are 260 KiB of the service's memory.
pub const TCP_CONNECTIONS: usize = 256;
/// The most shards (K203): one per CPU at most, and 4 at most - step 4's
/// gate decides whether more than one is used.
pub const SHARDS_MAX: usize = 4;
/// How many free ports `Stack::port_for` tries for the shard it wants:
/// with 4 shards, the chance that none of 8 lands there is a tenth.
const PORT_TRIES: usize = 8;
/// The free ports `claim_tcp_port` looks at for one on the shard asked
/// (net-fast-4): with four shards, one in 10,000 misses it, where
/// PORT_TRIES' eight missed one in ten - a shard's thread asked straight
/// hands a miss on to the shard it lands on.
const CLAIM_TRIES: usize = 32;
/// How many ports can be listened on at once (16 before K203: test_ftplib's
/// servers, left running by failed set-ups, held them all), and how many
/// connections to one such port may be waiting - half made, or made and
/// not yet taken by its program.
pub const TCP_LISTENERS: usize = 64;
pub const TCP_BACKLOG: usize = 16;
/// In a batch (K228), data in order is acknowledged at least every this
/// many segments: 2, as RFC 9293 (3.8.6.3) and RFC 1122 (4.2.3.2) ask -
/// and at least every this many full-sized segments' bytes (the MSS this
/// side said), so that a segment the card joined (k228-rx-1: up to 64
/// KiB, some 45 full-sized ones) is answered at once, as Linux answers
/// one of more than a full-sized segment, not held for a second.
/// Over the tap (k228-1's journal) TCP in was about 300 MB/s with 2,
/// 370 with 4, 420 with 8 and 485 with one acknowledgment a batch; the
/// rule is kept, and the gain left to joined segments from the card
/// (K228's step 3), which need fewer acknowledgments by RFC too.
const ACK_EVERY: usize = 2;
/// What each TCP connection keeps each way (K228): the most it has on
/// its way unacknowledged, and the most window it offers. 16 KiB each
/// way held a connection through a card to 16 KiB a round trip. The
/// receive side 1 MiB (net-fast-2; 256 KiB before), the most a window
/// scale lets `Connection::new` take: on a tap TCP in went from 1.5 to
/// 1.6 GB/s (with the program's ring the limit then). The send side 1
/// MiB too (net-fast-3; 256 KiB before): on a tap with 2 CPUs TCP out
/// went from 1.4-2.4 to 2.5-2.9 GB/s, and to 3.8-4.0 with the service
/// sending a program's records together. Only a limit: the buffer
/// starts at 16 KiB and doubles as data waits in it, and gives the
/// memory back once idle (`tcp::Ring`), as Linux grows a connection's
/// buffers only as they are used - though a connection to a slow
/// reader may hold its whole 1 MiB to send, four times what it could.
pub const TCP_BUFFERS: Buffers = Buffers { send: 1024 * 1024, receive: 1024 * 1024 };
/// The longest TCP segment over IPv6 (K36): a frame less the two
/// headers, IPv6's being 40 bytes.
pub const MSS6: u16 = (FRAME_MAX - INNER6_AT - tcp::HEADER) as u16;

/// How many other machines' card addresses are remembered at once.
const NEIGHBOURS: usize = 16;
/// How many frames are held back, waiting for a card's address: all
/// the pieces of a datagram of UDP_PAYLOAD_MAX (K34), and some.
const HELD: usize = 16;

/// A rule of the packet filter (K56): packets from `from`/`prefix`
/// (prefix 0: from anywhere), of `protocol` (0: any), to `port` on
/// this machine (0: any; a rule with a port never matches ICMP) are
/// dropped.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rule {
    pub from: Ipv4,
    pub prefix: u8,
    pub protocol: u8,
    pub port: u16,
}

/// How many rules the filter has room for.
pub const RULES_MAX: usize = 16;

/// Who this machine is on its network.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Config {
    pub mac: Mac,
    pub address: Ipv4,
    /// How many leading bits of the address name the network: with
    /// 24, every 10.0.2.x is a neighbour.
    pub prefix: u8,
    /// The router: where packets for everywhere else go. `Ipv4::NONE`
    /// if there is none.
    pub gateway: Ipv4,
}

/// A route (K57): packets for `network`/`prefix` go out of interface
/// `interface`, to `via` (a router on that interface's network), or
/// straight to their machine if `via` is `Ipv4::NONE`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RouteRule {
    pub network: Ipv4,
    pub prefix: u8,
    pub via: Ipv4,
    pub interface: usize,
}

/// What a route in the table is (K209), in the order a lookup prefers
/// them between two as long: one set, then an interface's network,
/// then a default by way of an interface's router.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum RouteKind {
    Default = 0,
    Network = 1,
    Set = 2,
}

/// Where a line of the routing table came from (K209), as Linux's
/// `proto kernel`, `proto dhcp` and `proto static`: what a new lease may
/// replace (`Dhcp`), and what it may not (`Admin`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RouteOrigin {
    /// An interface's own network: there while it has an address.
    Link,
    /// A lease's router.
    Dhcp,
    /// Set by a program given net.admin: there until one takes it away,
    /// or its card goes.
    Admin,
}

/// One line of the routing table, as `table` gives it (K209).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TableRoute {
    pub network: Ipv4,
    pub prefix: u8,
    /// The router; `Ipv4::NONE`: straight to the machine.
    pub via: Ipv4,
    pub interface: usize,
    pub kind: RouteKind,
    pub origin: RouteOrigin,
}

/// Why a route, or a router, is not taken (K209).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RouteRefused {
    /// No such interface.
    NoInterface,
    /// A prefix over 32, or an address with bits past the prefix.
    BadNetwork,
    /// The router is not a neighbour on that interface's network (or
    /// is this machine, or the interface has no address yet).
    NotNeighbour,
    /// ROUTES_MAX set already.
    NoRoom,
}

/// Routes set at most, and interfaces at most.
pub const ROUTES_MAX: usize = 16;
pub const INTERFACES_MAX: usize = 4;

/// What the card is to do with a frame (K58), as abi::nic's HINT:
/// finish its checksum - the TCP or UDP header at `checksum_start`
/// from the frame's start, its checksum `checksum_offset` into it - and
/// perhaps cut a TCP segment into frames of `segment` bytes of data.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Hint {
    pub checksum_start: u16,
    pub checksum_offset: u16,
    pub segment: u16,
}

impl Hint {
    /// A segment cut into frames here, as a card would (K58's TSO, for a
    /// wire that cannot): each `segment` bytes of data after the same
    /// headers, its IP length, number and sum, its TCP sequence number
    /// and sum right, FIN and PSH on the last only.
    pub fn cut(&self, frame: &[u8]) -> Vec<Vec<u8>> {
        let start = usize::from(self.checksum_start);
        let Some(&offset) = frame.get(start + 12) else { return Vec::new() };
        let headers = start + usize::from(offset >> 4) * 4;
        let (Some(head), Some(data)) = (frame.get(..headers), frame.get(headers..)) else { return Vec::new() };
        let mss = usize::from(self.segment).max(1);
        let sequence = u32::from_be_bytes([head[start + 4], head[start + 5], head[start + 6], head[start + 7]]);
        let identification = u16::from_be_bytes([head[IP_AT + 4], head[IP_AT + 5]]);
        let pieces: Vec<&[u8]> = data.chunks(mss).collect();
        let mut out = Vec::new();
        for (n, piece) in pieces.iter().enumerate() {
            let mut f = head.to_vec();
            f.extend_from_slice(piece);
            let total = (f.len() - IP_AT) as u16;
            f[IP_AT + 2..IP_AT + 4].copy_from_slice(&total.to_be_bytes());
            f[IP_AT + 4..IP_AT + 6].copy_from_slice(&identification.wrapping_add(n as u16).to_be_bytes());
            f[IP_AT + 10..IP_AT + 12].copy_from_slice(&[0, 0]);
            let sum = crate::checksum::of(&f[IP_AT..start]);
            f[IP_AT + 10..IP_AT + 12].copy_from_slice(&sum.to_be_bytes());
            f[start + 4..start + 8].copy_from_slice(&sequence.wrapping_add((n * mss) as u32).to_be_bytes());
            if n + 1 < pieces.len() {
                f[start + 13] &= !(tcp::FIN | tcp::PSH);
            }
            // The pseudo-header's sum came without the length: added.
            let length = (f.len() - start) as u32;
            let at = start + usize::from(self.checksum_offset);
            let partial = u32::from(u16::from_be_bytes([f[at], f[at + 1]])) + length;
            let folded = !crate::checksum::finish(partial);
            f[at..at + 2].copy_from_slice(&folded.to_be_bytes());
            self.finish(&mut f);
            out.push(f);
        }
        out
    }

    /// The checksum finished here, as a card would.
    pub fn finish(&self, frame: &mut [u8]) {
        let (start, at) = (usize::from(self.checksum_start), usize::from(self.checksum_start + self.checksum_offset));
        if at + 2 <= frame.len() {
            let mut sum = crate::checksum::of(&frame[start..]);
            if sum == 0 {
                sum = 0xFFFF;
            }
            frame[at..at + 2].copy_from_slice(&sum.to_be_bytes());
        }
    }
}

/// What the card does itself (K58): `Stack::set_offloads`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Offloads {
    /// It finishes the TCP and UDP checksums of what is sent.
    pub checksum: bool,
    /// It cuts a TCP segment of up to SEGMENT_MAX bytes into frames
    /// (TSO). Only with `checksum`.
    pub segment: bool,
    /// And segments of up to SEGMENT_LARGE (K228 step 2): one 64 KiB
    /// segment where four of 16 KiB were - a quarter of the stack's
    /// passes, records and card descriptors for the same bytes. Only
    /// with `segment`.
    pub large: bool,
}

/// Where frames go out.
pub trait Wire {
    fn send(&mut self, frame: &[u8]);

    /// A frame for the card of interface `interface` (K57). A wire with
    /// one card sends every frame on it.
    fn send_on(&mut self, interface: usize, frame: &[u8]) {
        let _ = interface;
        self.send(frame);
    }

    /// `send_hinted`, on interface `interface`'s card.
    fn send_hinted_on(&mut self, interface: usize, frame: &[u8], hint: Hint) {
        let _ = interface;
        self.send_hinted(frame, hint);
    }

    /// A frame with a HINT for the card (K58). Without a card that does
    /// it, the checksum is finished here.
    fn send_hinted(&mut self, frame: &[u8], hint: Hint) {
        if hint.segment != 0 {
            for piece in hint.cut(frame) {
                self.send(&piece);
            }
            return;
        }
        let mut copy = frame.to_vec();
        hint.finish(&mut copy);
        self.send(&copy);
    }

    /// Something was put on queue `queue` (K203 step 3): shard `queue`'s,
    /// or the control path's (the last). The thread that serves it is to
    /// be woken, if that is another than this one. A wire with one
    /// thread has nobody to wake.
    fn wake(&mut self, queue: usize) {
        let _ = queue;
    }
}

impl<F: FnMut(&[u8])> Wire for F {
    fn send(&mut self, frame: &[u8]) {
        self(frame)
    }
}

/// What became of a frame that was received.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Received<'a> {
    /// Dealt with in here: an ARP packet, a ping that was answered.
    Handled,
    /// A datagram for a program. If no program has `to_port`, the
    /// sender should be told so: `Stack::refuse_udp`, with `packet`.
    /// `to` is where it was sent (this machine, everyone, or the mDNS
    /// group), `hops` the TTL or hop limit it came with, `on` the
    /// interface it came in on (mdns-1: Multicast DNS checks all three,
    /// RFC 6762 11).
    Udp { from: Ip, from_port: u16, to: Ip, to_port: u16, hops: u8, on: usize, payload: &'a [u8], packet: &'a [u8] },
    /// The answer to a ping sent from here.
    EchoReply { from: Ip, identifier: u16, sequence: u16, ttl: u8, data: &'a [u8] },
    /// An ICMP error about a datagram sent from `from_port` here to
    /// `to_port` on `to` (K34): `refused` if no program there has the
    /// port (or the machine has no UDP), else it could not be reached.
    /// For the program with `from_port`.
    UdpError { from_port: u16, to: Ip, to_port: u16, refused: bool },
    /// A piece of a packet (K34), kept until the rest come.
    Piece,
    Dropped(Why),
    /// For shard .0, served by another thread (K203 step 3): put on its
    /// queue. Only ever seen inside the stack - `receive_on` says
    /// `Handled` for it.
    Passed(usize),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Why {
    /// Too short, or lengths that do not agree.
    Malformed,
    BadChecksum,
    /// For another machine.
    NotForUs,
    /// A piece of a packet cut up on the way that cannot be put
    /// together (K34): pieces that overlap, a packet longer than
    /// WHOLE_MAX, or no room for another.
    Fragment,
    /// A protocol, or a kind of message, nothing here speaks.
    Unsupported,
    /// A rule of the packet filter says so (K56).
    Filtered,
}

/// What became of something to send.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sent {
    /// On the wire.
    Sent,
    /// Held back until the card that has the address is known.
    Waiting,
    /// Too many packets are being held back already: dropped.
    NoRoom,
    /// More than UDP_PAYLOAD_MAX (or, for a ping, a frame) carries.
    TooBig,
    /// Not on this network, and there is no gateway; or to 0.0.0.0.
    NoRoute,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Counters {
    pub frames_in: u64,
    pub frames_out: u64,
    /// "Who has my address?" answered.
    pub arp_answered: u64,
    pub echoes_answered: u64,
    pub datagrams_in: u64,
    /// Received and not understood: malformed, a wrong checksum.
    pub bad: u64,
    pub not_for_us: u64,
    /// Fragments, and protocols not spoken.
    pub unsupported: u64,
    /// Packets dropped because nobody had the address, or too many
    /// were waiting.
    pub undelivered: u64,
    /// TCP segments that arrived whole.
    pub segments_in: u64,
    /// Segments sent a second time.
    pub segments_again: u64,
    /// Segments answered "no such connection here".
    pub refused: u64,
    /// Packets put together from pieces (K34).
    pub reassembled: u64,
    /// Packets whose pieces were dropped: never all came, overlapped,
    /// or too long (K34).
    pub pieces_dropped: u64,
    /// ICMP errors about what was sent from here, believed (K34).
    pub icmp_errors: u64,
    /// Packets the filter dropped (K56).
    pub filtered: u64,
}

impl Counters {
    /// Both added up, each count to each.
    fn plus(self, other: &Counters) -> Counters {
        Counters {
            frames_in: self.frames_in + other.frames_in,
            frames_out: self.frames_out + other.frames_out,
            arp_answered: self.arp_answered + other.arp_answered,
            echoes_answered: self.echoes_answered + other.echoes_answered,
            datagrams_in: self.datagrams_in + other.datagrams_in,
            bad: self.bad + other.bad,
            not_for_us: self.not_for_us + other.not_for_us,
            unsupported: self.unsupported + other.unsupported,
            undelivered: self.undelivered + other.undelivered,
            segments_in: self.segments_in + other.segments_in,
            segments_again: self.segments_again + other.segments_again,
            refused: self.refused + other.refused,
            reassembled: self.reassembled + other.reassembled,
            pieces_dropped: self.pieces_dropped + other.pieces_dropped,
            icmp_errors: self.icmp_errors + other.icmp_errors,
            filtered: self.filtered + other.filtered,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Neighbour {
    Free,
    /// Asked for `tries` times on interface `on`; to be asked again (or
    /// given up) at `next`.
    Asking { ip: Ip, on: usize, tries: u8, next: u64 },
    Known { ip: Ip, on: usize, mac: Mac, until: u64 },
}

impl Neighbour {
    /// Whether it is `ip` on interface `on`.
    fn is(&self, ip: Ip, on: usize) -> bool {
        match *self {
            Neighbour::Free => false,
            Neighbour::Asking { ip: known, on: known_on, .. } | Neighbour::Known { ip: known, on: known_on, .. } => known == ip && known_on == on,
        }
    }
}

/// A packet waiting for a card's address: the whole frame, all but
/// its first six bytes, and its HINT for the card (K58).
struct Held {
    frame: Vec<u8>,
    hint: Option<Hint>,
}

/// The packets waiting for one address on one interface (K203 step 3):
/// whoever learns the address - an answer to ARP or Neighbour Discovery,
/// on the control path - sends them all, in the order they were held,
/// whichever shard's thread held each.
struct Wait {
    ip: Ip,
    /// The interface they go out of (K57).
    on: usize,
    frames: VecDeque<Held>,
}

enum Route {
    /// Everyone on interface .0's network.
    Everyone(usize),
    /// Out of interface .0, to the machine .1.
    Via(usize, Ip),
    /// Out of interface .0, to the group of IPv6 machines whose cards
    /// take frames to .1 (K36).
    Group(usize, Mac),
    /// This machine itself (K33): 127.0.0.0/8, or its own address.
    Local,
    None,
}

/// Packets this machine sent to itself and has not yet taken (K33),
/// at most this many.
const LOOPED_MAX: usize = 256;

/// A packet being put together from its pieces (K34).
struct Whole {
    /// Which packet: its two ends, its protocol and its number.
    source: Ipv4,
    destination: Ipv4,
    protocol: u8,
    identification: u16,
    /// Its pieces are dropped at this time if they are not all here.
    until: u64,
    /// The payload so far, WHOLE_MAX bytes.
    data: Vec<u8>,
    /// Which of its 8-byte blocks have come.
    have: Vec<bool>,
    /// Its length, once the last piece has come.
    length: Option<usize>,
    /// The first piece's IP header, for the whole packet's.
    header: [u8; ipv4::HEADER],
    /// Its pieces are this machine's own, sent to itself (K305): the
    /// whole is too, and never judged. Pieces from a card and pieces of
    /// its own are never put together in one.
    own: bool,
}

impl Whole {
    /// Whether every block up to the end has come.
    fn complete(&self) -> Option<usize> {
        let length = self.length?;
        self.have[..length.div_ceil(8)].iter().all(|&have| have).then_some(length)
    }
}

/// 127.0.0.1: the address a packet to 127.0.0.0/8 comes from.
pub const LOOPBACK: Ipv4 = Ipv4([127, 0, 0, 1]);

/// A connection, and whose it is.
struct Slot {
    connection: Connection,
    /// This machine's end's address (dhcp-renew-1): the one its segments
    /// go from - an interface's, 127.0.0.1, or IPv6's. When it stops
    /// being this machine's (a lease ended, or gave another address),
    /// the connection is over and its program told
    /// (`Shard::addresses_gone`).
    local: Ip,
    local_port: u16,
    remote: Ip,
    remote_port: u16,
    /// It came in on a port that is listened on, and no program has
    /// taken it yet (`tcp_accept`).
    waiting: bool,
    /// Its program is done with it: forgotten as soon as it is closed.
    released: bool,
    /// Made from here (`tcp_connect`), not accepted: its port is the one
    /// a new connection could take again (`Shard::time_wait_apart`).
    from_here: bool,
    /// Its firewall flow told that it is over (K305, `Firewall::ended`):
    /// once, when the connection closed - not only when the slot is
    /// freed, which waits for its program to let go (the sixth code
    /// review: a RST the firewall could not take as exact, the peer's
    /// data and its RST in one batch, left the flow established for as
    /// long as the program kept the socket).
    ended: bool,
}

/// What every connection reads and few things change (K203's split):
/// the interfaces, the routes, the routers an admin chose and the ones
/// leases named, the filter's rules, what each card does itself, and
/// each interface's IPv6. Changed only by the control path (DHCP, the
/// admin's `ip` and `route`, hotplug, IPv6's own clock), and published
/// as an `Arc`: `Stack::tables` hands the current one out, and a change
/// is made on a copy if anyone still holds the old (`Arc::make_mut`) -
/// a shard working with the old one goes on with it until its next
/// batch.
#[derive(Clone)]
pub struct Tables {
    /// The interfaces (K57): a card each, with its address, network and
    /// router. The first is the one `config` and `set_config` speak of.
    interfaces: Vec<Config>,
    /// The routes set (K57), besides each interface's own network and
    /// router. Each is an admin's (K209): nothing learns routes, and a
    /// lease does not touch them.
    routes: Vec<RouteRule>,
    /// Each interface's router as an admin chose it (K209), `Ipv4::NONE`
    /// for none: kept over what each new lease says, as Linux and the
    /// BSDs keep a static route over a DHCP client's. None: the lease's.
    admin_gateways: [Option<Ipv4>; INTERFACES_MAX],
    /// Each interface's router as its last lease (or `set_interface`)
    /// said, for when an admin's choice is let go.
    learned_gateways: [Ipv4; INTERFACES_MAX],
    /// The firewall's rules and policy (K305; K56's rules among them):
    /// None, off - until the service sets them (`set_firewall`).
    firewall: Option<Arc<crate::firewall::RuleSet>>,
    /// What each interface's card does itself (K58; per card since
    /// net-usb-1: a USB adapter beside a virtio card does none of it).
    offloads: Vec<Offloads>,
    /// Each interface's IPv6 (K36): off until `enable_ipv6`.
    six: Vec<six::Six>,
    /// How many times an interface's IPv4 address has changed
    /// (dhcp-renew-1): a stack whose count is behind looks for
    /// connections on an address no longer this machine's.
    addresses: u64,
    /// The mDNS groups (224.0.0.251, ff02::fb) are taken on every
    /// interface (mdns-1, `set_mdns`): while net's mDNS socket is bound.
    mdns: bool,
}

/// Who has which card address (ARP's and Neighbour Discovery's answers),
/// and the frames held back waiting for one (K203's split): read on
/// every send, changed when an answer comes or an entry ages - behind a
/// reader's lock (`Common`), read by every thread, written by a send
/// that finds nobody known and by the control path.
pub struct Neighbours {
    table: [Neighbour; NEIGHBOURS],
    /// A wait list for each address being asked for; HELD frames in all.
    waits: Vec<Wait>,
}

/// The frame being built, by the control path or by one shard: each has
/// its own (K203).
struct Frame {
    /// (Room for a segment the card cuts up, K58: SEGMENTED_MAX, or
    /// SEGMENTED_LARGE, K228 step 2; an IPv6 header is 20 bytes longer,
    /// K36.)
    out: Vec<u8>,
    /// The HINT for the frame being sent (in `out`), if the card is to
    /// finish its checksum.
    hint: Option<Hint>,
    /// The frame being sent (in `out`) is a TCP segment to this machine
    /// itself whose checksum was left unsummed (K203): it goes back in
    /// as checked. Nothing on a wire ever sees it.
    unsummed: bool,
}

impl Frame {
    fn new() -> Frame {
        Frame { out: alloc::vec![0; SEGMENTED_LARGE + ipv6::HEADER - ipv4::HEADER], hint: None, unsummed: false }
    }
}

/// A set of TCP connections and everything that is only theirs (K203's
/// split): their slots, the acknowledgments their batch holds back, the
/// frame being built for them, and their counters. A connection is on
/// the shard its four-tuple hashes to (`Stack::shard_of`) from its first
/// segment to its last; nothing of one shard's is touched while another
/// shard's connection is served. One shard, served by the one thread,
/// is today's stack; several, each a thread, are K203's later steps.
pub struct Shard {
    /// Which shard it is.
    index: usize,
    /// The connections, by their place in this shard.
    slots: Vec<Option<Slot>>,
    /// Each place's ends - its port here, the other's port and address -
    /// as `slots` has them: what `find` looks through for every segment,
    /// a few bytes a place, not a whole connection's.
    ends: Vec<Option<(u16, u16, Ip)>>,
    /// K228: while frames are received in a batch (`begin_batch` to
    /// `end_of_batch`), this shard's connections that took one segment
    /// of data in order and whose answer waits for `end_of_batch`, or
    /// for their second such segment, or for ACK_EVERY full-sized
    /// segments' bytes - whichever comes first: (place, segments held,
    /// bytes held).
    deferred: Vec<(usize, usize, usize)>,
    frame: Frame,
    counters: Counters,
    /// Ports held for a TIME-WAIT whose place was given back (K203,
    /// `Shard::time_wait_apart`): each counted in use (`Common::ports`)
    /// until the tick it says, HELD_PORTS_MAX at most.
    held_ports: Vec<HeldPort>,
}

/// A port held for a TIME-WAIT given back its place (`held_ports`): the
/// port held, and the TIME-WAIT's own ends - this machine's port, the
/// other's, its address - to answer the other end's FIN asked for again
/// as the TIME-WAIT would have (`answer_held`).
#[derive(Clone, Copy)]
struct HeldPort {
    port: u16,
    local_port: u16,
    remote_port: u16,
    remote: Ip,
    until: u64,
}

/// The most ports the machine holds for TIME-WAITs given back their
/// places (one each), whatever its shards: beyond them a TIME-WAIT keeps
/// its place, as any other. A quarter of the ports a connection from
/// here is given (`EPHEMERAL_FIRST..=65535`): it was 4096 a shard, and
/// four shards could hold all 16384, so that no connect found a free
/// port (k203-threads-2's review, `free_tcp_port`).
const HELD_PORTS_MAX: usize = 4096;

/// The first port a connection from here, or a listener that asked for
/// none, is given (IANA's dynamic ports, 49152 to 65535).
pub const EPHEMERAL_FIRST: u16 = 49152;

impl Shard {
    fn new(index: usize, places: usize) -> Shard {
        Shard {
            index,
            slots: (0..places).map(|_| None).collect(),
            ends: alloc::vec![None; places],
            deferred: Vec::new(),
            frame: Frame::new(),
            counters: Counters::default(),
            held_ports: Vec::new(),
        }
    }

    fn free_place(&self) -> Option<usize> {
        self.slots.iter().position(Option::is_none)
    }

    /// A free place that is not owed to a connection to itself whose SYN
    /// has not come yet (`Common::promised`): what any new connection
    /// here may take.
    fn free_place_leaving(&self, common: &Common) -> Option<usize> {
        let free = self.slots.iter().filter(|slot| slot.is_none()).count();
        if free > common.promised[self.index].load(Ordering::Acquire) { self.free_place() } else { None }
    }

    /// `slot` in place `place` - its port counted as used, and the
    /// shard's load (K203 step 3: others look at both).
    fn fill(&mut self, common: &Common, place: usize, slot: Slot) {
        *common.ports.lock().entry(slot.local_port).or_insert(0) += 1;
        common.loads[self.index].fetch_add(1, Ordering::Relaxed);
        self.ends[place] = Some((slot.local_port, slot.remote_port, slot.remote));
        self.slots[place] = Some(slot);
    }

    /// A connection between two ends of this machine, in TIME-WAIT and
    /// let go of by its program (K203; K264's test_manager ran out of
    /// its 256 places with connections closed in bursts, each end that
    /// closed first holding its place for TIME_WAIT_MS): its place given
    /// back at once, and the port of the end that made the connection -
    /// this one's, or the other's, both this machine's - held in its
    /// stead until TIME-WAIT would have ended. TIME-WAIT is there to
    /// answer the other end's FIN again if the last ACK was lost, and
    /// to keep the four numbers from a new connection while old
    /// segments may still arrive. Through loopback nothing is late or
    /// doubled - both ends are on this shard (step 4), its queue taken
    /// in order - so the second needs only the four numbers kept from
    /// use: the connecting end's port is not free (`tcp_port_free`)
    /// until then, and a connection is made only from a free port (the
    /// other port is the listener's, and listened on again at once, as
    /// before: a program that listens on it anew must not hear
    /// EADDRINUSE for 10 s). A FIN asked again (the ACK dropped from a
    /// full queue) finds no connection, and is answered with an ACK as
    /// the TIME-WAIT would have answered it (`answer_held`; it was a
    /// RST, counted as "no such connection" - k203-threads-2's review).
    /// False: kept in its place (another kind of connection, or
    /// HELD_PORTS_MAX ports held on the machine).
    fn time_wait_apart(&mut self, common: &Common, tables: &Tables, place: usize) -> bool {
        let Some(slot) = self.slots[place].as_ref() else { return false };
        // Through loopback: the rule `dispatch` loops a frame back by -
        // its route being this machine itself - and not a test of the
        // address beside it (k203-threads-2's review), so that the two
        // cannot come apart if either changes.
        if slot.connection.state() != State::TimeWait || !slot.released || !matches!(tables.route(slot.remote, None), Route::Local) {
            return false;
        }
        let Some(until) = slot.connection.next_timer() else { return false };
        // One more held on the machine, if there is room (every shard's
        // count together, not this one's).
        if common.held.fetch_add(1, Ordering::AcqRel) >= HELD_PORTS_MAX {
            common.held.fetch_sub(1, Ordering::AcqRel);
            return false;
        }
        let port = if slot.from_here { slot.local_port } else { slot.remote_port };
        *common.ports.lock().entry(port).or_insert(0) += 1;
        self.held_ports.push(HeldPort { port, local_port: slot.local_port, remote_port: slot.remote_port, remote: slot.remote, until });
        self.empty(common, place);
        true
    }

    /// A segment for the ends of a TIME-WAIT given back its place
    /// (`time_wait_apart`), while its port is still held: answered as
    /// TIME-WAIT answers anything but a RST - an ACK of all of it, with
    /// the number the other end expects next (a FIN asked for again, its
    /// first ACK lost, ends its LAST-ACK as it should). Whether it was.
    fn answer_held(&mut self, way: &mut Way<'_>, from: Ip, segment: &tcp::Segment<'_>, now: u64, wire: &mut dyn Wire) -> bool {
        if segment.has(tcp::RST) || segment.has(tcp::SYN) {
            return false;
        }
        let ours = |held: &HeldPort| held.local_port == segment.destination_port && held.remote_port == segment.source_port && held.remote == from;
        if !self.held_ports.iter().any(ours) {
            return false;
        }
        let answer = tcp::Segment {
            source_port: segment.destination_port,
            destination_port: segment.source_port,
            sequence: segment.acknowledgment,
            acknowledgment: segment.sequence.wrapping_add(segment.length()),
            flags: tcp::ACK,
            window: 0,
            mss: None,
            options: tcp::Options::NONE,
            payload: &[],
        };
        let source = way.tables.source_for(from, None);
        let length = tcp::write(&mut self.frame.out[inner_at(from)..], source, from, &answer, 0);
        let queue = shard_of(way.keys, way.shards, from, segment.source_port, source, segment.destination_port);
        way.dispatch(&mut self.frame, &mut self.counters, queue, from, ipv4::PROTOCOL_TCP, length, now, wire);
        true
    }

    /// The ports held for TIME-WAITs given back their places, let go of
    /// once their time has come.
    fn let_held_ports_go(&mut self, common: &Common, now: u64) {
        self.held_ports.retain(|&HeldPort { port, until, .. }| {
            let keep = now < until;
            if !keep {
                release_port(common, port);
                common.held.fetch_sub(1, Ordering::AcqRel);
            }
            keep
        });
    }

    /// Place `place` free again.
    fn empty(&mut self, common: &Common, place: usize) {
        if let Some(slot) = self.slots[place].take() {
            if slot.waiting {
                give_backlog(common, slot.local_port);
            }
            release_port(common, slot.local_port);
            common.loads[self.index].fetch_sub(1, Ordering::Relaxed);
        }
        self.ends[place] = None;
    }
}

/// A place in `port`'s backlog (`Common::backlog`), if it has one free:
/// fewer than TCP_BACKLOG connections to it waiting on every shard.
fn take_backlog(common: &Common, port: u16) -> bool {
    let mut backlog = common.backlog.lock();
    let waiting = backlog.entry(port).or_insert(0);
    if *waiting >= TCP_BACKLOG {
        return false;
    }
    *waiting += 1;
    true
}

/// A connection to `port` waits no longer: taken, or ended.
fn give_backlog(common: &Common, port: u16) {
    let mut backlog = common.backlog.lock();
    if let Some(waiting) = backlog.get_mut(&port) {
        *waiting = waiting.saturating_sub(1);
        if *waiting == 0 {
            backlog.remove(&port);
        }
    }
}

/// One use of `port` less (`Common::ports`).
fn release_port(common: &Common, port: u16) {
    let mut ports = common.ports.lock();
    if let Some(count) = ports.get_mut(&port) {
        *count -= 1;
        if *count == 0 {
            ports.remove(&port);
        }
    }
}

/// What waits on a queue (K203): a frame - one this machine sent itself
/// (K33), or one from a card, handed on by the control path to the shard
/// whose connection it is for - or word for a shard's connections from
/// the control path.
enum Item {
    /// `looped`: sent by this machine to itself (counted against
    /// LOOPED_MAX, and not yet counted in); else from interface `on`'s
    /// card, counted in already. `checked`: its TCP or UDP sum known good.
    /// `own`: this machine's to itself (K305: never judged by the
    /// firewall) - not a packet put together from a card's pieces, which
    /// is `looped` and not `own`, with the card's interface.
    Frame { on: usize, frame: Vec<u8>, checked: bool, looped: bool, own: bool },
    /// Nobody answered for this next hop: connections by way of it
    /// will never be made.
    GaveUp(Ip),
    /// The port is no longer listened on: connections to it that no
    /// program took are cut off.
    Unlisten(u16),
}

/// How many frames from a card may wait on one shard's queue: past that,
/// dropped, as a full card drops them, and TCP sends them again.
const PASSED_MAX: usize = 1024;

/// The queues between the stack's threads (K203): one for each shard -
/// the segments for its connections - and one, the last, for the control
/// path - everything else this machine sent itself. Each item has a
/// number, so that one thread taking from several (`take_looped`) takes
/// them in about the order they were put there. Exactly within a queue:
/// numbered under its lock. Across queues not exactly: the number is
/// taken from one counter, but two threads putting on two queues at once
/// may each push in either order, and a taker that looks between the
/// pushes takes the later number first (k203-threads-2's review). What
/// is kept in order is what needs it: a loopback connection's segments
/// all go on one queue, its shard's (both its ends hash to one shard,
/// step 4); across queues, an item taken a little early is only what a
/// network does anyway, and each protocol here copes with it. Each
/// queue has its own lock (k203-threads-2): a shard's
/// thread takes from its queue alone, and others only put there - one
/// lock for them all was taken by every thread for every segment, and
/// four shard threads carried less through loopback than one.
struct Loopback {
    queues: Vec<Mutex<Queue>>,
    /// The number the next item put on any queue takes.
    next: AtomicU64,
    /// Frames sent to itself on all the queues: LOOPED_MAX at most, for
    /// the machine.
    count: AtomicUsize,
}

/// One queue of `Loopback`'s: its items in the order put, how many are
/// frames from a card, and buffers its thread is done with.
struct Queue {
    items: VecDeque<(u64, Item)>,
    passed: usize,
    /// Frames' buffers given back once received (`Loopback::give_back`),
    /// for the next frames put here (`Loopback::buffer`): a segment
    /// through loopback is up to 64 KiB, and a block that big taken
    /// from the heap and given back for every one - the heap's lock,
    /// its pages handed back to the kernel and touched again - cost
    /// more than the segment's work (k203-threads-2). SPARE_MAX at most.
    spare: Vec<Vec<u8>>,
}

/// The most buffers a queue keeps for frames to come.
const SPARE_MAX: usize = 8;

impl Loopback {
    fn new(queues: usize) -> Loopback {
        Loopback { queues: (0..queues).map(|_| Mutex::new(Queue { items: VecDeque::new(), passed: 0, spare: Vec::new() })).collect(), next: AtomicU64::new(0), count: AtomicUsize::new(0) }
    }

    /// A buffer for a frame to put on queue `queue`, empty: one its
    /// thread gave back, or a new one.
    fn buffer(&self, queue: usize) -> Vec<u8> {
        let at = queue.min(self.queues.len() - 1);
        self.queues[at].lock().spare.pop().unwrap_or_default()
    }

    /// `frame`'s buffer, received from queue `queue`, kept for another
    /// frame to it - if it has fewer than SPARE_MAX.
    fn give_back(&self, queue: usize, mut frame: Vec<u8>) {
        frame.clear();
        let at = queue.min(self.queues.len() - 1);
        let mut queue = self.queues[at].lock();
        if queue.spare.len() < SPARE_MAX {
            queue.spare.push(frame);
        }
    }

    /// `frame` sent to this machine itself onto queue `queue`, with
    /// whether its TCP checksum is known good: false, not put, if
    /// LOOPED_MAX are waiting.
    fn push(&self, queue: usize, frame: Vec<u8>, checked: bool) -> bool {
        self.put(queue, Item::Frame { on: 0, frame, checked, looped: true, own: true })
    }

    /// A packet put together from pieces that came on interface `on`
    /// (K34), onto the control path's queue: counted as looped, judged as
    /// from that card (K305 review B1) - unless its pieces were this
    /// machine's own (`own`), sent to itself.
    fn push_whole(&self, queue: usize, frame: Vec<u8>, on: usize, own: bool) -> bool {
        self.put(queue, Item::Frame { on, frame, checked: false, looped: true, own })
    }

    /// `item` onto queue `queue`: false if it is a card's frame and the
    /// queue has PASSED_MAX of those, or one this machine sent itself
    /// and LOOPED_MAX wait.
    fn put(&self, queue: usize, item: Item) -> bool {
        let at = queue.min(self.queues.len() - 1);
        let mut queue = self.queues[at].lock();
        match item {
            // (Counted up first: two threads at the last place do not
            // both take it.)
            Item::Frame { looped: true, .. } => {
                if self.count.fetch_add(1, Ordering::AcqRel) >= LOOPED_MAX {
                    self.count.fetch_sub(1, Ordering::AcqRel);
                    return false;
                }
            }
            Item::Frame { looped: false, .. } if queue.passed >= PASSED_MAX => return false,
            Item::Frame { looped: false, .. } => queue.passed += 1,
            _ => {}
        }
        // (Numbered under the queue's lock: a queue's items in order.)
        let n = self.next.fetch_add(1, Ordering::Relaxed);
        queue.items.push_back((n, item));
        true
    }

    /// The item with the lowest number of those at the fronts of the
    /// queues `mine` says are this thread's (the first put, but for
    /// items put on two queues at once: `Loopback`), and the queue it
    /// was on. Only their thread
    /// takes from them, so the front found is still there when taken;
    /// others only add behind.
    fn pop(&self, mine: &dyn Fn(usize) -> bool) -> Option<(usize, Item)> {
        let at = (0..self.queues.len()).filter(|&q| mine(q)).filter_map(|q| self.queues[q].lock().items.front().map(|(n, _)| (*n, q))).min()?.1;
        let mut queue = self.queues[at].lock();
        let (_, item) = queue.items.pop_front()?;
        match item {
            Item::Frame { looped: true, .. } => {
                self.count.fetch_sub(1, Ordering::AcqRel);
            }
            Item::Frame { looped: false, .. } => queue.passed -= 1,
            _ => {}
        }
        Some((at, item))
    }

    /// Whether anything waits on the queues `mine` says are this thread's.
    fn any(&self, mine: &dyn Fn(usize) -> bool) -> bool {
        (0..self.queues.len()).any(|q| mine(q) && !self.queues[q].lock().items.is_empty())
    }

    /// The number the next item takes (for tests that serve in step).
    #[cfg(test)]
    fn next(&self) -> u64 {
        self.next.load(Ordering::Relaxed)
    }

    /// How many items wait on queue `q`.
    #[cfg(test)]
    fn len(&self, q: usize) -> usize {
        self.queues[q].lock().items.len()
    }

    /// How many items wait on all the queues.
    #[cfg(test)]
    fn total(&self) -> usize {
        (0..self.queues.len()).map(|q| self.len(q)).sum()
    }
}

/// What the stack's threads share (K203 step 3). A `Stack` with every
/// shard is the whole stack, as on one thread; `Stack::split` hands a
/// shard to another `Stack`, for another thread, and the two share this.
///
/// The locks, and the order they are taken in when one is held while
/// another is: `listening`, then `neighbours`, then a queue of
/// `looped`'s, then `ports`, then `tables`. None is held across a send to a `Wire`; a
/// frame found waiting is taken out under the lock and sent after.
pub struct Common {
    /// Read on every send; written when an address is asked for or
    /// learnt, or ages.
    neighbours: RwLock<Neighbours>,
    /// A queue per shard and the control path's, each with its lock.
    looped: Loopback,
    /// A number for each IPv4 packet sent (for putting fragments
    /// together, which matters to others even if not here): an atomic
    /// of 32 bits, of which a packet takes the low 16 - every target
    /// TheTaaJ builds for has 32-bit atomics, not all 16-bit ones.
    identification: AtomicU32,
    /// The ports listened on; 0 is a free place. Changed at listen and
    /// unlisten only; read for a SYN.
    listening: RwLock<[u16; TCP_LISTENERS]>,
    /// The ports of this machine that connections use, with how many
    /// (and those set aside for a connection being made on another
    /// thread, `reserve_port`): what `tcp_port_free` looks at.
    ports: Mutex<BTreeMap<u16, u32>>,
    /// The ports every shard holds for TIME-WAITs given back their
    /// places (`Shard::held_ports`), together: HELD_PORTS_MAX at most.
    held: AtomicUsize,
    /// Each shard's connections, kept by whoever serves it.
    loads: [AtomicUsize; SHARDS_MAX],
    /// The connections to each listened port that are waiting - half
    /// made, or made and not taken by its program - on every shard
    /// together: TCP_BACKLOG at most (k228-rest-1: each shard counted its
    /// own, so four shards took four times a listener's backlog, and
    /// cnet's "until nobody takes more" never found the one left over).
    /// Taken at a SYN, given back when the connection is taken or ends.
    backlog: Mutex<BTreeMap<u16, usize>>,
    /// Places promised on each shard (k203-threads-1, bug 5): a
    /// connection from here to a port of its own that is listened on
    /// counts the place its SYN will take at the other end from the
    /// connect until that SYN comes - so that two connects in a row do
    /// not both count one free place, the second's SYN refused.
    promised: [AtomicUsize; SHARDS_MAX],
    /// The tables as the control path last made them, and how many
    /// times it has: a shard's thread takes them when that moves.
    tables: Mutex<Arc<Tables>>,
    generation: AtomicU64,
    /// What each shard served on another thread has counted, as it last
    /// said (`Stack::publish`).
    counted: [Mutex<Counters>; SHARDS_MAX],
    /// The firewall's flows, counters and log (K305).
    firewall: crate::firewall::Firewall,
    /// Each TCP port listened on and UDP port bound, by protocol and
    /// port: how many through "net.admin" or "net.ssh", and through
    /// "net" (the listener policy, K305 review B3). A leaf lock.
    opened: Mutex<BTreeMap<(u8, u16), [u16; 2]>>,
}

/// A frame from the loopback queue (`Stack::take_looped_from`).
pub struct Looped {
    pub on: usize,
    pub frame: Vec<u8>,
    /// Its TCP or UDP sum known good.
    pub checked: bool,
    /// This machine's own, to itself: never judged (K305).
    pub own: bool,
}

/// What sending a frame needs besides the frame (K203): the tables to
/// route by, the neighbours, the queues, the shared packet number and
/// the key (all in `common`). The control path and every shard send
/// through one, each with its own `Frame` and `Counters`.
struct Way<'a> {
    tables: &'a Tables,
    /// The interface a datagram is pinned to (`send_udp_on`), if any.
    pinned: Option<usize>,
    /// The TTL or hop limit a datagram goes with, if not the usual
    /// (`send_udp_as`, mdns-1).
    hops: Option<u8>,
    common: &'a Common,
    secret: &'a [u8; SECRET],
    /// Which shard a connection is on (`shard_of`): SipHash's key and
    /// the card's (Toeplitz's, K228).
    keys: &'a ShardKeys,
    /// How many shards there are (`shard_of`).
    shards: usize,
}

pub struct Stack {
    /// Read-mostly (K203): see `Tables`. On a shard's thread, a copy of
    /// the control path's, taken again when it changes (`refresh`).
    tables: Arc<Tables>,
    /// What this stack's threads share (K203 step 3).
    common: Arc<Common>,
    /// The TCP connections, in shards (K203). None: a shard served by
    /// another `Stack`, on another thread (`split`).
    shards: Vec<Option<Shard>>,
    /// How many connections each shard has room for: TCP_CONNECTIONS
    /// shared out. Connection `n` is place `n % places` of shard
    /// `n / places`.
    places: usize,
    /// This is the control path's stack, not one shard's (`split`): it
    /// answers ARP, pings, Neighbour Discovery, and takes the control
    /// path's queue; its clock asks for addresses and ages them.
    control: bool,
    /// Some shard is served on another thread: the tables are published
    /// for it whenever they change.
    split: bool,
    /// The tables' generation this stack has (`Common::generation`).
    generation: u64,
    /// `Tables::addresses` when this stack last looked for connections
    /// on addresses gone (dhcp-renew-1).
    addresses_seen: u64,
    /// The control path's own: the frame it builds (ARP, ICMP, UDP,
    /// Neighbour Discovery) and its counters.
    frame: Frame,
    counters: Counters,
    /// While a datagram is sent out of one interface whatever the routes
    /// say (`send_udp_on`: DHCP, asking a card's network for an address).
    pinned: Option<usize>,
    /// While a datagram is sent with a TTL of its own (`send_udp_as`).
    hops: Option<u8>,
    /// What the connections' first numbers are made from (`seed`): a
    /// BLAKE2s key.
    secret: [u8; SECRET],
    /// Which shard each connection is on (`shard_of`): keys made from
    /// `secret` when it is given (`seed`).
    keys: ShardKeys,
    /// Packets being put together from their pieces (K34): rare, so the
    /// control path's.
    wholes: Vec<Option<Whole>>,
    /// K228: frames are being received in a batch (`begin_batch`).
    batching: bool,
    /// The firewall was set (`set_firewall`), not put on by K56's
    /// `set_filter` alone: never turned off again.
    walled: bool,
    /// The frame being received is this machine's own, sent to itself
    /// (K305: never judged), and the interface it came on.
    receiving_own: bool,
    /// The frame being received was handed over by the control path
    /// (`Received::Passed`): what it judged there - ICMP's errors about a
    /// connection served here - is not judged again (K305).
    receiving_passed: bool,
    receiving_on: usize,
}

/// The tables, being changed by the control path: published for the
/// shards' threads once the change is made (when the guard goes), if
/// any shard is on one.
struct TablesMut<'a> {
    tables: &'a mut Arc<Tables>,
    common: &'a Common,
    split: bool,
}

impl core::ops::Deref for TablesMut<'_> {
    type Target = Tables;
    fn deref(&self) -> &Tables {
        self.tables
    }
}

impl core::ops::DerefMut for TablesMut<'_> {
    fn deref_mut(&mut self) -> &mut Tables {
        Arc::make_mut(self.tables)
    }
}

impl Drop for TablesMut<'_> {
    fn drop(&mut self) {
        if self.split {
            publish_tables(self.common, self.tables);
        }
    }
}

/// `tables` as the ones the shards' threads are to take.
fn publish_tables(common: &Common, tables: &Arc<Tables>) {
    *common.tables.lock() = Arc::clone(tables);
    common.generation.fetch_add(1, Ordering::Release);
}

impl Tables {
    /// What the card a packet to `to` leaves by does itself (K58): none
    /// for a packet that goes back in to this machine, or nowhere - and
    /// none over IPv6 (K36): what the cards are told is said for IPv4's
    /// header.
    fn offloads_to(&self, to: Ip, pinned: Option<usize>) -> Offloads {
        let on = match (to, self.route(to, pinned)) {
            (Ip::V4(_), Route::Everyone(on) | Route::Via(on, _) | Route::Group(on, _)) => on,
            _ => return Offloads::default(),
        };
        self.offloads.get(on).copied().unwrap_or_default()
    }

    /// Whether a TCP or UDP packet to `to` may leave its checksum to
    /// the card (K58): the card it leaves by does it, and the packet goes
    /// to a card - not back in to this machine.
    fn card_sums(&self, to: Ip, pinned: Option<usize>) -> bool {
        self.offloads_to(to, pinned).checksum
    }

    /// Whether `via` is a router interface `on` can hand packets to: a
    /// neighbour on its network, not this machine.
    fn neighbour_router(&self, on: usize, via: Ipv4) -> bool {
        let config = &self.interfaces[on];
        config.address != Ipv4::NONE && via != config.address && via.same_network(config.address, config.prefix) && via != via.network_broadcast(config.prefix)
    }

    /// The interface whose network's broadcast `address` is, if one's.
    fn broadcast_of(&self, address: Ipv4) -> Option<usize> {
        self.interfaces.iter().position(|config| config.prefix < 31 && config.address != Ipv4::NONE && address == config.address.network_broadcast(config.prefix))
    }

    fn is_broadcast(&self, address: Ipv4) -> bool {
        address == Ipv4::BROADCAST || self.broadcast_of(address).is_some()
    }

    /// Whether `ip` is this machine: an interface's address, or
    /// 127.0.0.0/8 (K33).
    /// Whether `ip` is this machine's, of either kind (K36).
    pub fn is_mine_ip(&self, ip: Ip) -> bool {
        match ip {
            Ip::V4(ip) => self.is_mine(ip),
            Ip::V6(ip) => self.is_mine6(ip),
        }
    }

    pub fn is_mine(&self, ip: Ipv4) -> bool {
        ip.0[0] == 127 || (ip != Ipv4::NONE && self.interfaces.iter().any(|config| config.address == ip))
    }

    /// The address a packet to `to` comes from: 127.0.0.1 to 127.0.0.0/8,
    /// so that the answer is to the address that was asked; else the
    /// address of the interface it goes out of (K57) - the first's if it
    /// goes nowhere, or to this machine itself.
    fn source_for(&self, to: Ip, pinned: Option<usize>) -> Ip {
        match to {
            Ip::V4(to) => Ip::V4(self.source_for4(to, pinned)),
            Ip::V6(to) => Ip::V6(self.source_for6(to, pinned)),
        }
    }

    fn source_for4(&self, to: Ipv4, pinned: Option<usize>) -> Ipv4 {
        if to.0[0] == 127 {
            return LOOPBACK;
        }
        if self.is_mine(to) {
            return to;
        }
        match self.route4(to, pinned) {
            Route::Via(on, _) | Route::Everyone(on) | Route::Group(on, _) => self.interfaces[on].address,
            _ => self.interfaces[0].address,
        }
    }

    /// Where a packet for `to` goes (K57): the longest of the routes
    /// that take it - those set, each interface's own network, and a
    /// default by way of each interface's router - with, between two as
    /// long, one set before an interface's network before a default, and
    /// a first interface before a later one. 255.255.255.255 goes out of
    /// the first interface.
    fn route(&self, to: Ip, pinned: Option<usize>) -> Route {
        match to {
            Ip::V4(to) => self.route4(to, pinned),
            Ip::V6(to) => self.route6(to, pinned),
        }
    }

    fn route4(&self, to: Ipv4, pinned: Option<usize>) -> Route {
        if self.is_mine(to) {
            return Route::Local;
        }
        if to == Ipv4::NONE {
            return Route::None;
        }
        if to == Ipv4::BROADCAST {
            return Route::Everyone(pinned.unwrap_or(0));
        }
        if let Some(on) = self.broadcast_of(to) {
            return Route::Everyone(on);
        }
        // A group (mdns-1): out of the interface asked for, else the
        // first, to the group's card address - never to a router (224/4
        // went to the default route before, as any address did).
        if to.is_multicast() {
            let on = pinned.unwrap_or(0);
            return match self.interfaces.get(on) {
                Some(config) if config.address != Ipv4::NONE => Route::Group(on, to.multicast_mac()),
                _ => Route::None,
            };
        }
        // (prefix, rank: 2 set, 1 a network, 0 a default; the route.)
        let mut best: Option<(u8, u8, usize, Ipv4)> = None;
        let mut consider = |prefix: u8, rank: u8, on: usize, via: Ipv4| {
            if best.is_none_or(|(p, r, _, _)| (prefix, rank) > (p, r)) {
                best = Some((prefix, rank, on, via));
            }
        };
        for route in &self.routes {
            if route.network.same_network(to, route.prefix) && self.interfaces[route.interface].address != Ipv4::NONE {
                consider(route.prefix, 2, route.interface, route.via);
            }
        }
        for (on, config) in self.interfaces.iter().enumerate() {
            if config.address != Ipv4::NONE && config.address.same_network(to, config.prefix) {
                consider(config.prefix, 1, on, Ipv4::NONE);
            }
        }
        // (A router through an interface with no address - its lease
        // over, dhcp-renew-1 - is no way out: nothing could go from it.)
        for (on, config) in self.interfaces.iter().enumerate() {
            if config.gateway != Ipv4::NONE && config.address != Ipv4::NONE {
                consider(0, 0, on, config.gateway);
            }
        }
        match best {
            Some((_, _, on, via)) => Route::Via(on, Ip::V4(if via == Ipv4::NONE { to } else { via })),
            None => Route::None,
        }
    }

}

impl Stack {
    pub fn new(config: Config) -> Stack {
        Stack::with_shards(config, 1)
    }

    /// A stack whose connections are spread over `shards` shards (K203
    /// step 2: 1 to SHARDS_MAX), each with TCP_CONNECTIONS / `shards`
    /// places, all served by whoever calls - until `split` hands one to
    /// another thread.
    pub fn with_shards(config: Config, shards: usize) -> Stack {
        let shards = shards.clamp(1, SHARDS_MAX);
        let places = TCP_CONNECTIONS / shards;
        let tables = Arc::new(Tables {
            learned_gateways: [config.gateway, Ipv4::NONE, Ipv4::NONE, Ipv4::NONE],
            interfaces: alloc::vec![config],
            routes: Vec::new(),
            admin_gateways: [None; INTERFACES_MAX],
            firewall: None,
            offloads: alloc::vec![Offloads::default()],
            six: alloc::vec![six::Six::default()],
            addresses: 0,
            mdns: false,
        });
        let common = Common {
            neighbours: RwLock::new(Neighbours { table: [Neighbour::Free; NEIGHBOURS], waits: Vec::new() }),
            looped: Loopback::new(shards + 1),
            identification: AtomicU32::new(0),
            listening: RwLock::new([0; TCP_LISTENERS]),
            ports: Mutex::new(BTreeMap::new()),
            held: AtomicUsize::new(0),
            loads: core::array::from_fn(|_| AtomicUsize::new(0)),
            backlog: Mutex::new(BTreeMap::new()),
            promised: core::array::from_fn(|_| AtomicUsize::new(0)),
            tables: Mutex::new(Arc::clone(&tables)),
            generation: AtomicU64::new(0),
            counted: core::array::from_fn(|_| Mutex::new(Counters::default())),
            firewall: crate::firewall::Firewall::new(),
            opened: Mutex::new(BTreeMap::new()),
        };
        Stack {
            tables,
            common: Arc::new(common),
            shards: (0..shards).map(|s| Some(Shard::new(s, places))).collect(),
            places,
            control: true,
            split: false,
            generation: 0,
            addresses_seen: 0,
            frame: Frame::new(),
            counters: Counters::default(),
            pinned: None,
            hops: None,
            secret: [0; SECRET],
            keys: ShardKeys::new(&[0; SECRET]),
            wholes: (0..WHOLES).map(|_| None).collect(),
            batching: false,
            walled: false,
            receiving_own: false,
            receiving_passed: false,
            receiving_on: 0,
        }
    }

    /// Shard `s` handed to a stack of its own, for another thread to
    /// serve (K203 step 3): its connections, their timers and its queue
    /// are that stack's from now on, and this one passes it what is for
    /// them - a card's segments, ICMP's errors about them, word that a
    /// port is no longer listened on or a router never answered. The two
    /// share the neighbours, the queues, the ports, the packet numbers
    /// and the tables (`Common`); this one keeps the control path - ARP,
    /// pings, UDP, Neighbour Discovery, the tables' changes. None if `s`
    /// is not this stack's to give.
    ///
    /// The returned stack is asked only what is a shard's: `tcp_*`,
    /// `serve`, `tick`, `begin_batch` and `end_of_batch`, `next_timer`,
    /// `refresh` and `publish`.
    pub fn split(&mut self, s: usize) -> Option<Stack> {
        let shard = self.shards.get_mut(s)?.take()?;
        if !self.split {
            self.split = true;
            publish_tables(&self.common, &self.tables);
        }
        let mut shards: Vec<Option<Shard>> = (0..self.shards.len()).map(|_| None).collect();
        shards[s] = Some(shard);
        Some(Stack {
            tables: Arc::clone(&self.tables),
            common: Arc::clone(&self.common),
            shards,
            places: self.places,
            control: false,
            split: true,
            generation: self.common.generation.load(Ordering::Acquire),
            addresses_seen: self.tables.addresses,
            frame: Frame::new(),
            counters: Counters::default(),
            pinned: None,
            hops: None,
            secret: self.secret,
            keys: self.keys.clone(),
            wholes: Vec::new(),
            batching: false,
            walled: false,
            receiving_own: false,
            receiving_passed: false,
            receiving_on: 0,
        })
    }

    /// A shard's stack takes the control path's tables if they have
    /// changed since it last did (K203 step 3): at the start of each of
    /// its turns, so that a route changed takes effect at its next batch.
    pub fn refresh(&mut self) {
        let generation = self.common.generation.load(Ordering::Acquire);
        if generation != self.generation {
            self.tables = Arc::clone(&self.common.tables.lock());
            self.generation = generation;
        }
    }

    /// A shard's stack says what it has counted, for the control path's
    /// `counters` (K203 step 3).
    pub fn publish(&self) {
        let mut sum = self.counters;
        let mut first = None;
        for shard in self.shards.iter().flatten() {
            sum = sum.plus(&shard.counters);
            first = first.or(Some(shard.index));
        }
        if let Some(s) = first {
            *self.common.counted[s].lock() = sum;
        }
    }

    /// The tables as they are now (K203): what a shard routes by until
    /// its next batch.
    pub fn tables(&self) -> Arc<Tables> {
        Arc::clone(&self.tables)
    }

    /// The tables, to change: the control path's alone. A copy if a
    /// shard still holds the ones published; published again, for the
    /// shards' threads, when the change is made.
    fn tables_mut(&mut self) -> TablesMut<'_> {
        TablesMut { tables: &mut self.tables, common: &self.common, split: self.split }
    }

    /// The control path's way out, its frame and its counters.
    fn control(&mut self) -> (Way<'_>, &mut Frame, &mut Counters) {
        let way = Way { tables: &self.tables, pinned: self.pinned, hops: self.hops, common: &self.common, secret: &self.secret, keys: &self.keys, shards: self.shards.len() };
        (way, &mut self.frame, &mut self.counters)
    }

    /// Shard `s`, and the way out its frames take - None if another
    /// stack serves it.
    fn shard(&mut self, s: usize) -> Option<(&mut Shard, Way<'_>)> {
        let way = Way { tables: &self.tables, pinned: None, hops: None, common: &self.common, secret: &self.secret, keys: &self.keys, shards: self.shards.len() };
        Some((self.shards.get_mut(s)?.as_mut()?, way))
    }

    /// The loopback queue of the control path.
    fn control_queue(&self) -> usize {
        self.shards.len()
    }

    /// Whether queue `q` is this stack's to take from: its shards', and
    /// the control path's if it is the control path's stack.
    fn mine(&self, q: usize) -> bool {
        if q == self.shards.len() { self.control } else { self.shards.get(q).is_some_and(Option::is_some) }
    }

    /// `item` onto queue `queue`, and its thread woken: false if there
    /// was no room.
    fn pass(&self, queue: usize, item: Item, wire: &mut dyn Wire) -> bool {
        let put = self.common.looped.put(queue, item);
        if put {
            wire.wake(queue);
        }
        put
    }

    /// How many shards the connections are spread over (K203).
    pub fn shards(&self) -> usize {
        self.shards.len()
    }

    /// How many connections shard `s` has now, wherever it is served.
    pub fn shard_load(&self, s: usize) -> usize {
        self.common.loads.get(s).map_or(0, |load| load.load(Ordering::Relaxed))
    }

    /// The shard with the fewest connections (the first of those): where
    /// a connection made from here had best be (`shard_of`).
    pub fn least_loaded_shard(&self) -> usize {
        (0..self.shards.len()).min_by_key(|&s| self.shard_load(s)).unwrap_or(0)
    }

    /// The shard the connection between `local_port` here and
    /// `remote_port` on `remote` is on (K203, K228): `shard_of_ends`,
    /// with this machine's end the address the routes send from to
    /// `remote` - which is what `remote` sends to, and so what a card
    /// steering by RSS hashes.
    pub fn shard_of(&self, local_port: u16, remote: Ip, remote_port: u16) -> usize {
        self.shard_of_ends(self.source_for(remote), local_port, remote, remote_port)
    }

    /// The shard of the connection between `local`:`local_port` here
    /// and `remote`:`remote_port` (K203, K228; the free `shard_of`): a
    /// keyed hash of the ends, so that nobody outside can choose ports
    /// that all land on one shard. Between two ends of this machine
    /// (`local` is `remote`), SipHash-2-4 with the ports in order, so
    /// that both ends are on one shard; with another machine, the
    /// card's RSS hash (Toeplitz) and table, so that the connection is
    /// on the shard whose queue its frames arrive on. With one shard, 0
    /// without a hash.
    pub fn shard_of_ends(&self, local: Ip, local_port: u16, remote: Ip, remote_port: u16) -> usize {
        shard_of(&self.keys, self.shards.len(), local, local_port, remote, remote_port)
    }

    /// The key the card is to steer by (K228: VIRTIO_NET_F_RSS), for the
    /// driver: the one `shard_of` hashes a connection with another
    /// machine by, so that its frames come in on its shard's queue.
    pub fn rss_key(&self) -> [u8; RSS_KEY] {
        self.keys.rss
    }

    /// Whether shard `s` is served by this stack.
    pub fn serves(&self, s: usize) -> bool {
        self.shards.get(s).is_some_and(Option::is_some)
    }

    /// A port for a connection from here to `remote_port` on `remote`
    /// (K203): of the next PORT_TRIES ports `next_free` gives (each free:
    /// `tcp_port_free`), the first whose connection would be on the
    /// shard with the fewest - or the first, if none of them is. With
    /// one shard, the first.
    pub fn port_for(&self, remote: Ip, remote_port: u16, next_free: &mut dyn FnMut() -> Option<u16>) -> Option<u16> {
        let first = next_free()?;
        if self.shards.len() == 1 {
            return Some(first);
        }
        let wanted = self.least_loaded_shard();
        let mut port = first;
        for _ in 0..PORT_TRIES {
            if self.shard_of(port, remote, remote_port) == wanted {
                return Some(port);
            }
            let Some(next) = next_free() else { break };
            port = next;
        }
        Some(first)
    }

    /// The first free port (`tcp_port_free`) from `*next` on, round
    /// EPHEMERAL_FIRST..=65535, `*next` moved past it; None if every one
    /// is taken (k203-threads-2's review: the scan looped for ever, and
    /// took the ports' lock once a port). Each port looked at once, both
    /// locks taken once.
    pub fn free_tcp_port(&self, next: &mut u16) -> Option<u16> {
        let listening = self.common.listening.read();
        let ports = self.common.ports.lock();
        let span = usize::from(u16::MAX - EPHEMERAL_FIRST) + 1;
        for _ in 0..span {
            let port = (*next).max(EPHEMERAL_FIRST);
            *next = port.checked_add(1).unwrap_or(EPHEMERAL_FIRST);
            if !listening.contains(&port) && !ports.contains_key(&port) {
                return Some(port);
            }
        }
        None
    }

    /// A port for a connection from here to `remote_port` on `remote`,
    /// found and set aside (`reserve_port`) at once, under the ports'
    /// lock - so that two threads choosing ports (net-fast-4: the
    /// control thread, and a shard's thread a program asked straight)
    /// never choose the same one. Of the next CLAIM_TRIES free ports from
    /// `*next` on (as `free_tcp_port` finds them), the first whose
    /// connection is on shard `wanted` - or, with None, on the shard with
    /// the fewest (as `port_for`) - else the first of them. None if
    /// every dynamic port is taken. The caller makes the connection (on
    /// the shard `shard_of` says), then calls `unreserve_port`.
    pub fn claim_tcp_port(&self, wanted: Option<usize>, remote: Ip, remote_port: u16, next: &mut u16) -> Option<u16> {
        let shards = self.shards.len();
        let wanted = wanted.unwrap_or_else(|| self.least_loaded_shard());
        let local = self.source_for(remote);
        let listening = self.common.listening.read();
        let mut ports = self.common.ports.lock();
        let span = usize::from(u16::MAX - EPHEMERAL_FIRST) + 1;
        let mut first = None;
        let mut tried = 0;
        for _ in 0..span {
            let port = (*next).max(EPHEMERAL_FIRST);
            *next = port.checked_add(1).unwrap_or(EPHEMERAL_FIRST);
            if listening.contains(&port) || ports.contains_key(&port) {
                continue;
            }
            first.get_or_insert(port);
            if shards == 1 || shard_of(&self.keys, shards, local, port, remote, remote_port) == wanted {
                first = Some(port);
                break;
            }
            tried += 1;
            if tried == CLAIM_TRIES {
                break;
            }
        }
        let port = first?;
        *ports.entry(port).or_insert(0) += 1;
        Some(port)
    }

    /// `port` set aside for a connection another thread is to make
    /// (K203 step 3): not free (`tcp_port_free`) until `unreserve_port`.
    pub fn reserve_port(&self, port: u16) {
        *self.common.ports.lock().entry(port).or_insert(0) += 1;
    }

    /// What `reserve_port` set aside, let go: the connection is made (and
    /// counts itself), or was not.
    pub fn unreserve_port(&self, port: u16) {
        release_port(&self.common, port);
    }

    /// Connection `n`'s shard and place in it.
    fn locate(&self, n: usize) -> Option<(usize, usize)> {
        let (s, place) = (n / self.places, n % self.places);
        (s < self.shards.len()).then_some((s, place))
    }

    fn slot(&self, n: usize) -> Option<&Slot> {
        let (s, place) = self.locate(n)?;
        self.shards[s].as_ref()?.slots[place].as_ref()
    }

    fn slot_mut(&mut self, n: usize) -> Option<&mut Slot> {
        let (s, place) = self.locate(n)?;
        self.shards[s].as_mut()?.slots[place].as_mut()
    }

    /// The shards this stack serves.
    fn here(&self) -> impl Iterator<Item = &Shard> {
        self.shards.iter().flatten()
    }

    /// The numbers of the connections of the shards this stack serves,
    /// in order.
    fn numbers(&self) -> impl Iterator<Item = usize> + '_ {
        self.here().flat_map(|shard| shard.index * self.places..(shard.index + 1) * self.places)
    }

    /// A batch of frames begins (K228). Until `end_of_batch`, a TCP
    /// segment that brings data in order is not answered at once: its
    /// connection is answered at the batch's end, or when a second such
    /// segment comes, whichever is first - an acknowledgment at least
    /// every second segment, as RFC 9293 (3.8.6.3) asks. A segment that
    /// arrives past a gap, or fills one, is answered at once (RFC 5681,
    /// 4.2), as is anything without data. Outside a batch - DHCP's own
    /// wait for its answer, anything else that receives - every segment
    /// is answered at once.
    pub fn begin_batch(&mut self) {
        self.batching = true;
    }

    /// The batch is over: every connection that took data in it and was
    /// not answered yet sends what it has to - its acknowledgment, and
    /// what that let it send. Batching is off until the next
    /// `begin_batch`. Each shard ends its own.
    pub fn end_of_batch(&mut self, now: u64, wire: &mut dyn Wire) {
        self.batching = false;
        for s in 0..self.shards.len() {
            if let Some((shard, mut way)) = self.shard(s) {
                shard.end_of_batch(&mut way, now, wire);
            }
        }
    }

    /// A key nobody outside should know (K29: from the kernel's random
    /// numbers): where each connection's numbering starts is worked out
    /// from it, and which shard it is on (K203) - so it is given before
    /// the first connection, and not changed after.
    pub fn seed(&mut self, secret: [u8; SECRET]) {
        self.secret = secret;
        self.keys = ShardKeys::new(&secret);
        self.common.firewall.seed(wall::key_of(&secret));
    }

    /// What the first card does itself, from now on (K58): what it
    /// does, the stack leaves to it.
    pub fn set_offloads(&mut self, offloads: Offloads) {
        self.set_offloads_on(0, offloads);
    }

    /// What interface `n`'s card does itself (net-usb-1). A new interface,
    /// or one given to another card, does none of it until told.
    pub fn set_offloads_on(&mut self, n: usize, offloads: Offloads) {
        if let Some(slot) = self.tables_mut().offloads.get_mut(n) {
            *slot = offloads;
        }
    }

    /// What interface `n`'s card was last told it does itself (K58).
    pub fn offloads_on(&self, n: usize) -> Offloads {
        self.tables.offloads.get(n).copied().unwrap_or_default()
    }

    /// Whether a TCP or UDP packet to `to` may leave its checksum to
    /// the card (K58): the card it leaves by does it, and the packet goes
    /// to a card - not back in to this machine.
    fn card_sums(&self, to: Ip) -> bool {
        self.tables.card_sums(to, self.pinned)
    }

    /// K56's rules from now on, in place of K56's old ones (FilterSet):
    /// the firewall's leading run of rules of K56's shape is replaced,
    /// the rest kept after them, in order (K305 review S11). False, and
    /// nothing changed, if there are more than RULES_MAX, or the rules
    /// would not fit. With the firewall off (a test's stack), it is put
    /// on letting everything else in, as K56's filter did.
    pub fn set_filter(&mut self, rules: &[Rule]) -> bool {
        if rules.len() > RULES_MAX {
            return false;
        }
        let old: Vec<crate::firewall::Rule> = rules.iter().map(|rule| crate::firewall::Rule::from_old(rule.from, rule.prefix, rule.protocol, rule.port)).collect();
        let mut config = match self.firewall() {
            Some((config, _)) => config,
            None => Self::filter_only(Vec::new()),
        };
        let leading = config.rules.iter().take_while(|rule| rule.is_old()).count();
        // More of them than FilterGet could show: a K56 program writing
        // back what it read would take away rules it never saw.
        if leading > RULES_MAX {
            return false;
        }
        config.rules.splice(..leading, old);
        // No rules left on a stack whose firewall was put on only for
        // them (a test's): off again, as it was. Never a firewall the
        // service set (`set_firewall`).
        if !self.walled && config == Self::filter_only(Vec::new()) {
            self.tables_mut().firewall = None;
            return true;
        }
        config.check().is_ok() && {
            self.tables_mut().firewall = Some(Arc::new(crate::firewall::RuleSet::new(config)));
            true
        }
    }

    /// What K56's rules alone amount to on a test's stack: `old`, then
    /// everything let in.
    fn filter_only(mut old: Vec<crate::firewall::Rule>) -> crate::firewall::Config {
        old.push(crate::firewall::Rule::new(crate::firewall::Direction::In, crate::firewall::Action::Accept));
        crate::firewall::Config { policy: crate::firewall::Policy { listeners: crate::firewall::Listeners::All, log: false }, rules: old }
    }

    /// K56's rules: the firewall's leading rules of K56's shape, at most
    /// RULES_MAX (FilterGet).
    pub fn filter(&self) -> Vec<Rule> {
        let Some((config, _)) = self.firewall() else { return Vec::new() };
        config
            .rules
            .iter()
            .take_while(|rule| rule.is_old())
            .take(RULES_MAX)
            .map(|rule| {
                let (from, prefix, protocol, port) = rule.old();
                Rule { from, prefix, protocol, port }
            })
            .collect()
    }

    /// A new address, network and router for the first interface (K30:
    /// what DHCP gave).
    pub fn set_config(&mut self, config: Config) {
        self.set_interface(0, config);
    }

    /// The first interface's.
    pub fn config(&self) -> &Config {
        &self.tables.interfaces[0]
    }

    /// Another interface (K57): a second card, with its address, network
    /// and router; its number, or None if there are INTERFACES_MAX.
    pub fn add_interface(&mut self, config: Config) -> Option<usize> {
        if self.tables.interfaces.len() >= INTERFACES_MAX {
            return None;
        }
        let n = self.tables.interfaces.len();
        self.tables_mut().learned_gateways[n] = config.gateway;
        self.tables_mut().admin_gateways[n] = None;
        self.tables_mut().interfaces.push(config);
        self.tables_mut().offloads.push(Offloads::default());
        self.tables_mut().six.push(six::Six::default());
        Some(self.tables.interfaces.len() - 1)
    }

    /// Interface `n`'s new address, network and router - a lease's. The
    /// router is the lease's only if no admin chose one (K209): an
    /// admin's stays, and the lease's is kept for when it is let go.
    pub fn set_interface(&mut self, n: usize, mut config: Config) {
        let mut tables = self.tables_mut();
        if n < tables.interfaces.len() {
            tables.learned_gateways[n] = config.gateway;
            if let Some(chosen) = tables.admin_gateways[n] {
                config.gateway = chosen;
            }
            if tables.interfaces[n].address != config.address {
                tables.addresses += 1;
            }
            tables.interfaces[n] = config;
        }
    }

    /// Where interface `n`'s router came from (K209): `Admin` if an
    /// admin chose it, else `Dhcp` - its lease's (or the machine's
    /// settings', on a machine with no DHCP).
    pub fn gateway_origin(&self, n: usize) -> RouteOrigin {
        if self.tables.admin_gateways.get(n).copied().flatten().is_some() {
            RouteOrigin::Admin
        } else {
            RouteOrigin::Dhcp
        }
    }

    /// The router interface `n`'s last lease named, an admin's choice
    /// aside (K209).
    pub fn learned_gateway(&self, n: usize) -> Ipv4 {
        self.tables.learned_gateways.get(n).copied().unwrap_or(Ipv4::NONE)
    }

    /// Interface `n` given to another card (net-usb-1: a USB adapter
    /// pulled out and another plugged in): `config` in place of what it
    /// had, and all that was the old card's dropped - the routes through
    /// it, its neighbours and the frames held for them, its IPv6 (off
    /// until `enable_ipv6` again; its groups' generation moved on, so the
    /// card is told them again). Its number stays: no other interface's
    /// changes. Connections from its old address end by themselves.
    pub fn reset_interface(&mut self, n: usize, config: Config) {
        if n >= self.tables.interfaces.len() {
            return;
        }
        if self.tables.interfaces[n].address != config.address {
            self.tables_mut().addresses += 1;
        }
        self.tables_mut().interfaces[n] = config;
        // The card is gone: so are an admin's choices for it (K209).
        self.tables_mut().admin_gateways[n] = None;
        self.tables_mut().learned_gateways[n] = config.gateway;
        self.tables_mut().offloads[n] = Offloads::default();
        self.tables_mut().routes.retain(|route| route.interface != n);
        {
            let mut neighbours = self.common.neighbours.write();
            for neighbour in &mut neighbours.table {
                if matches!(*neighbour, Neighbour::Asking { on, .. } | Neighbour::Known { on, .. } if on == n) {
                    *neighbour = Neighbour::Free;
                }
            }
            neighbours.waits.retain(|wait| wait.on != n);
        }
        if self.pinned == Some(n) {
            self.pinned = None;
        }
        self.reset6(n);
    }

    pub fn interfaces(&self) -> &[Config] {
        &self.tables.interfaces
    }

    /// The routes from now on, in place of the old (K57): False, and
    /// nothing changed, if there are more than ROUTES_MAX or one names
    /// an interface there is not.
    pub fn set_routes(&mut self, routes: &[RouteRule]) -> bool {
        if routes.len() > ROUTES_MAX || routes.iter().any(|route| route.interface >= self.tables.interfaces.len() || route.prefix > 32) {
            return false;
        }
        self.tables_mut().routes = routes.to_vec();
        true
    }

    pub fn routes(&self) -> &[RouteRule] {
        &self.tables.routes
    }

    /// Whether `via` is a router interface `on` can hand packets to: a
    /// neighbour on its network, not this machine.
    fn neighbour_router(&self, on: usize, via: Ipv4) -> bool {
        self.tables.neighbour_router(on, via)
    }

    /// One route more (K209), or in place of the one set for the same
    /// network and prefix. Its network must have no bits past its
    /// prefix, and its router - if it has one - be a neighbour on its
    /// interface's network.
    pub fn add_route(&mut self, route: RouteRule) -> Result<(), RouteRefused> {
        if route.interface >= self.tables.interfaces.len() {
            return Err(RouteRefused::NoInterface);
        }
        if route.prefix > 32 || route.network.to_u32() & !Ipv4::mask(route.prefix) != 0 {
            return Err(RouteRefused::BadNetwork);
        }
        if route.via != Ipv4::NONE && !self.neighbour_router(route.interface, route.via) {
            return Err(RouteRefused::NotNeighbour);
        }
        let full = self.tables.routes.len() >= ROUTES_MAX;
        let mut tables = self.tables_mut();
        match tables.routes.iter_mut().find(|there| there.network == route.network && there.prefix == route.prefix) {
            Some(there) => *there = route,
            None if full => return Err(RouteRefused::NoRoom),
            None => tables.routes.push(route),
        }
        Ok(())
    }

    /// The route set for `network`/`prefix` taken away (K209): whether
    /// there was one. An interface's own network and its router are not
    /// routes set: `set_gateway` takes a router away.
    pub fn remove_route(&mut self, network: Ipv4, prefix: u8) -> bool {
        let before = self.tables.routes.len();
        self.tables_mut().routes.retain(|route| !(route.network == network && route.prefix == prefix));
        self.tables.routes.len() != before
    }

    /// Interface `n`'s router from now on, an admin's choice (K209): the
    /// default by way of it, kept over each new lease's until
    /// `forget_gateway` or the card goes. `Ipv4::NONE`: none - no
    /// default through this interface, a lease's neither.
    pub fn set_gateway(&mut self, n: usize, gateway: Ipv4) -> Result<(), RouteRefused> {
        if n >= self.tables.interfaces.len() {
            return Err(RouteRefused::NoInterface);
        }
        if gateway != Ipv4::NONE && !self.neighbour_router(n, gateway) {
            return Err(RouteRefused::NotNeighbour);
        }
        self.tables_mut().admin_gateways[n] = Some(gateway);
        self.tables_mut().interfaces[n].gateway = gateway;
        Ok(())
    }

    /// An admin's router for interface `n` let go (K209): its last
    /// lease's again.
    pub fn forget_gateway(&mut self, n: usize) -> Result<(), RouteRefused> {
        if n >= self.tables.interfaces.len() {
            return Err(RouteRefused::NoInterface);
        }
        let mut tables = self.tables_mut();
        tables.admin_gateways[n] = None;
        tables.interfaces[n].gateway = tables.learned_gateways[n];
        Ok(())
    }

    /// The whole routing table (K209), in the order a lookup prefers its
    /// lines: the routes set, each interface's network and each default
    /// by way of an interface's router - the longest prefix first, then
    /// by kind (`RouteKind`), then the first interface first. Interfaces
    /// with no address yet have no network, and their routes are not
    /// used, so not listed.
    pub fn table(&self) -> Vec<TableRoute> {
        let mut table = Vec::new();
        for route in &self.tables.routes {
            if self.tables.interfaces[route.interface].address != Ipv4::NONE {
                table.push(TableRoute { network: route.network, prefix: route.prefix, via: route.via, interface: route.interface, kind: RouteKind::Set, origin: RouteOrigin::Admin });
            }
        }
        for (on, config) in self.tables.interfaces.iter().enumerate() {
            if config.address != Ipv4::NONE {
                let network = Ipv4::from_u32(config.address.to_u32() & Ipv4::mask(config.prefix));
                table.push(TableRoute { network, prefix: config.prefix, via: Ipv4::NONE, interface: on, kind: RouteKind::Network, origin: RouteOrigin::Link });
            }
        }
        for (on, config) in self.tables.interfaces.iter().enumerate() {
            if config.gateway != Ipv4::NONE && config.address != Ipv4::NONE {
                table.push(TableRoute { network: Ipv4::NONE, prefix: 0, via: config.gateway, interface: on, kind: RouteKind::Default, origin: self.gateway_origin(on) });
            }
        }
        // Stable: among the routes set, the first set first.
        table.sort_by(|a, b| (b.prefix, b.kind).cmp(&(a.prefix, a.kind)).then(a.interface.cmp(&b.interface)));
        table
    }

    /// What has been counted: the control path's and every shard's,
    /// added up (K203) - those served on another thread as they last
    /// said (`publish`).
    pub fn counters(&self) -> Counters {
        (0..self.shards.len()).fold(self.counters, |sum, s| match &self.shards[s] {
            Some(shard) => sum.plus(&shard.counters),
            None => sum.plus(&self.common.counted[s].lock()),
        })
    }

    fn is_broadcast(&self, address: Ipv4) -> bool {
        self.tables.is_broadcast(address)
    }

    /// Whether `ip` is this machine: an interface's address, or
    /// 127.0.0.0/8 (K33).
    /// Whether `ip` is this machine's, of either kind (K36).
    pub fn is_mine_ip(&self, ip: Ip) -> bool {
        self.tables.is_mine_ip(ip)
    }

    pub fn is_mine(&self, ip: Ipv4) -> bool {
        self.tables.is_mine(ip)
    }

    /// The address a packet to `to` comes from: 127.0.0.1 to 127.0.0.0/8,
    /// so that the answer is to the address that was asked; else the
    /// address of the interface it goes out of (K57) - the first's if it
    /// goes nowhere, or to this machine itself.
    fn source_for(&self, to: Ip) -> Ip {
        self.tables.source_for(to, self.pinned)
    }

    fn source_for4(&self, to: Ipv4) -> Ipv4 {
        self.tables.source_for4(to, self.pinned)
    }

    /// The next frame this machine sent to itself (K33), to be given to
    /// `receive` as one from the card.
    pub fn take_looped(&mut self) -> Option<Vec<u8>> {
        self.take_looped_checked().map(|(frame, _)| frame)
    }

    /// As `take_looped`, with whether the frame's TCP checksum is known
    /// good (K203), for `receive_on`'s `checked`: a segment this stack
    /// sent itself, whose sum it never wrote. A packet put together from
    /// pieces that came from a card (K34) is not: its sum is checked.
    /// (Only frames are on the queues of a stack that serves all its
    /// shards; anything else on them is a shard's stack's, `serve`.)
    /// Not for a stack with its firewall on (K305): the frame's origin is
    /// not given, and `receive_on` takes it as a card's - a packet this
    /// machine sent itself would be judged, and dropped as a forgery.
    /// The service takes them with `take_looped_from`.
    pub fn take_looped_checked(&mut self) -> Option<(Vec<u8>, bool)> {
        loop {
            let (_, item) = self.common.looped.pop(&|q| self.mine(q))?;
            if let Item::Frame { frame, checked, .. } = item {
                return Some((frame, checked));
            }
        }
    }

    /// As `take_looped_checked`, with where the frame came from (K305):
    /// the network service takes them so, and gives them back to
    /// `receive_looped`, so that a packet put together from a card's
    /// pieces is judged as the card's and this machine's own are not.
    pub fn take_looped_from(&mut self) -> Option<Looped> {
        loop {
            let (_, item) = self.common.looped.pop(&|q| self.mine(q))?;
            if let Item::Frame { on, frame, checked, own, .. } = item {
                return Some(Looped { on, frame, checked, own });
            }
        }
    }

    /// Whether frames this machine sent itself wait to be received - on
    /// this stack's queues.
    pub fn has_looped(&self) -> bool {
        self.common.looped.any(&|q| self.mine(q))
    }

    /// A shard's stack takes what waits on its queue (K203 step 3): the
    /// frames - this machine's to itself, and a card's handed on by the
    /// control path - received; word from the control path acted on. At
    /// most `most`; whether anything was taken. (Within a batch, as the
    /// control path's frames from a card are.)
    pub fn serve(&mut self, most: usize, now: u64, wire: &mut dyn Wire) -> bool {
        self.refresh();
        let mut any = false;
        for _ in 0..most {
            let Some((q, item)) = self.common.looped.pop(&|q| self.mine(q)) else { break };
            any = true;
            match item {
                // (A card's frame was counted in by the control path,
                // which took it.)
                Item::Frame { on, frame, checked, looped, own } => {
                    self.receive_counted(on, &frame, checked, looped, own, now, wire);
                    self.common.looped.give_back(q, frame);
                }
                Item::GaveUp(hop) => self.unreachable_by_way_of(hop),
                Item::Unlisten(port) => self.cut_waiting(port, now, wire),
            }
        }
        any
    }

    /// Where a packet for `to` goes (K57): the longest of the routes
    /// that take it - those set, each interface's own network, and a
    /// default by way of each interface's router - with, between two as
    /// long, one set before an interface's network before a default, and
    /// a first interface before a later one. 255.255.255.255 goes out of
    /// the first interface.
    fn route(&self, to: Ip) -> Route {
        self.tables.route(to, self.pinned)
    }

    fn route4(&self, to: Ipv4) -> Route {
        self.tables.route4(to, self.pinned)
    }

    /// The machine on a wire that a packet for `to` is handed to: `to`
    /// itself, or a router. None for everyone, and for nowhere.
    pub fn next_hop(&self, to: impl Into<Ip>) -> Option<Ip> {
        match self.route(to.into()) {
            Route::Via(_, hop) => Some(hop),
            _ => None,
        }
    }

    /// The interface a packet for `to` goes out of (K57), if any.
    pub fn interface_for(&self, to: impl Into<Ip>) -> Option<usize> {
        match self.route(to.into()) {
            Route::Via(on, _) | Route::Everyone(on) | Route::Group(on, _) => Some(on),
            _ => None,
        }
    }

    /// The card that has `ip`, if that is known (and still believed), on
    /// the interface packets for it go out of.
    pub fn neighbour(&self, ip: impl Into<Ip>, now: u64) -> Option<Mac> {
        let ip = ip.into();
        let on = self.interface_for(ip).unwrap_or(0);
        self.neighbour_on(on, ip, now)
    }

    fn neighbour_on(&self, on: usize, ip: Ip, now: u64) -> Option<Mac> {
        self.common.neighbours.read().known(on, ip, now)
    }

    /// When `tick` next has something to do, if ever: for a shard's
    /// stack, its connections'.
    pub fn next_timer(&self) -> Option<u64> {
        let asking = if self.control {
            self.common.neighbours.read().table.iter().filter_map(|neighbour| match *neighbour {
                Neighbour::Asking { next, .. } => Some(next),
                _ => None,
            }).min()
        } else {
            None
        };
        let connections = self.here().flat_map(|shard| shard.slots.iter().flatten()).filter_map(|slot| slot.connection.next_timer());
        // (And the ports held for TIME-WAITs given back their places.)
        let held = self.here().flat_map(|shard| shard.held_ports.iter().map(|held| held.until));
        let connections = connections.chain(held);
        let six = if self.control { self.next_timer6() } else { None };
        asking.into_iter().chain(connections).chain(six).min()
    }

    fn put(&mut self, on: usize, frame: &[u8], wire: &mut dyn Wire) {
        put(&mut self.counters, on, frame, wire);
    }

    fn ask(&mut self, ip: Ip, on: usize, wire: &mut dyn Wire) {
        ask(&self.tables, &mut self.counters, ip, on, wire);
    }

    /// Notes that `ip` is at `mac`. An address being asked for, or
    /// known already, is always updated; a new one is added only if
    /// `add` (it spoke to this machine: an answer will be wanted).
    fn learn(&mut self, ip: Ip, mac: Mac, add: bool, on: usize, now: u64, wire: &mut dyn Wire) {
        // Not addresses a machine can have: nothing to remember.
        let nobody = match ip {
            Ip::V4(ip) => ip == Ipv4::NONE || self.is_broadcast(ip),
            Ip::V6(ip) => ip.is_unspecified() || ip.is_multicast(),
        };
        if nobody || mac[0] & 1 != 0 {
            return;
        }
        let known = Neighbour::Known { ip, on, mac, until: now + ARP_KEEP_MS };
        let mut neighbours = self.common.neighbours.write();
        if let Some(slot) = neighbours.table.iter().position(|neighbour| neighbour.is(ip, on)) {
            let was_asking = matches!(neighbours.table[slot], Neighbour::Asking { .. });
            neighbours.table[slot] = known;
            if was_asking {
                // Every frame that waited for it, whichever thread held
                // it - taken out under the lock, sent after it.
                let waiting = neighbours.release(ip, on);
                drop(neighbours);
                self.send_held(waiting, on, mac, wire);
            }
            return;
        }
        if !add {
            return;
        }
        // A free place; or the place of whoever was heard of longest
        // ago. (Never of one being asked for: packets wait on it.)
        let oldest = |neighbour: &Neighbour| match *neighbour {
            Neighbour::Free => Some(0),
            Neighbour::Known { until, .. } => Some(until.max(1)),
            Neighbour::Asking { .. } => None,
        };
        let slot = (0..NEIGHBOURS).filter(|&n| oldest(&neighbours.table[n]).is_some()).min_by_key(|&n| oldest(&neighbours.table[n]));
        if let Some(slot) = slot {
            neighbours.table[slot] = known;
        }
    }

    /// Sends the packets that were waiting for `mac`'s card on interface
    /// `on`, in the order they were held.
    fn send_held(&mut self, waiting: VecDeque<Held>, on: usize, mac: Mac, wire: &mut dyn Wire) {
        for mut held in waiting {
            held.frame[..6].copy_from_slice(&mac);
            self.counters.frames_out += 1;
            match held.hint {
                Some(hint) => wire.send_hinted_on(on, &held.frame, hint),
                None => wire.send_on(on, &held.frame),
            }
        }
    }

    /// One frame from the card.
    pub fn receive<'a>(&mut self, frame: &'a [u8], now: u64, wire: &mut dyn Wire) -> Received<'a> {
        self.receive_checked(frame, false, now, wire)
    }

    /// As `receive`; `checked`: the card checked the frame's TCP or UDP
    /// checksum, and it was right (K58) - it is not added up again.
    pub fn receive_checked<'a>(&mut self, frame: &'a [u8], checked: bool, now: u64, wire: &mut dyn Wire) -> Received<'a> {
        self.receive_on(0, frame, checked, now, wire)
    }

    /// As `receive_checked`, from interface `on`'s card (K57).
    pub fn receive_on<'a>(&mut self, on: usize, frame: &'a [u8], checked: bool, now: u64, wire: &mut dyn Wire) -> Received<'a> {
        self.receive_counted(on, frame, checked, true, false, now, wire)
    }

    /// As `receive_on`, said whether the frame is this machine's own,
    /// sent to itself: a frame from the loopback queue
    /// (`take_looped_from`) is received as it came - this machine's own,
    /// never judged by the firewall, or put together from a card's
    /// pieces, judged as from that card (K305).
    pub fn receive_as<'a>(&mut self, on: usize, frame: &'a [u8], checked: bool, own: bool, now: u64, wire: &mut dyn Wire) -> Received<'a> {
        self.receive_counted(on, frame, checked, true, own, now, wire)
    }

    /// A frame from `take_looped_from`, received as it came.
    pub fn receive_looped<'a>(&mut self, looped: &'a Looped, now: u64, wire: &mut dyn Wire) -> Received<'a> {
        self.receive_as(looped.on, &looped.frame, looped.checked, looped.own, now, wire)
    }

    /// As `receive_on`; counted in only if `count`.
    #[allow(clippy::too_many_arguments)]
    fn receive_counted<'a>(&mut self, on: usize, frame: &'a [u8], checked: bool, count: bool, own: bool, now: u64, wire: &mut dyn Wire) -> Received<'a> {
        if count {
            self.counters.frames_in += 1;
        }
        let on = on.min(self.tables.interfaces.len() - 1);
        self.receiving_own = own;
        // (Only a frame handed over is received uncounted: `serve`.)
        self.receiving_passed = !count;
        self.receiving_on = on;
        let received = self.receive_inner(on, frame, checked, now, wire);
        self.receiving_own = false;
        if let Received::Passed(s) = received {
            // For a shard another thread serves (K203 step 3): onto its
            // queue, whole - it is parsed again there, its sum checked
            // on that thread. Dropped if the queue is full, as a card
            // drops what it has no room for. With its origin (`own`, not
            // `receiving_own`, reset above - the second code review).
            let mut copy = self.common.looped.buffer(s);
            copy.extend_from_slice(frame);
            if !self.pass(s, Item::Frame { on, frame: copy, checked, looped: false, own }, wire) {
                self.counters.undelivered += 1;
            }
            return Received::Handled;
        }
        received
    }

    fn receive_inner<'a>(&mut self, on: usize, frame: &'a [u8], checked: bool, now: u64, wire: &mut dyn Wire) -> Received<'a> {
        let received = match ethernet::parse(frame) {
            Some(frame) if frame.kind == ethernet::TYPE_ARP => self.receive_arp(frame.payload, on, now, wire),
            Some(frame) if frame.kind == ethernet::TYPE_IPV4 => self.receive_ip(on, frame.payload, checked, now, wire),
            Some(frame) if frame.kind == ipv6::ETHERTYPE => self.receive_ip6(on, frame.from, frame.payload, checked, now, wire),
            Some(_) => Received::Dropped(Why::Unsupported),
            None => Received::Dropped(Why::Malformed),
        };
        match received {
            Received::Dropped(Why::Malformed | Why::BadChecksum) => self.counters.bad += 1,
            Received::Dropped(Why::NotForUs) => self.counters.not_for_us += 1,
            Received::Dropped(Why::Fragment) => self.counters.pieces_dropped += 1,
            Received::Dropped(Why::Unsupported) => self.counters.unsupported += 1,
            Received::Dropped(Why::Filtered) => self.counters.filtered += 1,
            _ => {}
        }
        received
    }

    fn receive_arp<'a>(&mut self, payload: &[u8], on: usize, now: u64, wire: &mut dyn Wire) -> Received<'a> {
        let Some(packet) = arp::parse(payload) else {
            return Received::Dropped(Why::Malformed);
        };
        let config = self.tables.interfaces[on];
        // Someone else saying they have this interface's address: not
        // believed, and not answered.
        if packet.sender_ip == config.address {
            return Received::Dropped(Why::NotForUs);
        }
        let for_us = config.address != Ipv4::NONE && packet.target_ip == config.address;
        self.learn(Ip::V4(packet.sender_ip), packet.sender_mac, for_us, on, now, wire);
        if !for_us {
            return Received::Dropped(Why::NotForUs);
        }
        if packet.operation == arp::REQUEST {
            let mut frame = [0u8; ethernet::HEADER + arp::SIZE];
            ethernet::write(&mut frame, packet.sender_mac, config.mac, ethernet::TYPE_ARP);
            let answer = arp::Packet {
                operation: arp::REPLY,
                sender_mac: config.mac,
                sender_ip: config.address,
                target_mac: packet.sender_mac,
                target_ip: packet.sender_ip,
            };
            answer.write(&mut frame[ethernet::HEADER..]);
            self.counters.arp_answered += 1;
            self.put(on, &frame, wire);
        }
        Received::Handled
    }

    fn receive_ip<'a>(&mut self, on: usize, packet: &'a [u8], checked: bool, now: u64, wire: &mut dyn Wire) -> Received<'a> {
        let (header, payload) = match ipv4::parse(packet) {
            Ok(parsed) => parsed,
            Err(Bad::Checksum) => return Received::Dropped(Why::BadChecksum),
            Err(_) => return Received::Dropped(Why::Malformed),
        };
        // The mDNS group (mdns-1) is taken as everyone is: UDP only.
        let to_everyone = self.is_broadcast(header.destination) || (self.tables.mdns && header.destination == Ipv4::MDNS);
        if !self.is_mine(header.destination) && !to_everyone {
            return Received::Dropped(Why::NotForUs);
        }
        // From everyone, or from nobody in particular: no packet is.
        // (So a socket's message from 255.255.255.255 is never a
        // datagram: abi::net's errors use it, K34.)
        if header.source == Ipv4::BROADCAST || header.source.0[0] >= 224 {
            return Received::Dropped(Why::Malformed);
        }
        // From a card, claiming this machine or loopback (K305 review B1)
        // - but for an ICMP error from 127/8: QEMU's own network sends
        // "port unreachable" from 127.0.0.1 when the host's port is
        // closed (found by ip64-test). Such an error (the kinds
        // `firewall::is_error` reads) is judged as any card's, let in only
        // if it quotes a flow of this machine's (`judge_icmp`).
        let icmp_error = header.protocol == ipv4::PROTOCOL_ICMP && !header.fragment && matches!(payload.first(), Some(3 | 11 | 12));
        if self.spoofed(Ip::V4(header.source), Ip::V4(header.destination), icmp_error) {
            return Received::Dropped(Why::Filtered);
        }
        if header.fragment {
            // Never a piece sent to the mDNS group (review 1, finding 20):
            // mDNS needs none, and put together it would come back as if
            // from the first interface.
            if header.destination == Ipv4::MDNS {
                return Received::Dropped(Why::Unsupported);
            }
            return self.piece(&header, payload, &packet[..header.header_length], now);
        }
        // The firewall (K305) judges whole packets only - a piece has no
        // ports but the first, and comes back whole when put together -
        // and each where its sum has been checked, below (TCP on the
        // thread that serves it).
        let packet = &packet[..header.header_length + payload.len()];
        // A segment for a connection another thread serves (K203 step
        // 3): handed on before its sum is checked - that is the shard's
        // work.
        if header.protocol == ipv4::PROTOCOL_TCP && !to_everyone {
            if let Some(s) = self.away(Ip::V4(header.source), Ip::V4(header.destination), payload) {
                return Received::Passed(s);
            }
        }
        match header.protocol {
            ipv4::PROTOCOL_ICMP => {
                let message = match icmp::parse(payload) {
                    Ok(message) => message,
                    Err(Bad::Checksum) => return Received::Dropped(Why::BadChecksum),
                    Err(_) => return Received::Dropped(Why::Malformed),
                };
                if let Some(dropped) = self.judge_icmp(crate::firewall::ICMP, Ip::V4(header.source), Ip::V4(header.destination), payload, to_everyone, header.ttl, now) {
                    return dropped;
                }
                match message.kind {
                    // A ping to everyone is not answered: a way to make
                    // a whole network shout at one address.
                    icmp::ECHO_REQUEST if !to_everyone && message.data.len() <= ECHO_DATA_MAX => {
                        self.frame.out[INNER_AT + icmp::HEADER..][..message.data.len()].copy_from_slice(message.data);
                        let length = icmp::write(&mut self.frame.out[INNER_AT..], icmp::ECHO_REPLY, 0, message.rest, message.data.len());
                        self.counters.echoes_answered += 1;
                        self.dispatch(Ip::V4(header.source), ipv4::PROTOCOL_ICMP, length, now, wire);
                        Received::Handled
                    }
                    icmp::ECHO_REPLY => Received::EchoReply {
                        from: Ip::V4(header.source),
                        identifier: message.identifier(),
                        sequence: message.sequence(),
                        ttl: header.ttl,
                        data: message.data,
                    },
                    icmp::UNREACHABLE | icmp::TIME_EXCEEDED if !to_everyone => self.icmp_error(&message),
                    _ => Received::Dropped(Why::Unsupported),
                }
            }
            ipv4::PROTOCOL_TCP => match tcp::parse_checked(header.source, header.destination, payload, checked) {
                // (A connection is between two machines: nothing sent
                // to everyone can belong to one.)
                Ok(_) if to_everyone => Received::Dropped(Why::NotForUs),
                Ok(segment) => {
                    self.counters.segments_in += 1;
                    if !self.judge_tcp(Ip::V4(header.source), Ip::V4(header.destination), &segment, now, wire) {
                        return Received::Dropped(Why::Filtered);
                    }
                    self.receive_tcp(Ip::V4(header.source), Ip::V4(header.destination), &segment, now, wire);
                    Received::Handled
                }
                Err(Bad::Checksum) => Received::Dropped(Why::BadChecksum),
                Err(_) => Received::Dropped(Why::Malformed),
            },
            ipv4::PROTOCOL_UDP => match udp::parse_checked(header.source, header.destination, payload, checked) {
                Ok(datagram) => {
                    if let Some(dropped) = self.judge_udp(Ip::V4(header.source), Ip::V4(header.destination), datagram.source_port, datagram.destination_port, to_everyone, header.ttl, packet, now, wire) {
                        return dropped;
                    }
                    self.counters.datagrams_in += 1;
                    Received::Udp { from: Ip::V4(header.source), from_port: datagram.source_port, to: Ip::V4(header.destination), to_port: datagram.destination_port, hops: header.ttl, on, payload: datagram.payload, packet }
                }
                Err(Bad::Checksum) => Received::Dropped(Why::BadChecksum),
                Err(_) => Received::Dropped(Why::Malformed),
            },
            _ => Received::Dropped(Why::Unsupported),
        }
    }

    /// Sends what is in the control path's frame from `INNER_AT` on -
    /// `inner` bytes of ICMP or UDP - to `to` (`Way::dispatch`).
    fn dispatch(&mut self, to: Ip, protocol: u8, inner: usize, now: u64, wire: &mut dyn Wire) -> Sent {
        let queue = self.control_queue();
        let (mut way, frame, counters) = self.control();
        way.dispatch(frame, counters, queue, to, protocol, inner, now, wire)
    }

    /// Sends the control path's frame, its IP header written
    /// (`Way::dispatch_written`).
    fn dispatch_written(&mut self, to: Ip, inner: usize, now: u64, wire: &mut dyn Wire) -> Sent {
        let queue = self.control_queue();
        let (mut way, frame, counters) = self.control();
        way.dispatch_written(frame, counters, queue, to, inner, now, wire)
    }

    /// A datagram from port `from_port` here to `to_port` on `to`.
    pub fn send_udp(&mut self, from_port: u16, to: impl Into<Ip>, to_port: u16, payload: &[u8], now: u64, wire: &mut dyn Wire) -> Sent {
        let to = match to.into() {
            Ip::V4(to) => to,
            Ip::V6(to) => return self.send_udp6(from_port, to, to_port, payload, now, wire),
        };
        if payload.len() > UDP_PAYLOAD_MAX {
            return Sent::TooBig;
        }
        let source = self.source_for4(to);
        if udp::HEADER + payload.len() <= PIECE_MAX {
            self.frame.out[INNER_AT + udp::HEADER..][..payload.len()].copy_from_slice(payload);
            let partial = self.card_sums(Ip::V4(to));
            let length = udp::write_with(&mut self.frame.out[INNER_AT..], source, to, from_port, to_port, payload.len(), partial);
            if partial {
                self.frame.hint = Some(Hint { checksum_start: INNER_AT as u16, checksum_offset: udp::CHECKSUM_AT as u16, segment: 0 });
            }
            return self.dispatch(Ip::V4(to), ipv4::PROTOCOL_UDP, length, now, wire);
        }
        // Too big for one frame (K34): the datagram whole, then in
        // pieces of PIECE_MAX (a multiple of 8), each a packet with the
        // same number and where its piece belongs. Never to everyone:
        // pieces sent to the whole network are a way to fill every
        // machine's memory.
        if matches!(self.route4(to), Route::Everyone(_) | Route::Group(..)) {
            return Sent::TooBig;
        }
        let mut whole = alloc::vec![0u8; udp::HEADER + payload.len()];
        whole[udp::HEADER..].copy_from_slice(payload);
        udp::write(&mut whole, source, to, from_port, to_port, payload.len());
        let identification = next_identification(&self.common);
        let mut result = Sent::Sent;
        for (n, piece) in whole.chunks(PIECE_MAX).enumerate() {
            let offset = n * PIECE_MAX;
            self.frame.out[INNER_AT..][..piece.len()].copy_from_slice(piece);
            let more = offset + piece.len() < whole.len();
            ipv4::write_piece(&mut self.frame.out[IP_AT..], ipv4::PROTOCOL_UDP, source, to, identification, piece.len(), offset, more);
            match self.dispatch_written(Ip::V4(to), piece.len(), now, wire) {
                Sent::Sent => {}
                Sent::Waiting => result = Sent::Waiting,
                // One piece lost is the datagram lost: no more sent.
                other => return other,
            }
        }
        result
    }

    /// As `send_udp`, out of interface `on` whatever the routes say, from
    /// its address (K57): for DHCP, which asks each card's own network -
    /// to everyone on it - before the card has an address.
    pub fn send_udp_on(&mut self, on: usize, from_port: u16, to: impl Into<Ip>, to_port: u16, payload: &[u8], now: u64, wire: &mut dyn Wire) -> Sent {
        if on >= self.tables.interfaces.len() {
            return Sent::NoRoute;
        }
        self.pinned = Some(on);
        let sent = self.send_udp(from_port, to, to_port, payload, now, wire);
        self.pinned = None;
        sent
    }

    /// As `send_udp_on`, with TTL (or hop limit) `hops` (mdns-1:
    /// Multicast DNS sends everything with 255, RFC 6762 11, and to its
    /// group out of each interface in turn). A group over IPv6 goes out
    /// of interface `on` too, from its link-local address. Anything else
    /// only to interface `on`'s own link (mdns-1, review 1, finding 9):
    /// an address in its IPv4 network, or an IPv6 link-local one - never
    /// through a router, whatever the sender asks.
    #[allow(clippy::too_many_arguments)]
    pub fn send_udp_as(&mut self, on: usize, hops: u8, from_port: u16, to: impl Into<Ip>, to_port: u16, payload: &[u8], now: u64, wire: &mut dyn Wire) -> Sent {
        let to: Ip = to.into();
        let Some(config) = self.tables.interfaces.get(on) else { return Sent::NoRoute };
        let on_link = match to {
            // Not the network's own address nor its broadcast: one
            // machine (review 2, finding 1).
            Ip::V4(to) => {
                to.is_multicast()
                    || (config.address != Ipv4::NONE
                        && config.address.same_network(to, config.prefix)
                        && (config.prefix >= 31 || (to != config.address.network_broadcast(config.prefix) && to != Ipv4::from_u32(config.address.to_u32() & Ipv4::mask(config.prefix)))))
            }
            Ip::V6(to) => to.is_multicast() || to.is_link_local(),
        };
        if !on_link {
            return Sent::NoRoute;
        }
        self.hops = Some(hops);
        let sent = self.send_udp_on(on, from_port, to, to_port, payload, now, wire);
        self.hops = None;
        sent
    }

    /// The mDNS groups taken on every interface, or not (mdns-1): on
    /// while net's mDNS socket is bound. The groups the cards are to
    /// take frames for change with it (`groups4`, `groups6`).
    pub fn set_mdns(&mut self, on: bool) {
        if self.tables.mdns == on {
            return;
        }
        let mut tables = self.tables_mut();
        tables.mdns = on;
        for six in tables.six.iter_mut() {
            six.touch();
        }
    }

    pub fn mdns(&self) -> bool {
        self.tables.mdns
    }

    /// The card addresses of the IPv4 groups interface `on`'s card is to
    /// take frames for: the mDNS group's while it is taken.
    pub fn groups4(&self, on: usize) -> Vec<Mac> {
        if self.tables.mdns && on < self.tables.interfaces.len() {
            alloc::vec![Ipv4::MDNS.multicast_mac()]
        } else {
            Vec::new()
        }
    }

    /// A ping: `to` should send `data` back, with the same two numbers.
    pub fn send_echo(&mut self, to: impl Into<Ip>, identifier: u16, sequence: u16, data: &[u8], now: u64, wire: &mut dyn Wire) -> Sent {
        let to = match to.into() {
            Ip::V4(to) => to,
            Ip::V6(to) => return self.send_echo6(to, identifier, sequence, data, now, wire),
        };
        if data.len() > ECHO_DATA_MAX {
            return Sent::TooBig;
        }
        self.frame.out[INNER_AT + icmp::HEADER..][..data.len()].copy_from_slice(data);
        let [i0, i1] = identifier.to_be_bytes();
        let [s0, s1] = sequence.to_be_bytes();
        let length = icmp::write(&mut self.frame.out[INNER_AT..], icmp::ECHO_REQUEST, 0, [i0, i1, s0, s1], data.len());
        self.dispatch(Ip::V4(to), ipv4::PROTOCOL_ICMP, length, now, wire)
    }

    /// Tells the sender of a datagram that no program here has its
    /// port ("destination unreachable: port"). `packet` is the one a
    /// `Received::Udp` carried. The message quotes the packet's header
    /// and its first eight bytes - the ports - so that the sender can
    /// tell which of its datagrams is meant.
    pub fn refuse_udp(&mut self, packet: &[u8], now: u64, wire: &mut dyn Wire) {
        if packet.first().is_some_and(|first| first >> 4 == 6) {
            return self.refuse_udp6(packet, now, wire);
        }
        let Ok((header, payload)) = ipv4::parse(packet) else { return };
        // Only what was sent to this machine alone: an answer to a
        // broadcast would be one from every machine on the wire.
        if !self.is_mine(header.destination) {
            return;
        }
        let quoted = header.header_length + payload.len().min(8);
        self.frame.out[INNER_AT + icmp::HEADER..][..quoted].copy_from_slice(&packet[..quoted]);
        let length = icmp::write(&mut self.frame.out[INNER_AT..], icmp::UNREACHABLE, icmp::CODE_PORT, [0; 4], quoted);
        self.dispatch(Ip::V4(header.source), ipv4::PROTOCOL_ICMP, length, now, wire);
    }

    /// A piece of a packet (K34): kept with the others of its packet,
    /// and once all have come, the packet whole is queued to be
    /// received (`take_looped`), as one that came in one frame.
    /// Pieces that overlap drop the whole packet: two different
    /// answers for the same bytes is how a firewall is got past (RFC
    /// 5722 says so for IPv6, and it holds here).
    fn piece<'a>(&mut self, header: &ipv4::Header, payload: &[u8], ip_header: &[u8], now: u64) -> Received<'a> {
        let end = header.offset + payload.len();
        // Every piece but the last a multiple of 8 bytes, and none empty.
        if payload.is_empty() || (header.more && payload.len() % 8 != 0) {
            return Received::Dropped(Why::Malformed);
        }
        let same = |whole: &Whole| {
            whole.source == header.source && whole.destination == header.destination && whole.protocol == header.protocol && whole.identification == header.identification && whole.own == self.receiving_own
        };
        let n = match self.wholes.iter().position(|whole| whole.as_ref().is_some_and(same)) {
            Some(n) => n,
            None => {
                // A free place, or the place of the one that has waited
                // longest: its pieces are lost.
                let n = match self.wholes.iter().position(Option::is_none) {
                    Some(n) => n,
                    None => {
                        let oldest = (0..WHOLES).min_by_key(|&n| self.wholes[n].as_ref().map_or(0, |whole| whole.until)).unwrap_or(0);
                        self.counters.pieces_dropped += 1;
                        oldest
                    }
                };
                self.wholes[n] = Some(Whole {
                    source: header.source,
                    destination: header.destination,
                    protocol: header.protocol,
                    identification: header.identification,
                    until: now + PIECES_KEEP_MS,
                    data: alloc::vec![0; WHOLE_MAX],
                    have: alloc::vec![false; WHOLE_MAX.div_ceil(8)],
                    length: None,
                    header: [0; ipv4::HEADER],
                    own: self.receiving_own,
                });
                n
            }
        };
        let Some(whole) = self.wholes[n].as_mut() else { return Received::Dropped(Why::Fragment) };
        let blocks = header.offset / 8..end.div_ceil(8);
        let wrong = end > WHOLE_MAX
            || whole.have[blocks.clone()].iter().any(|&have| have)
            || whole.length.is_some_and(|length| end > length || !header.more)
            || (!header.more && whole.have[end.div_ceil(8)..].iter().any(|&have| have));
        if wrong {
            self.wholes[n] = None;
            return Received::Dropped(Why::Fragment);
        }
        whole.data[header.offset..end].copy_from_slice(payload);
        whole.have[blocks].fill(true);
        if header.offset == 0 {
            whole.header.copy_from_slice(&ip_header[..ipv4::HEADER]);
        }
        if !header.more {
            whole.length = Some(end);
        }
        let Some(length) = whole.complete() else { return Received::Piece };
        // The packet whole: the first piece's header, with no options,
        // its new length, and not a piece any more.
        let mut frame = alloc::vec![0u8; INNER_AT + length];
        let mac = self.tables.interfaces[0].mac;
        ethernet::write(&mut frame, mac, mac, ethernet::TYPE_IPV4);
        frame[IP_AT..INNER_AT].copy_from_slice(&whole.header);
        frame[IP_AT] = 0x45;
        frame[IP_AT + 2..IP_AT + 4].copy_from_slice(&((ipv4::HEADER + length) as u16).to_be_bytes());
        frame[IP_AT + 6..IP_AT + 8].copy_from_slice(&[0, 0]);
        frame[IP_AT + 10..IP_AT + 12].copy_from_slice(&[0, 0]);
        let sum = crate::checksum::of(&frame[IP_AT..INNER_AT]);
        frame[IP_AT + 10..IP_AT + 12].copy_from_slice(&sum.to_be_bytes());
        frame[INNER_AT..].copy_from_slice(&whole.data[..length]);
        self.wholes[n] = None;
        if !self.common.looped.push_whole(self.control_queue(), frame, self.receiving_on, self.receiving_own) {
            return Received::Dropped(Why::Fragment);
        }
        self.counters.reassembled += 1;
        Received::Piece
    }

    /// An ICMP error (K34): "unreachable" or "time exceeded", quoting
    /// the start of a packet from here. A TCP connection being made
    /// ends (`Connection::icmp_error` says when it is believed); for a
    /// UDP datagram, its program is to be told.
    fn icmp_error<'a>(&mut self, message: &icmp::Message<'_>) -> Received<'a> {
        let Some((protocol, source, destination, first)) = ipv4::quoted(message.data) else {
            return Received::Dropped(Why::Malformed);
        };
        // About a packet this machine sent, or nothing to do with it.
        if !self.is_mine(source) {
            return Received::Dropped(Why::NotForUs);
        }
        // "Too big, and not to be cut up": Path MTU discovery, which is
        // not done here - nothing sent from here is that big.
        if message.kind == icmp::UNREACHABLE && message.code == icmp::CODE_TOO_BIG {
            return Received::Dropped(Why::Unsupported);
        }
        let refused = message.kind == icmp::UNREACHABLE && matches!(message.code, icmp::CODE_PORT | icmp::CODE_PROTOCOL);
        self.transport_error(protocol, Ip::V4(source), Ip::V4(destination), first, refused)
    }

    /// An ICMP or ICMPv6 error about a packet from `source` here to
    /// `destination` of `protocol`, whose first eight bytes are `first`
    /// (K34, K36). (The shard by the packet's own ends: the local address
    /// is in the hash since k228-rest-1, and the one quoted is the
    /// connection's, which may not be the routes' source.)
    fn transport_error<'a>(&mut self, protocol: u8, source: Ip, destination: Ip, first: &[u8], refused: bool) -> Received<'a> {
        let from_port = u16::from_be_bytes([first[0], first[1]]);
        let to_port = u16::from_be_bytes([first[2], first[3]]);
        match protocol {
            ipv4::PROTOCOL_UDP => {
                self.counters.icmp_errors += 1;
                Received::UdpError { from_port, to: destination, to_port, refused }
            }
            ipv4::PROTOCOL_TCP => {
                // (About a connection another thread serves: the whole
                // message handed on, K203 step 3.)
                let s = self.shard_of_ends(source, from_port, destination, to_port);
                if !self.serves(s) {
                    return Received::Passed(s);
                }
                let sequence = u32::from_be_bytes([first[4], first[5], first[6], first[7]]);
                let ended = self
                    .tcp_find(source, from_port, destination, to_port)
                    .and_then(|n| self.slot_mut(n))
                    .is_some_and(|slot| slot.connection.icmp_error(sequence, refused));
                if ended {
                    self.counters.icmp_errors += 1;
                }
                Received::Handled
            }
            _ => Received::Dropped(Why::Unsupported),
        }
    }

    /// The clock. Asks again for addresses nobody has answered for,
    /// and gives up on those asked for often enough: the packets
    /// waiting for them are dropped, and `gave_up` is told the address
    /// (a next hop: see `next_hop`).
    pub fn tick(&mut self, now: u64, wire: &mut dyn Wire, gave_up: &mut dyn FnMut(Ip)) {
        if self.control {
            self.tick6(now, wire);
            self.tick_neighbours(now, wire, gave_up);
            // The firewall's flows past their time (K305), a stripe a tick.
            if self.tables.firewall.is_some() {
                self.common.firewall.sweep(now);
            }
        }
        // Each shard's connections, by their own clocks - and, if an
        // address went or changed since the last look (dhcp-renew-1),
        // those on an address no longer this machine's over first.
        self.refresh();
        let gone = self.tables.addresses != self.addresses_seen;
        self.addresses_seen = self.tables.addresses;
        for s in 0..self.shards.len() {
            if let Some((shard, mut way)) = self.shard(s) {
                if gone {
                    shard.addresses_gone(&mut way, now, wire);
                }
                shard.tick(&mut way, now, wire);
            }
        }
        // Packets whose pieces never all came (K34).
        for whole in self.wholes.iter_mut() {
            if whole.as_ref().is_some_and(|whole| now >= whole.until) {
                *whole = None;
                self.counters.pieces_dropped += 1;
            }
        }
    }

    /// The control path's clock for the neighbours (`tick`): questions
    /// asked again, or given up.
    fn tick_neighbours(&mut self, now: u64, wire: &mut dyn Wire, gave_up: &mut dyn FnMut(Ip)) {
        // (What to do once the lock is let go: ask again, or give up.)
        let mut asks = Vec::new();
        let mut gone = Vec::new();
        {
            let mut neighbours = self.common.neighbours.write();
            for n in 0..NEIGHBOURS {
                match neighbours.table[n] {
                    Neighbour::Asking { ip, on, tries, next } if now >= next => {
                        if tries >= ARP_TRIES {
                            neighbours.table[n] = Neighbour::Free;
                            let dropped = neighbours.release(ip, on);
                            self.counters.undelivered += dropped.len() as u64;
                            gone.push(ip);
                        } else {
                            neighbours.table[n] = Neighbour::Asking { ip, on, tries: tries + 1, next: now + ARP_RETRY_MS };
                            asks.push((ip, on));
                        }
                    }
                    Neighbour::Known { until, .. } if now >= until => neighbours.table[n] = Neighbour::Free,
                    _ => {}
                }
            }
        }
        for (ip, on) in asks {
            self.ask(ip, on, wire);
        }
        for ip in gone {
            // A connection being made to there, or by way of there, will
            // never be - on whichever shard, here or on another thread.
            self.unreachable_by_way_of(ip);
            for s in 0..self.shards.len() {
                if !self.serves(s) {
                    self.pass(s, Item::GaveUp(ip), wire);
                }
            }
            gave_up(ip);
        }
    }

    /// Nobody answered for next hop `hop`: the connections of this
    /// stack's shards to there, or by way of there, will never be made.
    fn unreachable_by_way_of(&mut self, hop: Ip) {
        let tables = &self.tables;
        for slot in self.shards.iter_mut().flatten().flat_map(|shard| shard.slots.iter_mut().flatten()) {
            if matches!(tables.route(slot.remote, None), Route::Via(_, via) if via == hop) {
                slot.connection.unreachable();
            }
        }
    }

    /// The connections to `port` of this stack's shards that no program
    /// took, cut off: nobody listens there any more.
    fn cut_waiting(&mut self, port: u16, now: u64, wire: &mut dyn Wire) {
        for s in 0..self.shards.len() {
            let Some((shard, mut way)) = self.shard(s) else { continue };
            for place in 0..shard.slots.len() {
                if let Some(slot) = shard.slots[place].as_mut().filter(|slot| slot.waiting && slot.local_port == port) {
                    slot.connection.abort();
                    shard.flush(&mut way, place, now, wire);
                }
            }
        }
    }

    // TCP.

    fn is_listening(&self, port: u16) -> bool {
        is_listening(&self.common, port)
    }

    /// The connection between `local_port` here and `remote_port` on
    /// `remote`, if there is one (and it has not ended): on the shard
    /// the ends hash to, and nowhere else.
    fn tcp_find(&self, local: Ip, local_port: u16, remote: Ip, remote_port: u16) -> Option<usize> {
        let s = self.shard_of_ends(local, local_port, remote, remote_port);
        self.shards[s].as_ref()?.find(local_port, remote, remote_port).map(|place| s * self.places + place)
    }

    /// Nothing is using `port` on this machine: no connection, and
    /// nobody listening.
    pub fn tcp_port_free(&self, port: u16) -> bool {
        !self.is_listening(port) && !self.common.ports.lock().contains_key(&port)
    }

    /// Connections to `port` are accepted from now on (`tcp_accept`
    /// hands them out). False if the port is in use, or too many are
    /// listened on.
    pub fn tcp_listen(&mut self, port: u16) -> bool {
        // The look and the taking under the listening lock, the ports'
        // after it, as `claim_tcp_port` takes them (net-fast-4): a port
        // a shard's thread claims meanwhile is not listened on as well.
        let mut listening = self.common.listening.write();
        if port == 0 || listening.contains(&port) || self.common.ports.lock().contains_key(&port) {
            return false;
        }
        match listening.iter_mut().find(|listened| **listened == 0) {
            Some(place) => {
                *place = port;
                true
            }
            None => false,
        }
    }

    /// No more connections to `port`; those nobody took are cut off.
    pub fn tcp_unlisten(&mut self, port: u16, now: u64, wire: &mut dyn Wire) {
        for listened in self.common.listening.write().iter_mut().filter(|listened| **listened == port) {
            *listened = 0;
        }
        self.cut_waiting(port, now, wire);
        // (And on the shards other threads serve, K203 step 3.)
        for s in 0..self.shards.len() {
            if !self.serves(s) {
                self.pass(s, Item::Unlisten(port), wire);
            }
        }
    }

    /// A connection to `port` that has been made and not handed out
    /// yet: its number, and who it is with. It is the caller's from
    /// now on, until `tcp_close`.
    pub fn tcp_accept(&mut self, port: u16) -> Option<(usize, Ip, u16)> {
        let n = self.numbers().find(|&n| {
            self.slot(n).is_some_and(|slot| slot.waiting && slot.local_port == port && !matches!(slot.connection.state(), State::SynReceived | State::Closed))
        })?;
        let common = Arc::clone(&self.common);
        let slot = self.slot_mut(n)?;
        slot.waiting = false;
        give_backlog(&common, port);
        Some((n, slot.remote, slot.remote_port))
    }

    /// Starts a connection from `local_port` (which must be free:
    /// `tcp_port_free`) to `remote_port` on `remote`: its number, to
    /// ask about with `tcp`. `NoRoute` if no packet can be sent there,
    /// `NoRoom` if its shard (`shard_of`) has no place for it - or, to a
    /// port of this machine's own that is listened on, if the other
    /// end's shard has no place for the connection the SYN will make
    /// there: refused now, not left to wait for a SYN-ACK that cannot
    /// come (K203: CPython's test_manager hung so).
    pub fn tcp_connect(&mut self, local_port: u16, remote: impl Into<Ip>, remote_port: u16, now: u64, wire: &mut dyn Wire) -> Result<usize, Sent> {
        let remote = remote.into();
        if (self.next_hop(remote).is_none() && !self.is_mine_ip(remote)) || remote_port == 0 || remote.is_unspecified() {
            return Err(Sent::NoRoute);
        }
        let s = self.shard_of(local_port, remote, remote_port);
        let place = self.shards[s].as_ref().ok_or(Sent::NoRoom)?.free_place_leaving(&self.common).ok_or(Sent::NoRoom)?;
        if self.is_mine_ip(remote) && self.is_listening(remote_port) {
            // (Its load as its thread last counted it, if another
            // serves it: a SYN that still finds no place is refused, K203.)
            let other = self.shard_of_ends(remote, remote_port, self.source_for(remote), local_port);
            // (And the places other connects to itself are owed there
            // until their SYNs come.)
            let promised = self.common.promised[other].load(Ordering::Acquire);
            let free = self.places.saturating_sub(self.shard_load(other) + promised);
            if free < 1 + usize::from(other == s) {
                return Err(Sent::NoRoom);
            }
            self.common.promised[other].fetch_add(1, Ordering::AcqRel);
        }
        let first = self.first_number(local_port, remote, remote_port, now);
        // The firewall first (K305 review S6): a connection it would not
        // let out fails now, not after its SYN's every try.
        // (Never this machine itself: nothing to release here.)
        if !self.may_connect(local_port, remote, remote_port, first, now) {
            return Err(Sent::NoRoute);
        }
        let Some((shard, mut way)) = self.shard(s) else { return Err(Sent::NoRoom) };
        shard.connect(&mut way, place, first, local_port, remote, remote_port, now, wire);
        Ok(s * self.places + place)
    }

    /// Where a new connection's numbering starts (`Way::first_number`).
    fn first_number(&self, local_port: u16, remote: Ip, remote_port: u16, now: u64) -> u32 {
        first_number(&self.tables, &self.secret, local_port, remote, remote_port, now)
    }

    /// Connection `n`, to ask how it is: its state, why it failed, how
    /// much can be read or written.
    pub fn tcp(&self, n: usize) -> Option<&Connection> {
        self.slot(n).map(|slot| &slot.connection)
    }

    /// Connection `n`'s shard, its place there, and the way out: for
    /// what a program asks of its connection.
    fn tcp_mut(&mut self, n: usize) -> Option<(&mut Shard, usize, Way<'_>)> {
        let (s, place) = self.locate(n)?;
        let (shard, way) = self.shard(s)?;
        shard.slots[place].is_some().then_some((shard, place, way))
    }

    /// Takes as much of `data` as connection `n` has room for, and
    /// sends what can be sent; how much was taken.
    pub fn tcp_write(&mut self, n: usize, data: &[u8], now: u64, wire: &mut dyn Wire) -> usize {
        let Some((shard, place, mut way)) = self.tcp_mut(n) else { return 0 };
        let taken = shard.slots[place].as_mut().map_or(0, |slot| slot.connection.write(data));
        shard.flush(&mut way, place, now, wire);
        taken
    }

    /// Copies what has arrived on connection `n` to `out`, without
    /// taking it; how much.
    pub fn tcp_peek(&self, n: usize, out: &mut [u8]) -> usize {
        self.tcp(n).map_or(0, |connection| connection.peek(out))
    }

    /// What has arrived on connection `n`, `most` bytes at most, without
    /// taking it: in two pieces (`Connection::peek_parts`).
    pub fn tcp_peek_parts(&self, n: usize, most: usize) -> (&[u8], &[u8]) {
        self.tcp(n).map_or((&[], &[]), |connection| connection.peek_parts(most))
    }

    /// As `tcp_write`: `count` bytes at most, which `fill` writes in
    /// place (`Connection::write_with`). How many.
    pub fn tcp_write_with(&mut self, n: usize, count: usize, fill: &mut dyn FnMut(&mut [u8], &mut [u8]), now: u64, wire: &mut dyn Wire) -> usize {
        let Some((shard, place, mut way)) = self.tcp_mut(n) else { return 0 };
        let taken = shard.slots[place].as_mut().map_or(0, |slot| slot.connection.write_with(count, fill));
        shard.flush(&mut way, place, now, wire);
        taken
    }

    /// As `tcp_write_with`, but nothing sent yet (net-fast-3): what is
    /// written goes out at the next `tcp_flush`, or with what is
    /// written or arrives after it - so that records written one after
    /// another go out as whole segments, not one segment each (Linux's
    /// corking of a write until a segment's worth is there).
    pub fn tcp_write_held(&mut self, n: usize, count: usize, fill: &mut dyn FnMut(&mut [u8], &mut [u8])) -> usize {
        let Some((shard, place, _)) = self.tcp_mut(n) else { return 0 };
        shard.slots[place].as_mut().map_or(0, |slot| slot.connection.write_with(count, fill))
    }

    /// Sends what connection `n` has to send now (after `tcp_write_held`).
    pub fn tcp_flush(&mut self, n: usize, now: u64, wire: &mut dyn Wire) {
        if let Some((shard, place, mut way)) = self.tcp_mut(n) {
            shard.flush(&mut way, place, now, wire);
        }
    }

    /// How many bytes `tcp_write` would take now on connection `n`.
    pub fn tcp_writable(&self, n: usize) -> usize {
        self.tcp(n).map_or(0, Connection::writable)
    }

    /// Takes `count` bytes that `tcp_peek` showed.
    pub fn tcp_consume(&mut self, n: usize, count: usize, now: u64, wire: &mut dyn Wire) {
        if let Some((shard, place, mut way)) = self.tcp_mut(n) {
            if let Some(slot) = shard.slots[place].as_mut() {
                slot.connection.consume(count);
            }
            shard.flush(&mut way, place, now, wire);
        }
    }

    /// Connection `n` has no more to send (the other direction stays
    /// open).
    pub fn tcp_shutdown(&mut self, n: usize, now: u64, wire: &mut dyn Wire) {
        if let Some((shard, place, mut way)) = self.tcp_mut(n) {
            if let Some(slot) = shard.slots[place].as_mut() {
                slot.connection.shutdown();
            }
            shard.flush(&mut way, place, now, wire);
        }
    }

    /// The program is done with connection `n`: it is closed in order
    /// (or cut off, if something was left unread), and its number is
    /// free for another once that is over.
    pub fn tcp_close(&mut self, n: usize, now: u64, wire: &mut dyn Wire) {
        if let Some((shard, place, mut way)) = self.tcp_mut(n) {
            if let Some(slot) = shard.slots[place].as_mut() {
                slot.released = true;
                slot.connection.close(now);
            }
            shard.flush(&mut way, place, now, wire);
        }
    }

    /// The program is done with connection `n` and wants nothing more
    /// of it: cut off (a RST), and forgotten.
    pub fn tcp_abort(&mut self, n: usize, now: u64, wire: &mut dyn Wire) {
        if let Some((shard, place, mut way)) = self.tcp_mut(n) {
            if let Some(slot) = shard.slots[place].as_mut() {
                slot.released = true;
                slot.connection.abort();
            }
            shard.flush(&mut way, place, now, wire);
        }
    }

    /// The port of this machine that connection `n` uses.
    pub fn tcp_local_port(&self, n: usize) -> Option<u16> {
        self.slot(n).map(|slot| slot.local_port)
    }

    /// The shard another thread serves that the TCP segment `segment`
    /// (unparsed) from `from` to `to` is for (K203 step 3), if it is for
    /// one.
    fn away(&self, from: Ip, to: Ip, segment: &[u8]) -> Option<usize> {
        if !self.split || segment.len() < 4 {
            return None;
        }
        let from_port = u16::from_be_bytes([segment[0], segment[1]]);
        let to_port = u16::from_be_bytes([segment[2], segment[3]]);
        let s = self.shard_of_ends(to, to_port, from, from_port);
        (!self.serves(s)).then_some(s)
    }

    /// A segment from `from` to `to`: to the shard its ends hash to
    /// (K203).
    fn receive_tcp(&mut self, from: Ip, to: Ip, segment: &tcp::Segment<'_>, now: u64, wire: &mut dyn Wire) {
        // (Nothing held back outlives its batch, K228 - even if a batch
        // was never ended.)
        if !self.batching && self.here().any(|shard| !shard.deferred.is_empty()) {
            self.end_of_batch(now, wire);
        }
        let s = self.shard_of_ends(to, segment.destination_port, from, segment.source_port);
        let batching = self.batching;
        // (Never another thread's: `away` handed those on.)
        if let Some((shard, mut way)) = self.shard(s) {
            shard.receive(&mut way, from, segment, batching, now, wire);
        }
    }
}

/// Whether `port` is listened on (`Common::listening`).
fn is_listening(common: &Common, port: u16) -> bool {
    port != 0 && common.listening.read().contains(&port)
}

/// The next IPv4 packet number (`Common::identification`).
fn next_identification(common: &Common) -> u16 {
    common.identification.fetch_add(1, Ordering::Relaxed).wrapping_add(1) as u16
}

/// Which of `shards` shards the connection between `local`:`local_port`
/// here and `remote`:`remote_port` is on (`Stack::shard_of_ends`).
///
/// Keyed (`ShardKeys`, from the service's secret), so that nobody
/// outside can choose ports that land on one shard.
///
/// - Between two ends of this machine (`local` is `remote`): SipHash-2-4
///   of the address and the two ports in order, not BLAKE2s as at first
///   - this is worked out for every segment, and there BLAKE2s cost
///   about as much as the rest of the segment's work (big-net-pool-1,
///   `siphash`). No card sees such a connection.
/// - With another machine (K228, k228-rest-1): what a card steering by
///   RSS does with the connection's incoming frames - the Toeplitz hash
///   of the remote end then this one (a received frame's source, then
///   its destination), its low bits an entry of a table of RSS_TABLE
///   whose entry i is queue `toeplitz::entry(i, shards)` (`abi::nic`'s
///   steering: the driver sets the card's table so). So the connection is on the shard whose queue
///   its frames arrive on, and a shard sends on its own queue pair -
///   both ways on one CPU's thread.
fn shard_of(keys: &ShardKeys, shards: usize, local: Ip, local_port: u16, remote: Ip, remote_port: u16) -> usize {
    if shards <= 1 {
        return 0;
    }
    if local != remote {
        let address = |ip: &Ip| -> ([u8; 16], usize) {
            let mut bytes = [0u8; 16];
            match ip {
                Ip::V4(v4) => {
                    bytes[..4].copy_from_slice(&v4.0);
                    (bytes, 4)
                }
                Ip::V6(v6) => (v6.0, 16),
            }
        };
        let ((from, a), (to, b)) = (address(&remote), address(&local));
        let mut input = [0u8; crate::toeplitz::INPUT_MAX];
        let n = crate::toeplitz::input(&from[..a], &to[..b], remote_port, local_port, &mut input);
        return crate::toeplitz::queue(keys.toeplitz.hash(&input[..n]), shards);
    }
    let key = &keys.sip;
    // The remote address, then the two ports.
    let mut ends = [0u8; 16 + 4];
    let bytes: &[u8] = match &remote {
        Ip::V4(v4) => &v4.0,
        Ip::V6(v6) => &v6.0,
    };
    let at = bytes.len();
    ends[..at].copy_from_slice(bytes);
    // The two ports in order, the lower first (K203 step 4): a loopback
    // connection's two ends - each with this machine as `remote`, and
    // the other's port as `remote_port` - hash alike and are on one
    // shard, so that its segments never cross to another thread.
    let (low, high) = (local_port.min(remote_port), local_port.max(remote_port));
    ends[at..at + 2].copy_from_slice(&low.to_be_bytes());
    ends[at + 2..at + 4].copy_from_slice(&high.to_be_bytes());
    // (The length tells an IPv4 address from an IPv6 one.)
    (crate::siphash::siphash24(key, &ends[..at + 4]) % shards as u64) as usize
}

/// The shards' SipHash key, from the service's secret: BLAKE2s of the
/// word "shard" under it, once (`Stack::seed`) - the secret itself is
/// BLAKE2s's key for the first numbers (`first_number`), and one key is
/// not given to two hashes.
fn shard_key(secret: &[u8; SECRET]) -> [u64; 2] {
    let mut bytes = [0u8; 16];
    // (Only fails for a key or an output of a size BLAKE2s has not.)
    let _ = crypto::blake2::blake2s(&mut bytes, secret, b"shard");
    crate::siphash::key(&bytes)
}

/// The key a card steers by (K228): RSS_KEY bytes of BLAKE2s under the
/// secret - of "rss", then of "rss, more" for the 8 past BLAKE2s's 32 -
/// once (`Stack::seed`), as `shard_key`.
pub fn rss_key(secret: &[u8; SECRET]) -> [u8; RSS_KEY] {
    let mut key = [0u8; RSS_KEY];
    let (first, more) = key.split_at_mut(32);
    let _ = crypto::blake2::blake2s(first, secret, b"rss");
    let _ = crypto::blake2::blake2s(more, secret, b"rss, more");
    key
}

/// The bytes of a card's steering key (K228; `abi::nic::RSS_KEY`).
pub const RSS_KEY: usize = crate::toeplitz::KEY;
/// The entries of a card's steering table (K228; `abi::nic::RSS_TABLE`):
/// a connection with another machine is on shard (its hash mod this) mod
/// the shards.
pub const RSS_TABLE: usize = crate::toeplitz::TABLE;

/// What the shards are chosen by (`shard_of`), all from the secret:
/// SipHash's key, and the card's - with its tables, built once.
#[derive(Clone)]
struct ShardKeys {
    sip: [u64; 2],
    rss: [u8; RSS_KEY],
    toeplitz: Arc<crate::toeplitz::Toeplitz>,
}

impl ShardKeys {
    fn new(secret: &[u8; SECRET]) -> ShardKeys {
        let rss = rss_key(secret);
        ShardKeys { sip: shard_key(secret), rss, toeplitz: Arc::new(crate::toeplitz::Toeplitz::new(&rss)) }
    }
}

/// Where a new connection's numbering starts: different for every pair
/// of ends, moving on with the clock (so that a connection made again
/// between the same ends does not take the old one's late segments for
/// its own), and not to be guessed without `secret`. RFC 6528's way
/// (K29): a keyed hash of the two ends - BLAKE2s here - plus the clock.
/// Seeing one connection's number says nothing of another's.
fn first_number(tables: &Tables, secret: &[u8; SECRET], local_port: u16, remote: Ip, remote_port: u16, now: u64) -> u32 {
    // The two addresses, of either kind, then the two ports.
    let mut ends = [0u8; 36];
    let mut at = 0;
    for address in [tables.source_for(remote, None), remote] {
        let bytes: &[u8] = match &address {
            Ip::V4(v4) => &v4.0,
            Ip::V6(v6) => &v6.0,
        };
        ends[at..at + bytes.len()].copy_from_slice(bytes);
        at += bytes.len();
    }
    ends[at..at + 2].copy_from_slice(&local_port.to_be_bytes());
    ends[at + 2..at + 4].copy_from_slice(&remote_port.to_be_bytes());
    let mut hash = [0u8; 4];
    // (Only fails for a key or an output of a size BLAKE2s has not.)
    let _ = crypto::blake2::blake2s(&mut hash, secret, &ends[..at + 4]);
    // One step every four microseconds, as the standard has it.
    u32::from_le_bytes(hash).wrapping_add((now as u32).wrapping_mul(250))
}

impl Shard {
    /// The connection between `local_port` here and `remote_port` on
    /// `remote` in this shard, if there is one (and it has not ended).
    fn find(&self, local_port: u16, remote: Ip, remote_port: u16) -> Option<usize> {
        let ends = Some((local_port, remote_port, remote));
        (0..self.ends.len()).find(|&place| self.ends[place] == ends && self.slots[place].as_ref().is_some_and(|slot| slot.connection.state() != State::Closed))
    }

    /// The batch is over (`Stack::end_of_batch`), for this shard.
    fn end_of_batch(&mut self, way: &mut Way<'_>, now: u64, wire: &mut dyn Wire) {
        let deferred = core::mem::take(&mut self.deferred);
        for &(place, _, _) in &deferred {
            self.flush(way, place, now, wire);
        }
        self.deferred = deferred;
        self.deferred.clear();
    }

    /// Each connection's clock, then what it has to send.
    fn tick(&mut self, way: &mut Way<'_>, now: u64, wire: &mut dyn Wire) {
        if !self.held_ports.is_empty() {
            self.let_held_ports_go(way.common, now);
        }
        for place in 0..self.slots.len() {
            if let Some(slot) = self.slots[place].as_mut() {
                slot.connection.tick(now);
                self.flush(way, place, now, wire);
            }
        }
    }

    /// The connections whose address is no longer this machine's - its
    /// lease ended, or was renewed with another address (dhcp-renew-1):
    /// over, their programs told (`Failure::AddressGone`), as Windows
    /// and Android end them; nothing sent, since nothing can go from
    /// that address any more. Those no program has taken yet are
    /// forgotten. How many ended.
    fn addresses_gone(&mut self, way: &mut Way<'_>, now: u64, wire: &mut dyn Wire) -> usize {
        let mut ended = 0;
        for place in 0..self.slots.len() {
            let Some(slot) = self.slots[place].as_mut() else { continue };
            let Ip::V4(local) = slot.local else { continue };
            // Made while there was no address: its SYN would go again
            // from whichever comes, so that one is its own now (the second
            // review of dhcp-renew-1). A defence: tcp_connect refuses with
            // no address (NoRoute) and no SYN is taken for none, so no
            // test reaches it.
            if local == Ipv4::NONE {
                slot.local = way.tables.source_for(slot.remote, None);
                continue;
            }
            if way.tables.is_mine(local) || slot.connection.state() == State::Closed {
                continue;
            }
            slot.connection.address_gone();
            ended += 1;
            self.flush(way, place, now, wire);
        }
        ended
    }

    /// A connection from here, in place `place`, its SYN sent.
    #[allow(clippy::too_many_arguments)]
    fn connect(&mut self, way: &mut Way<'_>, place: usize, first: u32, local_port: u16, remote: Ip, remote_port: u16, now: u64, wire: &mut dyn Wire) {
        let mut connection = Connection::connect(first, TCP_BUFFERS);
        // Probed after two hours of quiet (K35, RFC 1122), so that a
        // connection whose other end is gone does not stay for ever.
        connection.set_keepalive(Some(crate::tcp::Keepalive::USUAL));
        if matches!(remote, Ip::V6(_)) {
            connection.set_mss_ours(MSS6);
        }
        let local = way.tables.source_for(remote, None);
        self.fill(way.common, place, Slot { connection, local, local_port, remote, remote_port, waiting: false, released: false, from_here: true, ended: false });
        self.flush(way, place, now, wire);
    }

    /// Sends everything the connection in place `place` has to send now
    /// - and forgets it if it has ended and nobody will ask about it.
    fn flush(&mut self, way: &mut Way<'_>, place: usize, now: u64, wire: &mut dyn Wire) {
        // Whatever it sends answers what it held back (K228).
        if !self.deferred.is_empty() {
            self.deferred.retain(|&(m, _, _)| m != place);
        }
        let Some(at) = self.slots[place].as_ref().map(|slot| inner_at(slot.remote)) else { return };
        let data_at = at + tcp::HEADER;
        let tables = way.tables;
        loop {
            // To this machine itself (K203): a segment as long as for a
            // card that cuts them up, and not cut - nothing on the way
            // has a frame's limit - and not summed.
            let (large, card_large, local) = self.slots[place].as_ref().map_or((false, false, false), |slot| {
                let offloads = tables.offloads_to(slot.remote, None);
                let local = matches!(tables.route(slot.remote, None), Route::Local);
                let cuts = offloads.segment && offloads.checksum;
                (cuts || local, cuts && offloads.large, local)
            });
            let Some(slot) = self.slots[place].as_mut() else { return };
            let again = slot.connection.retransmitted();
            // A segment the card cuts up may be SEGMENT_MAX long (K58);
            // else a frame's worth.
            slot.connection.allow_large(large);
            // (Less the options' most, K35: the whole stays SEGMENTED_MAX,
            // or SEGMENTED_LARGE for a card that takes those, K228 step 2.)
            let room = if card_large {
                SEGMENT_LARGE - tcp::OPTIONS_MAX
            } else if large {
                SEGMENT_MAX - tcp::OPTIONS_MAX
            } else {
                FRAME_MAX - data_at
            };
            let Some(out) = slot.connection.poll(now, &mut self.frame.out[data_at..data_at + room]) else { break };
            // Options make the header longer than DATA_AT allows for
            // (K35): the data moves up behind it. (The connection made
            // the data short enough for the frame.)
            let header = tcp::header_length(out.mss, &out.options);
            if header > tcp::HEADER {
                self.frame.out.copy_within(data_at..data_at + out.payload, at + header);
            }
            let segment = slot.connection.segment_size();
            self.counters.segments_again += u64::from(slot.connection.retransmitted() - again);
            let (remote, local_port, described) = (
                slot.remote,
                slot.local_port,
                tcp::Segment {
                    source_port: slot.local_port,
                    destination_port: slot.remote_port,
                    sequence: out.sequence,
                    acknowledgment: out.acknowledgment,
                    flags: out.flags,
                    window: out.window,
                    mss: out.mss,
                    options: out.options,
                    payload: &[],
                },
            );
            let source = tables.source_for(remote, None);
            let partial = tables.card_sums(remote, None);
            // To this machine itself (K203): no sum at all - the segment
            // goes back in as checked (`take_looped_checked`), and the
            // bytes are not read twice for a sum nobody needs. (Through
            // loopback, the sums were a quarter of the service's time.)
            let cut = large && !local && out.payload > segment;
            let length = if cut {
                tcp::write_segmented(&mut self.frame.out[at..], source, remote, &described, out.payload)
            } else {
                tcp::write_with(&mut self.frame.out[at..], source, remote, &described, out.payload, partial || local)
            };
            self.frame.unsummed = local;
            if partial {
                let segment = if cut { segment as u16 } else { 0 };
                self.frame.hint = Some(Hint { checksum_start: INNER_AT as u16, checksum_offset: tcp::CHECKSUM_AT as u16, segment });
            }
            // Back in to this machine: onto the queue of the shard of
            // the connection at the other end (K203) - this one's, with
            // no hash, when that end's remote is this end's (both ends
            // of a loopback connection hash alike, `shard_of`).
            let queue = match local {
                false => 0,
                true if source == remote => self.index,
                true => shard_of(way.keys, way.shards, remote, described.destination_port, source, local_port),
            };
            // Not sent - held back for an address, or dropped for want
            // of room - is the same as lost on the way: the connection
            // sends it again.
            way.dispatch(&mut self.frame, &mut self.counters, queue, remote, ipv4::PROTOCOL_TCP, length, now, wire);
        }
        // Its flow ends with it (K305 review S2), once, as it closes.
        if let Some(slot) = self.slots[place].as_mut() {
            if slot.connection.state() == State::Closed && !slot.ended {
                slot.ended = true;
                if way.tables.firewall.is_some() {
                    way.common.firewall.ended(way.tables.source_for(slot.remote, None), slot.local_port, slot.remote, slot.remote_port, now);
                }
            }
        }
        if self.slots[place].as_ref().is_some_and(|slot| slot.connection.state() == State::Closed && (slot.released || slot.waiting)) {
            self.empty(way.common, place);
        } else {
            self.time_wait_apart(way.common, way.tables, place);
        }
    }

    /// A segment from `from` whose ends hash to this shard. `batching`:
    /// frames are being received in a batch (K228).
    #[allow(clippy::too_many_arguments)]
    fn receive(&mut self, way: &mut Way<'_>, from: Ip, segment: &tcp::Segment<'_>, batching: bool, now: u64, wire: &mut dyn Wire) {
        if let Some(place) = self.find(segment.destination_port, from, segment.source_port) {
            if let Some(slot) = self.slots[place].as_mut() {
                let had_gap = slot.connection.has_gap();
                slot.connection.segment(segment, now);
                // In a batch (K228): the first segment of data in order
                // is answered at the batch's end; the second at once,
                // for both (`flush` takes it off the list) - or the
                // first already, if it alone is ACK_EVERY full-sized
                // segments' bytes (a joined one).
                let in_order = !had_gap && !slot.connection.has_gap();
                if batching && !segment.payload.is_empty() && slot.connection.state() == State::Established && in_order {
                    let bytes = segment.payload.len();
                    let full = ACK_EVERY * usize::from(slot.connection.mss_ours());
                    match self.deferred.iter_mut().find(|(m, _, _)| *m == place) {
                        None if ACK_EVERY > 1 && bytes < full => {
                            self.deferred.push((place, 1, bytes));
                            return;
                        }
                        Some((_, held, held_bytes)) if *held + 1 < ACK_EVERY && *held_bytes + bytes < full => {
                            *held += 1;
                            *held_bytes += bytes;
                            return;
                        }
                        _ => {}
                    }
                }
            }
            return self.flush(way, place, now, wire);
        }
        // No such connection. A SYN for a port that is listened on
        // makes one - if there is a place, and not too many are
        // waiting there already. If not, nothing is said: the other
        // side will ask again, and there may be room then. Except from
        // this machine itself with no place at all: refused (a RST,
        // below), so that its program hears ECONNREFUSED now rather
        // than wait out its SYN's tries (K203).
        let opening = segment.flags & (tcp::SYN | tcp::ACK | tcp::RST | tcp::FIN) == tcp::SYN;
        if opening && is_listening(way.common, segment.destination_port) {
            // A SYN from itself: the place its connect promised is the
            // one it takes now, or none (and its connect hears so).
            if way.tables.is_mine_ip(from) {
                // try_update: fetch_update's name now (deprecated in the
                // toolchain user64 builds with; stack-night-1).
                let _ = way.common.promised[self.index].try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_sub(1));
            }
            let place = self.free_place_leaving(way.common);
            match (place, place.is_some() && take_backlog(way.common, segment.destination_port)) {
                (Some(place), true) => {
                    let first = first_number(way.tables, way.secret, segment.destination_port, from, segment.source_port, now);
                    let mut connection = Connection::accept(first, segment, TCP_BUFFERS);
                    connection.set_keepalive(Some(crate::tcp::Keepalive::USUAL));
                    if matches!(from, Ip::V6(_)) {
                        connection.set_mss_ours(MSS6);
                    }
                    self.fill(way.common, place, Slot {
                        connection,
                        // (What it answers from: `flush` sends from
                        // `source_for` the other end, as here.)
                        local: way.tables.source_for(from, None),
                        local_port: segment.destination_port,
                        remote: from,
                        remote_port: segment.source_port,
                        ended: false,
                        waiting: true,
                        released: false,
                        from_here: false,
                    });
                    self.flush(way, place, now, wire);
                    return;
                }
                (None, _) if way.tables.is_mine_ip(from) => {}
                _ => return,
            }
        }
        // The ends of a TIME-WAIT given back its place: answered as it
        // would have been (an ACK), not refused.
        if self.answer_held(way, from, segment, now, wire) {
            return;
        }
        self.refuse(way, from, segment, now, wire);
    }

    /// `segment` from `from` refused: a RST, as for no such connection -
    /// also the firewall's reject (K305).
    fn refuse(&mut self, way: &mut Way<'_>, from: Ip, segment: &tcp::Segment<'_>, now: u64, wire: &mut dyn Wire) {
        // Everything else is answered "no such connection": a RST made
        // so that the other side believes it - with the number it
        // expects next (the one it acknowledged), or, if it
        // acknowledged nothing, acknowledging all of its segment.
        // Except a RST itself: two machines could say "no" to each
        // other for ever.
        let nobody = match from {
            Ip::V4(from) => from == Ipv4::NONE || way.tables.is_broadcast(from),
            Ip::V6(from) => from.is_unspecified() || from.is_multicast(),
        };
        if segment.has(tcp::RST) || nobody {
            return;
        }
        let (sequence, acknowledgment, flags) = if segment.has(tcp::ACK) {
            (segment.acknowledgment, 0, tcp::RST)
        } else {
            (0, segment.sequence.wrapping_add(segment.length()), tcp::RST | tcp::ACK)
        };
        let answer = tcp::Segment {
            source_port: segment.destination_port,
            destination_port: segment.source_port,
            sequence,
            acknowledgment,
            flags,
            window: 0,
            mss: None,
            options: tcp::Options::NONE,
            payload: &[],
        };
        let source = way.tables.source_for(from, None);
        let length = tcp::write(&mut self.frame.out[inner_at(from)..], source, from, &answer, 0);
        self.counters.refused += 1;
        let queue = shard_of(way.keys, way.shards, from, segment.source_port, source, segment.destination_port);
        way.dispatch(&mut self.frame, &mut self.counters, queue, from, ipv4::PROTOCOL_TCP, length, now, wire);
    }
}

/// A frame onto interface `on`'s card, counted.
fn put(counters: &mut Counters, on: usize, frame: &[u8], wire: &mut dyn Wire) {
    counters.frames_out += 1;
    wire.send_on(on, frame);
}

/// "Who has `ip`?" on interface `on`: ARP's question, or Neighbour
/// Discovery's (K36) - each in a frame of its own, as a shard's send may
/// ask (K203).
fn ask(tables: &Tables, counters: &mut Counters, ip: Ip, on: usize, wire: &mut dyn Wire) {
    let ip = match ip {
        Ip::V4(ip) => ip,
        Ip::V6(ip) => return six::solicit(tables, counters, on, ip, wire),
    };
    let config = tables.interfaces[on];
    let mut frame = [0u8; ethernet::HEADER + arp::SIZE];
    ethernet::write(&mut frame, EVERYONE, config.mac, ethernet::TYPE_ARP);
    let question = arp::Packet { operation: arp::REQUEST, sender_mac: config.mac, sender_ip: config.address, target_mac: [0; 6], target_ip: ip };
    question.write(&mut frame[ethernet::HEADER..]);
    put(counters, on, &frame, wire);
}

impl Neighbours {
    /// The card that has `ip` on interface `on`, if known and still
    /// believed.
    fn known(&self, on: usize, ip: Ip, now: u64) -> Option<Mac> {
        self.table.iter().find_map(|neighbour| match *neighbour {
            Neighbour::Known { ip: known, on: known_on, mac, until } if known == ip && known_on == on && now < until => Some(mac),
            _ => None,
        })
    }
}

impl Way<'_> {
    /// Sends what is in `frame.out` from `INNER_AT` on - `inner` bytes
    /// of ICMP or UDP - to `to`: writes the two headers before it, and
    /// either puts the frame on the wire or holds it back and asks who
    /// has the address.
    /// (Over IPv6, K36, its payload starts at INNER6_AT, and `protocol`
    /// is its next header: TCP's and UDP's numbers are IPv4's.)
    #[allow(clippy::too_many_arguments)]
    fn dispatch(&mut self, frame: &mut Frame, counters: &mut Counters, queue: usize, to: Ip, protocol: u8, inner: usize, now: u64, wire: &mut dyn Wire) -> Sent {
        match (to, self.tables.source_for(to, self.pinned)) {
            (Ip::V6(to), Ip::V6(source)) => {
                let hop_limit = if to.is_multicast() && to.0[1] & 0x0F == 2 { crate::wire::ndp::HOP_LIMIT } else { self.tables.hop_limit6() };
                ipv6::write(&mut frame.out[IP_AT..], protocol, source, to, self.hops.unwrap_or(hop_limit), inner);
            }
            (Ip::V4(to), Ip::V4(source)) => {
                let identification = next_identification(self.common);
                ipv4::write(&mut frame.out[IP_AT..], protocol, source, to, identification, inner);
                if let Some(ttl) = self.hops {
                    ipv4::set_ttl(&mut frame.out[IP_AT..], ttl);
                }
            }
            _ => return Sent::NoRoute,
        }
        self.dispatch_written(frame, counters, queue, to, inner, now, wire)
    }

    /// Sends the frame in `frame.out`, its IP header written, `inner`
    /// bytes after it: to the card, back in, or held back.
    #[allow(clippy::too_many_arguments)]
    fn dispatch_written(&mut self, frame: &mut Frame, counters: &mut Counters, queue: usize, to: Ip, inner: usize, now: u64, wire: &mut dyn Wire) -> Sent {
        let length = inner_at(to) + inner;
        // The card is to finish the checksum (K58) - only this frame's.
        let hint = frame.hint.take();
        let unsummed = core::mem::take(&mut frame.unsummed);
        let route = self.tables.route(to, self.pinned);
        let on = match route {
            Route::Via(on, _) | Route::Everyone(on) | Route::Group(on, _) => on,
            _ => 0,
        };
        let mac = self.tables.interfaces[on].mac;
        let kind = if matches!(to, Ip::V6(_)) { ipv6::ETHERTYPE } else { ethernet::TYPE_IPV4 };
        ethernet::write(&mut frame.out, [0; 6], mac, kind);
        let next_hop = match route {
            // To this machine itself (K33): not to the card, but back in.
            Route::Local => {
                frame.out[..6].copy_from_slice(&mac);
                let mut copy = self.common.looped.buffer(queue);
                copy.extend_from_slice(&frame.out[..length]);
                if let Some(hint) = hint {
                    hint.finish(&mut copy);
                }
                // On the queue of the shard whose connection it is for
                // (`queue`), or the control path's (K203) - and its thread
                // woken, if another's (step 3).
                if !self.common.looped.push(queue, copy, unsummed) {
                    counters.undelivered += 1;
                    return Sent::NoRoom;
                }
                wire.wake(queue);
                return Sent::Sent;
            }
            Route::Everyone(_) | Route::Group(..) => {
                if !wall::judge_out(self.tables, self.common, &frame.out[IP_AT..length], on, now) {
                    counters.filtered += 1;
                    return Sent::NoRoute;
                }
                let to = if let Route::Group(_, group) = route { group } else { EVERYONE };
                frame.out[..6].copy_from_slice(&to);
                counters.frames_out += 1;
                match hint {
                    Some(hint) => wire.send_hinted_on(on, &frame.out[..length], hint),
                    None => wire.send_on(on, &frame.out[..length]),
                }
                return Sent::Sent;
            }
            Route::Via(_, hop) => hop,
            Route::None => {
                counters.undelivered += 1;
                return Sent::NoRoute;
            }
        };
        // The firewall (K305): out, as judged - its flow made before the
        // frame goes. (Loopback, above, is never judged; a group's or
        // everyone's datagram is, above. A datagram in pieces is judged
        // by its first, which has its ports; when that is refused,
        // `send_udp` sends no more.)
        if !wall::judge_out(self.tables, self.common, &frame.out[IP_AT..length], on, now) {
            counters.filtered += 1;
            return Sent::NoRoute;
        }
        // (A reader's lock, let go at once: every send takes it, K203.)
        let known = self.common.neighbours.read().known(on, next_hop, now);
        if let Some(mac) = known {
            frame.out[..6].copy_from_slice(&mac);
            counters.frames_out += 1;
            match hint {
                Some(hint) => wire.send_hinted_on(on, &frame.out[..length], hint),
                None => wire.send_on(on, &frame.out[..length]),
            }
            return Sent::Sent;
        }
        // A segment for the card to cut up is too long to hold (K58):
        // lost, and sent again - by then the address is known.
        if length > FRAME_MAX {
            counters.undelivered += 1;
            return Sent::NoRoom;
        }
        // Held on the address's wait list, and asked for if nobody asks
        // yet - unless it was learnt meanwhile (another thread's answer),
        // when it goes now.
        let held = Held { frame: frame.out[..length].to_vec(), hint };
        let outcome = self.common.neighbours.write().hold(next_hop, on, held, now);
        match outcome {
            Holding::Held { ask: true } => {
                ask(self.tables, counters, next_hop, on, wire);
                Sent::Waiting
            }
            Holding::Held { ask: false } => Sent::Waiting,
            Holding::Known(mac, held) => {
                let mut frame = held.frame;
                frame[..6].copy_from_slice(&mac);
                counters.frames_out += 1;
                match held.hint {
                    Some(hint) => wire.send_hinted_on(on, &frame, hint),
                    None => wire.send_on(on, &frame),
                }
                Sent::Sent
            }
            Holding::NoRoom => {
                counters.undelivered += 1;
                Sent::NoRoom
            }
        }
    }
}

/// What became of a frame `Neighbours::hold` was given.
enum Holding {
    /// On its address's wait list; `ask`: nobody was asking for it yet,
    /// so the question is to be sent.
    Held { ask: bool },
    /// The address was learnt meanwhile: the frame back, to send.
    Known(Mac, Held),
    /// HELD frames wait already, or NEIGHBOURS addresses are being asked
    /// for: dropped.
    NoRoom,
}

impl Neighbours {
    /// Frames waiting, for every address.
    fn held(&self) -> usize {
        self.waits.iter().map(|wait| wait.frames.len()).sum()
    }

    /// `held` onto the wait list for `next_hop` on interface `on`, and
    /// the address asked for - in the place of what was known of it and
    /// is no longer believed, or in a free one, or in that of the one
    /// heard of longest ago.
    fn hold(&mut self, next_hop: Ip, on: usize, held: Held, now: u64) -> Holding {
        if let Some(mac) = self.known(on, next_hop, now) {
            return Holding::Known(mac, held);
        }
        if self.held() >= HELD {
            return Holding::NoRoom;
        }
        let asking = self.table.iter().any(|neighbour| matches!(neighbour, Neighbour::Asking { ip, on: asked_on, .. } if *ip == next_hop && *asked_on == on));
        if !asking {
            let slot = self
                .table
                .iter()
                .position(|neighbour| neighbour.is(next_hop, on))
                .or_else(|| self.table.iter().position(|neighbour| *neighbour == Neighbour::Free))
                .or_else(|| {
                    (0..NEIGHBOURS)
                        .filter_map(|n| match self.table[n] {
                            Neighbour::Known { until, .. } => Some((until, n)),
                            _ => None,
                        })
                        .min()
                        .map(|(_, n)| n)
                });
            // NEIGHBOURS addresses being asked for at once: this one
            // cannot be.
            let Some(slot) = slot else { return Holding::NoRoom };
            self.table[slot] = Neighbour::Asking { ip: next_hop, on, tries: 1, next: now + ARP_RETRY_MS };
            self.waits.retain(|wait| !(wait.ip == next_hop && wait.on == on));
        }
        match self.waits.iter_mut().find(|wait| wait.ip == next_hop && wait.on == on) {
            Some(wait) => wait.frames.push_back(held),
            None => self.waits.push(Wait { ip: next_hop, on, frames: VecDeque::from([held]) }),
        }
        Holding::Held { ask: !asking }
    }

    /// The wait list for `ip` on interface `on`, taken: every frame that
    /// waited for it, in the order held.
    fn release(&mut self, ip: Ip, on: usize) -> VecDeque<Held> {
        match self.waits.iter().position(|wait| wait.ip == ip && wait.on == on) {
            Some(n) => self.waits.swap_remove(n).frames,
            None => VecDeque::new(),
        }
    }
}

/// What the tests of the stack's threads look at (K203 step 3).
#[cfg(test)]
impl Stack {
    /// The oldest frame on any queue, whoever's: for a test that serves
    /// a control stack and a shard's stack in step, as one would be.
    pub(crate) fn take_looped_any(&mut self) -> Option<(Vec<u8>, bool)> {
        loop {
            let (_, item) = self.common.looped.pop(&|_| true)?;
            if let Item::Frame { frame, checked, .. } = item {
                return Some((frame, checked));
            }
        }
    }

    /// The number the next item queued will have.
    pub(crate) fn queued_next(&self) -> u64 {
        self.common.looped.next()
    }

    /// The items numbered `from` to `until` on this stack's queues, taken
    /// in order and served (`serve`) - those before and after stay.
    pub(crate) fn serve_range(&mut self, from: u64, until: u64, now: u64, wire: &mut dyn Wire) {
        self.refresh();
        loop {
            let item = {
                let looped = &self.common.looped;
                let found = (0..looped.queues.len())
                    .filter(|&q| self.mine(q))
                    .flat_map(|q| looped.queues[q].lock().items.iter().enumerate().map(|(at, (n, _))| (*n, q, at)).collect::<Vec<_>>())
                    .filter(|&(n, _, _)| (from..until).contains(&n))
                    .min();
                let Some((_, q, at)) = found else { break };
                let mut queue = looped.queues[q].lock();
                let (_, item) = queue.items.remove(at).unwrap();
                match item {
                    Item::Frame { looped: true, .. } => {
                        looped.count.fetch_sub(1, Ordering::AcqRel);
                    }
                    Item::Frame { looped: false, .. } => queue.passed -= 1,
                    _ => {}
                }
                item
            };
            match item {
                Item::Frame { on, frame, checked, looped, own } => {
                    self.receive_counted(on, &frame, checked, looped, own, now, wire);
                }
                Item::GaveUp(hop) => self.unreachable_by_way_of(hop),
                Item::Unlisten(port) => self.cut_waiting(port, now, wire),
            }
        }
    }

    /// What is left: connections on this stack's shards, ports in use
    /// on the machine, items on any queue, frames waiting for an address.
    pub(crate) fn leftovers(&self) -> (usize, usize, usize, usize) {
        let connections = self.here().map(|shard| shard.slots.iter().flatten().count()).sum();
        let ports = self.common.ports.lock().len();
        let queued = self.common.looped.total();
        let held = self.common.neighbours.read().held();
        (connections, ports, queued, held)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUR_MAC: Mac = [0x52, 0x54, 0x00, 0x12, 0x34, 0x56];
    const OURS: Ipv4 = Ipv4([10, 0, 2, 15]);
    const GATEWAY: Ipv4 = Ipv4([10, 0, 2, 2]);
    const GATEWAY_MAC: Mac = [0x52, 0x55, 0x0a, 0x00, 0x02, 0x02];
    const PEER: Ipv4 = Ipv4([10, 0, 2, 7]);
    const PEER_MAC: Mac = [2, 0, 0, 0, 0, 7];
    const FAR: Ipv4 = Ipv4([93, 184, 216, 34]);

    fn stack() -> Stack {
        Stack::new(Config { mac: OUR_MAC, address: OURS, prefix: 24, gateway: GATEWAY })
    }

    /// The wire: every frame sent, kept.
    #[derive(Default)]
    struct Sink(Vec<Vec<u8>>);

    impl Wire for Sink {
        fn send(&mut self, frame: &[u8]) {
            self.0.push(frame.to_vec());
        }
    }

    // The other machines' side, written with the same `wire` functions
    // (which have tests of their own against bytes written by hand).

    fn arp_frame(operation: u16, from_mac: Mac, from: Ipv4, to_mac: Mac, target: Ipv4) -> Vec<u8> {
        let mut frame = vec![0u8; 60];
        ethernet::write(&mut frame, if operation == arp::REQUEST { EVERYONE } else { to_mac }, from_mac, ethernet::TYPE_ARP);
        arp::Packet { operation, sender_mac: from_mac, sender_ip: from, target_mac: if operation == arp::REQUEST { [0; 6] } else { to_mac }, target_ip: target }
            .write(&mut frame[14..]);
        frame
    }

    fn ip_frame(from_mac: Mac, from: Ipv4, to: Ipv4, protocol: u8, inner: &[u8]) -> Vec<u8> {
        let mut frame = vec![0u8; (34 + inner.len()).max(60)];
        ethernet::write(&mut frame, OUR_MAC, from_mac, ethernet::TYPE_IPV4);
        frame[34..34 + inner.len()].copy_from_slice(inner);
        ipv4::write(&mut frame[14..], protocol, from, to, 99, inner.len());
        frame
    }

    fn echo(kind: u8, identifier: u16, sequence: u16, data: &[u8]) -> Vec<u8> {
        let mut message = vec![0u8; 8 + data.len()];
        message[8..].copy_from_slice(data);
        let [i0, i1] = identifier.to_be_bytes();
        let [s0, s1] = sequence.to_be_bytes();
        icmp::write(&mut message, kind, 0, [i0, i1, s0, s1], data.len());
        message
    }

    fn datagram(from: Ipv4, to: Ipv4, from_port: u16, to_port: u16, payload: &[u8]) -> Vec<u8> {
        let mut segment = vec![0u8; 8 + payload.len()];
        segment[8..].copy_from_slice(payload);
        udp::write(&mut segment, from, to, from_port, to_port, payload.len());
        segment
    }

    /// What a frame the stack sent is, read back.
    fn read(frame: &[u8]) -> (ethernet::Frame<'_>, ipv4::Header, &[u8]) {
        let frame = ethernet::parse(frame).unwrap();
        assert_eq!(frame.kind, ethernet::TYPE_IPV4);
        assert_eq!(frame.from, OUR_MAC);
        let (header, payload) = ipv4::parse(frame.payload).unwrap();
        assert_eq!(header.source, OURS);
        (frame, header, payload)
    }

    fn is_question(frame: &[u8], about: Ipv4) -> bool {
        let Some(frame) = ethernet::parse(frame) else { return false };
        frame.kind == ethernet::TYPE_ARP
            && frame.to == EVERYONE
            && frame.from == OUR_MAC
            && arp::parse(frame.payload)
                == Some(arp::Packet { operation: arp::REQUEST, sender_mac: OUR_MAC, sender_ip: OURS, target_mac: [0; 6], target_ip: about })
    }

    #[test]
    fn who_has_my_address_is_answered() {
        let (mut stack, mut wire) = (stack(), Sink::default());
        let question = arp_frame(arp::REQUEST, PEER_MAC, PEER, [0; 6], OURS);
        assert_eq!(stack.receive(&question, 0, &mut wire), Received::Handled);
        assert_eq!(wire.0.len(), 1);
        let frame = ethernet::parse(&wire.0[0]).unwrap();
        // To the one who asked, not to everyone.
        assert_eq!((frame.to, frame.from, frame.kind), (PEER_MAC, OUR_MAC, ethernet::TYPE_ARP));
        assert_eq!(
            arp::parse(frame.payload),
            Some(arp::Packet { operation: arp::REPLY, sender_mac: OUR_MAC, sender_ip: OURS, target_mac: PEER_MAC, target_ip: PEER })
        );
        // And who asked is remembered: an answer to it needs no question.
        assert_eq!(stack.neighbour(PEER, 1), Some(PEER_MAC));
        assert_eq!(stack.counters().arp_answered, 1);
    }

    #[test]
    fn questions_about_others_are_not_answered_and_teach_nothing() {
        let (mut stack, mut wire) = (stack(), Sink::default());
        let question = arp_frame(arp::REQUEST, PEER_MAC, PEER, [0; 6], Ipv4([10, 0, 2, 9]));
        assert_eq!(stack.receive(&question, 0, &mut wire), Received::Dropped(Why::NotForUs));
        assert!(wire.0.is_empty());
        assert_eq!(stack.neighbour(PEER, 1), None, "a table of everyone who ever asked anything would be full at once");
        // Someone claiming this machine's own address is not believed.
        let question = arp_frame(arp::REQUEST, PEER_MAC, OURS, [0; 6], OURS);
        assert_eq!(stack.receive(&question, 0, &mut wire), Received::Dropped(Why::NotForUs));
        assert!(wire.0.is_empty());
        // Nor is an answer nobody asked for, about a broadcast address
        // or from a group's card address.
        stack.receive(&arp_frame(arp::REPLY, PEER_MAC, Ipv4([10, 0, 2, 255]), OUR_MAC, OURS), 0, &mut wire);
        stack.receive(&arp_frame(arp::REPLY, [1, 0, 0x5e, 0, 0, 1], Ipv4([10, 0, 2, 8]), OUR_MAC, OURS), 0, &mut wire);
        assert_eq!(stack.neighbour(Ipv4([10, 0, 2, 255]), 1), None);
        assert_eq!(stack.neighbour(Ipv4([10, 0, 2, 8]), 1), None);
    }

    #[test]
    fn a_ping_is_answered() {
        let (mut stack, mut wire) = (stack(), Sink::default());
        stack.receive(&arp_frame(arp::REQUEST, PEER_MAC, PEER, [0; 6], OURS), 0, &mut wire);
        wire.0.clear();
        for data in [&b""[..], b"x", b"abcdefgh", &[0xA5; 1472]] {
            let request = ip_frame(PEER_MAC, PEER, OURS, ipv4::PROTOCOL_ICMP, &echo(icmp::ECHO_REQUEST, 0xBEEF, 7, data));
            assert_eq!(stack.receive(&request, 5, &mut wire), Received::Handled);
            let sent = wire.0.pop().expect("an answer");
            let (frame, header, payload) = read(&sent);
            assert_eq!((frame.to, header.destination, header.protocol), (PEER_MAC, PEER, ipv4::PROTOCOL_ICMP));
            let message = icmp::parse(payload).unwrap();
            assert_eq!((message.kind, message.code, message.identifier(), message.sequence()), (icmp::ECHO_REPLY, 0, 0xBEEF, 7));
            assert_eq!(message.data, data);
        }
        assert_eq!(stack.counters().echoes_answered, 4);
    }

    #[test]
    fn a_ping_from_a_stranger_is_answered_once_its_card_is_known() {
        let (mut stack, mut wire) = (stack(), Sink::default());
        let request = ip_frame(PEER_MAC, PEER, OURS, ipv4::PROTOCOL_ICMP, &echo(icmp::ECHO_REQUEST, 1, 1, b"hi"));
        assert_eq!(stack.receive(&request, 0, &mut wire), Received::Handled);
        // Not taken from the frame it came in: asked for.
        assert_eq!(wire.0.len(), 1);
        assert!(is_question(&wire.0[0], PEER));
        stack.receive(&arp_frame(arp::REPLY, PEER_MAC, PEER, OUR_MAC, OURS), 10, &mut wire);
        assert_eq!(wire.0.len(), 2);
        let (frame, _, payload) = read(&wire.0[1]);
        assert_eq!(frame.to, PEER_MAC);
        assert_eq!(icmp::parse(payload).unwrap().data, b"hi");
    }

    #[test]
    fn a_ping_goes_out_after_the_question_and_its_answer_comes_back() {
        let (mut stack, mut wire) = (stack(), Sink::default());
        assert_eq!(stack.send_echo(PEER, 0x0102, 3, b"ping!", 0, &mut wire), Sent::Waiting);
        assert_eq!(wire.0.len(), 1);
        assert!(is_question(&wire.0[0], PEER));
        assert_eq!(stack.next_timer(), Some(ARP_RETRY_MS));

        assert_eq!(stack.receive(&arp_frame(arp::REPLY, PEER_MAC, PEER, OUR_MAC, OURS), 20, &mut wire), Received::Handled);
        assert_eq!(wire.0.len(), 2);
        let (frame, header, payload) = read(&wire.0[1]);
        assert_eq!((frame.to, header.destination, header.ttl), (PEER_MAC, PEER, 64));
        let message = icmp::parse(payload).unwrap();
        assert_eq!((message.kind, message.identifier(), message.sequence(), message.data), (icmp::ECHO_REQUEST, 0x0102, 3, &b"ping!"[..]));
        assert_eq!(stack.next_timer(), None);

        // The second needs no question.
        assert_eq!(stack.send_echo(PEER, 0x0102, 4, b"ping!", 30, &mut wire), Sent::Sent);
        assert_eq!(wire.0.len(), 3);

        let answer = ip_frame(PEER_MAC, PEER, OURS, ipv4::PROTOCOL_ICMP, &echo(icmp::ECHO_REPLY, 0x0102, 3, b"ping!"));
        assert_eq!(
            stack.receive(&answer, 40, &mut wire),
            Received::EchoReply { from: Ip::V4(PEER), identifier: 0x0102, sequence: 3, ttl: 64, data: b"ping!" }
        );
        assert_eq!(wire.0.len(), 3, "an answer is not answered");
    }

    #[test]
    fn what_is_not_on_this_wire_goes_to_the_gateway() {
        let (mut stack, mut wire) = (stack(), Sink::default());
        assert_eq!(stack.next_hop(FAR), Some(Ip::V4(GATEWAY)));
        assert_eq!(stack.next_hop(PEER), Some(Ip::V4(PEER)));
        assert_eq!(stack.send_udp(4000, FAR, 53, b"far away", 0, &mut wire), Sent::Waiting);
        // The question is about the gateway, not about the far machine.
        assert!(is_question(&wire.0[0], GATEWAY));
        stack.receive(&arp_frame(arp::REPLY, GATEWAY_MAC, GATEWAY, OUR_MAC, OURS), 1, &mut wire);
        let (frame, header, payload) = read(&wire.0[1]);
        // The frame is for the gateway's card; the packet in it for the
        // far machine.
        assert_eq!((frame.to, header.destination), (GATEWAY_MAC, FAR));
        let datagram = udp::parse(OURS, FAR, payload).unwrap();
        assert_eq!((datagram.source_port, datagram.destination_port, datagram.payload), (4000, 53, &b"far away"[..]));
    }

    #[test]
    fn without_a_gateway_far_is_nowhere() {
        let mut stack = Stack::new(Config { mac: OUR_MAC, address: OURS, prefix: 24, gateway: Ipv4::NONE });
        let mut wire = Sink::default();
        assert_eq!(stack.send_udp(1, FAR, 2, b"x", 0, &mut wire), Sent::NoRoute);
        assert_eq!(stack.send_udp(1, Ipv4::NONE, 2, b"x", 0, &mut wire), Sent::NoRoute);
        assert!(wire.0.is_empty());
        assert_eq!(stack.counters().undelivered, 2);
    }

    /// Every frame this machine sent itself, received, until none is
    /// left (K33): what the service does between turns.
    fn drain(stack: &mut Stack, now: u64, wire: &mut Sink) -> Vec<(Ip, u16, u16, Vec<u8>)> {
        let mut datagrams = Vec::new();
        while let Some((frame, checked)) = stack.take_looped_checked() {
            if let Received::Udp { from, from_port, to_port, payload, .. } = stack.receive_checked(&frame, checked, now, wire) {
                datagrams.push((from, from_port, to_port, payload.to_vec()));
            }
        }
        datagrams
    }

    #[test]
    fn this_machine_reaches_itself() {
        // K33: 127.0.0.0/8 and its own address, never on the wire.
        let mut stack = Stack::new(Config { mac: OUR_MAC, address: OURS, prefix: 24, gateway: Ipv4::NONE });
        let mut wire = Sink::default();
        assert_eq!(stack.send_udp(4000, LOOPBACK, 7, b"to myself", 0, &mut wire), Sent::Sent);
        assert_eq!(stack.send_udp(4001, OURS, 8, b"to my address", 0, &mut wire), Sent::Sent);
        assert_eq!(stack.send_udp(4002, Ipv4([127, 1, 2, 3]), 9, b"anywhere in 127", 0, &mut wire), Sent::Sent);
        let got = drain(&mut stack, 0, &mut wire);
        assert_eq!(got, vec![
            (Ip::V4(LOOPBACK), 4000, 7, b"to myself".to_vec()),
            (Ip::V4(OURS), 4001, 8, b"to my address".to_vec()),
            (Ip::V4(LOOPBACK), 4002, 9, b"anywhere in 127".to_vec()),
        ]);
        assert!(wire.0.is_empty(), "nothing on the wire");

        // A TCP connection to itself: made, and bytes through it.
        assert!(stack.tcp_listen(80));
        let client = stack.tcp_connect(5000, LOOPBACK, 80, 1, &mut wire).unwrap();
        drain(&mut stack, 1, &mut wire);
        let (server, from, from_port) = stack.tcp_accept(80).expect("the connection came");
        assert_eq!((from, from_port), (Ip::V4(LOOPBACK), 5000));
        drain(&mut stack, 2, &mut wire);
        assert_eq!(stack.tcp(client).map(|c| c.state()), Some(State::Established));
        assert_eq!(stack.tcp_write(client, b"hello, me", 3, &mut wire), 9);
        drain(&mut stack, 3, &mut wire);
        let mut out = [0u8; 16];
        let n = stack.tcp_peek(server, &mut out);
        assert_eq!(&out[..n], b"hello, me");
        assert!(wire.0.is_empty(), "still nothing on the wire");
    }

    #[test]
    fn a_closure_is_a_wire_and_what_loops_back_is_said_to_wait() {
        let mut stack = stack();
        stack.seed([7; SECRET]);
        let mut frames = 0;
        let mut wire = |_: &[u8]| frames += 1;
        assert!(!stack.has_looped());
        assert_eq!(stack.send_udp(4000, LOOPBACK, 7, b"to myself", 0, &mut wire), Sent::Sent);
        assert!(stack.has_looped(), "a datagram to itself waits to be received");
        assert!(stack.take_looped().is_some());
        assert!(!stack.has_looped());
        // One to the gateway: asked for on the closure.
        assert_eq!(stack.send_udp(4000, FAR, 7, b"far", 0, &mut wire), Sent::Waiting);
        assert_eq!(frames, 1, "the question went out on the closure");
    }

    #[test]
    fn a_question_is_asked_three_times_and_then_given_up() {
        let (mut stack, mut wire) = (stack(), Sink::default());
        let mut gone = Vec::new();
        assert_eq!(stack.send_echo(PEER, 1, 1, b"a", 0, &mut wire), Sent::Waiting);
        assert_eq!(stack.send_udp(9, PEER, 9, b"b", 5, &mut wire), Sent::Waiting);
        assert_eq!(wire.0.len(), 1, "one question for both");

        stack.tick(999, &mut wire, &mut |ip| gone.push(ip));
        assert_eq!(wire.0.len(), 1);
        stack.tick(1000, &mut wire, &mut |ip| gone.push(ip));
        assert_eq!(wire.0.len(), 2);
        assert_eq!(stack.next_timer(), Some(2000));
        stack.tick(2000, &mut wire, &mut |ip| gone.push(ip));
        assert_eq!(wire.0.len(), 3);
        assert!(wire.0.iter().all(|frame| is_question(frame, PEER)));
        assert!(gone.is_empty());

        stack.tick(3000, &mut wire, &mut |ip| gone.push(ip));
        assert_eq!(gone, [Ip::V4(PEER)]);
        assert_eq!(wire.0.len(), 3, "no fourth question");
        assert_eq!(stack.next_timer(), None);
        assert_eq!(stack.counters().undelivered, 2);

        // An answer that comes too late releases nothing: the packets
        // are gone.
        stack.receive(&arp_frame(arp::REPLY, PEER_MAC, PEER, OUR_MAC, OURS), 3500, &mut wire);
        assert_eq!(wire.0.len(), 3);
    }

    #[test]
    fn only_so_many_packets_wait_and_they_leave_in_order() {
        let (mut stack, mut wire) = (stack(), Sink::default());
        for n in 0..HELD as u8 {
            assert_eq!(stack.send_udp(100, PEER, 200, &[n], 0, &mut wire), Sent::Waiting);
        }
        assert_eq!(stack.send_udp(100, PEER, 200, &[99], 0, &mut wire), Sent::NoRoom);
        assert_eq!(wire.0.len(), 1);
        stack.receive(&arp_frame(arp::REPLY, PEER_MAC, PEER, OUR_MAC, OURS), 1, &mut wire);
        assert_eq!(wire.0.len(), 1 + HELD);
        for n in 0..HELD {
            let (frame, _, payload) = read(&wire.0[1 + n]);
            assert_eq!(frame.to, PEER_MAC);
            assert_eq!(udp::parse(OURS, PEER, payload).unwrap().payload, [n as u8]);
        }
        // And there is room again.
        assert_eq!(stack.send_udp(100, PEER, 200, &[5], 2, &mut wire), Sent::Sent);
        // For as many as before, once the address has to be asked for
        // again - and what left the first time does not leave twice.
        let later = ARP_KEEP_MS + 10;
        wire.0.clear();
        for n in 0..HELD as u8 {
            assert_eq!(stack.send_udp(100, PEER, 200, &[50 + n], later, &mut wire), Sent::Waiting);
        }
        stack.receive(&arp_frame(arp::REPLY, PEER_MAC, PEER, OUR_MAC, OURS), later + 1, &mut wire);
        assert_eq!(wire.0.len(), 1 + HELD);
        for n in 0..HELD {
            assert_eq!(udp::parse(OURS, PEER, read(&wire.0[1 + n]).2).unwrap().payload, [50 + n as u8]);
        }
    }

    #[test]
    fn what_is_known_is_asked_again_after_a_minute() {
        let (mut stack, mut wire) = (stack(), Sink::default());
        stack.receive(&arp_frame(arp::REQUEST, PEER_MAC, PEER, [0; 6], OURS), 0, &mut wire);
        wire.0.clear();
        assert_eq!(stack.send_udp(1, PEER, 2, b"x", ARP_KEEP_MS - 1, &mut wire), Sent::Sent);
        // Not believed any longer - with or without a tick in between.
        assert_eq!(stack.send_udp(1, PEER, 2, b"x", ARP_KEEP_MS, &mut wire), Sent::Waiting);
        assert!(is_question(&wire.0[1], PEER));
        // The card was replaced meanwhile: the new address is used.
        let new_mac = [2, 0, 0, 0, 0, 0x77];
        stack.receive(&arp_frame(arp::REPLY, new_mac, PEER, OUR_MAC, OURS), ARP_KEEP_MS + 5, &mut wire);
        assert_eq!(ethernet::parse(&wire.0[2]).unwrap().to, new_mac);

        // With a tick: forgotten.
        let (mut stack, mut wire) = (self::stack(), Sink::default());
        stack.receive(&arp_frame(arp::REQUEST, PEER_MAC, PEER, [0; 6], OURS), 0, &mut wire);
        stack.tick(ARP_KEEP_MS, &mut wire, &mut |_| panic!("nothing was being asked for"));
        assert_eq!(stack.neighbour(PEER, 0), None);
    }

    #[test]
    fn a_full_table_forgets_whoever_was_heard_of_longest_ago() {
        let (mut stack, mut wire) = (stack(), Sink::default());
        for n in 0..NEIGHBOURS as u8 {
            let (ip, mac) = (Ipv4([10, 0, 2, 100 + n]), [2, 0, 0, 0, 1, n]);
            stack.receive(&arp_frame(arp::REQUEST, mac, ip, [0; 6], OURS), u64::from(n), &mut wire);
        }
        assert_eq!(stack.neighbour(Ipv4([10, 0, 2, 100]), 20), Some([2, 0, 0, 0, 1, 0]));
        stack.receive(&arp_frame(arp::REQUEST, PEER_MAC, PEER, [0; 6], OURS), 20, &mut wire);
        assert_eq!(stack.neighbour(PEER, 20), Some(PEER_MAC));
        assert_eq!(stack.neighbour(Ipv4([10, 0, 2, 100]), 20), None, "the oldest made room");
        assert_eq!(stack.neighbour(Ipv4([10, 0, 2, 101]), 20), Some([2, 0, 0, 0, 1, 1]));
        // Asking for one more takes a place the same way.
        wire.0.clear();
        assert_eq!(stack.send_udp(1, Ipv4([10, 0, 2, 50]), 2, b"x", 21, &mut wire), Sent::Waiting);
        assert!(is_question(&wire.0[0], Ipv4([10, 0, 2, 50])));
        assert_eq!(stack.neighbour(Ipv4([10, 0, 2, 101]), 21), None);
    }

    #[test]
    fn a_datagram_arrives_or_is_dropped_for_a_reason() {
        let (mut stack, mut wire) = (stack(), Sink::default());
        let segment = datagram(PEER, OURS, 5000, 7, b"hello");
        let frame = ip_frame(PEER_MAC, PEER, OURS, ipv4::PROTOCOL_UDP, &segment);
        match stack.receive(&frame, 0, &mut wire) {
            Received::Udp { from, from_port, to_port, payload, packet, .. } => {
                assert_eq!((from, from_port, to_port, payload), (Ip::V4(PEER), 5000, 7, &b"hello"[..]));
                // The packet, without the frame's filling.
                assert_eq!(packet, &frame[14..14 + 20 + 13]);
            }
            other => panic!("{other:?}"),
        }
        assert!(wire.0.is_empty(), "receiving a datagram sends nothing");

        // To everyone, both ways of saying it.
        for to in [Ipv4::BROADCAST, Ipv4([10, 0, 2, 255])] {
            let frame = ip_frame(PEER_MAC, PEER, to, ipv4::PROTOCOL_UDP, &datagram(PEER, to, 68, 67, b"anyone?"));
            assert!(matches!(stack.receive(&frame, 0, &mut wire), Received::Udp { to_port: 67, .. }));
        }

        let mut wrong = frame.clone();
        wrong[45] ^= 1; // a byte of the data
        assert_eq!(stack.receive(&wrong, 0, &mut wire), Received::Dropped(Why::BadChecksum));
        let mut wrong = frame.clone();
        wrong[20] ^= 1; // a byte of the IPv4 header
        assert_eq!(stack.receive(&wrong, 0, &mut wire), Received::Dropped(Why::BadChecksum));

        let other = Ipv4([10, 0, 2, 16]);
        let frame = ip_frame(PEER_MAC, PEER, other, ipv4::PROTOCOL_UDP, &datagram(PEER, other, 1, 2, b"x"));
        assert_eq!(stack.receive(&frame, 0, &mut wire), Received::Dropped(Why::NotForUs));

        // A piece of a bigger packet that cannot be one: more follow,
        // and it is not a multiple of 8 bytes (K34).
        let mut piece = ip_frame(PEER_MAC, PEER, OURS, ipv4::PROTOCOL_UDP, &segment);
        piece[20] = 0x20; // "more fragments"
        piece[24..26].copy_from_slice(&[0, 0]);
        let sum = crate::checksum::of(&piece[14..34]);
        piece[24..26].copy_from_slice(&sum.to_be_bytes());
        assert_eq!(segment.len() % 8 == 0, false);
        assert_eq!(stack.receive(&piece, 0, &mut wire), Received::Dropped(Why::Malformed));

        // From everyone: no packet is.
        let frame = ip_frame(PEER_MAC, Ipv4::BROADCAST, OURS, ipv4::PROTOCOL_UDP, &datagram(Ipv4::BROADCAST, OURS, 1, 2, b"x"));
        assert_eq!(stack.receive(&frame, 0, &mut wire), Received::Dropped(Why::Malformed));

        // Protocols nothing here speaks: GRE (47), and IPv6 as a frame type.
        let frame = ip_frame(PEER_MAC, PEER, OURS, 47, &[0; 20]);
        assert_eq!(stack.receive(&frame, 0, &mut wire), Received::Dropped(Why::Unsupported));
        let mut frame = vec![0u8; 60];
        ethernet::write(&mut frame, OUR_MAC, PEER_MAC, 0x86DD);
        assert_eq!(stack.receive(&frame, 0, &mut wire), Received::Dropped(Why::Unsupported));

        assert!(wire.0.is_empty());
        let counters = stack.counters();
        assert_eq!((counters.datagrams_in, counters.bad, counters.not_for_us, counters.unsupported), (3, 4, 1, 2));
        assert_eq!(counters.frames_in, 10);
    }

    #[test]
    fn a_port_nobody_has_is_said_to_be_closed() {
        let (mut stack, mut wire) = (stack(), Sink::default());
        stack.receive(&arp_frame(arp::REQUEST, PEER_MAC, PEER, [0; 6], OURS), 0, &mut wire);
        wire.0.clear();
        let frame = ip_frame(PEER_MAC, PEER, OURS, ipv4::PROTOCOL_UDP, &datagram(PEER, OURS, 5000, 9999, b"anybody home?"));
        let Received::Udp { packet, .. } = stack.receive(&frame, 0, &mut wire) else { panic!() };
        let packet = packet.to_vec();
        stack.refuse_udp(&packet, 0, &mut wire);
        let (sent, header, payload) = read(&wire.0[0]);
        assert_eq!((sent.to, header.destination), (PEER_MAC, PEER));
        let message = icmp::parse(payload).unwrap();
        assert_eq!((message.kind, message.code, message.rest), (icmp::UNREACHABLE, icmp::CODE_PORT, [0; 4]));
        // The quote: the datagram's own header and its two ports.
        assert_eq!(message.data, &packet[..28]);

        // What was sent to everyone is not answered at all.
        let frame = ip_frame(PEER_MAC, PEER, Ipv4::BROADCAST, ipv4::PROTOCOL_UDP, &datagram(PEER, Ipv4::BROADCAST, 5000, 9999, b"x"));
        let Received::Udp { packet, .. } = stack.receive(&frame, 0, &mut wire) else { panic!() };
        let packet = packet.to_vec();
        stack.refuse_udp(&packet, 0, &mut wire);
        stack.refuse_udp(&[1, 2, 3], 0, &mut wire);
        assert_eq!(wire.0.len(), 1);
    }

    #[test]
    fn a_ping_to_everyone_is_not_answered() {
        let (mut stack, mut wire) = (stack(), Sink::default());
        let frame = ip_frame(PEER_MAC, PEER, Ipv4::BROADCAST, ipv4::PROTOCOL_ICMP, &echo(icmp::ECHO_REQUEST, 1, 1, b"all of you"));
        assert_eq!(stack.receive(&frame, 0, &mut wire), Received::Dropped(Why::Unsupported));
        // Nor is a ping whose checksum is wrong.
        let mut frame = ip_frame(PEER_MAC, PEER, OURS, ipv4::PROTOCOL_ICMP, &echo(icmp::ECHO_REQUEST, 1, 1, b"hm"));
        frame[43] ^= 4;
        assert_eq!(stack.receive(&frame, 0, &mut wire), Received::Dropped(Why::BadChecksum));
        assert!(wire.0.is_empty());
    }

    #[test]
    fn datagrams_go_out_as_they_should() {
        let (mut stack, mut wire) = (stack(), Sink::default());
        // To everyone: no question, the card address that means everyone.
        assert_eq!(stack.send_udp(68, Ipv4::BROADCAST, 67, b"discover", 0, &mut wire), Sent::Sent);
        let (frame, header, payload) = read(&wire.0[0]);
        assert_eq!((frame.to, header.destination, header.protocol), (EVERYONE, Ipv4::BROADCAST, ipv4::PROTOCOL_UDP));
        assert_eq!(udp::parse(OURS, Ipv4::BROADCAST, payload).unwrap().payload, b"discover");
        assert_eq!(stack.send_udp(68, Ipv4([10, 0, 2, 255]), 67, b"x", 0, &mut wire), Sent::Sent);
        assert_eq!(ethernet::parse(&wire.0[1]).unwrap().to, EVERYONE);

        // The longest in one frame; and more than the longest of all.
        stack.receive(&arp_frame(arp::REQUEST, PEER_MAC, PEER, [0; 6], OURS), 0, &mut wire);
        wire.0.clear();
        let most = vec![0x5A; PIECE_MAX - udp::HEADER];
        assert_eq!(stack.send_udp(1, PEER, 2, &most, 0, &mut wire), Sent::Sent);
        assert_eq!(wire.0[0].len(), FRAME_MAX);
        assert!(!read(&wire.0[0]).1.fragment);
        assert_eq!(udp::parse(OURS, PEER, read(&wire.0[0]).2).unwrap().payload, &most[..]);
        assert_eq!(stack.send_udp(1, PEER, 2, &vec![0; UDP_PAYLOAD_MAX + 1], 0, &mut wire), Sent::TooBig);
        assert_eq!(stack.send_echo(PEER, 1, 1, &vec![0; ECHO_DATA_MAX + 1], 0, &mut wire), Sent::TooBig);
        assert_eq!(wire.0.len(), 1);

        // Each packet has a number of its own.
        stack.send_udp(1, PEER, 2, b"a", 0, &mut wire);
        stack.send_udp(1, PEER, 2, b"b", 0, &mut wire);
        assert_ne!(read(&wire.0[1]).1.identification, read(&wire.0[2]).1.identification);
    }

    #[test]
    fn nothing_on_the_wire_can_make_it_fall_over() {
        // Every beginning of some real frames, and every one of them
        // with each byte changed in turn: whatever comes of it, it must
        // be an answer and not a panic (an index out of range, an
        // overflow - a test build checks both).
        let frames = [
            arp_frame(arp::REQUEST, PEER_MAC, PEER, [0; 6], OURS),
            ip_frame(PEER_MAC, PEER, OURS, ipv4::PROTOCOL_ICMP, &echo(icmp::ECHO_REQUEST, 1, 1, b"abcdefghij")),
            ip_frame(PEER_MAC, PEER, OURS, ipv4::PROTOCOL_UDP, &datagram(PEER, OURS, 1, 2, b"0123456789abcdefghijklmnopqrstuvwxyz")),
            ip_frame(PEER_MAC, PEER, OURS, ipv4::PROTOCOL_ICMP, &echo(icmp::ECHO_REPLY, 1, 1, b"")),
        ];
        let (mut stack, mut wire) = (stack(), Sink::default());
        let mut seen = 0u32;
        for frame in &frames {
            for length in 0..=frame.len() {
                if let Received::Udp { packet, .. } = stack.receive(&frame[..length], 0, &mut wire) {
                    let packet = packet.to_vec();
                    stack.refuse_udp(&packet, 0, &mut wire);
                }
                seen += 1;
            }
            for at in 0..frame.len() {
                for change in [0x01, 0x80, 0xFF] {
                    let mut wrong = frame.clone();
                    wrong[at] ^= change;
                    if let Received::Udp { packet, .. } = stack.receive(&wrong, 0, &mut wire) {
                        let packet = packet.to_vec();
                        stack.refuse_udp(&packet, 0, &mut wire);
                    }
                    seen += 1;
                }
            }
        }
        assert_eq!(stack.counters().frames_in, u64::from(seen));
        // Whatever was sent in answer is itself well-formed.
        for sent in &wire.0 {
            let frame = ethernet::parse(sent).unwrap();
            assert_eq!(frame.from, OUR_MAC);
            match frame.kind {
                ethernet::TYPE_ARP => assert!(arp::parse(frame.payload).is_some()),
                _ => assert!(ipv4::parse(frame.payload).is_ok()),
            }
        }
    }

    // TCP. The other machine's segments are written by hand here; what
    // the stack sends is read back with `tcp::parse`, which checks its
    // checksum.

    /// The frames `stack` sent, as another machine (PEER) receives
    /// them: what its stack makes of each, and what it put together.
    fn peer_receives(frames: &[Vec<u8>], now: u64) -> (Vec<Received<'static>>, Vec<Vec<u8>>) {
        let mut peer = Stack::new(Config { mac: PEER_MAC, address: PEER, prefix: 24, gateway: GATEWAY });
        let mut sink = Sink::default();
        let results = frames
            .iter()
            .map(|frame| match peer.receive(frame, now, &mut sink) {
                Received::Piece => Received::Piece,
                Received::Dropped(why) => Received::Dropped(why),
                Received::Handled => Received::Handled,
                _ => panic!("a piece came out as something else"),
            })
            .collect();
        let mut wholes = Vec::new();
        while let Some(frame) = peer.take_looped() {
            let mut payload = Vec::new();
            if let Received::Udp { payload: data, .. } = peer.receive(&frame, now, &mut sink) {
                payload.extend_from_slice(data);
            }
            wholes.push(payload);
        }
        (results, wholes)
    }

    #[test]
    fn a_big_datagram_goes_in_pieces_and_comes_back_whole() {
        let (mut stack, mut wire) = (stack(), Sink::default());
        stack.receive(&arp_frame(arp::REQUEST, PEER_MAC, PEER, [0; 6], OURS), 0, &mut wire);
        wire.0.clear();
        let data: Vec<u8> = (0..5000u32).map(|n| (n * 7 % 251) as u8).collect();
        assert_eq!(stack.send_udp(4000, PEER, 53, &data, 0, &mut wire), Sent::Sent);
        // 5008 bytes of UDP: three pieces of 1480 and one of 568.
        assert_eq!(wire.0.len(), 4);
        let headers: Vec<ipv4::Header> = wire.0.iter().map(|frame| read(frame).1).collect();
        assert!(headers.iter().all(|header| header.fragment && header.identification == headers[0].identification));
        assert_eq!(headers.iter().map(|header| (header.offset, header.more)).collect::<Vec<_>>(), [(0, true), (1480, true), (2960, true), (4440, false)]);

        // In any order: whole, once the last has come.
        let mut frames = wire.0.clone();
        frames.reverse();
        frames.swap(1, 2);
        let (results, wholes) = peer_receives(&frames, 0);
        assert_eq!(results, [Received::Piece; 4]);
        assert_eq!(wholes, [data.clone()]);

        // One piece twice: the packet is dropped, not guessed at.
        let mut twice = wire.0.clone();
        twice.insert(2, wire.0[1].clone());
        let (results, wholes) = peer_receives(&twice, 0);
        assert_eq!(results[2], Received::Dropped(Why::Fragment));
        assert!(wholes.is_empty());

        // A piece missing: nothing, and after PIECES_KEEP_MS the others
        // are let go.
        let mut peer = Stack::new(Config { mac: PEER_MAC, address: PEER, prefix: 24, gateway: GATEWAY });
        let mut sink = Sink::default();
        for frame in &wire.0[..3] {
            assert_eq!(peer.receive(frame, 0, &mut sink), Received::Piece);
        }
        peer.tick(PIECES_KEEP_MS - 1, &mut sink, &mut |_| {});
        assert_eq!(peer.counters().pieces_dropped, 0);
        peer.tick(PIECES_KEEP_MS, &mut sink, &mut |_| {});
        assert_eq!(peer.counters().pieces_dropped, 1);
        assert_eq!(peer.receive(&wire.0[3], PIECES_KEEP_MS, &mut sink), Received::Piece);
        assert!(peer.take_looped().is_none());

        // The longest datagram goes, and comes back whole; never in
        // pieces to everyone.
        wire.0.clear();
        let most = vec![0xA5; UDP_PAYLOAD_MAX];
        assert_eq!(stack.send_udp(4000, PEER, 53, &most, 0, &mut wire), Sent::Sent);
        assert_eq!(peer_receives(&wire.0, 0).1, [most]);
        assert_eq!(stack.send_udp(4000, Ipv4::BROADCAST, 53, &data, 0, &mut wire), Sent::TooBig);
        // And to this machine itself (K33): in pieces, and whole again.
        assert_eq!(stack.send_udp(4000, LOOPBACK, 53, &data, 0, &mut wire), Sent::Sent);
        let mut whole = None;
        while let Some(frame) = stack.take_looped() {
            if let Received::Udp { payload, .. } = stack.receive(&frame, 0, &mut wire) {
                whole = Some(payload.to_vec());
            }
        }
        assert_eq!(whole, Some(data));
        assert_eq!(stack.counters().reassembled, 1);
    }

    #[test]
    fn the_mdns_group_is_taken_only_while_asked_and_sent_to_with_ttl_255() {
        let (mut stack, mut wire) = (stack(), Sink::default());
        let to_group = |ttl: u8| {
            let mut frame = ip_frame(PEER_MAC, PEER, Ipv4::MDNS, ipv4::PROTOCOL_UDP, &datagram(PEER, Ipv4::MDNS, 5353, 5353, b"q"));
            ipv4::set_ttl(&mut frame[14..], ttl);
            frame
        };
        assert_eq!(stack.receive(&to_group(255), 0, &mut wire), Received::Dropped(Why::NotForUs));
        assert!(stack.groups4(0).is_empty() && !stack.mdns());
        stack.set_mdns(true);
        assert_eq!(stack.groups4(0), [[0x01, 0x00, 0x5E, 0, 0, 0xFB]]);
        assert!(stack.groups4(5).is_empty());
        match stack.receive(&to_group(255), 0, &mut wire) {
            Received::Udp { from, to, to_port, hops, on, payload, .. } => {
                assert_eq!((from, to, to_port, hops, on, payload), (Ip::V4(PEER), Ip::V4(Ipv4::MDNS), 5353, 255, 0, &b"q"[..]));
            }
            other => panic!("{other:?}"),
        }
        // Its TTL is told as it came.
        assert!(matches!(stack.receive(&to_group(1), 0, &mut wire), Received::Udp { hops: 1, .. }));
        // A piece of a packet to the group: never taken.
        let mut piece = to_group(255);
        piece[14 + 6] = 0x20; // "more fragments"
        ipv4::set_ttl(&mut piece[14..], 255);
        assert_eq!(stack.receive(&piece, 0, &mut wire), Received::Dropped(Why::Unsupported));
        // To this machine: `to` is its address.
        let direct = ip_frame(PEER_MAC, PEER, OURS, ipv4::PROTOCOL_UDP, &datagram(PEER, OURS, 5353, 5353, b"q"));
        assert!(matches!(stack.receive(&direct, 0, &mut wire), Received::Udp { to: Ip::V4(OURS), hops: ipv4::TTL, .. }));
        // No TCP and no ping answered through the group.
        let ping = ip_frame(PEER_MAC, PEER, Ipv4::MDNS, ipv4::PROTOCOL_ICMP, &echo(icmp::ECHO_REQUEST, 1, 1, b"hm"));
        wire.0.clear();
        assert_eq!(stack.receive(&ping, 0, &mut wire), Received::Dropped(Why::Unsupported));
        assert!(wire.0.is_empty());
        // Another group: not taken.
        let other = ip_frame(PEER_MAC, PEER, Ipv4([224, 0, 0, 252]), ipv4::PROTOCOL_UDP, &datagram(PEER, Ipv4([224, 0, 0, 252]), 5355, 5355, b"q"));
        assert_eq!(stack.receive(&other, 0, &mut wire), Received::Dropped(Why::NotForUs));

        // Sent: to the group's card address, not the router; TTL 255.
        wire.0.clear();
        assert_eq!(stack.send_udp_as(0, 255, 5353, Ipv4::MDNS, 5353, b"answer", 0, &mut wire), Sent::Sent);
        let (frame, header, payload) = read(&wire.0[0]);
        assert_eq!((frame.to, header.destination, header.ttl), ([0x01, 0x00, 0x5E, 0, 0, 0xFB], Ipv4::MDNS, 255));
        assert_eq!(&udp::parse(header.source, header.destination, payload).unwrap().payload[..], b"answer");
        assert_eq!(ipv4::parse(&wire.0[0][14..]).map(|_| ()), Ok(()), "the checksum made again");
        // The next datagram has the usual TTL again.
        wire.0.clear();
        stack.send_udp(5000, PEER, 7, b"x", 0, &mut wire);
        assert!(wire.0.iter().all(|f| ethernet::parse(f).unwrap().kind != ethernet::TYPE_IPV4 || read(f).1.ttl == ipv4::TTL));
        // A group is never sent to in pieces, and not out of a card that
        // does not exist, or has no address.
        assert_eq!(stack.send_udp_as(0, 255, 5353, Ipv4::MDNS, 5353, &vec![0; 3000], 0, &mut wire), Sent::TooBig);
        assert_eq!(stack.send_udp_as(3, 255, 5353, Ipv4::MDNS, 5353, b"x", 0, &mut wire), Sent::NoRoute);
        // To one machine: only on that interface's own network, never
        // through the router.
        // (Waiting: its card address is asked for first.)
        assert!(matches!(stack.send_udp_as(0, 255, 5353, PEER, 5353, b"x", 0, &mut wire), Sent::Sent | Sent::Waiting));
        // Nor to the network's broadcast or its own address.
        assert_eq!(stack.send_udp_as(0, 255, 5353, Ipv4([10, 0, 2, 255]), 5353, b"x", 0, &mut wire), Sent::NoRoute);
        assert_eq!(stack.send_udp_as(0, 255, 5353, Ipv4([10, 0, 2, 0]), 5353, b"x", 0, &mut wire), Sent::NoRoute);
        assert_eq!(stack.send_udp_as(0, 255, 5353, FAR, 5353, b"x", 0, &mut wire), Sent::NoRoute);
        let mut bare = Stack::new(Config { mac: OUR_MAC, address: Ipv4::NONE, prefix: 0, gateway: Ipv4::NONE });
        assert_eq!(bare.send_udp(5353, Ipv4::MDNS, 5353, b"x", 0, &mut wire), Sent::NoRoute);
        stack.set_mdns(false);
        assert_eq!(stack.receive(&to_group(255), 0, &mut wire), Received::Dropped(Why::NotForUs));
        assert_eq!(Ipv4([239, 255, 1, 2]).multicast_mac(), [0x01, 0x00, 0x5E, 0x7F, 1, 2]);
    }

    #[test]
    fn the_filter_drops_what_its_rules_say() {
        let (mut stack, mut wire) = (stack(), Sink::default());
        let to_port = |port: u16| ip_frame(PEER_MAC, PEER, OURS, ipv4::PROTOCOL_UDP, &datagram(PEER, OURS, 1000, port, b"x"));
        let ping = ip_frame(PEER_MAC, PEER, OURS, ipv4::PROTOCOL_ICMP, &echo(icmp::ECHO_REQUEST, 1, 1, b"hm"));
        let from_far = ip_frame(GATEWAY_MAC, FAR, OURS, ipv4::PROTOCOL_UDP, &datagram(FAR, OURS, 1000, 53, b"x"));
        assert!(matches!(stack.receive(&to_port(53), 0, &mut wire), Received::Udp { .. }));

        let rules = [
            // UDP to port 53, from anyone.
            Rule { from: Ipv4::NONE, prefix: 0, protocol: ipv4::PROTOCOL_UDP, port: 53 },
            // Everything from 10.0.2.0/24 that is ICMP.
            Rule { from: Ipv4([10, 0, 2, 0]), prefix: 24, protocol: ipv4::PROTOCOL_ICMP, port: 0 },
        ];
        assert!(stack.set_filter(&rules));
        assert_eq!(stack.filter(), &rules);
        assert_eq!(stack.receive(&to_port(53), 0, &mut wire), Received::Dropped(Why::Filtered));
        assert!(matches!(stack.receive(&to_port(54), 0, &mut wire), Received::Udp { .. }));
        assert_eq!(stack.receive(&from_far, 0, &mut wire), Received::Dropped(Why::Filtered));
        wire.0.clear();
        assert_eq!(stack.receive(&ping, 0, &mut wire), Received::Dropped(Why::Filtered));
        assert!(wire.0.is_empty(), "a filtered ping is not answered");
        assert_eq!(stack.counters().filtered, 3);

        // A rule with a port never matches ICMP; one from another
        // network not this one's.
        assert!(stack.set_filter(&[
            Rule { from: Ipv4::NONE, prefix: 0, protocol: 0, port: 7 },
            Rule { from: Ipv4([192, 168, 0, 0]), prefix: 16, protocol: 0, port: 0 },
        ]));
        assert_eq!(stack.receive(&ping, 0, &mut wire), Received::Handled);
        assert!(matches!(stack.receive(&to_port(53), 0, &mut wire), Received::Udp { .. }));
        assert_eq!(stack.receive(&to_port(7), 0, &mut wire), Received::Dropped(Why::Filtered));
        // Too many: nothing changed.
        assert!(!stack.set_filter(&[rules[0]; RULES_MAX + 1]));
        assert_eq!(stack.filter().len(), 2);
        assert!(stack.set_filter(&[]));
        assert!(matches!(stack.receive(&to_port(7), 0, &mut wire), Received::Udp { .. }));
    }

    /// The wire as a card that finishes checksums sees it: each frame,
    /// and its hint.
    #[derive(Default)]
    struct Card(Vec<(Vec<u8>, Option<Hint>)>);

    impl Wire for Card {
        fn send(&mut self, frame: &[u8]) {
            self.0.push((frame.to_vec(), None));
        }

        fn send_hinted(&mut self, frame: &[u8], hint: Hint) {
            self.0.push((frame.to_vec(), Some(hint)));
        }
    }

    #[test]
    fn a_wire_that_finishes_nothing_gets_its_checksums_finished_here() {
        // A wire with only `send`: the default `send_hinted` finishes the
        // sum before it goes.
        let (mut stack, mut sink) = (stack(), Sink::default());
        stack.set_offloads(Offloads { checksum: true, segment: false, large: false });
        stack.receive(&arp_frame(arp::REQUEST, PEER_MAC, PEER, [0; 6], OURS), 0, &mut sink);
        sink.0.clear();
        stack.send_udp(5000, PEER, 53, b"question", 0, &mut sink);
        assert_eq!(sink.0.len(), 1);
        let (_, _, payload) = read(&sink.0[0]);
        assert!(udp::parse(OURS, PEER, payload).is_ok(), "a whole checksum");
        // And a new address, as DHCP gives one.
        let given = Config { mac: OUR_MAC, address: Ipv4([10, 0, 2, 16]), prefix: 24, gateway: GATEWAY };
        stack.set_config(given);
        assert_eq!(stack.config().address, Ipv4([10, 0, 2, 16]));
    }

    #[test]
    fn the_card_finishes_checksums_and_checks_them() {
        let (mut stack, mut card) = (stack(), Card::default());
        stack.set_offloads(Offloads { checksum: true, segment: false, large: false });
        stack.receive(&arp_frame(arp::REQUEST, PEER_MAC, PEER, [0; 6], OURS), 0, &mut card);
        card.0.clear();
        // A datagram, and a segment: each with only the pseudo-header's
        // sum, and a hint that says where the rest goes.
        stack.send_udp(5000, PEER, 53, b"question", 0, &mut card);
        stack.tcp_connect(49152, PEER, 80, 0, &mut card).unwrap();
        assert_eq!(card.0.len(), 2);
        let expected = [(udp::CHECKSUM_AT, ipv4::PROTOCOL_UDP), (tcp::CHECKSUM_AT, ipv4::PROTOCOL_TCP)];
        for ((frame, hint), (at, protocol)) in card.0.iter().zip(expected) {
            let hint = hint.expect("a hint");
            assert_eq!((hint.checksum_start, hint.checksum_offset, hint.segment), (34, at as u16, 0));
            let (_, header, payload) = read(frame);
            assert_eq!(header.protocol, protocol);
            // As sent: not a whole checksum. Finished as the card would:
            // a right one.
            let whole = |frame: &[u8]| {
                let (_, _, payload) = read(frame);
                if protocol == ipv4::PROTOCOL_UDP { udp::parse(OURS, PEER, payload).is_ok() } else { tcp::parse(OURS, PEER, payload).is_ok() }
            };
            assert!(!whole(frame), "{payload:?}");
            let mut finished = frame.clone();
            hint.finish(&mut finished);
            assert!(whole(&finished));
        }
        // To this machine itself: finished here - there is no card.
        card.0.clear();
        stack.send_udp(5000, LOOPBACK, 53, b"me", 0, &mut card);
        assert!(card.0.is_empty());
        let looped = stack.take_looped().unwrap();
        assert!(matches!(stack.receive(&looped, 0, &mut card), Received::Udp { .. }));

        // What the card checked is not checked again; what it did not is.
        let mut bad = ip_frame(PEER_MAC, PEER, OURS, ipv4::PROTOCOL_UDP, &datagram(PEER, OURS, 53, 5000, b"answer"));
        bad[34 + 6] ^= 1;
        assert_eq!(stack.receive(&bad, 0, &mut card), Received::Dropped(Why::BadChecksum));
        assert!(matches!(stack.receive_checked(&bad, true, 0, &mut card), Received::Udp { .. }));
    }

    /// An ICMP error from `from` about `packet`, a frame this stack sent.
    fn icmp_error_about(packet: &[u8], kind: u8, code: u8) -> Vec<u8> {
        let quoted = &packet[14..14 + 28];
        let mut message = vec![0u8; icmp::HEADER + quoted.len()];
        message[icmp::HEADER..].copy_from_slice(quoted);
        icmp::write(&mut message, kind, code, [0; 4], quoted.len());
        ip_frame(PEER_MAC, PEER, OURS, ipv4::PROTOCOL_ICMP, &message)
    }

    #[test]
    fn icmp_errors_reach_whom_they_are_about() {
        let (mut stack, mut wire) = (stack(), Sink::default());
        stack.receive(&arp_frame(arp::REQUEST, PEER_MAC, PEER, [0; 6], OURS), 0, &mut wire);
        wire.0.clear();
        // A datagram, and "nobody has that port": for its program.
        stack.send_udp(5000, PEER, 9, b"anyone?", 0, &mut wire);
        let error = icmp_error_about(&wire.0[0], icmp::UNREACHABLE, icmp::CODE_PORT);
        assert_eq!(stack.receive(&error, 0, &mut wire), Received::UdpError { from_port: 5000, to: Ip::V4(PEER), to_port: 9, refused: true });
        let error = icmp_error_about(&wire.0[0], icmp::UNREACHABLE, 1);
        assert_eq!(stack.receive(&error, 0, &mut wire), Received::UdpError { from_port: 5000, to: Ip::V4(PEER), to_port: 9, refused: false });
        // About a packet that was not this machine's: not believed.
        let mut other = wire.0[0].clone();
        other[14 + 12..14 + 16].copy_from_slice(&[10, 0, 2, 99]);
        assert_eq!(stack.receive(&icmp_error_about(&other, icmp::UNREACHABLE, icmp::CODE_PORT), 0, &mut wire), Received::Dropped(Why::NotForUs));
        wire.0.clear();

        // A connection being made: a forged error (the wrong number) is
        // not believed; the real one ends it, refused.
        stack.seed([3; SECRET]);
        let n = stack.tcp_connect(49152, PEER, 80, 0, &mut wire).unwrap();
        let syn = wire.0[0].clone();
        let mut forged = syn.clone();
        forged[14 + 20 + 4] ^= 0x40; // the sequence number's top bits
        assert_eq!(stack.receive(&icmp_error_about(&forged, icmp::UNREACHABLE, icmp::CODE_PORT), 0, &mut wire), Received::Handled);
        assert_eq!(stack.tcp(n).map(|connection| connection.state()), Some(State::SynSent));
        assert_eq!(stack.receive(&icmp_error_about(&syn, icmp::UNREACHABLE, icmp::CODE_PORT), 0, &mut wire), Received::Handled);
        assert_eq!(stack.tcp(n).and_then(|connection| connection.failure()), Some(crate::tcp::Failure::Refused));
        stack.tcp_close(n, 0, &mut wire);
        // "Host unreachable": unreachable.
        let m = stack.tcp_connect(49153, PEER, 80, 0, &mut wire).unwrap();
        let syn = wire.0.last().unwrap().clone();
        stack.receive(&icmp_error_about(&syn, icmp::UNREACHABLE, 1), 0, &mut wire);
        assert_eq!(stack.tcp(m).and_then(|connection| connection.failure()), Some(crate::tcp::Failure::Unreachable));
        assert_eq!(stack.counters().icmp_errors, 4);
    }

    fn segment(from_port: u16, to_port: u16, sequence: u32, acknowledgment: u32, flags: u8, data: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0u8; 20 + data.len()];
        bytes[20..].copy_from_slice(data);
        let described =
            tcp::Segment { source_port: from_port, destination_port: to_port, sequence, acknowledgment, flags, window: 8000, mss: None, options: tcp::Options::NONE, payload: &[] };
        tcp::write(&mut bytes, PEER, OURS, &described, data.len());
        bytes
    }

    /// A stack that knows the peer's card, the peer, and a wire.
    fn with_peer() -> (Stack, Sink) {
        let (mut stack, mut wire) = (stack(), Sink::default());
        stack.receive(&arp_frame(arp::REQUEST, PEER_MAC, PEER, [0; 6], OURS), 0, &mut wire);
        wire.0.clear();
        (stack, wire)
    }

    fn from_peer(stack: &mut Stack, wire: &mut Sink, now: u64, bytes: &[u8]) {
        assert_eq!(stack.receive(&ip_frame(PEER_MAC, PEER, OURS, ipv4::PROTOCOL_TCP, bytes), now, wire), Received::Handled);
    }

    /// The segments in what the stack sent, and the wire emptied.
    fn segments(wire: &mut Sink) -> Vec<(u16, u16, u32, u32, u8, Vec<u8>)> {
        let sent: Vec<_> = wire
            .0
            .iter()
            .map(|frame| {
                let (frame, header, payload) = read(frame);
                assert_eq!((frame.to, header.protocol, header.destination), (PEER_MAC, ipv4::PROTOCOL_TCP, PEER));
                let segment = tcp::parse(OURS, PEER, payload).expect("a segment with a good checksum");
                (segment.source_port, segment.destination_port, segment.sequence, segment.acknowledgment, segment.flags, segment.payload.to_vec())
            })
            .collect();
        wire.0.clear();
        sent
    }

    /// A connection from the peer's `port` to port 7 here, made: its
    /// number, and where this side's numbering starts.
    fn accepted(stack: &mut Stack, wire: &mut Sink, port: u16) -> (usize, u32) {
        from_peer(stack, wire, 0, &segment(port, 7, 100, 0, tcp::SYN, &[]));
        let answer = segments(wire);
        assert_eq!(answer.len(), 1);
        let first = answer[0].2;
        assert_eq!(answer[0], (7, port, first, 101, tcp::SYN | tcp::ACK, vec![]));
        assert_eq!(stack.tcp_accept(7), None, "not before the handshake is done");
        from_peer(stack, wire, 0, &segment(port, 7, 101, first.wrapping_add(1), tcp::ACK, &[]));
        let (n, from, from_port) = stack.tcp_accept(7).expect("a connection to take");
        assert_eq!((from, from_port), (Ip::V4(PEER), port));
        (n, first)
    }

    /// K228: in a batch, data that comes in order is acknowledged at
    /// the batch's end or every second segment, whichever is first; data
    /// past a gap, or filling one, and what is not data, at once; and
    /// outside a batch every segment at once.
    #[test]
    fn data_in_a_batch_is_acknowledged_every_second_segment_and_a_gap_at_once() {
        let (mut stack, mut wire) = with_peer();
        assert!(stack.tcp_listen(7));
        let (n, first) = accepted(&mut stack, &mut wire, 4000);
        let ours = first.wrapping_add(1);
        let data = |stack: &mut Stack, wire: &mut Sink, now: u64, sequence: u32| {
            from_peer(stack, wire, now, &segment(4000, 7, sequence, ours, tcp::ACK, &[2; 100]));
        };
        // Outside a batch: one acknowledgment a segment.
        data(&mut stack, &mut wire, 1, 101);
        assert_eq!(segments(&mut wire), [(7, 4000, ours, 201, tcp::ACK, vec![])]);
        // One in a batch: nothing until its end, then one; a second end
        // sends nothing.
        stack.begin_batch();
        data(&mut stack, &mut wire, 2, 201);
        assert!(wire.0.is_empty(), "held to the batch's end");
        stack.end_of_batch(2, &mut wire);
        assert_eq!(segments(&mut wire), [(7, 4000, ours, 301, tcp::ACK, vec![])]);
        stack.end_of_batch(2, &mut wire);
        assert!(wire.0.is_empty(), "once");
        // Five in a batch: answered at the second and the fourth, and
        // the fifth at the end.
        stack.begin_batch();
        let mut answers = Vec::new();
        for k in 0..5u32 {
            data(&mut stack, &mut wire, 3, 301 + 100 * k);
            answers.push(segments(&mut wire).iter().map(|one| one.3).collect::<Vec<_>>());
        }
        assert_eq!(answers, [vec![], vec![501], vec![], vec![701], vec![]]);
        stack.end_of_batch(3, &mut wire);
        assert_eq!(segments(&mut wire), [(7, 4000, ours, 801, tcp::ACK, vec![])]);
        // Past a gap: at once, each time, saying where the gap is.
        stack.begin_batch();
        data(&mut stack, &mut wire, 4, 901);
        assert_eq!(segments(&mut wire), [(7, 4000, ours, 801, tcp::ACK, vec![])]);
        data(&mut stack, &mut wire, 4, 1001);
        assert_eq!(segments(&mut wire), [(7, 4000, ours, 801, tcp::ACK, vec![])]);
        // The segment that fills the gap whole: at once too (RFC 5681,
        // 4.2), though no gap is left after it.
        data(&mut stack, &mut wire, 4, 801);
        assert_eq!(segments(&mut wire), [(7, 4000, ours, 1101, tcp::ACK, vec![])]);
        // A keepalive probe brings no data: answered at once.
        from_peer(&mut stack, &mut wire, 4, &segment(4000, 7, 1100, ours, tcp::ACK, &[]));
        assert_eq!(segments(&mut wire), [(7, 4000, ours, 1101, tcp::ACK, vec![])]);
        // A batch never ended: the next receive outside one (DHCP's,
        // between batches) answers what was held, and itself, at once.
        data(&mut stack, &mut wire, 5, 1101);
        assert!(wire.0.is_empty());
        stack.batching = false;
        data(&mut stack, &mut wire, 5, 1201);
        assert_eq!(segments(&mut wire).iter().map(|one| one.3).collect::<Vec<_>>(), [1201, 1301]);
        // After a batch, outside one: at once.
        stack.begin_batch();
        stack.end_of_batch(6, &mut wire);
        data(&mut stack, &mut wire, 6, 1301);
        assert_eq!(segments(&mut wire), [(7, 4000, ours, 1401, tcp::ACK, vec![])]);
        // A FIN brings no data: answered at once.
        stack.begin_batch();
        from_peer(&mut stack, &mut wire, 7, &segment(4000, 7, 1401, ours, tcp::ACK | tcp::FIN, &[]));
        assert_eq!(segments(&mut wire), [(7, 4000, ours, 1402, tcp::ACK, vec![])]);
        stack.end_of_batch(7, &mut wire);
        let mut all = vec![0u8; 2000];
        assert_eq!(stack.tcp_peek(n, &mut all), 1300, "every byte kept");
    }

    /// k228-notes-1: a segment the card joined - ACK_EVERY full-sized
    /// segments' bytes or more in one - is answered at once in a batch,
    /// not held for a second segment; one a byte shorter is held, and
    /// two that make that many bytes between them are answered at the
    /// second, as two segments always were.
    #[test]
    fn a_joined_segment_in_a_batch_is_acknowledged_at_once() {
        let (mut stack, mut wire) = with_peer();
        assert!(stack.tcp_listen(7));
        let (_, first) = accepted(&mut stack, &mut wire, 4000);
        let ours = first.wrapping_add(1);
        let full = ACK_EVERY * usize::from(crate::tcp::MSS_OURS);
        let mut next = 101u32;
        let mut data = |stack: &mut Stack, wire: &mut Sink, length: usize| {
            from_peer(stack, wire, 1, &segment(4000, 7, next, ours, tcp::ACK, &vec![3; length]));
            next = next.wrapping_add(length as u32);
            next
        };
        // Joined: at once.
        stack.begin_batch();
        let upto = data(&mut stack, &mut wire, full);
        assert_eq!(segments(&mut wire), [(7, 4000, ours, upto, tcp::ACK, vec![])]);
        stack.end_of_batch(1, &mut wire);
        assert!(wire.0.is_empty(), "nothing more at the end");
        // A byte short: held to the batch's end.
        stack.begin_batch();
        let upto = data(&mut stack, &mut wire, full - 1);
        assert!(wire.0.is_empty(), "held");
        stack.end_of_batch(1, &mut wire);
        assert_eq!(segments(&mut wire), [(7, 4000, ours, upto, tcp::ACK, vec![])]);
        // A small one held, then a joined one: both answered at once.
        stack.begin_batch();
        data(&mut stack, &mut wire, 10);
        assert!(wire.0.is_empty(), "held");
        let upto = data(&mut stack, &mut wire, full + 500);
        assert_eq!(segments(&mut wire), [(7, 4000, ours, upto, tcp::ACK, vec![])]);
        stack.end_of_batch(1, &mut wire);
        assert!(wire.0.is_empty());
    }

    #[test]
    fn what_belongs_to_no_connection_is_told_so() {
        let (mut stack, mut wire) = with_peer();
        // A SYN for a port nobody listens on: "no" to all of it.
        from_peer(&mut stack, &mut wire, 0, &segment(4000, 80, 100, 0, tcp::SYN, &[]));
        assert_eq!(segments(&mut wire), [(80, 4000, 0, 101, tcp::RST | tcp::ACK, vec![])]);
        // Data for a connection that is not: "no", with the number its
        // sender expects next.
        from_peer(&mut stack, &mut wire, 0, &segment(4000, 80, 100, 7777, tcp::ACK, b"abc"));
        assert_eq!(segments(&mut wire), [(80, 4000, 7777, 0, tcp::RST, vec![])]);
        assert_eq!((stack.counters().refused, stack.counters().segments_in), (2, 2));
        // A RST is never answered.
        from_peer(&mut stack, &mut wire, 0, &segment(4000, 80, 100, 0, tcp::RST, &[]));
        assert!(wire.0.is_empty());
        // Nor is anything sent to everyone.
        let mut to_all = ip_frame(PEER_MAC, PEER, Ipv4([10, 0, 2, 255]), ipv4::PROTOCOL_TCP, &[0; 20]);
        let mut bytes = vec![0u8; 20];
        tcp::write(
            &mut bytes,
            PEER,
            Ipv4([10, 0, 2, 255]),
            &tcp::Segment { source_port: 1, destination_port: 7, sequence: 1, acknowledgment: 0, flags: tcp::SYN, window: 1, mss: None, options: tcp::Options::NONE, payload: &[] },
            0,
        );
        to_all[34..54].copy_from_slice(&bytes);
        assert_eq!(stack.receive(&to_all, 0, &mut wire), Received::Dropped(Why::NotForUs));
        // A segment with a wrong checksum is no segment.
        let mut damaged = segment(4000, 80, 100, 0, tcp::SYN, &[]);
        damaged[5] ^= 1;
        assert_eq!(stack.receive(&ip_frame(PEER_MAC, PEER, OURS, ipv4::PROTOCOL_TCP, &damaged), 0, &mut wire), Received::Dropped(Why::BadChecksum));
        assert!(wire.0.is_empty());
        assert_eq!((stack.counters().refused, stack.counters().segments_in, stack.counters().bad), (2, 3, 1));
    }

    /// net-fast-3: what is written held goes out at the flush, records
    /// together in one segment.
    #[test]
    fn writes_held_go_out_together_at_the_flush() {
        let (mut stack, mut wire) = with_peer();
        assert!(stack.tcp_listen(7));
        let (n, first) = accepted(&mut stack, &mut wire, 4000);
        let fill = |text: &'static [u8]| move |one: &mut [u8], two: &mut [u8]| {
            one.copy_from_slice(&text[..one.len()]);
            two.copy_from_slice(&text[one.len()..one.len() + two.len()]);
        };
        assert_eq!(stack.tcp_write_held(n, 6, &mut fill(b"hello ")), 6);
        assert_eq!(stack.tcp_write_held(n, 8, &mut fill(b"yourself")), 8);
        assert!(segments(&mut wire).is_empty(), "held: nothing sent yet");
        stack.tcp_flush(n, 6, &mut wire);
        assert_eq!(segments(&mut wire), [(7, 4000, first + 1, 101, tcp::ACK | tcp::PSH, b"hello yourself".to_vec())]);
        // No connection there: nothing taken, nothing sent.
        assert_eq!(stack.tcp_write_held(n + 1, 3, &mut fill(b"bad")), 0);
        stack.tcp_flush(n + 1, 6, &mut wire);
        assert!(segments(&mut wire).is_empty());
    }

    #[test]
    fn a_port_that_is_listened_on_takes_connections() {
        let (mut stack, mut wire) = with_peer();
        assert!(stack.tcp_port_free(7));
        assert!(stack.tcp_listen(7));
        assert!(!stack.tcp_listen(7), "one listener to a port");
        assert!(!stack.tcp_listen(0));
        assert!(!stack.tcp_port_free(7));
        let (n, first) = accepted(&mut stack, &mut wire, 4000);
        assert_eq!(stack.tcp_accept(7), None, "handed out once");
        // Data in, and out.
        from_peer(&mut stack, &mut wire, 5, &segment(4000, 7, 101, first + 1, tcp::ACK | tcp::PSH, b"hello"));
        assert_eq!(segments(&mut wire), [(7, 4000, first + 1, 106, tcp::ACK, vec![])]);
        let mut data = [0u8; 16];
        assert_eq!(stack.tcp_peek(n, &mut data), 5);
        assert_eq!(&data[..5], b"hello");
        assert_eq!(stack.tcp(n).map(|connection| connection.readable()), Some(5), "peeking takes nothing");
        stack.tcp_consume(n, 5, 5, &mut wire);
        assert_eq!(stack.tcp_write(n, b"hello yourself", 6, &mut wire), 14);
        assert_eq!(segments(&mut wire), [(7, 4000, first + 1, 106, tcp::ACK | tcp::PSH, b"hello yourself".to_vec())]);
        // The same ports from another machine: not this connection's.
        // (The gateway says who it is first, so the answer to it waits
        // for no question.)
        stack.receive(&arp_frame(arp::REQUEST, GATEWAY_MAC, GATEWAY, [0; 6], OURS), 6, &mut wire);
        let mut stranger = vec![0u8; 23];
        stranger[20..].copy_from_slice(b"bad");
        let described = tcp::Segment {
            source_port: 4000,
            destination_port: 7,
            sequence: 106,
            acknowledgment: first + 15,
            flags: tcp::ACK,
            window: 8000,
            mss: None,
            options: tcp::Options::NONE,
            payload: &[],
        };
        tcp::write(&mut stranger, GATEWAY, OURS, &described, 3);
        stack.receive(&ip_frame(GATEWAY_MAC, GATEWAY, OURS, ipv4::PROTOCOL_TCP, &stranger), 6, &mut wire);
        assert_eq!(stack.tcp(n).map(|connection| connection.readable()), Some(0));
        assert_eq!(stack.counters().refused, 1);
        wire.0.clear();
        // A SYN+ACK to a port that is listened on opens nothing: it
        // answers a SYN never sent, and is told so.
        from_peer(&mut stack, &mut wire, 6, &segment(4999, 7, 100, 3333, tcp::SYN | tcp::ACK, &[]));
        assert_eq!(segments(&mut wire), [(7, 4999, 3333, 0, tcp::RST, vec![])]);
        assert_eq!(stack.tcp_accept(7), None);
        // A second connection to the same port, from another port of
        // the same machine, is another connection.
        let (m, other) = accepted(&mut stack, &mut wire, 4001);
        assert_ne!(n, m);
        assert_ne!(first, other, "each with a numbering of its own");
        from_peer(&mut stack, &mut wire, 7, &segment(4001, 7, 101, other + 1, tcp::ACK, b"second"));
        assert_eq!((stack.tcp(n).unwrap().readable(), stack.tcp(m).unwrap().readable()), (0, 6));
        wire.0.clear();
        // The program closes the first: FIN, FIN back, and after the
        // wait its place is free.
        from_peer(&mut stack, &mut wire, 8, &segment(4000, 7, 106, first + 15, tcp::ACK, &[]));
        stack.tcp_close(n, 8, &mut wire);
        assert_eq!(segments(&mut wire), [(7, 4000, first + 15, 106, tcp::FIN | tcp::ACK, vec![])]);
        from_peer(&mut stack, &mut wire, 9, &segment(4000, 7, 106, first + 16, tcp::FIN | tcp::ACK, &[]));
        assert_eq!(segments(&mut wire), [(7, 4000, first + 16, 107, tcp::ACK, vec![])]);
        assert_eq!(stack.tcp(n).map(|connection| connection.state()), Some(State::TimeWait));
        assert_eq!(stack.next_timer(), Some(9 + crate::tcp::TIME_WAIT_MS));
        stack.tick(9 + crate::tcp::TIME_WAIT_MS, &mut wire, &mut |_| {});
        assert!(stack.tcp(n).is_none());
        assert!(stack.tcp(m).is_some());
        // Not listened on any more: the one nobody took is cut off,
        // and a new SYN is refused.
        from_peer(&mut stack, &mut wire, 20_000, &segment(4002, 7, 100, 0, tcp::SYN, &[]));
        let answer = segments(&mut wire);
        stack.tcp_unlisten(7, 20_001, &mut wire);
        assert_eq!(segments(&mut wire), [(7, 4002, answer[0].2 + 1, 101, tcp::RST | tcp::ACK, vec![])]);
        from_peer(&mut stack, &mut wire, 20_002, &segment(4003, 7, 100, 0, tcp::SYN, &[]));
        assert_eq!(segments(&mut wire)[0].4, tcp::RST | tcp::ACK);
        assert!(stack.tcp(m).is_some(), "one that was taken is its program's, listener or no listener");
        assert!(!stack.tcp_port_free(7), "and its port is still in use");
        assert_eq!(stack.tcp_local_port(m), Some(7));
        stack.tcp_close(m, 20_003, &mut wire);
        assert_eq!(segments(&mut wire)[0].4, tcp::RST | tcp::ACK, "closed with something unread: cut off");
        assert!(stack.tcp(m).is_none());
        assert!(stack.tcp_port_free(7));
        // Cut off on purpose: the same, whatever was or was not read.
        assert!(stack.tcp_listen(7));
        let (k, first) = accepted(&mut stack, &mut wire, 4004);
        stack.tcp_abort(k, 20_004, &mut wire);
        assert_eq!(segments(&mut wire), [(7, 4004, first + 1, 101, tcp::RST | tcp::ACK, vec![])]);
        assert!(stack.tcp(k).is_none());
    }

    #[test]
    fn only_so_many_connections_wait_for_a_program() {
        let (mut stack, mut wire) = with_peer();
        assert!(stack.tcp_listen(7));
        for port in 0..TCP_BACKLOG as u16 + 2 {
            from_peer(&mut stack, &mut wire, 0, &segment(5000 + port, 7, 100, 0, tcp::SYN, &[]));
        }
        let answers = segments(&mut wire);
        assert_eq!(answers.len(), TCP_BACKLOG, "the rest get no answer, and will ask again");
        assert!(answers.iter().all(|answer| answer.4 == tcp::SYN | tcp::ACK));
        // Half-made connections that are never finished go away by
        // themselves (the SYN+ACK is sent again a few times first).
        let mut again = 0;
        while let Some(now) = stack.next_timer() {
            stack.tick(now, &mut wire, &mut |_| {});
            again += segments(&mut wire).iter().filter(|answer| answer.4 == tcp::SYN | tcp::ACK).count();
        }
        assert_eq!(again, TCP_BACKLOG * usize::from(crate::tcp::SYN_RETRIES));
        assert_eq!(stack.counters().segments_again, again as u64);
        // And then there is room again - for as many connections as
        // there are places, when a program takes them as they come.
        // (By now the peer's card has been forgotten; it speaks up.)
        stack.receive(&arp_frame(arp::REQUEST, PEER_MAC, PEER, [0; 6], OURS), 100_000, &mut wire);
        wire.0.clear();
        let mut taken = Vec::new();
        for port in 0..TCP_CONNECTIONS as u16 + 1 {
            from_peer(&mut stack, &mut wire, 100_000, &segment(6000 + port, 7, 100, 0, tcp::SYN, &[]));
            let Some(answer) = segments(&mut wire).pop() else { break };
            from_peer(&mut stack, &mut wire, 100_000, &segment(6000 + port, 7, 101, answer.2 + 1, tcp::ACK, &[]));
            taken.push(stack.tcp_accept(7).expect("made").0);
        }
        assert_eq!(taken.len(), TCP_CONNECTIONS);
        assert_eq!(stack.tcp_connect(50_000, PEER, 80, 100_000, &mut wire), Err(Sent::NoRoom));
    }

    #[test]
    fn a_connection_out_waits_for_the_card_and_then_for_the_answer() {
        let (mut stack, mut wire) = (stack(), Sink::default());
        stack.seed([0x5a; SECRET]);
        let n = stack.tcp_connect(49152, PEER, 80, 0, &mut wire).unwrap();
        // First, who has that address? The SYN waits.
        assert_eq!(wire.0.len(), 1);
        assert!(is_question(&wire.0[0], PEER));
        wire.0.clear();
        stack.receive(&arp_frame(arp::REPLY, PEER_MAC, PEER, OUR_MAC, OURS), 20, &mut wire);
        let syn = segments(&mut wire);
        assert_eq!(syn.len(), 1);
        let first = syn[0].2;
        assert_eq!(syn[0], (49152, 80, first, 0, tcp::SYN, vec![]));
        assert_eq!(stack.tcp(n).map(|connection| connection.state()), Some(State::SynSent));
        assert!(!stack.tcp_port_free(49152));
        from_peer(&mut stack, &mut wire, 40, &segment(80, 49152, 900, first + 1, tcp::SYN | tcp::ACK, &[]));
        assert_eq!(segments(&mut wire), [(49152, 80, first + 1, 901, tcp::ACK, vec![])]);
        assert_eq!(stack.tcp(n).map(|connection| connection.state()), Some(State::Established));

        // The same ends a little later, or other ends: another first
        // number. And none of them without the secret.
        let numbers = [
            stack.first_number(49152, Ip::V4(PEER), 80, 0),
            stack.first_number(49152, Ip::V4(PEER), 80, 1000),
            stack.first_number(49153, Ip::V4(PEER), 80, 0),
            stack.first_number(49152, Ip::V4(GATEWAY), 80, 0),
            stack.first_number(49152, Ip::V4(PEER), 81, 0),
        ];
        for (n, number) in numbers.iter().enumerate() {
            assert!(!numbers[..n].contains(number), "{numbers:x?}");
        }
        assert_eq!(numbers[1].wrapping_sub(numbers[0]), 250_000);
        stack.seed([1; SECRET]);
        assert_ne!(stack.first_number(49152, Ip::V4(PEER), 80, 0), numbers[0]);

        // Refused: the program can ask why, until it lets go.
        let m = stack.tcp_connect(49153, PEER, 81, 50, &mut wire).unwrap();
        let syn = segments(&mut wire);
        from_peer(&mut stack, &mut wire, 60, &segment(81, 49153, 0, syn[0].2 + 1, tcp::RST | tcp::ACK, &[]));
        assert_eq!(stack.tcp(m).map(|connection| (connection.state(), connection.failure())), Some((State::Closed, Some(crate::tcp::Failure::Refused))));
        stack.tcp_close(m, 60, &mut wire);
        assert!(stack.tcp(m).is_none() && wire.0.is_empty());
    }

    #[test]
    fn a_connection_to_nobody_or_nowhere_fails() {
        let (mut stack, mut wire) = (stack(), Sink::default());
        let nobody = Ipv4([10, 0, 2, 99]);
        let n = stack.tcp_connect(49152, nobody, 80, 0, &mut wire).unwrap();
        let mut told = Vec::new();
        while stack.tcp(n).is_some_and(|connection| connection.state() != State::Closed) {
            let now = stack.next_timer().expect("something is being waited for");
            stack.tick(now, &mut wire, &mut |hop| told.push((hop, now)));
        }
        assert_eq!(stack.tcp(n).and_then(|connection| connection.failure()), Some(crate::tcp::Failure::Unreachable));
        assert_eq!(told, [(Ip::V4(nobody), 3000)], "as soon as the question is given up");
        assert!(wire.0.iter().all(|frame| is_question(frame, nobody)), "no SYN ever left");
        // To port 0, or - without a gateway - to another network: not
        // even tried. (To this machine itself, since K33, it is tried:
        // this_machine_reaches_itself.)
        assert_eq!(stack.tcp_connect(49153, PEER, 0, 0, &mut wire), Err(Sent::NoRoute));
        let mut alone = Stack::new(Config { mac: OUR_MAC, address: OURS, prefix: 24, gateway: Ipv4::NONE });
        assert_eq!(alone.tcp_connect(49153, FAR, 80, 0, &mut wire), Err(Sent::NoRoute));
        // Far away goes by way of the gateway - and fails with it.
        let mut stack = self::stack();
        let far = stack.tcp_connect(49152, FAR, 80, 0, &mut wire).unwrap();
        stack.tick(1000, &mut wire, &mut |_| {});
        stack.tick(2000, &mut wire, &mut |_| {});
        stack.tick(3000, &mut wire, &mut |_| {});
        assert_eq!(stack.tcp(far).and_then(|connection| connection.failure()), Some(crate::tcp::Failure::Unreachable));
    }

    /// A sends to B through a card that cuts segments (K58) - large ones
    /// if `large` (K228 step 2): what A hands it is cut here as a card
    /// would, and B gets every byte. The longest frame A handed the card.
    /// With `joined` (K228 step 3), B's card hands B each segment whole
    /// and checked, as a host that joins what it passes on (GRO) does.
    fn through_a_card_that_cuts(large: bool, joined: bool) -> usize {
        let config = |mac, address| Config { mac, address, prefix: 24, gateway: Ipv4::NONE };
        let (mut a, mut b) = (Stack::new(config(OUR_MAC, OURS)), Stack::new(config(PEER_MAC, PEER)));
        a.set_offloads(Offloads { checksum: true, segment: true, large });
        assert!(b.tcp_listen(80));
        let (mut card, mut to_a) = (Card::default(), Sink::default());
        let there: Vec<u8> = (0..if large { 2_000_000u32 } else { 200_000 }).map(|n| (n * 7 + n / 251) as u8).collect();
        let n = a.tcp_connect(49152, PEER, 80, 0, &mut card).unwrap();
        let (mut m, mut written, mut got) = (None, 0, Vec::new());
        let (mut longest, mut cut) = (0, 0);
        // (Read as fast as a program would, so the windows open wide.)
        let mut piece = std::vec![0u8; if large { 256 * 1024 } else { 4096 }];
        for now in (0..20_000).step_by(10) {
            for (frame, hint) in core::mem::take(&mut card.0) {
                longest = longest.max(frame.len());
                // The IPv4 header's length is the frame's (a u16: never
                // cut short by a segment past 64 KiB).
                if frame.len() > FRAME_MAX {
                    assert_eq!(usize::from(u16::from_be_bytes([frame[IP_AT + 2], frame[IP_AT + 3]])), frame.len() - IP_AT);
                }
                let frames = match hint {
                    Some(hint) if hint.segment != 0 && joined => {
                        cut += 1;
                        assert!(matches!(b.receive_checked(&frame, true, now, &mut to_a), Received::Handled));
                        std::vec![]
                    }
                    Some(hint) if hint.segment != 0 => {
                        cut += 1;
                        assert_eq!(usize::from(hint.segment), 1448, "cut at the other side's MSS, less the timestamps (K35)");
                        hint.cut(&frame)
                    }
                    Some(hint) => {
                        let mut frame = frame;
                        hint.finish(&mut frame);
                        std::vec![frame]
                    }
                    None => std::vec![frame],
                };
                for frame in frames {
                    assert!(frame.len() <= FRAME_MAX, "a frame of {} bytes on the wire", frame.len());
                    b.receive(&frame, now, &mut to_a);
                }
            }
            for frame in core::mem::take(&mut to_a.0) {
                a.receive(&frame, now, &mut card);
            }
            a.tick(now, &mut card, &mut |_| {});
            b.tick(now, &mut to_a, &mut |_| {});
            written += a.tcp_write(n, &there[written..], now, &mut card);
            if written == there.len() {
                a.tcp_shutdown(n, now, &mut card);
            }
            m = m.or_else(|| b.tcp_accept(80).map(|(m, _, _)| m));
            if let Some(m) = m {
                let count = b.tcp_peek(m, &mut piece);
                got.extend_from_slice(&piece[..count]);
                b.tcp_consume(m, count, now, &mut to_a);
                if b.tcp(m).is_some_and(|connection| connection.finished()) {
                    b.tcp_shutdown(m, now, &mut to_a);
                }
            }
        }
        assert!(got == there, "{} of {}", got.len(), there.len());
        assert!(cut > 0 && longest > FRAME_MAX, "no segment was given to the card to cut ({cut}, the longest {longest})");
        assert_eq!(a.counters().segments_again, 0, "nothing was lost: nothing sent twice");
        longest
    }

    #[test]
    fn segments_the_card_cuts_up_carry_the_same_bytes() {
        let longest = through_a_card_that_cuts(false, false);
        assert!(longest <= SEGMENTED_MAX, "{longest}");
    }

    #[test]
    fn large_segments_for_a_card_that_takes_them_carry_the_same_bytes() {
        // K228 step 2: longer than SEGMENTED_MAX, never past SEGMENTED_LARGE.
        let longest = through_a_card_that_cuts(true, false);
        assert!(longest > SEGMENTED_MAX && longest <= SEGMENTED_LARGE, "{longest}");
    }

    #[test]
    fn segments_joined_by_the_card_are_taken_whole() {
        // K228 step 3: the receiving card hands over each 16 KiB segment
        // whole, and each 64 KiB one - longer than a frame, checked.
        for large in [false, true] {
            let longest = through_a_card_that_cuts(large, true);
            assert!(longest > FRAME_MAX, "{longest}");
        }
    }

    #[test]
    fn large_alone_cuts_nothing() {
        // `large` alone cuts nothing: the frames stay a frame long.
        let config = |mac, address| Config { mac, address, prefix: 24, gateway: Ipv4::NONE };
        let (mut a, mut b) = (Stack::new(config(OUR_MAC, OURS)), Stack::new(config(PEER_MAC, PEER)));
        a.set_offloads(Offloads { checksum: true, segment: false, large: true });
        assert_eq!(a.offloads_on(0), Offloads { checksum: true, segment: false, large: true });
        assert_eq!(a.offloads_on(5), Offloads::default(), "no such interface: nothing");
        assert!(b.tcp_listen(80));
        let (mut card, mut to_a) = (Card::default(), Sink::default());
        let n = a.tcp_connect(49152, PEER, 80, 0, &mut card).unwrap();
        let there = std::vec![7u8; 100_000];
        let mut written = 0;
        for now in (0..5_000).step_by(10) {
            for (frame, hint) in core::mem::take(&mut card.0) {
                assert!(frame.len() <= FRAME_MAX && hint.is_none_or(|hint| hint.segment == 0), "{} bytes", frame.len());
                let mut frame = frame;
                if let Some(hint) = hint {
                    hint.finish(&mut frame);
                }
                b.receive(&frame, now, &mut to_a);
            }
            for frame in core::mem::take(&mut to_a.0) {
                a.receive(&frame, now, &mut card);
            }
            a.tick(now, &mut card, &mut |_| {});
            b.tick(now, &mut to_a, &mut |_| {});
            written += a.tcp_write(n, &there[written..], now, &mut card);
            if let Some((m, _, _)) = b.tcp_accept(80) {
                let _ = m;
            }
        }
        assert!(written > 0);
    }

    #[test]
    fn a_connection_carries_a_lot_both_ways_through_the_stack() {
        // Two stacks, wired to each other: everything one sends, the
        // other receives.
        let config = |mac, address| Config { mac, address, prefix: 24, gateway: Ipv4::NONE };
        let (mut a, mut b) = (Stack::new(config(OUR_MAC, OURS)), Stack::new(config(PEER_MAC, PEER)));
        assert!(b.tcp_listen(80));
        let (mut to_b, mut to_a) = (Sink::default(), Sink::default());
        let there: Vec<u8> = (0..70_000u32).map(|n| (n * 7 + n / 251) as u8).collect();
        let back: Vec<u8> = (0..30_000u32).map(|n| (n * 13 + n / 127) as u8).collect();
        let n = a.tcp_connect(49152, PEER, 80, 0, &mut to_b).unwrap();
        let (mut m, mut written, mut answered) = (None, 0, 0);
        let (mut got_there, mut got_back) = (Vec::new(), Vec::new());
        let mut piece = [0u8; 999];
        for now in (0..20_000).step_by(10) {
            for frame in core::mem::take(&mut to_b.0) {
                b.receive(&frame, now, &mut to_a);
            }
            for frame in core::mem::take(&mut to_a.0) {
                a.receive(&frame, now, &mut to_b);
            }
            a.tick(now, &mut to_b, &mut |_| {});
            b.tick(now, &mut to_a, &mut |_| {});
            written += a.tcp_write(n, &there[written..], now, &mut to_b);
            if written == there.len() {
                a.tcp_shutdown(n, now, &mut to_b);
            }
            let count = a.tcp_peek(n, &mut piece);
            got_back.extend_from_slice(&piece[..count]);
            a.tcp_consume(n, count, now, &mut to_b);
            m = m.or_else(|| b.tcp_accept(80).map(|(m, _, _)| m));
            if let Some(m) = m {
                let count = b.tcp_peek(m, &mut piece);
                got_there.extend_from_slice(&piece[..count]);
                b.tcp_consume(m, count, now, &mut to_a);
                answered += b.tcp_write(m, &back[answered..], now, &mut to_a);
                if answered == back.len() && b.tcp(m).is_some_and(|connection| connection.finished()) {
                    b.tcp_shutdown(m, now, &mut to_a);
                }
            }
        }
        assert!(got_there == there, "{} of {}", got_there.len(), there.len());
        assert!(got_back == back, "{} of {}", got_back.len(), back.len());
        assert_eq!(a.tcp(n).map(|connection| connection.state()), Some(State::Closed), "after its TimeWait");
        assert_eq!(b.tcp(m.unwrap()).map(|connection| (connection.state(), connection.failure())), Some((State::Closed, None)));
        assert_eq!((a.counters().segments_again, b.counters().segments_again), (0, 0), "nothing was lost: nothing sent twice");
    }

    /// net-fast-1: A sends `total` bytes to B; each round's frames to B
    /// go through a driver's joiner (`gro::Joiner`, `limit` bytes of data
    /// at most) when `limit` is given, in one batch, two of them swapped
    /// if `reorder`. What B got, the acknowledgments B sent, and the
    /// segments A sent again.
    fn through_a_joiner(total: usize, limit: Option<usize>, reorder: bool) -> (Vec<u8>, usize, u64) {
        let config = |mac, address| Config { mac, address, prefix: 24, gateway: Ipv4::NONE };
        let (mut a, mut b) = (Stack::new(config(OUR_MAC, OURS)), Stack::new(config(PEER_MAC, PEER)));
        assert!(b.tcp_listen(80));
        let (mut to_b, mut to_a) = (Sink::default(), Sink::default());
        let there: Vec<u8> = (0..total as u32).map(|n| (n * 7 + n / 251) as u8).collect();
        let n = a.tcp_connect(49152, PEER, 80, 0, &mut to_b).unwrap();
        let (mut m, mut written, mut got, mut acks) = (None, 0, Vec::new(), 0);
        let mut joiner = limit.map(crate::gro::Joiner::with_limit);
        let mut piece = [0u8; 65536];
        for now in (0..20_000).step_by(10) {
            let mut frames = core::mem::take(&mut to_b.0);
            if reorder && frames.len() > 3 {
                frames.swap(1, 2);
            }
            b.begin_batch();
            match joiner.as_mut() {
                Some(joiner) => {
                    let mut joined = Vec::new();
                    for frame in &frames {
                        joiner.feed(frame, false, &mut |f, c| joined.push((f.to_vec(), c)));
                    }
                    joiner.flush(&mut |f, c| joined.push((f.to_vec(), c)));
                    for (frame, checked) in joined {
                        b.receive_checked(&frame, checked, now, &mut to_a);
                    }
                }
                None => {
                    for frame in &frames {
                        b.receive(frame, now, &mut to_a);
                    }
                }
            }
            b.end_of_batch(now, &mut to_a);
            for frame in core::mem::take(&mut to_a.0) {
                if frame.len() <= INNER_AT + tcp::HEADER + tcp::OPTIONS_MAX {
                    acks += 1;
                }
                a.receive(&frame, now, &mut to_b);
            }
            a.tick(now, &mut to_b, &mut |_| {});
            b.tick(now, &mut to_a, &mut |_| {});
            written += a.tcp_write(n, &there[written..], now, &mut to_b);
            m = m.or_else(|| b.tcp_accept(80).map(|(m, _, _)| m));
            if let Some(m) = m {
                let count = b.tcp_peek(m, &mut piece);
                got.extend_from_slice(&piece[..count]);
                b.tcp_consume(m, count, now, &mut to_a);
            }
            if got.len() == total {
                break;
            }
        }
        assert_eq!(got.len(), total);
        assert!(got == there, "the same bytes, in order");
        (got, acks, a.counters().segments_again)
    }

    #[test]
    fn segments_joined_by_the_driver_carry_the_same_bytes_with_fewer_acknowledgments() {
        let total = 600_000;
        let (_, plain, again) = through_a_joiner(total, None, false);
        assert_eq!(again, 0);
        let (_, joined, again) = through_a_joiner(total, Some(16 * 1024), false);
        assert_eq!(again, 0, "nothing lost, nothing sent again");
        assert!(joined * 3 < plain, "acknowledgments: {joined} joined, {plain} not");
        // Out of order within a batch: nothing joined across the gap,
        // every byte still there in order.
        let (_, _, _) = through_a_joiner(total, Some(16 * 1024), true);
        // A joiner with room for less than one full segment joins only
        // short ones (the last pieces): about as many acknowledgments.
        let (_, one, _) = through_a_joiner(total, Some(1000), false);
        assert!(one <= plain && one + 5 >= plain, "{one} against {plain}");
    }

    // ---- K57: two cards, and a routing table ------------------------

    /// A wire with several cards: every frame and the card it went to.
    #[derive(Default)]
    struct Cards(Vec<(usize, Vec<u8>)>);

    impl Wire for Cards {
        fn send(&mut self, frame: &[u8]) {
            self.0.push((0, frame.to_vec()));
        }
        fn send_on(&mut self, interface: usize, frame: &[u8]) {
            self.0.push((interface, frame.to_vec()));
        }
    }

    const SECOND_MAC: Mac = [2, 0, 0, 0, 0, 0x22];
    const SECOND: Ipv4 = Ipv4([192, 168, 7, 10]);
    const SECOND_PEER: Ipv4 = Ipv4([192, 168, 7, 20]);
    const SECOND_ROUTER: Ipv4 = Ipv4([192, 168, 7, 1]);

    /// An ARP question in `frame`: (who asks, for whom), if it is one.
    fn question(frame: &[u8]) -> Option<(Mac, Ipv4, Ipv4)> {
        let frame = ethernet::parse(frame).filter(|frame| frame.kind == ethernet::TYPE_ARP)?;
        let packet = arp::parse(frame.payload).filter(|packet| packet.operation == arp::REQUEST)?;
        Some((packet.sender_mac, packet.sender_ip, packet.target_ip))
    }

    fn two_cards() -> Stack {
        let mut stack = Stack::new(Config { mac: OUR_MAC, address: OURS, prefix: 24, gateway: Ipv4::NONE });
        assert_eq!(stack.add_interface(Config { mac: SECOND_MAC, address: SECOND, prefix: 24, gateway: SECOND_ROUTER }), Some(1));
        stack
    }

    #[test]
    fn each_network_is_reached_through_its_own_card() {
        let mut stack = two_cards();
        let mut cards = Cards::default();
        assert_eq!(stack.send_udp(5000, PEER, 53, b"first", 0, &mut cards), Sent::Waiting);
        assert_eq!(stack.send_udp(5000, SECOND_PEER, 53, b"second", 0, &mut cards), Sent::Waiting);
        // Each asks on its own card, as itself there.
        assert_eq!(cards.0.len(), 2);
        assert_eq!((cards.0[0].0, question(&cards.0[0].1)), (0, Some((OUR_MAC, OURS, PEER))));
        assert_eq!((cards.0[1].0, question(&cards.0[1].1)), (1, Some((SECOND_MAC, SECOND, SECOND_PEER))));
        // Anywhere else: by way of the second card's router, the only one.
        assert_eq!(stack.next_hop(Ipv4([8, 8, 8, 8])), Some(Ip::V4(SECOND_ROUTER)));
        assert_eq!(stack.interface_for(Ipv4([8, 8, 8, 8])), Some(1));
        assert!(stack.is_mine(SECOND) && stack.is_mine(OURS));
        // The answer on the second card lets the held datagram go, on it.
        let mut answer = [0u8; ethernet::HEADER + arp::SIZE];
        ethernet::write(&mut answer, SECOND_MAC, [2, 0, 0, 0, 0, 0x20], ethernet::TYPE_ARP);
        arp::Packet { operation: arp::REPLY, sender_mac: [2, 0, 0, 0, 0, 0x20], sender_ip: SECOND_PEER, target_mac: SECOND_MAC, target_ip: SECOND }.write(&mut answer[ethernet::HEADER..]);
        cards.0.clear();
        assert_eq!(stack.receive_on(1, &answer, false, 1, &mut cards), Received::Handled);
        assert_eq!(cards.0.len(), 1);
        let (on, frame) = &cards.0[0];
        let frame = ethernet::parse(frame).unwrap();
        let (header, _) = ipv4::parse(frame.payload).unwrap();
        assert_eq!((*on, frame.to, header.source, header.destination), (1, [2, 0, 0, 0, 0, 0x20], SECOND, SECOND_PEER));
        // The same address heard of on the first card is another machine.
        assert_eq!(stack.neighbour_on(0, Ip::V4(SECOND_PEER), 1), None);
    }

    #[test]
    fn a_datagram_to_everyone_can_be_sent_out_of_one_card() {
        let mut stack = two_cards();
        let mut cards = Cards::default();
        assert_eq!(stack.send_udp_on(1, 68, Ipv4::BROADCAST, 67, b"discover", 0, &mut cards), Sent::Sent);
        let (on, frame) = &cards.0[0];
        let (header, _) = ipv4::parse(ethernet::parse(frame).unwrap().payload).unwrap();
        assert_eq!((*on, header.source), (1, SECOND));
        assert_eq!(stack.send_udp(68, Ipv4::BROADCAST, 67, b"x", 0, &mut cards), Sent::Sent);
        assert_eq!(cards.0[1].0, 0, "unpinned again: the first card's");
        assert_eq!(stack.send_udp_on(7, 68, Ipv4::BROADCAST, 67, b"x", 0, &mut cards), Sent::NoRoute);
    }

    /// The table's first line that takes `to`: what a lookup should
    /// pick, read from `table` alone.
    fn first_in_table(stack: &Stack, to: Ipv4) -> Option<(usize, Ipv4)> {
        stack.table().iter().find(|line| line.network.same_network(to, line.prefix)).map(|line| (line.interface, if line.via == Ipv4::NONE { to } else { line.via }))
    }

    #[test]
    fn the_longest_prefix_wins() {
        let mut stack = two_cards();
        let host = Ipv4([172, 16, 4, 9]);
        let wide = RouteRule { network: Ipv4([172, 16, 0, 0]), prefix: 12, via: GATEWAY, interface: 0 };
        let narrow = RouteRule { network: Ipv4([172, 16, 4, 0]), prefix: 24, via: SECOND_ROUTER, interface: 1 };
        let one = RouteRule { network: host, prefix: 32, via: GATEWAY, interface: 0 };
        assert_eq!(stack.add_route(wide), Ok(()));
        assert_eq!((stack.interface_for(host), stack.next_hop(host)), (Some(0), Some(Ip::V4(GATEWAY))));
        assert_eq!(stack.add_route(narrow), Ok(()));
        assert_eq!((stack.interface_for(host), stack.next_hop(host)), (Some(1), Some(Ip::V4(SECOND_ROUTER))));
        assert_eq!(stack.add_route(one), Ok(()));
        assert_eq!((stack.interface_for(host), stack.next_hop(host)), (Some(0), Some(Ip::V4(GATEWAY))));
        // Its neighbour in the /24 still goes the /24's way, and the rest
        // of the /12 the /12's.
        assert_eq!(stack.next_hop(Ipv4([172, 16, 4, 10])), Some(Ip::V4(SECOND_ROUTER)));
        assert_eq!(stack.interface_for(Ipv4([172, 17, 0, 1])), Some(0));
        // The table says the same as the lookup, line by line.
        for to in [host, Ipv4([172, 16, 4, 10]), Ipv4([172, 17, 0, 1]), Ipv4([8, 8, 8, 8]), PEER, SECOND_PEER] {
            assert_eq!(first_in_table(&stack, to), stack.interface_for(to).zip(stack.next_hop(to).map(|hop| match hop {
                Ip::V4(hop) => hop,
                Ip::V6(_) => Ipv4::NONE,
            })), "{to}");
        }
        let kinds: Vec<(u8, RouteKind)> = stack.table().iter().map(|line| (line.prefix, line.kind)).collect();
        assert_eq!(kinds, [(32, RouteKind::Set), (24, RouteKind::Set), (24, RouteKind::Network), (24, RouteKind::Network), (12, RouteKind::Set), (0, RouteKind::Default)]);
    }

    #[test]
    fn ties_between_routes_as_long() {
        let mut stack = two_cards();
        // A route set as long as the first card's own network, for that
        // network, by way of a router: the route set wins.
        let over = RouteRule { network: Ipv4([10, 0, 2, 0]), prefix: 24, via: GATEWAY, interface: 0 };
        assert_eq!(stack.next_hop(PEER), Some(Ip::V4(PEER)));
        assert_eq!(stack.add_route(over), Ok(()));
        assert_eq!(stack.next_hop(PEER), Some(Ip::V4(GATEWAY)));
        assert_eq!(first_in_table(&stack, PEER), Some((0, GATEWAY)));
        // The same network and prefix again: in place of the first, not a
        // second line.
        assert_eq!(stack.add_route(RouteRule { via: Ipv4::NONE, ..over }), Ok(()));
        assert_eq!(stack.routes().len(), 1);
        assert_eq!(stack.next_hop(PEER), Some(Ip::V4(PEER)));
        // Two defaults: the first card's router before the second's.
        assert_eq!(stack.set_gateway(0, GATEWAY), Ok(()));
        assert_eq!((stack.interface_for(FAR), stack.next_hop(FAR)), (Some(0), Some(Ip::V4(GATEWAY))));
        assert_eq!(first_in_table(&stack, FAR), Some((0, GATEWAY)));
        // Two cards on one network: the first card's.
        let mut same = Stack::new(Config { mac: OUR_MAC, address: OURS, prefix: 24, gateway: Ipv4::NONE });
        same.add_interface(Config { mac: SECOND_MAC, address: Ipv4([10, 0, 2, 16]), prefix: 24, gateway: Ipv4::NONE });
        assert_eq!(same.interface_for(PEER), Some(0));
        assert_eq!(first_in_table(&same, PEER), Some((0, PEER)));
    }

    #[test]
    fn removing_the_default() {
        let mut stack = two_cards();
        assert_eq!(stack.next_hop(FAR), Some(Ip::V4(SECOND_ROUTER)));
        assert_eq!(stack.set_gateway(1, Ipv4::NONE), Ok(()));
        // No way out: only the two networks are reached.
        assert_eq!((stack.next_hop(FAR), stack.interface_for(FAR)), (None, None));
        assert_eq!(stack.next_hop(PEER), Some(Ip::V4(PEER)));
        assert!(stack.table().iter().all(|line| line.kind != RouteKind::Default));
        let mut cards = Cards::default();
        assert_eq!(stack.send_udp(5000, FAR, 53, b"x", 0, &mut cards), Sent::NoRoute);
        // A route set for everywhere is a default too; taken away, none.
        let everywhere = RouteRule { network: Ipv4::NONE, prefix: 0, via: GATEWAY, interface: 0 };
        assert_eq!(stack.add_route(everywhere), Ok(()));
        assert_eq!(stack.next_hop(FAR), Some(Ip::V4(GATEWAY)));
        assert!(stack.remove_route(Ipv4::NONE, 0));
        assert!(!stack.remove_route(Ipv4::NONE, 0), "not there twice");
        assert_eq!(stack.next_hop(FAR), None);
        // And the router back.
        assert_eq!(stack.set_gateway(1, SECOND_ROUTER), Ok(()));
        assert_eq!(stack.next_hop(FAR), Some(Ip::V4(SECOND_ROUTER)));
    }

    #[test]
    fn an_admins_router_and_routes_outlast_a_lease() {
        let mut stack = two_cards();
        let lease = |stack: &mut Stack, router: Ipv4| stack.set_interface(0, Config { mac: OUR_MAC, address: OURS, prefix: 24, gateway: router });
        let other = Ipv4([10, 0, 2, 3]);
        lease(&mut stack, GATEWAY);
        assert_eq!(stack.gateway_origin(0), RouteOrigin::Dhcp);
        // An admin's router: a new lease's does not replace it.
        assert_eq!(stack.set_gateway(0, other), Ok(()));
        let route = RouteRule { network: Ipv4([172, 16, 0, 0]), prefix: 12, via: GATEWAY, interface: 0 };
        assert_eq!(stack.add_route(route), Ok(()));
        lease(&mut stack, GATEWAY);
        assert_eq!((stack.interfaces()[0].gateway, stack.gateway_origin(0), stack.learned_gateway(0)), (other, RouteOrigin::Admin, GATEWAY));
        assert_eq!(stack.next_hop(FAR), Some(Ip::V4(other)));
        assert_eq!(stack.routes(), &[route]);
        let origins: Vec<(RouteKind, RouteOrigin)> = stack.table().iter().filter(|line| line.interface == 0).map(|line| (line.kind, line.origin)).collect();
        assert_eq!(origins, [(RouteKind::Network, RouteOrigin::Link), (RouteKind::Set, RouteOrigin::Admin), (RouteKind::Default, RouteOrigin::Admin)]);
        // Let go: the last lease's again, and a lease's from then on.
        assert_eq!(stack.forget_gateway(0), Ok(()));
        assert_eq!((stack.interfaces()[0].gateway, stack.gateway_origin(0)), (GATEWAY, RouteOrigin::Dhcp));
        lease(&mut stack, other);
        assert_eq!(stack.interfaces()[0].gateway, other);
        // An admin's "none" outlasts a lease too.
        assert_eq!(stack.set_gateway(0, Ipv4::NONE), Ok(()));
        lease(&mut stack, GATEWAY);
        assert_eq!((stack.interfaces()[0].gateway, stack.gateway_origin(0)), (Ipv4::NONE, RouteOrigin::Admin));
        // The card gone: its admin's router and routes with it.
        assert_eq!(stack.set_gateway(1, Ipv4([192, 168, 7, 2])), Ok(()));
        assert_eq!(stack.add_route(RouteRule { via: SECOND_ROUTER, interface: 1, ..route }), Ok(()));
        stack.reset_interface(1, Config { mac: SECOND_MAC, address: Ipv4::NONE, prefix: 0, gateway: Ipv4::NONE });
        stack.set_interface(1, Config { mac: SECOND_MAC, address: SECOND, prefix: 24, gateway: SECOND_ROUTER });
        assert_eq!((stack.interfaces()[1].gateway, stack.gateway_origin(1)), (SECOND_ROUTER, RouteOrigin::Dhcp));
        assert!(stack.routes().iter().all(|route| route.interface == 0));
        assert_eq!(stack.forget_gateway(4), Err(RouteRefused::NoInterface));
    }

    #[test]
    fn an_interface_whose_lease_ended_is_no_way_out() {
        // (dhcp-renew-1) The lease over: its address gone, an admin's
        // router kept for the next lease - but nothing goes by way of it
        // meanwhile, and the table shows no default through it.
        let mut stack = stack();
        assert_eq!(stack.set_gateway(0, Ipv4([10, 0, 2, 3])), Ok(()));
        assert_eq!(stack.next_hop(FAR), Some(Ip::V4(Ipv4([10, 0, 2, 3]))));
        stack.set_config(Config { mac: OUR_MAC, address: Ipv4::NONE, prefix: 0, gateway: Ipv4::NONE });
        assert_eq!(stack.interfaces()[0].gateway, Ipv4([10, 0, 2, 3]), "the admin's choice kept");
        assert_eq!(stack.next_hop(FAR), None);
        assert!(stack.table().is_empty(), "{:?}", stack.table());
        // A new lease: the admin's router again.
        stack.set_config(Config { mac: OUR_MAC, address: OURS, prefix: 24, gateway: GATEWAY });
        assert_eq!(stack.next_hop(FAR), Some(Ip::V4(Ipv4([10, 0, 2, 3]))));
    }

    #[test]
    fn connections_on_an_address_gone_are_over_and_say_why() {
        // (dhcp-renew-1) A connection out, and one this machine made to
        // itself on 127.0.0.1.
        let (mut stack, mut card) = (stack(), Card::default());
        stack.receive(&arp_frame(arp::REQUEST, PEER_MAC, PEER, [0; 6], OURS), 0, &mut card);
        let out = stack.tcp_connect(49152, PEER, 80, 0, &mut card).unwrap();
        assert!(stack.tcp_listen(9000));
        let looped = stack.tcp_connect(49153, Ipv4([127, 0, 0, 1]), 9000, 0, &mut card).unwrap();
        let failure = |stack: &Stack, n: usize| stack.tcp(n).and_then(|connection| connection.failure());
        // A lease renewed with the same address: nothing changes.
        stack.set_config(Config { mac: OUR_MAC, address: OURS, prefix: 24, gateway: GATEWAY });
        stack.tick(10, &mut card, &mut |_| {});
        assert_eq!((failure(&stack, out), stack.tcp(out).map(|c| c.state())), (None, Some(State::SynSent)));
        // Another address: the connection from the old one is over, its
        // program to be told - and nothing sent from an address that is
        // not this machine's.
        card.0.clear();
        stack.set_config(Config { mac: OUR_MAC, address: Ipv4([10, 0, 2, 16]), prefix: 24, gateway: GATEWAY });
        stack.tick(20, &mut card, &mut |_| {});
        assert_eq!(failure(&stack, out), Some(crate::tcp::Failure::AddressGone));
        assert_eq!(stack.tcp(out).map(|c| c.state()), Some(State::Closed));
        let from_old = |frame: &[u8]| {
            let frame = ethernet::parse(frame).unwrap();
            frame.kind == ethernet::TYPE_IPV4 && ipv4::parse(frame.payload).is_ok_and(|(header, _)| header.source == OURS)
        };
        assert!(!card.0.iter().any(|(frame, _)| from_old(frame)), "nothing from the old address");
        assert_ne!(failure(&stack, looped), Some(crate::tcp::Failure::AddressGone), "127.0.0.1 stays");
        // A connection made on the new address lives through the next
        // look, and ends when the address goes altogether.
        let new = stack.tcp_connect(49154, PEER, 80, 30, &mut card).unwrap();
        stack.tick(40, &mut card, &mut |_| {});
        assert_eq!(failure(&stack, new), None);
        stack.set_config(Config { mac: OUR_MAC, address: Ipv4::NONE, prefix: 0, gateway: Ipv4::NONE });
        stack.tick(50, &mut card, &mut |_| {});
        assert_eq!(failure(&stack, new), Some(crate::tcp::Failure::AddressGone));
        // With no address there is no way out: no connection is made
        // (so addresses_gone's 0.0.0.0 case is only a defence).
        assert_eq!(stack.tcp_connect(49155, PEER, 80, 60, &mut card), Err(Sent::NoRoute));
    }

    #[test]
    fn routes_refused() {
        let mut stack = two_cards();
        let good = RouteRule { network: Ipv4([172, 16, 0, 0]), prefix: 12, via: GATEWAY, interface: 0 };
        assert_eq!(stack.add_route(RouteRule { interface: 2, ..good }), Err(RouteRefused::NoInterface));
        assert_eq!(stack.add_route(RouteRule { prefix: 33, ..good }), Err(RouteRefused::BadNetwork));
        assert_eq!(stack.add_route(RouteRule { network: Ipv4([172, 16, 0, 1]), ..good }), Err(RouteRefused::BadNetwork));
        // A router not on its interface's network, this machine, or the
        // network's broadcast address.
        for via in [SECOND_ROUTER, OURS, Ipv4([10, 0, 2, 255])] {
            assert_eq!(stack.add_route(RouteRule { via, ..good }), Err(RouteRefused::NotNeighbour), "{via}");
            assert_eq!(stack.set_gateway(0, via), Err(RouteRefused::NotNeighbour), "{via}");
        }
        assert_eq!(stack.set_gateway(4, GATEWAY), Err(RouteRefused::NoInterface));
        assert!(stack.routes().is_empty());
        // An interface with no address yet has no neighbours.
        stack.set_interface(1, Config { mac: SECOND_MAC, address: Ipv4::NONE, prefix: 0, gateway: Ipv4::NONE });
        assert_eq!(stack.add_route(RouteRule { via: SECOND_ROUTER, interface: 1, ..good }), Err(RouteRefused::NotNeighbour));
        // Room for ROUTES_MAX; then only one in place of another.
        for n in 0..ROUTES_MAX {
            assert_eq!(stack.add_route(RouteRule { network: Ipv4([172, 16, n as u8, 0]), prefix: 24, ..good }), Ok(()));
        }
        assert_eq!(stack.add_route(good), Err(RouteRefused::NoRoom));
        assert_eq!(stack.add_route(RouteRule { network: Ipv4([172, 16, 3, 0]), prefix: 24, via: Ipv4::NONE, ..good }), Ok(()));
        assert_eq!(stack.routes().len(), ROUTES_MAX);
    }

    #[test]
    fn a_route_set_wins_over_the_default() {
        let mut stack = two_cards();
        let far = Ipv4([172, 16, 4, 9]);
        assert_eq!(stack.next_hop(far), Some(Ip::V4(SECOND_ROUTER)));
        let rule = RouteRule { network: Ipv4([172, 16, 0, 0]), prefix: 12, via: GATEWAY, interface: 0 };
        assert!(stack.set_routes(&[rule]));
        assert_eq!((stack.next_hop(far), stack.interface_for(far)), (Some(Ip::V4(GATEWAY)), Some(0)));
        assert_eq!(stack.next_hop(Ipv4([8, 8, 8, 8])), Some(Ip::V4(SECOND_ROUTER)), "the rest as before");
        // A route through an interface there is not: refused.
        assert!(!stack.set_routes(&[RouteRule { interface: 5, ..rule }]));
        assert_eq!(stack.routes(), [rule]);
        // A packet's source is the address of the card it leaves by.
        let mut cards = Cards::default();
        stack.send_udp(5000, far, 53, b"x", 0, &mut cards);
        assert_eq!(cards.0.iter().filter_map(|(on, frame)| question(frame).map(|q| (*on, q))).next(), Some((0, (OUR_MAC, OURS, GATEWAY))));
    }

    #[test]
    fn each_card_answers_for_its_own_address_only() {
        let mut stack = two_cards();
        let mut cards = Cards::default();
        let ask = |target: Ipv4| {
            let mut frame = [0u8; ethernet::HEADER + arp::SIZE];
            ethernet::write(&mut frame, EVERYONE, PEER_MAC, ethernet::TYPE_ARP);
            arp::Packet { operation: arp::REQUEST, sender_mac: PEER_MAC, sender_ip: Ipv4([192, 168, 7, 30]), target_mac: [0; 6], target_ip: target }.write(&mut frame[ethernet::HEADER..]);
            frame
        };
        assert_eq!(stack.receive_on(1, &ask(SECOND), false, 0, &mut cards), Received::Handled);
        assert_eq!(cards.0.len(), 1);
        let answer = arp::parse(ethernet::parse(&cards.0[0].1).unwrap().payload).unwrap();
        assert_eq!((cards.0[0].0, answer.sender_mac, answer.sender_ip), (1, SECOND_MAC, SECOND));
        // The first card's address asked on the second card: not its.
        assert_eq!(stack.receive_on(1, &ask(OURS), false, 0, &mut cards), Received::Dropped(Why::NotForUs));
        assert_eq!(stack.add_interface(stack.interfaces()[0]), Some(2));
        assert_eq!(stack.add_interface(stack.interfaces()[0]), Some(3));
        assert_eq!(stack.add_interface(stack.interfaces()[0]), None, "INTERFACES_MAX");
    }

    /// Cards that say whether each frame came with a HINT.
    #[derive(Default)]
    struct HintedCards(Vec<(usize, bool)>);

    impl Wire for HintedCards {
        fn send(&mut self, _: &[u8]) {
            self.0.push((0, false));
        }
        fn send_on(&mut self, interface: usize, _: &[u8]) {
            self.0.push((interface, false));
        }
        fn send_hinted_on(&mut self, interface: usize, _: &[u8], _: Hint) {
            self.0.push((interface, true));
        }
    }

    #[test]
    fn each_card_is_left_only_what_it_does_itself() {
        // net-usb-1: a virtio card that finishes checksums beside a USB
        // adapter that does nothing of the sort; a second card's offloads
        // once were the first's.
        let mut stack = Stack::new(Config { mac: OUR_MAC, address: OURS, prefix: 24, gateway: Ipv4::NONE });
        stack.set_offloads(Offloads { checksum: true, segment: true, large: false });
        let usb = stack.add_interface(Config { mac: SECOND_MAC, address: SECOND, prefix: 24, gateway: Ipv4::NONE }).unwrap();
        let mut cards = HintedCards::default();
        let answer = |stack: &mut Stack, on: usize, mac: Mac, ip: Ipv4, ours: Ipv4| {
            let mut frame = [0u8; ethernet::HEADER + arp::SIZE];
            ethernet::write(&mut frame, EVERYONE, mac, ethernet::TYPE_ARP);
            arp::Packet { operation: arp::REPLY, sender_mac: mac, sender_ip: ip, target_mac: [0; 6], target_ip: ours }.write(&mut frame[ethernet::HEADER..]);
            stack.receive_on(on, &frame, false, 0, &mut HintedCards::default());
        };
        answer(&mut stack, 0, PEER_MAC, PEER, OURS);
        answer(&mut stack, usb, [2, 0, 0, 0, 0, 0x33], SECOND_PEER, SECOND);
        stack.send_udp(5000, PEER, 53, b"to the first", 0, &mut cards);
        stack.send_udp(5000, SECOND_PEER, 53, b"to the second", 0, &mut cards);
        assert_eq!(cards.0, alloc::vec![(0, true), (usb, false)], "the hint to the card that finishes the sum only");
        // Told what the adapter does: then it too.
        stack.set_offloads_on(usb, Offloads { checksum: true, segment: false, large: false });
        cards.0.clear();
        stack.send_udp(5000, SECOND_PEER, 53, b"again", 0, &mut cards);
        assert_eq!(cards.0, alloc::vec![(usb, true)]);
        // Given to another card: none again until told.
        stack.reset_interface(usb, Config { mac: SECOND_MAC, address: SECOND, prefix: 24, gateway: Ipv4::NONE });
        answer(&mut stack, usb, [2, 0, 0, 0, 0, 0x33], SECOND_PEER, SECOND);
        cards.0.clear();
        stack.send_udp(5000, SECOND_PEER, 53, b"new card", 0, &mut cards);
        assert_eq!(cards.0, alloc::vec![(usb, false)]);
        stack.set_offloads_on(9, Offloads { checksum: true, segment: true, large: false });
    }

    #[test]
    fn an_interface_given_to_another_card_keeps_nothing_of_the_old_one() {
        // net-usb-1: a USB adapter's interface, another adapter plugged in.
        let mut stack = Stack::new(Config { mac: OUR_MAC, address: OURS, prefix: 24, gateway: Ipv4([10, 0, 2, 2]) });
        let mut cards = Cards::default();
        let usb = stack.add_interface(Config { mac: SECOND_MAC, address: SECOND, prefix: 24, gateway: Ipv4::NONE }).unwrap();
        assert!(stack.set_routes(&[RouteRule { network: Ipv4([172, 16, 0, 0]), prefix: 12, via: Ipv4([192, 168, 7, 1]), interface: usb }, RouteRule { network: Ipv4([172, 17, 0, 0]), prefix: 16, via: Ipv4([10, 0, 2, 2]), interface: 0 }]));
        stack.enable_ipv6(usb, 0);
        stack.enable_ipv6(0, 0);
        // A neighbour learnt, and a frame held for one being asked, on it.
        let mut frame = [0u8; ethernet::HEADER + arp::SIZE];
        ethernet::write(&mut frame, SECOND_MAC, PEER_MAC, ethernet::TYPE_ARP);
        arp::Packet { operation: arp::REPLY, sender_mac: PEER_MAC, sender_ip: Ipv4([192, 168, 7, 30]), target_mac: SECOND_MAC, target_ip: SECOND }.write(&mut frame[ethernet::HEADER..]);
        stack.receive_on(usb, &frame, false, 0, &mut cards);
        let _ = stack.send_udp(1000, Ipv4([192, 168, 7, 40]), 2000, b"held", 0, &mut cards);
        assert!(stack.common.neighbours.read().table.iter().any(|n| matches!(n, Neighbour::Known { on, .. } if *on == usb)));
        assert!(stack.common.neighbours.read().waits.iter().any(|wait| !wait.frames.is_empty() && wait.on == usb));
        let groups = stack.generation6();
        let new_mac = [0x52, 0x54, 0, 0x12, 0x34, 0x59];
        stack.reset_interface(usb, Config { mac: new_mac, address: Ipv4::NONE, prefix: 0, gateway: Ipv4::NONE });
        assert_eq!(stack.interfaces()[usb], Config { mac: new_mac, address: Ipv4::NONE, prefix: 0, gateway: Ipv4::NONE });
        assert_eq!(stack.interfaces()[0].address, OURS, "the other interface as it was");
        assert_eq!(stack.routes().len(), 1, "the route through it gone, the other kept");
        assert_eq!(stack.routes()[0].interface, 0);
        assert!(!stack.common.neighbours.read().table.iter().any(|n| matches!(n, Neighbour::Asking { on, .. } | Neighbour::Known { on, .. } if *on == usb)));
        assert!(!stack.common.neighbours.read().waits.iter().any(|wait| wait.on == usb));
        assert!(stack.addresses6(usb).is_empty() && stack.groups6(usb).is_empty(), "IPv6 off on it");
        assert!(!stack.addresses6(0).is_empty(), "and on the other still on");
        assert_ne!(stack.generation6(), groups, "the card to be told its groups again");
        stack.enable_ipv6(usb, 0);
        assert_eq!(stack.addresses6(usb)[0].address, Ipv6::link_local(new_mac), "the new card's own link-local address");
        // An interface there is not: nothing.
        stack.reset_interface(9, stack.interfaces()[0]);
        assert_eq!(stack.interfaces().len(), 2);
    }

    #[test]
    fn tcp_to_itself_is_not_summed_and_pieces_are_checked() {
        // K203: a segment this stack sends itself goes back in unsummed,
        // marked checked - and is taken only so; a packet put together
        // from pieces is not marked, and its sum is looked at.
        let mut stack = Stack::new(Config { mac: OUR_MAC, address: OURS, prefix: 24, gateway: Ipv4::NONE });
        let mut cards = Cards::default();
        assert!(stack.tcp_listen(9000));
        stack.tcp_connect(40000, Ipv4([127, 0, 0, 1]), 9000, 0, &mut cards).unwrap();
        let (syn, checked) = stack.take_looped_checked().unwrap();
        assert!(checked, "a segment to itself is marked checked");
        let segment = &syn[INNER_AT..];
        let sum = crate::checksum::finish(crate::checksum::add(crate::wire::pseudo(Ip::V4(LOOPBACK), Ip::V4(LOOPBACK), ipv4::PROTOCOL_TCP, segment.len()), segment));
        assert_ne!(sum, 0, "its sum was not made");
        // Not marked, it is refused as any frame with a wrong sum.
        assert!(matches!(stack.receive(&syn, 0, &mut cards), Received::Dropped(Why::BadChecksum)));
        // Marked, it is taken: the SYN answered (to itself again).
        assert!(matches!(stack.receive_checked(&syn, true, 0, &mut cards), Received::Handled));
        let (answer, checked) = stack.take_looped_checked().unwrap();
        assert!(checked && answer[INNER_AT + 13] & tcp::SYN != 0, "the SYN-ACK came back, unsummed");
        // A datagram to itself in pieces (K34): put together, and not
        // marked - its sum is checked.
        let mut wire = Sink::default();
        let data = alloc::vec![7u8; 3000];
        assert_eq!(stack.send_udp(4000, LOOPBACK, 53, &data, 0, &mut wire), Sent::Sent);
        let mut marked = Vec::new();
        while let Some((frame, checked)) = stack.take_looped_checked() {
            marked.push(checked);
            let _ = stack.receive_checked(&frame, checked, 0, &mut wire);
        }
        assert!(marked.iter().all(|&checked| !checked), "no datagram, piece or whole, is marked");
    }

    #[test]
    fn tcp_through_loopback_carries_much_whole() {
        let mut stack = Stack::new(Config { mac: OUR_MAC, address: OURS, prefix: 24, gateway: Ipv4::NONE });
        let mut cards = Cards::default();
        assert!(stack.tcp_listen(9000));
        let a = stack.tcp_connect(40000, Ipv4([127, 0, 0, 1]), 9000, 0, &mut cards).unwrap();
        let data: Vec<u8> = (0..2_000_000u32).map(|n| (n * 13 + n / 997) as u8).collect();
        let (mut written, mut got, mut b) = (0, Vec::new(), None);
        let mut piece = [0u8; 16384];
        for now in 0..200_000u64 {
            while let Some((frame, checked)) = stack.take_looped_checked() {
                stack.receive_checked(&frame, checked, now, &mut cards);
            }
            stack.tick(now, &mut cards, &mut |_| {});
            written += stack.tcp_write(a, &data[written..], now, &mut cards);
            if written == data.len() {
                stack.tcp_shutdown(a, now, &mut cards);
            }
            b = b.or_else(|| stack.tcp_accept(9000).map(|(n, _, _)| n));
            if let Some(b) = b {
                // A slow reader: the window shuts, and opens a little at
                // a time.
                let take = if now % 3 == 0 { 1000 } else { 0 };
                let count = stack.tcp_peek(b, &mut piece[..take]);
                got.extend_from_slice(&piece[..count]);
                stack.tcp_consume(b, count, now, &mut cards);
            }
            if got.len() == data.len() && b.and_then(|b| stack.tcp(b)).is_some_and(|c| c.finished()) {
                break;
            }
        }
        assert!(cards.0.is_empty(), "nothing through loopback goes to a card");
        assert!(b.and_then(|b| stack.tcp(b)).is_some_and(|c| c.finished()), "the end of the data (FIN) arrived");
        assert!(got == data, "{} of {} bytes", got.len(), data.len());
    }

    #[test]
    fn tcp_through_loopback_goes_in_long_segments() {
        through_loopback(false);
    }

    #[test]
    fn a_card_that_takes_large_segments_leaves_loopback_as_it_was() {
        // K228 step 2: `large` is the card's; to itself SEGMENTED_MAX still.
        through_loopback(true);
    }

    fn through_loopback(large: bool) {
        // K203: to itself, a segment is not held to a frame - the card's
        // limit - but as long as one a card would cut up; the bytes all
        // come, in order, whatever the reader takes at a time.
        let mut stack = Stack::new(Config { mac: OUR_MAC, address: OURS, prefix: 24, gateway: Ipv4::NONE });
        stack.set_offloads(Offloads { checksum: large, segment: large, large });
        let mut cards = Cards::default();
        assert!(stack.tcp_listen(9000));
        let a = stack.tcp_connect(40000, Ipv4([127, 0, 0, 1]), 9000, 0, &mut cards).unwrap();
        let data: Vec<u8> = (0..3_000_000u32).map(|n| (n * 7 + n / 1009) as u8).collect();
        let (mut written, mut got, mut b, mut longest) = (0, Vec::new(), None, 0);
        let mut piece = [0u8; 65536];
        for now in 0..100_000u64 {
            while let Some((frame, checked)) = stack.take_looped_checked() {
                longest = longest.max(frame.len());
                stack.receive_checked(&frame, checked, now, &mut cards);
            }
            stack.tick(now, &mut cards, &mut |_| {});
            written += stack.tcp_write(a, &data[written..], now, &mut cards);
            if written == data.len() {
                stack.tcp_shutdown(a, now, &mut cards);
            }
            b = b.or_else(|| stack.tcp_accept(9000).map(|(n, _, _)| n));
            if let Some(b) = b {
                // Now all of it, now an odd few bytes.
                let take = if now % 2 == 0 { piece.len() } else { 777 };
                let count = stack.tcp_peek(b, &mut piece[..take]);
                got.extend_from_slice(&piece[..count]);
                stack.tcp_consume(b, count, now, &mut cards);
            }
            if got.len() == data.len() && b.and_then(|b| stack.tcp(b)).is_some_and(|c| c.finished()) {
                break;
            }
        }
        assert!(cards.0.is_empty(), "nothing through loopback goes to a card");
        assert!(longest > FRAME_MAX, "segments to itself were cut to a frame (the longest {longest})");
        assert!(longest <= SEGMENTED_MAX, "a segment longer than the stack's own most ({longest})");
        assert!(b.and_then(|b| stack.tcp(b)).is_some_and(|c| c.finished()), "the end of the data (FIN) arrived");
        assert!(got == data, "{} of {} bytes", got.len(), data.len());
    }

    // K203 step 2: connections on several shards, one thread serving them.

    fn sharded(shards: usize, secret: u8) -> Stack {
        let mut stack = Stack::with_shards(Config { mac: OUR_MAC, address: OURS, prefix: 24, gateway: GATEWAY }, shards);
        stack.seed([secret; SECRET]);
        stack
    }

    /// Everything waiting on loopback taken in, and the clock.
    fn settle(stack: &mut Stack, now: u64, cards: &mut Cards) {
        while let Some((frame, checked)) = stack.take_looped_checked() {
            stack.receive_checked(&frame, checked, now, cards);
        }
        stack.tick(now, cards, &mut |_| {});
    }

    /// Connection `n` is on the shard its ends hash to, and where its
    /// number says.
    fn on_its_shard(stack: &Stack, n: usize) -> bool {
        let slot = stack.slot(n).unwrap();
        stack.locate(n).map(|(s, _)| s) == Some(stack.shard_of(slot.local_port, slot.remote, slot.remote_port))
    }

    #[test]
    fn loopback_connections_closed_in_bursts_give_their_places_back() {
        // K264's test_manager: connections to itself opened and closed
        // faster than TIME-WAIT passes. Three tables' worth, within a
        // second, on one shard and on four: none refused.
        for shards in [1, 4] {
            let mut stack = sharded(shards, 0x21);
            let mut cards = Cards::default();
            assert!(stack.tcp_listen(9000));
            let to = Ip::V4(LOOPBACK);
            let mut held = Vec::new();
            for k in 0..3 * TCP_CONNECTIONS as u16 {
                let now = u64::from(k) / 4;
                let port = 20000 + k;
                let client = stack.tcp_connect(port, to, 9000, now, &mut cards).unwrap_or_else(|why| panic!("{shards} shards, connection {k}: {why:?}"));
                settle(&mut stack, now, &mut cards);
                let (server, _, _) = stack.tcp_accept(9000).unwrap();
                assert_eq!(stack.tcp(client).map(Connection::state), Some(State::Established));
                // The client closes first one time, the server the next:
                // TIME-WAIT on either end.
                let (first, second) = if k % 2 == 0 { (client, server) } else { (server, client) };
                stack.tcp_close(first, now, &mut cards);
                settle(&mut stack, now, &mut cards);
                stack.tcp_close(second, now, &mut cards);
                settle(&mut stack, now, &mut cards);
                // Both places given back; the ports held.
                assert_eq!(stack.leftovers().0, 0, "{shards} shards, connection {k}: places");
                assert!(!stack.tcp_port_free(port), "the client's port is held for TIME-WAIT");
                held.push(port);
            }
            assert!(cards.0.is_empty());
            let last = (3 * TCP_CONNECTIONS as u64) / 4;
            // The listener's port is not held: listened on again at once
            // (netbench's pairs listen on the same ports run after run).
            stack.tcp_unlisten(9000, last, &mut cards);
            assert!(stack.tcp_port_free(9000) && stack.tcp_listen(9000), "{shards} shards: the listener's port free again");
            stack.tcp_unlisten(9000, last, &mut cards);
            // Held while TIME-WAIT would last, then let go.
            assert!(stack.next_timer().is_some_and(|at| at <= crate::tcp::TIME_WAIT_MS + last));
            stack.tick(crate::tcp::TIME_WAIT_MS - 1, &mut cards, &mut |_| {});
            assert!(!stack.tcp_port_free(*held.last().unwrap()));
            stack.tick(crate::tcp::TIME_WAIT_MS + last, &mut cards, &mut |_| {});
            assert!(held.iter().all(|&port| stack.tcp_port_free(port)), "{shards} shards: every port let go");
            assert_eq!(stack.leftovers(), (0, 0, 0, 0));
            assert_eq!(stack.next_timer(), None);
        }
    }

    #[test]
    fn a_fin_asked_again_after_the_place_was_given_back_is_acknowledged() {
        // k203-threads-2's review: the LAST-ACK end's FIN asked again
        // (its ACK lost) found no connection and was refused with a RST,
        // counted as "no such connection". Answered as TIME-WAIT would.
        let mut stack = sharded(1, 0x26);
        let mut cards = Cards::default();
        assert!(stack.tcp_listen(9000));
        let to = Ip::V4(LOOPBACK);
        let port = 30001;
        let client = stack.tcp_connect(port, to, 9000, 0, &mut cards).unwrap();
        settle(&mut stack, 0, &mut cards);
        let (server, _, _) = stack.tcp_accept(9000).unwrap();
        stack.tcp_close(client, 0, &mut cards);
        settle(&mut stack, 0, &mut cards);
        stack.tcp_close(server, 0, &mut cards);
        settle(&mut stack, 0, &mut cards);
        assert_eq!(stack.leftovers().0, 0, "the client's TIME-WAIT given back its place");
        // The server's FIN again, as a looped frame.
        let fin = |flags: u8| {
            let described = tcp::Segment { source_port: 9000, destination_port: port, sequence: 5000, acknowledgment: 7000, flags, window: 8000, mss: None, options: tcp::Options::NONE, payload: &[] };
            let mut bytes = vec![0u8; 20];
            tcp::write(&mut bytes, LOOPBACK, LOOPBACK, &described, 0);
            ip_frame(OUR_MAC, LOOPBACK, LOOPBACK, ipv4::PROTOCOL_TCP, &bytes)
        };
        let refused = stack.counters().refused;
        assert!(stack.common.looped.push(0, fin(tcp::FIN | tcp::ACK), false));
        let (frame, checked) = stack.take_looped_checked().unwrap();
        stack.receive_checked(&frame, checked, 1, &mut cards);
        assert_eq!(stack.counters().refused, refused, "not refused");
        let (answer, _) = stack.take_looped_checked().expect("an answer");
        let (header, payload) = ipv4::parse(ethernet::parse(&answer).unwrap().payload).unwrap();
        let segment = tcp::parse(header.source, header.destination, payload).unwrap();
        assert_eq!((segment.source_port, segment.destination_port), (port, 9000));
        assert_eq!(segment.flags, tcp::ACK, "an ACK, not a RST");
        assert_eq!((segment.sequence, segment.acknowledgment), (7000, 5001), "all of the FIN acknowledged");
        // Once the port is let go, refused as any other.
        stack.tick(crate::tcp::TIME_WAIT_MS, &mut cards, &mut |_| {});
        assert!(stack.common.looped.push(0, fin(tcp::FIN | tcp::ACK), false));
        let (frame, checked) = stack.take_looped_checked().unwrap();
        stack.receive_checked(&frame, checked, crate::tcp::TIME_WAIT_MS, &mut cards);
        assert_eq!(stack.counters().refused, refused + 1, "no TIME-WAIT any more: a RST");
    }

    #[test]
    fn past_the_ports_a_shard_holds_a_time_wait_keeps_its_place() {
        let mut stack = sharded(1, 0x23);
        let mut cards = Cards::default();
        assert!(stack.tcp_listen(9000));
        let to = Ip::V4(LOOPBACK);
        let apart = HELD_PORTS_MAX;
        for k in 0..apart as u16 + 5 {
            let client = stack.tcp_connect(10000 + k, to, 9000, 0, &mut cards).unwrap();
            settle(&mut stack, 0, &mut cards);
            let (server, _, _) = stack.tcp_accept(9000).unwrap();
            stack.tcp_close(client, 0, &mut cards);
            settle(&mut stack, 0, &mut cards);
            stack.tcp_close(server, 0, &mut cards);
            settle(&mut stack, 0, &mut cards);
        }
        // HELD_PORTS_MAX ports held, one a TIME-WAIT; the five after
        // them in their places, as before.
        assert_eq!(stack.shards[0].as_ref().unwrap().held_ports.len(), HELD_PORTS_MAX);
        assert_eq!(stack.leftovers().0, 5);
        assert!((0..5).all(|k| stack.slot(k).is_some_and(|slot| slot.connection.state() == State::TimeWait)));
        stack.tick(crate::tcp::TIME_WAIT_MS, &mut cards, &mut |_| {});
        assert_eq!(stack.leftovers(), (0, 0, 0, 0));
    }

    #[test]
    fn the_ports_held_for_time_waits_are_counted_for_the_machine_not_a_shard() {
        // Four shards: HELD_PORTS_MAX for them all (k203-threads-2's
        // review: 4096 a shard held all 16384 of the dynamic ports).
        let mut stack = sharded(4, 0x24);
        let mut cards = Cards::default();
        assert!(stack.tcp_listen(9000));
        let to = Ip::V4(LOOPBACK);
        let mut next = EPHEMERAL_FIRST;
        // Until the machine's cap is met, and five connections past it
        // (each closed from both ends at once: two TIME-WAITs).
        let mut past = 0;
        for k in 0.. {
            if stack.common.held.load(Ordering::Relaxed) >= HELD_PORTS_MAX {
                past += 1;
                if past > 5 {
                    break;
                }
            }
            let port = stack.free_tcp_port(&mut next).unwrap();
            let client = stack.tcp_connect(port, to, 9000, 0, &mut cards).unwrap_or_else(|e| panic!("connect {k}: {e:?}, held {}", stack.common.held.load(Ordering::Relaxed)));
            settle(&mut stack, 0, &mut cards);
            let (server, _, _) = stack.tcp_accept(9000).unwrap();
            stack.tcp_close(client, 0, &mut cards);
            stack.tcp_close(server, 0, &mut cards);
            settle(&mut stack, 0, &mut cards);
        }
        let held: usize = (0..4).map(|s| stack.shards[s].as_ref().unwrap().held_ports.len()).sum();
        assert_eq!(held, HELD_PORTS_MAX, "the machine's cap, across its shards");
        assert_eq!(stack.common.held.load(Ordering::Relaxed), HELD_PORTS_MAX);
        assert!(stack.free_tcp_port(&mut next).is_some(), "ports left for the next connect");
        stack.tick(crate::tcp::TIME_WAIT_MS, &mut cards, &mut |_| {});
        assert_eq!(stack.common.held.load(Ordering::Relaxed), 0, "given back with their ports");
    }

    #[test]
    fn the_free_port_scan_ends_when_every_port_is_taken() {
        let stack = sharded(1, 0x25);
        {
            let mut ports = stack.common.ports.lock();
            for port in EPHEMERAL_FIRST..=u16::MAX {
                ports.insert(port, 1);
            }
        }
        let mut next = 60000;
        assert_eq!(stack.free_tcp_port(&mut next), None, "all taken: no port, and no endless loop");
        stack.unreserve_port(EPHEMERAL_FIRST + 3);
        assert_eq!(stack.free_tcp_port(&mut next), Some(EPHEMERAL_FIRST + 3), "round past 65535 to the one free");
        assert_eq!(next, EPHEMERAL_FIRST + 4);
        // A port listened on is not free either; below the range is
        // never given.
        let mut next = 1000;
        stack.reserve_port(EPHEMERAL_FIRST + 3);
        stack.unreserve_port(u16::MAX);
        assert_eq!(stack.free_tcp_port(&mut next), Some(u16::MAX));
        assert_eq!(next, EPHEMERAL_FIRST, "wrapped");
    }

    #[test]
    fn a_claimed_port_is_set_aside_at_once_and_lands_on_the_shard_asked() {
        // net-fast-4: two threads choosing ports never choose one twice.
        let stack = sharded(4, 0x26);
        let to = Ip::V4(GATEWAY);
        let (mut a, mut b) = (EPHEMERAL_FIRST, EPHEMERAL_FIRST);
        let first = stack.claim_tcp_port(Some(2), to, 80, &mut a).unwrap();
        assert!(!stack.tcp_port_free(first), "set aside with the choice");
        assert_eq!(stack.shard_of(first, to, 80), 2, "on the shard asked");
        let second = stack.claim_tcp_port(Some(2), to, 80, &mut b).unwrap();
        assert_ne!(first, second, "a second chooser from the same place passes it by");
        let mut landed = [0usize; 4];
        let mut next = EPHEMERAL_FIRST;
        for _ in 0..64 {
            let port = stack.claim_tcp_port(Some(1), to, 80, &mut next).unwrap();
            landed[stack.shard_of(port, to, 80)] += 1;
        }
        assert!(landed[1] >= 60, "nearly always on the shard asked: {landed:?}");
        stack.unreserve_port(first);
        assert!(stack.tcp_port_free(first));
        // Every port taken: None, and no endless loop; one shard, the
        // first free.
        let one = sharded(1, 0x27);
        {
            let mut ports = one.common.ports.lock();
            for port in EPHEMERAL_FIRST..=u16::MAX {
                ports.insert(port, 1);
            }
        }
        let mut next = 60000;
        assert_eq!(one.claim_tcp_port(None, to, 80, &mut next), None);
        one.unreserve_port(EPHEMERAL_FIRST + 9);
        assert_eq!(one.claim_tcp_port(None, to, 80, &mut next), Some(EPHEMERAL_FIRST + 9));
        assert!(!one.tcp_port_free(EPHEMERAL_FIRST + 9));
    }

    #[test]
    fn a_time_wait_with_another_machine_keeps_its_place() {
        let mut stack = sharded(1, 0x22);
        let mut cards = Cards::default();
        // A connection to this machine left open by its program keeps
        // its place in TIME-WAIT, as does one to another machine
        // (`a_port_that_is_listened_on_takes_connections`' peer).
        assert!(stack.tcp_listen(9000));
        let to = Ip::V4(LOOPBACK);
        let client = stack.tcp_connect(30000, to, 9000, 0, &mut cards).unwrap();
        settle(&mut stack, 0, &mut cards);
        let (server, _, _) = stack.tcp_accept(9000).unwrap();
        stack.tcp_shutdown(client, 0, &mut cards);
        settle(&mut stack, 0, &mut cards);
        stack.tcp_close(server, 0, &mut cards);
        settle(&mut stack, 0, &mut cards);
        assert_eq!(stack.tcp(client).map(Connection::state), Some(State::TimeWait));
        assert_eq!(stack.leftovers().0, 1, "the client's program still holds it");
        // Let go of in TIME-WAIT: its place given back then.
        stack.tcp_close(client, 1, &mut cards);
        assert_eq!(stack.leftovers().0, 0);
        assert!(!stack.tcp_port_free(30000));
    }

    #[test]
    fn a_frames_buffer_given_back_is_used_again_empty_and_few_are_kept() {
        let looped = Loopback::new(2);
        let mut first = looped.buffer(0);
        first.extend_from_slice(&[7; 1514]);
        let at = first.as_ptr();
        looped.give_back(0, first);
        let again = looped.buffer(0);
        assert!(again.is_empty(), "given out empty");
        assert_eq!((again.as_ptr(), again.capacity() >= 1514), (at, true), "the same buffer");
        assert_eq!(looped.buffer(1).capacity(), 0, "another queue's is its own");
        for _ in 0..SPARE_MAX + 3 {
            looped.give_back(0, alloc::vec![1; 64]);
        }
        assert_eq!(looped.queues[0].lock().spare.len(), SPARE_MAX, "no more than SPARE_MAX kept");
    }

    #[test]
    fn a_queue_takes_passed_max_card_frames_and_its_own_count() {
        let looped = Loopback::new(2);
        let card = || Item::Frame { on: 0, frame: alloc::vec![0; 60], checked: false, looped: false, own: false };
        assert_eq!((0..PASSED_MAX + 5).filter(|_| looped.put(0, card())).count(), PASSED_MAX);
        assert!(looped.put(1, card()), "the other queue's are its own");
        assert!(looped.push(0, alloc::vec![0; 60], false), "and frames sent to itself are counted apart");
        assert!(matches!(looped.pop(&|q| q == 0), Some((0, Item::Frame { looped: false, .. }))));
        assert!(looped.put(0, card()), "room again once one is taken");
        assert!(!looped.put(0, card()));
    }

    #[test]
    fn a_loopback_connections_two_ends_are_on_one_shard() {
        let mut stack = sharded(4, 0x3C);
        let mut cards = Cards::default();
        assert!(stack.tcp_listen(9000));
        let mut shards_used = [0usize; 4];
        // To 127.0.0.1, to this machine's card address and to ::1, from
        // ports chosen and from ports given: each connection's two ends
        // on one shard, the SYN on that shard's own queue.
        for (k, to) in [Ip::V4(LOOPBACK), Ip::V4(OURS), Ip::V6(Ipv6::LOOPBACK)].into_iter().enumerate() {
            for port in (41000 + 100 * k as u16)..(41020 + 100 * k as u16) {
                let n = stack.tcp_connect(port, to, 9000, 0, &mut cards).unwrap();
                let s = stack.locate(n).unwrap().0;
                assert_eq!(s, stack.shard_of(9000, stack.source_for(to), port), "port {port} to {to:?}");
                let looped = &stack.common.looped;
                assert_eq!(looped.total(), looped.len(s), "the SYN on its own shard's queue");
                settle(&mut stack, 0, &mut cards);
                let (accepted, _, _) = stack.tcp_accept(9000).unwrap();
                assert_eq!(stack.locate(accepted).unwrap().0, s, "both ends on shard {s}");
                assert!(on_its_shard(&stack, accepted) && on_its_shard(&stack, n));
                shards_used[s] += 1;
                stack.tcp_abort(n, 0, &mut cards);
                stack.tcp_abort(accepted, 0, &mut cards);
                settle(&mut stack, 0, &mut cards);
            }
        }
        // And still spread over every shard.
        assert!(shards_used.iter().all(|&count| count >= 5), "{shards_used:?}");
        assert!(cards.0.is_empty(), "nothing through loopback goes to a card");
        // The hash takes the ports in either order between two ends of
        // this machine; with another machine it is the card's (below).
        let to = Ip::V4(LOOPBACK);
        assert!((1..2000u16).all(|port| stack.shard_of(port, to, 80) == stack.shard_of(80, to, port)));
    }

    /// A connection with another machine is on the shard whose queue a
    /// card steering by RSS puts its frames in (K228, k228-rest-1): the
    /// Toeplitz hash, under the key the driver is given (`rss_key`), of
    /// the frame's source then destination, through the steering table.
    #[test]
    fn a_connection_with_another_machine_is_on_its_queues_shard() {
        let stack = sharded(4, 0x3D);
        let key = stack.rss_key();
        assert_eq!(key, sharded(4, 0x3D).rss_key(), "the same secret, the same key");
        assert_ne!(key, sharded(4, 0x3E).rss_key());
        assert_ne!(key[..32], key[8..], "not one hash twice");
        let mut counts = [0usize; 4];
        for port in 1000..3000u16 {
            for (remote, local) in [(Ip::V4(PEER), Ip::V4(OURS)), (Ip::V6(Ipv6([0x20, 1, 0xd, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2])), Ip::V6(Ipv6([0x20, 1, 0xd, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x15])))] {
                let mut input = [0u8; crate::toeplitz::INPUT_MAX];
                let bytes = |ip: &Ip| -> Vec<u8> {
                    match ip {
                        Ip::V4(v4) => v4.0.to_vec(),
                        Ip::V6(v6) => v6.0.to_vec(),
                    }
                };
                let n = crate::toeplitz::input(&bytes(&remote), &bytes(&local), port, 80, &mut input);
                let card = crate::toeplitz::queue(crate::toeplitz::hash_bits(&key, &input[..n]), 4);
                let s = stack.shard_of_ends(local, 80, remote, port);
                assert_eq!(s, card, "{remote:?}:{port}");
                counts[s] += 1;
            }
        }
        // Spread: within a quarter of even (1000 each).
        assert!(counts.iter().all(|&c| (750..1250).contains(&c)), "{counts:?}");
        // The routes' address for `shard_of`.
        assert_eq!(stack.shard_of(80, Ip::V4(PEER), 1234), stack.shard_of_ends(Ip::V4(OURS), 80, Ip::V4(PEER), 1234));
    }

    /// The shards' key is made from the secret when it is given, the
    /// same for the same secret - and is not the secret's own bytes,
    /// which are BLAKE2s's key for the first numbers.
    #[test]
    fn the_shards_key_comes_from_the_secret_and_is_not_it() {
        let (one, two) = (sharded(4, 1), sharded(4, 2));
        assert_ne!(one.keys.sip, two.keys.sip);
        assert_eq!(one.keys.sip, sharded(4, 1).keys.sip);
        assert_ne!(one.keys.sip, crate::siphash::key(&[1; 16]));
        assert_ne!(one.keys.sip, Stack::with_shards(Config { mac: OUR_MAC, address: OURS, prefix: 24, gateway: Ipv4::NONE }, 4).keys.sip, "and not the unseeded one");
    }

    /// A segment to this machine goes onto the queue of the shard of the
    /// connection at the other end. For a loopback connection that is
    /// its own (both ends hash alike: above), taken without a hash
    /// (big-net-pool-1); to another of this machine's addresses, whose
    /// answer comes from the first (127.0.0.2's from 127.0.0.1), the
    /// other end's remote is not this end's, and the hash says where.
    #[test]
    fn a_segment_to_itself_goes_to_the_other_ends_shard() {
        let mut stack = sharded(4, 0x3C);
        let mut cards = Cards::default();
        let to = Ip::V4(Ipv4([127, 0, 0, 2]));
        let source = stack.source_for(to);
        assert_ne!(source, to, "answered from another address");
        let mut crossed = 0;
        for port in 42000..42040u16 {
            let n = stack.tcp_connect(port, to, 9000, 0, &mut cards).unwrap();
            let own = stack.locate(n).unwrap().0;
            // (The other end: 127.0.0.2's port 9000, its remote the
            // address this one is answered from.)
            let theirs = stack.shard_of_ends(to, 9000, source, port);
            let looped = &stack.common.looped;
            assert_eq!((looped.total(), looped.len(theirs)), (1, 1), "the SYN from port {port} on shard {theirs}'s queue");
            crossed += usize::from(own != theirs);
            stack.tcp_abort(n, 0, &mut cards);
            settle(&mut stack, 0, &mut cards);
        }
        assert!(crossed > 0, "some cross to another shard");
    }

    #[test]
    fn a_loopback_connection_carries_much_whole_and_in_order_beside_others() {
        let mut stack = sharded(4, 0x5A);
        assert_eq!((stack.shards(), stack.places), (4, TCP_CONNECTIONS / 4));
        let mut cards = Cards::default();
        assert!(stack.tcp_listen(9000));
        // Its two ends on one shard (step 4), and its SYN on that shard's
        // own queue (K203: a shard's thread takes its own, in order).
        // (No other loopback address answers as itself: 127.0.0.2 is
        // answered from 127.0.0.1, which the connection there does not
        // take for its own - loopback never crosses shards.)
        let to = Ip::V4(Ipv4([127, 0, 0, 1]));
        let port = 40000;
        let a = stack.tcp_connect(port, to, 9000, 0, &mut cards).unwrap();
        let (ours, theirs) = (stack.locate(a).unwrap().0, stack.shard_of(9000, to, port));
        assert_eq!(ours, theirs);
        let looped = &stack.common.looped;
        assert_eq!((looped.len(theirs), looped.total()), (1, 1));
        // And eight more beside it, from ports `port_for` chose, each
        // with a little to carry.
        let mut next = 50000u16;
        let mut others = Vec::new();
        for _ in 0..8 {
            let from = stack
                .port_for(to, 9000, &mut || {
                    next += 1;
                    Some(next)
                })
                .unwrap();
            others.push(stack.tcp_connect(from, to, 9000, 0, &mut cards).unwrap());
        }
        let data: Vec<u8> = (0..3_000_000u32).map(|n| (n * 31 + n / 1009) as u8).collect();
        let small: Vec<u8> = (0..100_000u32).map(|n| (n * 7) as u8).collect();
        let (mut written, mut got) = (0, Vec::new());
        let mut others_written = [0usize; 8];
        let mut accepted: Vec<usize> = Vec::new();
        let mut others_got: Vec<Vec<u8>> = vec![Vec::new(); 9];
        let mut piece = vec![0u8; 70_000];
        let mut sizes = 12345u32;
        for now in 0..400_000u64 {
            settle(&mut stack, now, &mut cards);
            written += stack.tcp_write(a, &data[written..], now, &mut cards);
            if written == data.len() {
                stack.tcp_shutdown(a, now, &mut cards);
            }
            for (k, &n) in others.iter().enumerate() {
                others_written[k] += stack.tcp_write(n, &small[others_written[k]..], now, &mut cards);
            }
            while let Some((n, _, _)) = stack.tcp_accept(9000) {
                assert!(on_its_shard(&stack, n));
                accepted.push(n);
            }
            for (k, &n) in accepted.iter().enumerate() {
                // The reader takes any size, from 1 byte to 70,000.
                sizes = sizes.wrapping_mul(1_103_515_245).wrapping_add(12345);
                let take = 1 + (sizes >> 8) as usize % piece.len();
                let count = stack.tcp_peek(n, &mut piece[..take]);
                others_got[k].extend_from_slice(&piece[..count]);
                stack.tcp_consume(n, count, now, &mut cards);
            }
            let first = accepted.iter().position(|&n| stack.slot(n).is_some_and(|slot| slot.remote_port == port));
            if let Some(k) = first {
                got = others_got[k].clone();
            }
            let all_small = accepted.len() == 9 && accepted.iter().enumerate().all(|(k, _)| Some(k) == first || others_got[k].len() == small.len());
            if got.len() == data.len() && all_small {
                break;
            }
        }
        assert!(cards.0.is_empty(), "nothing through loopback goes to a card");
        assert!(got == data, "{} of {} bytes, whole and in order", got.len(), data.len());
        let first = accepted.iter().position(|&n| stack.slot(n).is_some_and(|slot| slot.remote_port == port)).unwrap();
        for (k, bytes) in others_got.iter().enumerate().filter(|&(k, _)| k != first) {
            assert!(*bytes == small, "connection {k}: {} of {} bytes", bytes.len(), small.len());
        }
        // Every connection on its own shard, start to end; and spread.
        for &n in others.iter().chain(&accepted).chain([&a]) {
            assert!(on_its_shard(&stack, n), "connection {n}");
        }
        assert!((0..4).filter(|&s| stack.shard_load(s) > 0).count() >= 3, "the connections are spread: {:?}", (0..4).map(|s| stack.shard_load(s)).collect::<Vec<_>>());
    }

    #[test]
    fn connections_to_a_card_on_shards_are_found_again() {
        // Through the card: each segment from the peer reaches its
        // connection's shard; one that belongs to none is refused there,
        // and counted with the rest.
        let mut stack = sharded(4, 0x33);
        let mut wire = Sink::default();
        stack.receive(&arp_frame(arp::REPLY, PEER_MAC, PEER, OUR_MAC, OURS), 0, &mut wire);
        assert!(stack.tcp_listen(80));
        let mut made = Vec::new();
        for port in 0..12u16 {
            from_peer_tcp(&mut stack, &mut wire, 0, 3000 + port, 80, 1000, 0, tcp::SYN, &[]);
            let answer = segments(&mut wire).pop().expect("a SYN-ACK");
            assert_eq!(answer.4, tcp::SYN | tcp::ACK);
            from_peer_tcp(&mut stack, &mut wire, 0, 3000 + port, 80, 1001, answer.2.wrapping_add(1), tcp::ACK, &[port as u8; 10]);
            let (n, _, _) = stack.tcp_accept(80).unwrap();
            assert!(on_its_shard(&stack, n));
            made.push(n);
        }
        for (k, &n) in made.iter().enumerate() {
            let mut out = [0u8; 20];
            assert_eq!(stack.tcp_peek(n, &mut out), 10);
            assert_eq!(out[..10], [k as u8; 10], "connection {n}'s own bytes");
        }
        let before = stack.counters().refused;
        from_peer_tcp(&mut stack, &mut wire, 0, 4999, 80, 1, 1, tcp::ACK, &[]);
        assert_eq!(stack.counters().refused, before + 1, "a shard's refusals are counted");
    }

    /// A segment from PEER, as `segment` writes it, to the stack.
    #[allow(clippy::too_many_arguments)]
    fn from_peer_tcp(stack: &mut Stack, wire: &mut Sink, now: u64, from_port: u16, to_port: u16, sequence: u32, acknowledgment: u32, flags: u8, data: &[u8]) {
        let bytes = segment(from_port, to_port, sequence, acknowledgment, flags, data);
        from_peer(stack, wire, now, &bytes);
    }

    /// A listener's backlog is the listener's, on every shard together
    /// (k228-rest-1): with four shards, TCP_BACKLOG connections wait and
    /// the next SYN is not answered - as with one (above) - and taking
    /// one makes room for one more, whichever shard it lands on.
    #[test]
    fn a_listeners_backlog_counts_every_shard() {
        let (mut stack, mut wire) = (sharded(4, 0x31), Sink::default());
        stack.receive(&arp_frame(arp::REQUEST, PEER_MAC, PEER, [0; 6], OURS), 0, &mut wire);
        wire.0.clear();
        assert!(stack.tcp_listen(7));
        let mut answered = Vec::new();
        for port in 5000..5000 + 3 * TCP_BACKLOG as u16 {
            from_peer_tcp(&mut stack, &mut wire, 0, port, 7, 100, 0, tcp::SYN, &[]);
            if let Some(answer) = segments(&mut wire).pop() {
                assert_eq!(answer.4, tcp::SYN | tcp::ACK);
                answered.push((port, answer.2));
            }
        }
        assert_eq!(answered.len(), TCP_BACKLOG, "the rest get no answer, and will ask again");
        let shards: alloc::collections::BTreeSet<usize> = answered.iter().map(|&(port, _)| stack.shard_of(7, Ip::V4(PEER), port)).collect();
        assert!(shards.len() > 1, "spread over shards: {shards:?}");
        // One made and taken: room for one more, and only one.
        let (port, number) = answered[0];
        from_peer_tcp(&mut stack, &mut wire, 0, port, 7, 101, number.wrapping_add(1), tcp::ACK, &[]);
        assert!(stack.tcp_accept(7).is_some());
        let more: Vec<u16> = (6000..6000 + TCP_BACKLOG as u16)
            .filter(|&port| {
                from_peer_tcp(&mut stack, &mut wire, 0, port, 7, 100, 0, tcp::SYN, &[]);
                !segments(&mut wire).is_empty()
            })
            .collect();
        assert_eq!(more.len(), 1, "{more:?}");
        // One that waited and ended (its peer said RST) gives its place
        // back too.
        let (port, number) = answered[1];
        from_peer_tcp(&mut stack, &mut wire, 0, port, 7, 101, number.wrapping_add(1), tcp::RST, &[]);
        let again = (7000..7000 + TCP_BACKLOG as u16).filter(|&port| {
            from_peer_tcp(&mut stack, &mut wire, 0, port, 7, 100, 0, tcp::SYN, &[]);
            !segments(&mut wire).is_empty()
        });
        assert_eq!(again.count(), 1);
        // And a port no longer listened on forgets its count.
        stack.tcp_unlisten(7, 0, &mut wire);
        assert!(stack.common.backlog.lock().is_empty(), "every waiting connection cut off, its place given back");
    }

    #[test]
    fn the_shards_share_out_connections_evenly_and_by_a_secret() {
        let stack = sharded(4, 0x77);
        let mut dice = 0x2545_F491_4F6C_DD1Du64;
        let mut roll = || {
            dice ^= dice << 13;
            dice ^= dice >> 7;
            dice ^= dice << 17;
            dice
        };
        // Random ends: within a tenth of even.
        let mut counts = [0usize; 4];
        for _ in 0..20_000 {
            let r = roll();
            let remote = Ip::V4(Ipv4([(r >> 8) as u8, (r >> 16) as u8, (r >> 24) as u8, (r >> 32) as u8]));
            counts[stack.shard_of((r >> 40) as u16, remote, r as u16)] += 1;
        }
        assert!(counts.iter().all(|&count| (4500..5500).contains(&count)), "{counts:?}");
        // One machine choosing its ports, all to one port here: no shard
        // gets much more than its share either.
        let mut flood = [0usize; 4];
        for port in 1..=4000u16 {
            flood[stack.shard_of(80, Ip::V4(PEER), port)] += 1;
        }
        assert!(flood.iter().all(|&count| (850..1150).contains(&count)), "{flood:?}");
        // Without the key the shard cannot be told: another key puts
        // about three in four elsewhere.
        let other = sharded(4, 0x78);
        let moved = (1..=4000u16).filter(|&port| stack.shard_of(80, Ip::V4(PEER), port) != other.shard_of(80, Ip::V4(PEER), port)).count();
        assert!((2700..3300).contains(&moved), "{moved} of 4000 moved");
        // One shard: always the first, and no hash.
        assert_eq!(sharded(1, 0x77).shard_of(80, Ip::V4(PEER), 1234), 0);
    }

    #[test]
    fn a_port_is_chosen_for_the_shard_with_the_fewest() {
        let mut stack = sharded(4, 0x11);
        let mut cards = Cards::default();
        let to = Ip::V4(Ipv4([127, 0, 0, 1]));
        assert!(stack.tcp_listen(9000));
        let mut next = 30000u16;
        for _ in 0..40 {
            let wanted = stack.least_loaded_shard();
            let port = stack
                .port_for(to, 9000, &mut || {
                    next += 1;
                    Some(next)
                })
                .unwrap();
            let landed = stack.shard_of(port, to, 9000);
            let n = stack.tcp_connect(port, to, 9000, 0, &mut cards).unwrap();
            assert_eq!(stack.locate(n).unwrap().0, landed);
            if landed != wanted {
                // (Possible: none of PORT_TRIES landed there.)
                assert_eq!(port, next - PORT_TRIES as u16);
            }
            settle(&mut stack, 0, &mut cards);
        }
        // The connections from here are spread evenly (the accepted ends
        // hash where they will).
        let from_here: Vec<usize> = (0..4).map(|s| stack.shards[s].as_ref().unwrap().slots.iter().flatten().filter(|slot| slot.remote_port == 9000).count()).collect();
        assert!(from_here.iter().all(|&count| (8..=12).contains(&count)), "{from_here:?}");
        // One shard: the first port, as before K203.
        let one = sharded(1, 0x11);
        let mut asked = 0;
        assert_eq!(
            one.port_for(to, 9000, &mut || {
                asked += 1;
                Some(777)
            }),
            Some(777)
        );
        assert_eq!(asked, 1);
    }

    /// Connections through loopback until `left` places are free.
    fn fill(stack: &mut Stack, left: usize, cards: &mut Cards) {
        assert!(stack.tcp_listen(9000));
        let to = Ip::V4(Ipv4([127, 0, 0, 1]));
        let mut port = 20000;
        while stack.shards[0].as_ref().unwrap().slots.iter().filter(|slot| slot.is_none()).count() > left {
            let free = stack.shards[0].as_ref().unwrap().slots.iter().filter(|slot| slot.is_none()).count();
            if free - left == 1 {
                // One place too many for a pair: a connection out instead.
                stack.tcp_connect(port, Ip::V4(PEER), 80, 0, cards).unwrap();
            } else {
                stack.tcp_connect(port, to, 9000, 0, cards).unwrap();
                settle(stack, 0, cards);
                assert!(stack.tcp_accept(9000).is_some());
            }
            port += 1;
        }
    }

    #[test]
    fn a_connection_to_itself_with_no_place_for_the_other_end_is_refused_at_once() {
        // CPython's test_manager, a connection per proxy (k264-5): the
        // last place was taken by the connection out, its SYN to this
        // machine found no place for the other end and was dropped, and
        // the program waited out the SYN's tries (31 s) for each. Now
        // the connection is refused at once (ENOBUFS).
        let mut stack = stack();
        let mut cards = Cards::default();
        fill(&mut stack, 1, &mut cards);
        let to = Ip::V4(Ipv4([127, 0, 0, 1]));
        assert_eq!(stack.tcp_connect(30000, to, 9000, 0, &mut cards), Err(Sent::NoRoom));
        // To a port nobody listens on, or to another machine, the one
        // place is enough.
        let n = stack.tcp_connect(30001, Ip::V4(PEER), 80, 0, &mut cards).unwrap();
        stack.tcp_abort(n, 0, &mut cards);
        // With two places: made, both ends.
        let mut stack = self::stack();
        fill(&mut stack, 2, &mut cards);
        let n = stack.tcp_connect(30000, to, 9000, 0, &mut cards).unwrap();
        settle(&mut stack, 0, &mut cards);
        assert_eq!(stack.tcp(n).map(|c| c.state()), Some(State::Established));
        assert!(stack.tcp_accept(9000).is_some());
    }

    #[test]
    fn two_connections_to_itself_do_not_count_one_free_place_twice() {
        // netstress64-test (k203-threads-1, bug 5): the shard's thread
        // takes several connects at once before it serves its queue, so
        // each saw the places free that the SYN of the one before had not
        // taken yet - and the last SYN found none and was refused, to a
        // port that was listened on. With three places: the first is
        // made, the second hears NoRoom at once (and may ask again); so
        // does a connection to another machine, which would take the
        // place owed to the first one's SYN.
        let mut stack = stack();
        let mut cards = Cards::default();
        fill(&mut stack, 3, &mut cards);
        let to = Ip::V4(Ipv4([127, 0, 0, 1]));
        let n = stack.tcp_connect(30000, to, 9000, 0, &mut cards).unwrap();
        assert_eq!(stack.tcp_connect(30001, to, 9000, 0, &mut cards), Err(Sent::NoRoom));
        settle(&mut stack, 0, &mut cards);
        assert_eq!(stack.tcp(n).map(|c| c.state()), Some(State::Established));
        // The promise kept: nothing owed any more.
        assert_eq!(stack.common.promised[0].load(Ordering::Relaxed), 0);
        // With two places: the connection to itself takes one and is owed
        // the other, which a connection to another machine may not take.
        let mut stack = self::stack();
        fill(&mut stack, 2, &mut cards);
        let n = stack.tcp_connect(30000, to, 9000, 0, &mut cards).unwrap();
        assert_eq!(stack.tcp_connect(30002, Ip::V4(PEER), 80, 0, &mut cards), Err(Sent::NoRoom));
        settle(&mut stack, 0, &mut cards);
        assert_eq!(stack.tcp(n).map(|c| c.state()), Some(State::Established));
        assert_eq!(stack.common.promised[0].load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_syn_from_itself_that_finds_no_place_is_refused() {
        // The port listened on only after the connection began (so its
        // place was not kept), and the table full by the time its SYN
        // arrives: refused with a RST, not dropped - the program hears
        // ECONNREFUSED now, not after 31 s.
        let mut stack = stack();
        let mut cards = Cards::default();
        fill(&mut stack, 1, &mut cards);
        let to = Ip::V4(Ipv4([127, 0, 0, 1]));
        let n = stack.tcp_connect(30000, to, 9100, 0, &mut cards).unwrap();
        assert!(stack.tcp_listen(9100));
        let refused = stack.counters().refused;
        settle(&mut stack, 0, &mut cards);
        let connection = stack.tcp(n).unwrap();
        assert_eq!((connection.state(), connection.failure()), (State::Closed, Some(crate::tcp::Failure::Refused)));
        assert_eq!(stack.counters().refused, refused + 1);
        // From another machine, as before: nothing said, it asks again.
        let mut stack = self::stack();
        let mut wire = Sink::default();
        fill(&mut stack, 0, &mut cards);
        stack.receive(&arp_frame(arp::REPLY, PEER_MAC, PEER, OUR_MAC, OURS), 0, &mut wire);
        from_peer_tcp(&mut stack, &mut wire, 0, 3000, 9000, 1000, 0, tcp::SYN, &[]);
        assert!(segments(&mut wire).is_empty(), "no answer: the peer will ask again");
    }

    #[test]
    fn frames_to_itself_are_taken_in_the_order_sent_whichever_queue() {
        // A datagram (the control path's queue), a SYN (its shard's), a
        // datagram: taken in that order, with one shard or four.
        for shards in [1, 4] {
            let mut stack = sharded(shards, 0x21);
            let mut cards = Cards::default();
            assert!(stack.tcp_listen(9000));
            let to = Ipv4([127, 0, 0, 1]);
            assert_eq!(stack.send_udp(5000, to, 6000, b"one", 0, &mut cards), Sent::Sent);
            stack.tcp_connect(40000, to, 9000, 0, &mut cards).unwrap();
            assert_eq!(stack.send_udp(5000, to, 6000, b"two", 0, &mut cards), Sent::Sent);
            let mut kinds = Vec::new();
            while let Some(frame) = stack.take_looped() {
                kinds.push(frame[IP_AT + 9]);
            }
            assert_eq!(kinds, [ipv4::PROTOCOL_UDP, ipv4::PROTOCOL_TCP, ipv4::PROTOCOL_UDP], "{shards} shards");
        }
    }

    #[test]
    fn no_more_than_looped_max_wait_on_all_the_queues() {
        let mut stack = sharded(4, 0x22);
        let mut cards = Cards::default();
        assert!(stack.tcp_listen(9000));
        let to = Ipv4([127, 0, 0, 1]);
        stack.tcp_connect(40000, to, 9000, 0, &mut cards).unwrap();
        let sent = (0..LOOPED_MAX + 10).filter(|_| stack.send_udp(5000, to, 6000, b"x", 0, &mut cards) == Sent::Sent).count();
        assert_eq!(sent, LOOPED_MAX - 1, "the SYN's place counts");
        assert_eq!(stack.counters().undelivered, 11);
        let mut taken = 0;
        while stack.take_looped().is_some() {
            taken += 1;
        }
        assert_eq!(taken, LOOPED_MAX);
        assert!(!stack.has_looped());
        // The refused ones took no place: all LOOPED_MAX are free again.
        let sent = (0..LOOPED_MAX + 10).filter(|_| stack.send_udp(5000, to, 6000, b"x", 0, &mut cards) == Sent::Sent).count();
        assert_eq!(sent, LOOPED_MAX);
    }

    #[test]
    fn an_icmp_error_reaches_a_connection_on_any_shard() {
        let (mut stack, mut wire) = (sharded(4, 0x23), Sink::default());
        stack.receive(&arp_frame(arp::REQUEST, PEER_MAC, PEER, [0; 6], OURS), 0, &mut wire);
        wire.0.clear();
        for s in 1..4 {
            let port = (49152..60000).find(|&port| stack.tcp_port_free(port) && stack.shard_of(port, Ip::V4(PEER), 80) == s).unwrap();
            let n = stack.tcp_connect(port, PEER, 80, 0, &mut wire).unwrap();
            assert_eq!(stack.locate(n).unwrap().0, s);
            let syn = wire.0.pop().unwrap();
            assert_eq!(stack.receive(&icmp_error_about(&syn, icmp::UNREACHABLE, icmp::CODE_PORT), 0, &mut wire), Received::Handled);
            assert_eq!(stack.tcp(n).and_then(|connection| connection.failure()), Some(crate::tcp::Failure::Refused), "shard {s}");
        }
    }

    /// Connections from the peer's ports `ports` to port 80 here, made
    /// and accepted: their numbers and where this side's numbering
    /// starts.
    fn from_peer_made(stack: &mut Stack, wire: &mut Sink, ports: core::ops::Range<u16>) -> Vec<(usize, u32)> {
        assert!(stack.tcp_listen(80));
        let mut made = Vec::new();
        for port in ports {
            from_peer_tcp(stack, wire, 0, port, 80, 1000, 0, tcp::SYN, &[]);
            let answer = segments(wire).pop().expect("a SYN-ACK");
            from_peer_tcp(stack, wire, 0, port, 80, 1001, answer.2.wrapping_add(1), tcp::ACK, &[]);
            let (n, _, _) = stack.tcp_accept(80).unwrap();
            made.push((n, answer.2.wrapping_add(1)));
        }
        made
    }

    #[test]
    fn a_batch_ends_on_every_shard() {
        let (mut stack, mut wire) = (sharded(4, 0x24), Sink::default());
        stack.receive(&arp_frame(arp::REQUEST, PEER_MAC, PEER, [0; 6], OURS), 0, &mut wire);
        wire.0.clear();
        let made = from_peer_made(&mut stack, &mut wire, 3000..3012);
        assert!((0..4).all(|s| stack.shard_load(s) > 0), "{:?}", (0..4).map(|s| stack.shard_load(s)).collect::<Vec<_>>());
        wire.0.clear();
        stack.begin_batch();
        for (k, &(_, ours)) in made.iter().enumerate() {
            from_peer_tcp(&mut stack, &mut wire, 0, 3000 + k as u16, 80, 1001, ours, tcp::ACK, b"hello");
        }
        assert!(segments(&mut wire).is_empty(), "held back for the batch's end");
        stack.end_of_batch(0, &mut wire);
        let mut answered: Vec<u16> = segments(&mut wire).iter().filter(|segment| segment.3 == 1006).map(|segment| segment.1).collect();
        answered.sort_unstable();
        assert_eq!(answered, (3000..3012).collect::<Vec<_>>(), "every connection answered, on whichever shard");
    }

    #[test]
    fn every_shard_keeps_its_own_time() {
        // SYNs nobody answered, on every shard: each sent again when its
        // time comes.
        let (mut stack, mut wire) = (sharded(4, 0x25), Sink::default());
        stack.receive(&arp_frame(arp::REQUEST, PEER_MAC, PEER, [0; 6], OURS), 0, &mut wire);
        let mut ports = Vec::new();
        for s in 0..4 {
            let port = (49152..60000).find(|&port| stack.shard_of(port, Ip::V4(PEER), 80) == s).unwrap();
            stack.tcp_connect(port, PEER, 80, 0, &mut wire).unwrap();
            ports.push(port);
        }
        wire.0.clear();
        stack.tick(crate::tcp::RTO_FIRST_MS + 1, &mut wire, &mut |_| {});
        let mut again: Vec<u16> = segments(&mut wire).iter().filter(|segment| segment.4 == tcp::SYN).map(|segment| segment.0).collect();
        again.sort_unstable();
        ports.sort_unstable();
        assert_eq!(again, ports);
    }

    // K305: the firewall inside the stack.

    fn walled(config: crate::firewall::Config) -> (Stack, Sink) {
        let (mut stack, wire) = with_peer();
        stack.set_firewall(config).unwrap();
        (stack, wire)
    }

    fn rule(words: &str) -> crate::firewall::Rule {
        crate::firewall::text::parse_rule(&words.split(' ').collect::<Vec<_>>()).unwrap()
    }

    #[test]
    fn the_firewall_keeps_out_what_nobody_asked_for() {
        use crate::firewall::{Config, TCP, UDP};
        let (mut stack, mut wire) = walled(Config::default_config());
        let syn = |port: u16| ip_frame(PEER_MAC, PEER, OURS, ipv4::PROTOCOL_TCP, &segment(port, 7, 100, 0, tcp::SYN, &[]));
        // Port 7 listened on through "net": its SYN dropped, unanswered.
        assert!(stack.tcp_listen(7));
        stack.set_opened(TCP, 7, false, true);
        assert_eq!(stack.receive(&syn(4000), 0, &mut wire), Received::Dropped(Why::Filtered));
        assert!(wire.0.is_empty(), "not even a RST");
        // A datagram nobody asked for, a segment of no connection: the
        // same, no "unreachable", no RST.
        let datagram = ip_frame(PEER_MAC, PEER, OURS, ipv4::PROTOCOL_UDP, &datagram(PEER, OURS, 5000, 9, b"hi"));
        assert_eq!(stack.receive(&datagram, 0, &mut wire), Received::Dropped(Why::Filtered));
        assert_eq!(stack.receive(&ip_frame(PEER_MAC, PEER, OURS, ipv4::PROTOCOL_TCP, &segment(4001, 7, 5, 9, tcp::ACK, &[])), 0, &mut wire), Received::Dropped(Why::Filtered));
        assert!(wire.0.is_empty());
        // Through "net.admin": let in, and the connection made.
        stack.set_opened(TCP, 7, false, false);
        stack.set_opened(TCP, 7, true, true);
        accepted(&mut stack, &mut wire, 4002);
        // A rule opens a port for "net"; reject answers a RST.
        stack.set_opened(TCP, 7, true, false);
        stack.set_opened(TCP, 7, false, true);
        let mut config = Config::default_config();
        config.rules.insert(0, rule("in accept tcp port 7"));
        config.rules.push(rule("in reject tcp port 9"));
        config.rules.push(rule("in reject udp port 9"));
        stack.set_firewall(config).unwrap();
        accepted(&mut stack, &mut wire, 4003);
        let refused = ip_frame(PEER_MAC, PEER, OURS, ipv4::PROTOCOL_TCP, &segment(4004, 9, 100, 0, tcp::SYN, &[]));
        assert_eq!(stack.receive(&refused, 2, &mut wire), Received::Dropped(Why::Filtered));
        let answer = segments(&mut wire);
        assert_eq!(answer.len(), 1);
        assert_eq!(answer[0].4, tcp::RST | tcp::ACK);
        assert_eq!(stack.receive(&datagram, 2, &mut wire), Received::Dropped(Why::Filtered));
        let sent = wire.0.pop().unwrap();
        let (_, header, payload) = read(&sent);
        assert_eq!((header.protocol, payload[0]), (ipv4::PROTOCOL_ICMP, icmp::UNREACHABLE));
        // From a card, claiming this machine or loopback: never.
        for (source, destination) in [(OURS, OURS), (Ipv4([127, 0, 0, 1]), OURS), (PEER, Ipv4([127, 0, 0, 1]))] {
            let spoofed = ip_frame(PEER_MAC, source, destination, ipv4::PROTOCOL_UDP, &datagram_of(source, destination));
            assert_eq!(stack.receive(&spoofed, 3, &mut wire), Received::Dropped(Why::Filtered), "{source} > {destination}");
        }
        let _ = UDP;
        assert!(stack.counters().filtered >= 8);
        assert!(stack.firewall_counts().new_in >= 2);
    }

    fn datagram_of(from: Ipv4, to: Ipv4) -> Vec<u8> {
        datagram(from, to, 5000, 9, b"hi")
    }

    #[test]
    fn the_firewall_lets_answers_in_and_blocks_out() {
        use crate::firewall::Config;
        let mut config = Config::default_config();
        config.rules.push(rule("out drop tcp port 443"));
        config.rules.push(rule("out reject udp to 10.0.2.7 port 53"));
        let (mut stack, mut wire) = walled(config);
        // Out, and the answer in.
        let n = stack.tcp_connect(5000, PEER, 80, 0, &mut wire).unwrap();
        let syn = segments(&mut wire);
        assert_eq!(syn[0].4, tcp::SYN);
        from_peer(&mut stack, &mut wire, 1, &segment(80, 5000, 900, syn[0].2.wrapping_add(1), tcp::SYN | tcp::ACK, &[]));
        assert_eq!(stack.tcp(n).map(|c| c.state()), Some(State::Established));
        // Blocked out: at once, nothing on the wire.
        wire.0.clear();
        assert_eq!(stack.tcp_connect(5001, PEER, 443, 2, &mut wire), Err(Sent::NoRoute));
        assert_eq!(stack.send_udp(5002, PEER, 53, b"question", 2, &mut wire), Sent::NoRoute);
        assert!(wire.0.is_empty());
        // Another port: out.
        assert_eq!(stack.send_udp(5002, PEER, 54, b"question", 2, &mut wire), Sent::Sent);
        assert_eq!(stack.firewall().unwrap().1[2..], [1, 1]);
    }

    #[test]
    fn a_connection_that_fails_ends_its_flow_before_its_program_lets_go() {
        // The sixth code review: a connection the stack gave up (here:
        // never acknowledged) ends its firewall flow as it closes, not
        // when its program lets the socket go - which may be never.
        let (mut stack, mut wire) = walled(crate::firewall::Config::default_config());
        let n = stack.tcp_connect(5000, PEER, 80, 0, &mut wire).unwrap();
        let syn = segments(&mut wire);
        from_peer(&mut stack, &mut wire, 1, &segment(80, 5000, 900, syn[0].2.wrapping_add(1), tcp::SYN | tcp::ACK, &[]));
        assert_eq!(stack.tcp(n).map(|c| c.state()), Some(State::Established));
        assert_eq!(stack.tcp_write(n, b"hello", 2, &mut wire), 5);
        let mut now = 2;
        while stack.tcp(n).is_some_and(|c| c.state() != State::Closed) && now < 3_600_000 {
            now += 1000;
            stack.tick(now, &mut wire, &mut |_| {});
            wire.0.clear();
        }
        assert_eq!(stack.tcp(n).and_then(|c| c.failure()), Some(crate::tcp::Failure::TimedOut));
        let flows = stack.firewall_flows(0, 10, now).0;
        assert_eq!(flows.len(), 1);
        assert_eq!(flows[0].state_name(), "closed", "the program still holds the socket");
    }

    #[test]
    fn this_machine_to_itself_is_never_judged_but_its_pieces_from_a_card_are() {
        let closed = crate::firewall::Config::closed();
        let (mut stack, mut wire) = walled(closed);
        assert!(stack.tcp_listen(80));
        let client = stack.tcp_connect(5000, OURS, 80, 1, &mut wire).unwrap();
        for now in 1..4 {
            while let Some(looped) = stack.take_looped_from() {
                let _ = stack.receive_looped(&looped, now, &mut wire);
            }
        }
        assert!(stack.tcp_accept(80).is_some(), "to itself, whatever the rules");
        assert_eq!(stack.tcp(client).map(|c| c.state()), Some(State::Established));
        // A datagram from the peer in two pieces, to a port nobody opened:
        // put together, then judged as the card's - dropped.
        let whole = datagram(PEER, OURS, 5000, 9, &[7; 24]);
        for (offset, more) in [(0usize, true), (16, false)] {
            let piece = &whole[offset..(offset + 16).min(whole.len())];
            let mut frame = ip_frame(PEER_MAC, PEER, OURS, ipv4::PROTOCOL_UDP, piece);
            let flags = ((offset / 8) as u16) | if more { 0x2000 } else { 0 };
            frame[20..22].copy_from_slice(&flags.to_be_bytes());
            frame[24..26].copy_from_slice(&[0, 0]);
            let sum = crate::checksum::of(&frame[14..34]);
            frame[24..26].copy_from_slice(&sum.to_be_bytes());
            let _ = stack.receive(&frame, 5, &mut wire);
        }
        let looped = stack.take_looped_from().expect("put together");
        assert!(!looped.own);
        assert_eq!(stack.receive_looped(&looped, 5, &mut wire), Received::Dropped(Why::Filtered));
    }

    #[test]
    fn the_firewall_lets_dhcp_answer_before_there_is_an_address() {
        // K305: DHCP's DISCOVER, from 0.0.0.0 to everyone, and its answer
        // from the server let in; a datagram to port 68 from anyone else later is not.
        let mut stack = Stack::new(Config { mac: OUR_MAC, address: Ipv4::NONE, prefix: 0, gateway: Ipv4::NONE });
        stack.set_firewall(crate::firewall::Config::default_config()).unwrap();
        let mut wire = Sink::default();
        assert_eq!(stack.send_udp_on(0, 68, Ipv4::BROADCAST, 67, b"discover", 0, &mut wire), Sent::Sent);
        // (To everyone: a unicast offer to an address not yet this
        // machine's is not taken by the stack either way - NotForUs.)
        for to in [Ipv4::BROADCAST] {
            let mut frame = ip_frame(GATEWAY_MAC, GATEWAY, to, ipv4::PROTOCOL_UDP, &datagram(GATEWAY, to, 67, 68, b"offer"));
            if to == Ipv4::BROADCAST {
                frame[..6].copy_from_slice(&EVERYONE);
            }
            let got = stack.receive(&frame, 1, &mut wire);
            assert!(matches!(got, Received::Udp { to_port: 68, .. }), "to {to}: {got:?}");
        }
        stack.set_config(Config { mac: OUR_MAC, address: OURS, prefix: 24, gateway: GATEWAY });
        let far = ip_frame(GATEWAY_MAC, FAR, OURS, ipv4::PROTOCOL_UDP, &datagram(FAR, OURS, 67, 68, b"offer"));
        assert_eq!(stack.receive(&far, 2, &mut wire), Received::Dropped(Why::Filtered));
    }

    #[test]
    fn the_firewall_lets_dhcp_renew_and_rebind() {
        // K305 with dhcp-renew-1's three cases. RENEWING: a unicast
        // REQUEST from the bound address to the server, its ACK back
        // unicast 67 > 68 - an ordinary flow out, whatever the server's
        // network. REBINDING and INIT-REBOOT: a REQUEST to everyone, the
        // answer from a server (or the relay that carries it, whose
        // address is on this network) let in by the group flow.
        let (mut stack, mut wire) = walled(crate::firewall::Config::default_config());
        // A server off this network, reached through the router.
        assert!(matches!(stack.send_udp(68, FAR, 67, b"renew", 0, &mut wire), Sent::Sent | Sent::Waiting));
        let ack = ip_frame(GATEWAY_MAC, FAR, OURS, ipv4::PROTOCOL_UDP, &datagram(FAR, OURS, 67, 68, b"ack"));
        let got = stack.receive(&ack, 1, &mut wire);
        assert!(matches!(got, Received::Udp { to_port: 68, .. }), "renewal's ACK: {got:?}");
        // An answer from the same server to another port of ours: not.
        let other = ip_frame(GATEWAY_MAC, FAR, OURS, ipv4::PROTOCOL_UDP, &datagram(FAR, OURS, 67, 69, b"ack"));
        assert_eq!(stack.receive(&other, 1, &mut wire), Received::Dropped(Why::Filtered));
        // Rebinding: to everyone; the ACK from the relay on this network,
        // to the address (unicast) and to everyone.
        assert_eq!(stack.send_udp_on(0, 68, Ipv4::BROADCAST, 67, b"rebind", 2, &mut wire), Sent::Sent);
        for to in [OURS, Ipv4::BROADCAST] {
            let mut frame = ip_frame(PEER_MAC, PEER, to, ipv4::PROTOCOL_UDP, &datagram(PEER, to, 67, 68, b"ack"));
            if to == Ipv4::BROADCAST {
                frame[..6].copy_from_slice(&EVERYONE);
            }
            let got = stack.receive(&frame, 3, &mut wire);
            assert!(matches!(got, Received::Udp { to_port: 68, .. }), "rebinding's ACK to {to}: {got:?}");
        }
        // But from off this network, to a broadcast REQUEST: not (S3).
        let far = ip_frame(GATEWAY_MAC, Ipv4([93, 184, 216, 35]), OURS, ipv4::PROTOCOL_UDP, &datagram(Ipv4([93, 184, 216, 35]), OURS, 67, 68, b"ack"));
        assert_eq!(stack.receive(&far, 3, &mut wire), Received::Dropped(Why::Filtered));
    }

    /// K305's cost per packet, measured on the host (run by hand:
    /// `cargo test --release --lib firewall_cost -- --ignored
    /// --nocapture`): 20 000 segments of 1000 bytes in order, into one
    /// connection, each taken by its program - with the firewall off,
    /// and on with the built-in rules (each segment matched against its
    /// flow). The best of five runs of each.
    #[test]
    #[ignore]
    fn firewall_cost() {
        const SEGMENTS: usize = 20_000;
        let run = |walled: bool| -> f64 {
            let (mut stack, mut wire) = with_peer();
            if walled {
                stack.set_firewall(crate::firewall::Config::default_config()).unwrap();
                stack.set_opened(crate::firewall::TCP, 7, true, true);
            }
            assert!(stack.tcp_listen(7));
            let (n, first) = accepted(&mut stack, &mut wire, 4002);
            let frames: Vec<Vec<u8>> = (0..SEGMENTS)
                .map(|k| ip_frame(PEER_MAC, PEER, OURS, ipv4::PROTOCOL_TCP, &segment(4002, 7, 101 + (k * 1000) as u32, first.wrapping_add(1), tcp::ACK, &[7u8; 1000])))
                .collect();
            let started = std::time::Instant::now();
            for frame in &frames {
                stack.receive(frame, 1, &mut wire);
                stack.tcp_consume(n, 1000, 1, &mut wire);
                wire.0.clear();
            }
            started.elapsed().as_nanos() as f64 / SEGMENTS as f64
        };
        let best = |walled: bool| (0..5).map(|_| run(walled)).fold(f64::MAX, f64::min);
        let (off, on) = (best(false), best(true));
        std::println!("firewall_cost: {off:.0} ns a segment off, {on:.0} ns on: {:+.0} ns ({:+.1}%)", on - off, (on - off) / off * 100.0);
    }

    #[test]
    fn a_large_datagram_to_itself_passes_the_firewall() {
        // K305 (the code review, 1): a datagram to itself too long for a
        // frame goes in pieces; put together, it is still this machine's
        // own - never judged, never taken for a forgery.
        let (mut stack, mut wire) = walled(crate::firewall::Config::default_config());
        let payload = [5u8; 3000];
        for to in [LOOPBACK, OURS] {
            assert_eq!(stack.send_udp(4000, to, 4001, &payload, 0, &mut wire), Sent::Sent);
            let mut got = Vec::new();
            for _ in 0..8 {
                while let Some(looped) = stack.take_looped_from() {
                    if let Received::Udp { to_port, payload, .. } = stack.receive_looped(&looped, 1, &mut wire) {
                        got.push((to_port, payload.len()));
                    }
                }
            }
            assert_eq!(got, vec![(4001, 3000)], "to {to}");
        }
    }

    #[test]
    fn an_icmp_error_from_127_is_judged_not_dropped() {
        // K305, found by ip64-test: QEMU's own network answers a datagram
        // to a closed port of the host's with "port unreachable" from
        // 127.0.0.1. Let in when it quotes this machine's datagram; a
        // ping from 127.0.0.1 off the wire is still a forgery.
        let (mut stack, mut wire) = walled(crate::firewall::Config::default_config());
        assert!(matches!(stack.send_udp(49153, GATEWAY, 58409, b"anyone", 0, &mut wire), Sent::Sent | Sent::Waiting));
        let sent = datagram(OURS, GATEWAY, 49153, 58409, b"anyone");
        let mut quoted = vec![0u8; 20 + sent.len()];
        quoted[20..].copy_from_slice(&sent);
        ipv4::write(&mut quoted, ipv4::PROTOCOL_UDP, OURS, GATEWAY, 64, sent.len());
        let error = ip_frame(GATEWAY_MAC, LOOPBACK, OURS, ipv4::PROTOCOL_ICMP, &{
            let mut message = vec![0u8; 8 + quoted.len()];
            message[8..].copy_from_slice(&quoted);
            icmp::write(&mut message, icmp::UNREACHABLE, icmp::CODE_PORT, [0; 4], quoted.len());
            message
        });
        assert_ne!(stack.receive(&error, 1, &mut wire), Received::Dropped(Why::Filtered));
        assert_eq!(stack.counters().icmp_errors, 1);
        let ping = ip_frame(GATEWAY_MAC, LOOPBACK, OURS, ipv4::PROTOCOL_ICMP, &echo(icmp::ECHO_REQUEST, 1, 1, b"hi"));
        assert_eq!(stack.receive(&ping, 1, &mut wire), Received::Dropped(Why::Filtered));
    }
}
