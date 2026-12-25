//! The stack as it was before K203's split (k203-split-1), kept for this
//! step only: `split_check` runs scenarios through both and compares
//! them frame for frame. Not built outside the tests; to be removed
//! with the next step.
#![allow(dead_code, unused_imports, clippy::all)]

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

use alloc::vec::Vec;

use crate::tcp::{Buffers, Connection, State};
use crate::wire::{arp, ethernet, icmp, ipv4, ipv6, tcp, udp, Bad};
use crate::{Ip, Ipv4, Ipv6, Mac, EVERYONE};

/// IPv6 (K36): its addresses, Neighbour Discovery, and its packets in
/// and out - the rest of the stack takes either kind of address.
#[path = "stack_before6.rs"]
mod six;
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

/// How many TCP connections there can be at once, how many ports can
/// be listened on, and how many connections to one such port may be
/// waiting - half made, or made and not yet taken by its program.
// (As the split stack has them, K203: the test compares what the two
// do, not their limits.)
pub const TCP_CONNECTIONS: usize = crate::stack::TCP_CONNECTIONS;
pub const TCP_LISTENERS: usize = crate::stack::TCP_LISTENERS;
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
/// way held a connection through a card to 16 KiB a round trip.
pub const TCP_BUFFERS: Buffers = Buffers { send: 256 * 1024, receive: 256 * 1024 };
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

impl Rule {
    /// Whether a packet from `source`, of `protocol`, whose payload is
    /// `payload`, is this rule's.
    fn matches(&self, source: Ipv4, protocol: u8, payload: &[u8]) -> bool {
        let from = self.prefix == 0 || self.from.same_network(source, self.prefix.min(32));
        let of = self.protocol == 0 || self.protocol == protocol;
        let to = self.port == 0
            || (matches!(protocol, ipv4::PROTOCOL_TCP | ipv4::PROTOCOL_UDP) && payload.len() >= 4 && u16::from_be_bytes([payload[2], payload[3]]) == self.port);
        from && of && to
    }
}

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
    Udp { from: Ip, from_port: u16, to_port: u16, payload: &'a [u8], packet: &'a [u8] },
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
/// its first six bytes.
struct Held {
    used: bool,
    next_hop: Ip,
    /// The interface it goes out of (K57).
    on: usize,
    length: usize,
    frame: [u8; FRAME_MAX],
    /// Its HINT for the card (K58).
    hint: Option<Hint>,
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
    local_port: u16,
    remote: Ip,
    remote_port: u16,
    /// It came in on a port that is listened on, and no program has
    /// taken it yet (`tcp_accept`).
    waiting: bool,
    /// Its program is done with it: forgotten as soon as it is closed.
    released: bool,
}

pub struct Stack {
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
    /// While a datagram is sent out of one interface whatever the routes
    /// say (`send_udp_on`: DHCP, asking a card's network for an address).
    pinned: Option<usize>,
    neighbours: [Neighbour; NEIGHBOURS],
    held: [Held; HELD],
    /// The frame being built.
    /// (Room for a segment the card cuts up, K58: SEGMENTED_MAX, or
    /// SEGMENTED_LARGE, K228 step 2.)
    out: Vec<u8>,
    /// Frames sent to this machine itself (K33), to be received as if
    /// from the card: `take_looped`. With each, whether its TCP checksum
    /// is known good without looking (K203: a segment this stack wrote
    /// for itself is not summed, and not checked).
    looped: alloc::collections::VecDeque<(Vec<u8>, bool)>,
    /// A number for each packet sent (for putting fragments together,
    /// which matters to others even if not here).
    identification: u16,
    counters: Counters,
    /// The connections, by their number (`TCP_CONNECTIONS` places).
    connections: Vec<Option<Slot>>,
    /// The ports listened on; 0 is a free place.
    listening: [u16; TCP_LISTENERS],
    /// What the connections' first numbers are made from (`seed`): a
    /// BLAKE2s key.
    secret: [u8; SECRET],
    /// Packets being put together from their pieces (K34).
    wholes: Vec<Option<Whole>>,
    /// The packet filter's rules (K56).
    rules: Vec<Rule>,
    /// What the card does itself (K58).
    /// What each interface's card does itself (K58; per card since
    /// net-usb-1: a USB adapter beside a virtio card does none of it).
    offloads: Vec<Offloads>,
    /// The HINT for the frame being sent (in `out`), if the card is to
    /// finish its checksum.
    hint: Option<Hint>,
    /// The frame being sent (in `out`) is a TCP segment to this machine
    /// itself whose checksum was left unsummed (K203): it goes back in
    /// as checked. Nothing on a wire ever sees it.
    unsummed: bool,
    /// Each interface's IPv6 (K36): off until `enable_ipv6`.
    six: Vec<six::Six>,
    /// K228: while frames are received in a batch (`begin_batch` to
    /// `end_of_batch`), the connections that took one segment of data in
    /// order and whose answer waits for `end_of_batch`, or for their
    /// second such segment, or for ACK_EVERY full-sized segments' bytes -
    /// whichever comes first: (connection, segments held, bytes held).
    batching: bool,
    deferred: Vec<(usize, usize, usize)>,
}

impl Stack {
    pub fn new(config: Config) -> Stack {
        Stack {
            learned_gateways: [config.gateway, Ipv4::NONE, Ipv4::NONE, Ipv4::NONE],
            interfaces: alloc::vec![config],
            routes: Vec::new(),
            admin_gateways: [None; INTERFACES_MAX],
            pinned: None,
            neighbours: [Neighbour::Free; NEIGHBOURS],
            held: core::array::from_fn(|_| Held { used: false, next_hop: Ip::V4(Ipv4::NONE), on: 0, length: 0, frame: [0; FRAME_MAX], hint: None }),
            // (An IPv6 header is 20 bytes longer, K36.)
            out: alloc::vec![0; SEGMENTED_LARGE + ipv6::HEADER - ipv4::HEADER],
            looped: alloc::collections::VecDeque::new(),
            identification: 0,
            counters: Counters::default(),
            connections: (0..TCP_CONNECTIONS).map(|_| None).collect(),
            listening: [0; TCP_LISTENERS],
            secret: [0; SECRET],
            wholes: (0..WHOLES).map(|_| None).collect(),
            rules: Vec::new(),
            offloads: alloc::vec![Offloads::default()],
            hint: None,
            unsummed: false,
            six: alloc::vec![six::Six::default()],
            batching: false,
            deferred: Vec::new(),
        }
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
    /// `begin_batch`.
    pub fn end_of_batch(&mut self, now: u64, wire: &mut dyn Wire) {
        self.batching = false;
        let deferred = core::mem::take(&mut self.deferred);
        for &(n, _, _) in &deferred {
            self.tcp_flush(n, now, wire);
        }
        self.deferred = deferred;
        self.deferred.clear();
    }

    /// A key nobody outside should know (K29: from the kernel's random
    /// numbers): where each connection's numbering starts is worked out
    /// from it.
    pub fn seed(&mut self, secret: [u8; SECRET]) {
        self.secret = secret;
    }

    /// What the first card does itself, from now on (K58): what it
    /// does, the stack leaves to it.
    pub fn set_offloads(&mut self, offloads: Offloads) {
        self.set_offloads_on(0, offloads);
    }

    /// What interface `n`'s card does itself (net-usb-1). A new interface,
    /// or one given to another card, does none of it until told.
    pub fn set_offloads_on(&mut self, n: usize, offloads: Offloads) {
        if let Some(slot) = self.offloads.get_mut(n) {
            *slot = offloads;
        }
    }

    /// What interface `n`'s card was last told it does itself (K58).
    pub fn offloads_on(&self, n: usize) -> Offloads {
        self.offloads.get(n).copied().unwrap_or_default()
    }

    /// What the card a packet to `to` leaves by does itself (K58): none
    /// for a packet that goes back in to this machine, or nowhere - and
    /// none over IPv6 (K36): what the cards are told is said for IPv4's
    /// header.
    fn offloads_to(&self, to: Ip) -> Offloads {
        let on = match (to, self.route(to)) {
            (Ip::V4(_), Route::Everyone(on) | Route::Via(on, _) | Route::Group(on, _)) => on,
            _ => return Offloads::default(),
        };
        self.offloads.get(on).copied().unwrap_or_default()
    }

    /// Whether a TCP or UDP packet to `to` may leave its checksum to
    /// the card (K58): the card it leaves by does it, and the packet goes
    /// to a card - not back in to this machine.
    fn card_sums(&self, to: Ip) -> bool {
        self.offloads_to(to).checksum
    }

    /// The packet filter's rules from now on, in place of the old
    /// (K56). False, and nothing changed, if there are more than
    /// RULES_MAX.
    pub fn set_filter(&mut self, rules: &[Rule]) -> bool {
        if rules.len() > RULES_MAX {
            return false;
        }
        self.rules = rules.to_vec();
        true
    }

    /// The packet filter's rules.
    pub fn filter(&self) -> &[Rule] {
        &self.rules
    }

    /// A new address, network and router for the first interface (K30:
    /// what DHCP gave).
    pub fn set_config(&mut self, config: Config) {
        self.set_interface(0, config);
    }

    /// The first interface's.
    pub fn config(&self) -> &Config {
        &self.interfaces[0]
    }

    /// Another interface (K57): a second card, with its address, network
    /// and router; its number, or None if there are INTERFACES_MAX.
    pub fn add_interface(&mut self, config: Config) -> Option<usize> {
        if self.interfaces.len() >= INTERFACES_MAX {
            return None;
        }
        let n = self.interfaces.len();
        self.learned_gateways[n] = config.gateway;
        self.admin_gateways[n] = None;
        self.interfaces.push(config);
        self.offloads.push(Offloads::default());
        self.six.push(six::Six::default());
        Some(self.interfaces.len() - 1)
    }

    /// Interface `n`'s new address, network and router - a lease's. The
    /// router is the lease's only if no admin chose one (K209): an
    /// admin's stays, and the lease's is kept for when it is let go.
    pub fn set_interface(&mut self, n: usize, mut config: Config) {
        if let Some(slot) = self.interfaces.get_mut(n) {
            self.learned_gateways[n] = config.gateway;
            if let Some(chosen) = self.admin_gateways[n] {
                config.gateway = chosen;
            }
            *slot = config;
        }
    }

    /// Where interface `n`'s router came from (K209): `Admin` if an
    /// admin chose it, else `Dhcp` - its lease's (or the machine's
    /// settings', on a machine with no DHCP).
    pub fn gateway_origin(&self, n: usize) -> RouteOrigin {
        if self.admin_gateways.get(n).copied().flatten().is_some() {
            RouteOrigin::Admin
        } else {
            RouteOrigin::Dhcp
        }
    }

    /// The router interface `n`'s last lease named, an admin's choice
    /// aside (K209).
    pub fn learned_gateway(&self, n: usize) -> Ipv4 {
        self.learned_gateways.get(n).copied().unwrap_or(Ipv4::NONE)
    }

    /// Interface `n` given to another card (net-usb-1: a USB adapter
    /// pulled out and another plugged in): `config` in place of what it
    /// had, and all that was the old card's dropped - the routes through
    /// it, its neighbours and the frames held for them, its IPv6 (off
    /// until `enable_ipv6` again; its groups' generation moved on, so the
    /// card is told them again). Its number stays: no other interface's
    /// changes. Connections from its old address end by themselves.
    pub fn reset_interface(&mut self, n: usize, config: Config) {
        if n >= self.interfaces.len() {
            return;
        }
        self.interfaces[n] = config;
        // The card is gone: so are an admin's choices for it (K209).
        self.admin_gateways[n] = None;
        self.learned_gateways[n] = config.gateway;
        self.offloads[n] = Offloads::default();
        self.routes.retain(|route| route.interface != n);
        for neighbour in &mut self.neighbours {
            if matches!(*neighbour, Neighbour::Asking { on, .. } | Neighbour::Known { on, .. } if on == n) {
                *neighbour = Neighbour::Free;
            }
        }
        for held in &mut self.held {
            if held.used && held.on == n {
                held.used = false;
            }
        }
        if self.pinned == Some(n) {
            self.pinned = None;
        }
        self.reset6(n);
    }

    pub fn interfaces(&self) -> &[Config] {
        &self.interfaces
    }

    /// The routes from now on, in place of the old (K57): False, and
    /// nothing changed, if there are more than ROUTES_MAX or one names
    /// an interface there is not.
    pub fn set_routes(&mut self, routes: &[RouteRule]) -> bool {
        if routes.len() > ROUTES_MAX || routes.iter().any(|route| route.interface >= self.interfaces.len() || route.prefix > 32) {
            return false;
        }
        self.routes = routes.to_vec();
        true
    }

    pub fn routes(&self) -> &[RouteRule] {
        &self.routes
    }

    /// Whether `via` is a router interface `on` can hand packets to: a
    /// neighbour on its network, not this machine.
    fn neighbour_router(&self, on: usize, via: Ipv4) -> bool {
        let config = &self.interfaces[on];
        config.address != Ipv4::NONE && via != config.address && via.same_network(config.address, config.prefix) && via != via.network_broadcast(config.prefix)
    }

    /// One route more (K209), or in place of the one set for the same
    /// network and prefix. Its network must have no bits past its
    /// prefix, and its router - if it has one - be a neighbour on its
    /// interface's network.
    pub fn add_route(&mut self, route: RouteRule) -> Result<(), RouteRefused> {
        if route.interface >= self.interfaces.len() {
            return Err(RouteRefused::NoInterface);
        }
        if route.prefix > 32 || route.network.to_u32() & !Ipv4::mask(route.prefix) != 0 {
            return Err(RouteRefused::BadNetwork);
        }
        if route.via != Ipv4::NONE && !self.neighbour_router(route.interface, route.via) {
            return Err(RouteRefused::NotNeighbour);
        }
        let full = self.routes.len() >= ROUTES_MAX;
        match self.routes.iter_mut().find(|there| there.network == route.network && there.prefix == route.prefix) {
            Some(there) => *there = route,
            None if full => return Err(RouteRefused::NoRoom),
            None => self.routes.push(route),
        }
        Ok(())
    }

    /// The route set for `network`/`prefix` taken away (K209): whether
    /// there was one. An interface's own network and its router are not
    /// routes set: `set_gateway` takes a router away.
    pub fn remove_route(&mut self, network: Ipv4, prefix: u8) -> bool {
        let before = self.routes.len();
        self.routes.retain(|route| !(route.network == network && route.prefix == prefix));
        self.routes.len() != before
    }

    /// Interface `n`'s router from now on, an admin's choice (K209): the
    /// default by way of it, kept over each new lease's until
    /// `forget_gateway` or the card goes. `Ipv4::NONE`: none - no
    /// default through this interface, a lease's neither.
    pub fn set_gateway(&mut self, n: usize, gateway: Ipv4) -> Result<(), RouteRefused> {
        if n >= self.interfaces.len() {
            return Err(RouteRefused::NoInterface);
        }
        if gateway != Ipv4::NONE && !self.neighbour_router(n, gateway) {
            return Err(RouteRefused::NotNeighbour);
        }
        self.admin_gateways[n] = Some(gateway);
        self.interfaces[n].gateway = gateway;
        Ok(())
    }

    /// An admin's router for interface `n` let go (K209): its last
    /// lease's again.
    pub fn forget_gateway(&mut self, n: usize) -> Result<(), RouteRefused> {
        if n >= self.interfaces.len() {
            return Err(RouteRefused::NoInterface);
        }
        self.admin_gateways[n] = None;
        self.interfaces[n].gateway = self.learned_gateways[n];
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
        for route in &self.routes {
            if self.interfaces[route.interface].address != Ipv4::NONE {
                table.push(TableRoute { network: route.network, prefix: route.prefix, via: route.via, interface: route.interface, kind: RouteKind::Set, origin: RouteOrigin::Admin });
            }
        }
        for (on, config) in self.interfaces.iter().enumerate() {
            if config.address != Ipv4::NONE {
                let network = Ipv4::from_u32(config.address.to_u32() & Ipv4::mask(config.prefix));
                table.push(TableRoute { network, prefix: config.prefix, via: Ipv4::NONE, interface: on, kind: RouteKind::Network, origin: RouteOrigin::Link });
            }
        }
        for (on, config) in self.interfaces.iter().enumerate() {
            if config.gateway != Ipv4::NONE {
                table.push(TableRoute { network: Ipv4::NONE, prefix: 0, via: config.gateway, interface: on, kind: RouteKind::Default, origin: self.gateway_origin(on) });
            }
        }
        // Stable: among the routes set, the first set first.
        table.sort_by(|a, b| (b.prefix, b.kind).cmp(&(a.prefix, a.kind)).then(a.interface.cmp(&b.interface)));
        table
    }

    pub fn counters(&self) -> &Counters {
        &self.counters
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
    fn source_for(&self, to: Ip) -> Ip {
        match to {
            Ip::V4(to) => Ip::V4(self.source_for4(to)),
            Ip::V6(to) => Ip::V6(self.source_for6(to)),
        }
    }

    fn source_for4(&self, to: Ipv4) -> Ipv4 {
        if to.0[0] == 127 {
            return LOOPBACK;
        }
        if self.is_mine(to) {
            return to;
        }
        match self.route4(to) {
            Route::Via(on, _) | Route::Everyone(on) => self.interfaces[on].address,
            _ => self.interfaces[0].address,
        }
    }

    /// The next frame this machine sent to itself (K33), to be given to
    /// `receive` as one from the card.
    pub fn take_looped(&mut self) -> Option<Vec<u8>> {
        self.looped.pop_front().map(|(frame, _)| frame)
    }

    /// As `take_looped`, with whether the frame's TCP checksum is known
    /// good (K203), for `receive_on`'s `checked`: a segment this stack
    /// sent itself, whose sum it never wrote. A packet put together from
    /// pieces that came from a card (K34) is not: its sum is checked.
    pub fn take_looped_checked(&mut self) -> Option<(Vec<u8>, bool)> {
        self.looped.pop_front()
    }

    /// Whether frames this machine sent itself wait to be received.
    pub fn has_looped(&self) -> bool {
        !self.looped.is_empty()
    }

    /// Where a packet for `to` goes (K57): the longest of the routes
    /// that take it - those set, each interface's own network, and a
    /// default by way of each interface's router - with, between two as
    /// long, one set before an interface's network before a default, and
    /// a first interface before a later one. 255.255.255.255 goes out of
    /// the first interface.
    fn route(&self, to: Ip) -> Route {
        match to {
            Ip::V4(to) => self.route4(to),
            Ip::V6(to) => self.route6(to),
        }
    }

    fn route4(&self, to: Ipv4) -> Route {
        if self.is_mine(to) {
            return Route::Local;
        }
        if to == Ipv4::NONE {
            return Route::None;
        }
        if to == Ipv4::BROADCAST {
            return Route::Everyone(self.pinned.unwrap_or(0));
        }
        if let Some(on) = self.broadcast_of(to) {
            return Route::Everyone(on);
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
        for (on, config) in self.interfaces.iter().enumerate() {
            if config.gateway != Ipv4::NONE {
                consider(0, 0, on, config.gateway);
            }
        }
        match best {
            Some((_, _, on, via)) => Route::Via(on, Ip::V4(if via == Ipv4::NONE { to } else { via })),
            None => Route::None,
        }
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
        self.neighbours.iter().find_map(|neighbour| match *neighbour {
            Neighbour::Known { ip: known, on: known_on, mac, until } if known == ip && known_on == on && now < until => Some(mac),
            _ => None,
        })
    }

    /// When `tick` next has something to do, if ever.
    pub fn next_timer(&self) -> Option<u64> {
        let asking = self.neighbours.iter().filter_map(|neighbour| match *neighbour {
            Neighbour::Asking { next, .. } => Some(next),
            _ => None,
        });
        let connections = self.connections.iter().flatten().filter_map(|slot| slot.connection.next_timer());
        asking.chain(connections).chain(self.next_timer6()).min()
    }

    fn put(&mut self, on: usize, frame: &[u8], wire: &mut dyn Wire) {
        self.counters.frames_out += 1;
        wire.send_on(on, frame);
    }

    fn ask(&mut self, ip: Ip, on: usize, wire: &mut dyn Wire) {
        let ip = match ip {
            Ip::V4(ip) => ip,
            Ip::V6(ip) => return self.solicit(on, ip, wire),
        };
        let config = self.interfaces[on];
        let mut frame = [0u8; ethernet::HEADER + arp::SIZE];
        ethernet::write(&mut frame, EVERYONE, config.mac, ethernet::TYPE_ARP);
        let question = arp::Packet { operation: arp::REQUEST, sender_mac: config.mac, sender_ip: config.address, target_mac: [0; 6], target_ip: ip };
        question.write(&mut frame[ethernet::HEADER..]);
        self.put(on, &frame, wire);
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
        if let Some(slot) = self.neighbours.iter().position(|neighbour| neighbour.is(ip, on)) {
            let was_asking = matches!(self.neighbours[slot], Neighbour::Asking { .. });
            self.neighbours[slot] = known;
            if was_asking {
                self.release(ip, on, mac, wire);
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
        let slot = (0..NEIGHBOURS).filter(|&n| oldest(&self.neighbours[n]).is_some()).min_by_key(|&n| oldest(&self.neighbours[n]));
        if let Some(slot) = slot {
            self.neighbours[slot] = known;
        }
    }

    /// Sends every packet that was waiting for `next_hop`'s card on
    /// interface `on`.
    fn release(&mut self, next_hop: Ip, on: usize, mac: Mac, wire: &mut dyn Wire) {
        for n in 0..HELD {
            if self.held[n].used && self.held[n].next_hop == next_hop && self.held[n].on == on {
                self.held[n].used = false;
                self.held[n].frame[..6].copy_from_slice(&mac);
                self.counters.frames_out += 1;
                let frame = &self.held[n].frame[..self.held[n].length];
                match self.held[n].hint {
                    Some(hint) => wire.send_hinted_on(on, frame, hint),
                    None => wire.send_on(on, frame),
                }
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
        self.counters.frames_in += 1;
        let on = on.min(self.interfaces.len() - 1);
        let received = match ethernet::parse(frame) {
            Some(frame) if frame.kind == ethernet::TYPE_ARP => self.receive_arp(frame.payload, on, now, wire),
            Some(frame) if frame.kind == ethernet::TYPE_IPV4 => self.receive_ip(frame.payload, checked, now, wire),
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
        let config = self.interfaces[on];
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

    fn receive_ip<'a>(&mut self, packet: &'a [u8], checked: bool, now: u64, wire: &mut dyn Wire) -> Received<'a> {
        let (header, payload) = match ipv4::parse(packet) {
            Ok(parsed) => parsed,
            Err(Bad::Checksum) => return Received::Dropped(Why::BadChecksum),
            Err(_) => return Received::Dropped(Why::Malformed),
        };
        let to_everyone = self.is_broadcast(header.destination);
        if !self.is_mine(header.destination) && !to_everyone {
            return Received::Dropped(Why::NotForUs);
        }
        // From everyone, or from nobody in particular: no packet is.
        // (So a socket's message from 255.255.255.255 is never a
        // datagram: abi::net's errors use it, K34.)
        if header.source == Ipv4::BROADCAST || header.source.0[0] >= 224 {
            return Received::Dropped(Why::Malformed);
        }
        if header.fragment {
            return self.piece(&header, payload, &packet[..header.header_length], now);
        }
        // The filter (K56): on whole packets only - a piece has no
        // ports but the first, and comes back whole when put together.
        if self.rules.iter().any(|rule| rule.matches(header.source, header.protocol, payload)) {
            return Received::Dropped(Why::Filtered);
        }
        let packet = &packet[..header.header_length + payload.len()];
        match header.protocol {
            ipv4::PROTOCOL_ICMP => {
                let message = match icmp::parse(payload) {
                    Ok(message) => message,
                    Err(Bad::Checksum) => return Received::Dropped(Why::BadChecksum),
                    Err(_) => return Received::Dropped(Why::Malformed),
                };
                match message.kind {
                    // A ping to everyone is not answered: a way to make
                    // a whole network shout at one address.
                    icmp::ECHO_REQUEST if !to_everyone && message.data.len() <= ECHO_DATA_MAX => {
                        self.out[INNER_AT + icmp::HEADER..][..message.data.len()].copy_from_slice(message.data);
                        let length = icmp::write(&mut self.out[INNER_AT..], icmp::ECHO_REPLY, 0, message.rest, message.data.len());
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
                    self.receive_tcp(Ip::V4(header.source), &segment, now, wire);
                    Received::Handled
                }
                Err(Bad::Checksum) => Received::Dropped(Why::BadChecksum),
                Err(_) => Received::Dropped(Why::Malformed),
            },
            ipv4::PROTOCOL_UDP => match udp::parse_checked(header.source, header.destination, payload, checked) {
                Ok(datagram) => {
                    self.counters.datagrams_in += 1;
                    Received::Udp { from: Ip::V4(header.source), from_port: datagram.source_port, to_port: datagram.destination_port, payload: datagram.payload, packet }
                }
                Err(Bad::Checksum) => Received::Dropped(Why::BadChecksum),
                Err(_) => Received::Dropped(Why::Malformed),
            },
            _ => Received::Dropped(Why::Unsupported),
        }
    }

    /// Sends what is in `self.out` from `INNER_AT` on - `inner` bytes
    /// of ICMP or UDP - to `to`: writes the two headers before it, and
    /// either puts the frame on the wire or holds it back and asks who
    /// has the address.
    /// (Over IPv6, K36, its payload starts at INNER6_AT, and `protocol`
    /// is its next header: TCP's and UDP's numbers are IPv4's.)
    fn dispatch(&mut self, to: Ip, protocol: u8, inner: usize, now: u64, wire: &mut dyn Wire) -> Sent {
        match (to, self.source_for(to)) {
            (Ip::V6(to), Ip::V6(source)) => {
                let hop_limit = if to.is_multicast() && to.0[1] & 0x0F == 2 { crate::wire::ndp::HOP_LIMIT } else { self.hop_limit6() };
                ipv6::write(&mut self.out[IP_AT..], protocol, source, to, hop_limit, inner);
            }
            (Ip::V4(to), Ip::V4(source)) => {
                self.identification = self.identification.wrapping_add(1);
                ipv4::write(&mut self.out[IP_AT..], protocol, source, to, self.identification, inner);
            }
            _ => return Sent::NoRoute,
        }
        self.dispatch_written(to, inner, now, wire)
    }

    /// Sends the frame in `self.out`, its IP header written, `inner`
    /// bytes after it: to the card, back in, or held back.
    fn dispatch_written(&mut self, to: Ip, inner: usize, now: u64, wire: &mut dyn Wire) -> Sent {
        let length = inner_at(to) + inner;
        // The card is to finish the checksum (K58) - only this frame's.
        let hint = self.hint.take();
        let unsummed = core::mem::take(&mut self.unsummed);
        let route = self.route(to);
        let on = match route {
            Route::Via(on, _) | Route::Everyone(on) | Route::Group(on, _) => on,
            _ => 0,
        };
        let mac = self.interfaces[on].mac;
        let kind = if matches!(to, Ip::V6(_)) { ipv6::ETHERTYPE } else { ethernet::TYPE_IPV4 };
        ethernet::write(&mut self.out, [0; 6], mac, kind);
        let next_hop = match route {
            // To this machine itself (K33): not to the card, but back in.
            Route::Local => {
                if self.looped.len() >= LOOPED_MAX {
                    self.counters.undelivered += 1;
                    return Sent::NoRoom;
                }
                self.out[..6].copy_from_slice(&mac);
                let mut frame = self.out[..length].to_vec();
                if let Some(hint) = hint {
                    hint.finish(&mut frame);
                }
                self.looped.push_back((frame, unsummed));
                return Sent::Sent;
            }
            Route::Everyone(_) | Route::Group(..) => {
                let to = if let Route::Group(_, group) = route { group } else { EVERYONE };
                self.out[..6].copy_from_slice(&to);
                self.counters.frames_out += 1;
                match hint {
                    Some(hint) => wire.send_hinted_on(on, &self.out[..length], hint),
                    None => wire.send_on(on, &self.out[..length]),
                }
                return Sent::Sent;
            }
            Route::Via(_, hop) => hop,
            Route::None => {
                self.counters.undelivered += 1;
                return Sent::NoRoute;
            }
        };
        if let Some(mac) = self.neighbour_on(on, next_hop, now) {
            self.out[..6].copy_from_slice(&mac);
            self.counters.frames_out += 1;
            match hint {
                Some(hint) => wire.send_hinted_on(on, &self.out[..length], hint),
                None => wire.send_on(on, &self.out[..length]),
            }
            return Sent::Sent;
        }
        // A segment for the card to cut up is too long to hold (K58):
        // lost, and sent again - by then the address is known.
        if length > FRAME_MAX {
            self.counters.undelivered += 1;
            return Sent::NoRoom;
        }
        let Some(place) = self.held.iter().position(|held| !held.used) else {
            self.counters.undelivered += 1;
            return Sent::NoRoom;
        };
        let held = &mut self.held[place];
        held.used = true;
        held.next_hop = next_hop;
        held.on = on;
        held.length = length;
        held.frame[..length].copy_from_slice(&self.out[..length]);
        held.hint = hint;
        // Already being asked for? Then the answer will release this
        // one too. Otherwise ask now - in the place of what was known
        // of it and is no longer believed, or in a free one.
        if !self.neighbours.iter().any(|neighbour| matches!(neighbour, Neighbour::Asking { ip, on: asked_on, .. } if *ip == next_hop && *asked_on == on)) {
            let asking = Neighbour::Asking { ip: next_hop, on, tries: 1, next: now + ARP_RETRY_MS };
            let slot = self
                .neighbours
                .iter()
                .position(|neighbour| neighbour.is(next_hop, on))
                .or_else(|| self.neighbours.iter().position(|neighbour| *neighbour == Neighbour::Free))
                .or_else(|| {
                    // Full: the place of the one heard of longest ago.
                    (0..NEIGHBOURS)
                        .filter_map(|n| match self.neighbours[n] {
                            Neighbour::Known { until, .. } => Some((until, n)),
                            _ => None,
                        })
                        .min()
                        .map(|(_, n)| n)
                });
            match slot {
                Some(slot) => {
                    self.neighbours[slot] = asking;
                    self.ask(next_hop, on, wire);
                }
                // Sixteen addresses being asked for at once: this one
                // cannot be.
                None => {
                    self.held[place].used = false;
                    self.counters.undelivered += 1;
                    return Sent::NoRoom;
                }
            }
        }
        Sent::Waiting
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
            self.out[INNER_AT + udp::HEADER..][..payload.len()].copy_from_slice(payload);
            let partial = self.card_sums(Ip::V4(to));
            let length = udp::write_with(&mut self.out[INNER_AT..], source, to, from_port, to_port, payload.len(), partial);
            if partial {
                self.hint = Some(Hint { checksum_start: INNER_AT as u16, checksum_offset: udp::CHECKSUM_AT as u16, segment: 0 });
            }
            return self.dispatch(Ip::V4(to), ipv4::PROTOCOL_UDP, length, now, wire);
        }
        // Too big for one frame (K34): the datagram whole, then in
        // pieces of PIECE_MAX (a multiple of 8), each a packet with the
        // same number and where its piece belongs. Never to everyone:
        // pieces sent to the whole network are a way to fill every
        // machine's memory.
        if matches!(self.route4(to), Route::Everyone(_)) {
            return Sent::TooBig;
        }
        let mut whole = alloc::vec![0u8; udp::HEADER + payload.len()];
        whole[udp::HEADER..].copy_from_slice(payload);
        udp::write(&mut whole, source, to, from_port, to_port, payload.len());
        self.identification = self.identification.wrapping_add(1);
        let mut result = Sent::Sent;
        for (n, piece) in whole.chunks(PIECE_MAX).enumerate() {
            let offset = n * PIECE_MAX;
            self.out[INNER_AT..][..piece.len()].copy_from_slice(piece);
            let more = offset + piece.len() < whole.len();
            ipv4::write_piece(&mut self.out[IP_AT..], ipv4::PROTOCOL_UDP, source, to, self.identification, piece.len(), offset, more);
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
        if on >= self.interfaces.len() {
            return Sent::NoRoute;
        }
        self.pinned = Some(on);
        let sent = self.send_udp(from_port, to, to_port, payload, now, wire);
        self.pinned = None;
        sent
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
        self.out[INNER_AT + icmp::HEADER..][..data.len()].copy_from_slice(data);
        let [i0, i1] = identifier.to_be_bytes();
        let [s0, s1] = sequence.to_be_bytes();
        let length = icmp::write(&mut self.out[INNER_AT..], icmp::ECHO_REQUEST, 0, [i0, i1, s0, s1], data.len());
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
        self.out[INNER_AT + icmp::HEADER..][..quoted].copy_from_slice(&packet[..quoted]);
        let length = icmp::write(&mut self.out[INNER_AT..], icmp::UNREACHABLE, icmp::CODE_PORT, [0; 4], quoted);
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
            whole.source == header.source && whole.destination == header.destination && whole.protocol == header.protocol && whole.identification == header.identification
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
        let mac = self.interfaces[0].mac;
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
        if self.looped.len() >= LOOPED_MAX {
            return Received::Dropped(Why::Fragment);
        }
        self.counters.reassembled += 1;
        self.looped.push_back((frame, false));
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
        self.transport_error(protocol, Ip::V4(destination), first, refused)
    }

    /// An ICMP or ICMPv6 error about a packet from here to `destination`
    /// of `protocol`, whose first eight bytes are `first` (K34, K36).
    fn transport_error<'a>(&mut self, protocol: u8, destination: Ip, first: &[u8], refused: bool) -> Received<'a> {
        let from_port = u16::from_be_bytes([first[0], first[1]]);
        let to_port = u16::from_be_bytes([first[2], first[3]]);
        match protocol {
            ipv4::PROTOCOL_UDP => {
                self.counters.icmp_errors += 1;
                Received::UdpError { from_port, to: destination, to_port, refused }
            }
            ipv4::PROTOCOL_TCP => {
                let sequence = u32::from_be_bytes([first[4], first[5], first[6], first[7]]);
                let ended = self
                    .tcp_find(from_port, destination, to_port)
                    .and_then(|n| self.connections[n].as_mut())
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
        self.tick6(now, wire);
        for n in 0..NEIGHBOURS {
            match self.neighbours[n] {
                Neighbour::Asking { ip, on, tries, next } if now >= next => {
                    if tries >= ARP_TRIES {
                        self.neighbours[n] = Neighbour::Free;
                        for held in self.held.iter_mut().filter(|held| held.used && held.next_hop == ip && held.on == on) {
                            held.used = false;
                            self.counters.undelivered += 1;
                        }
                        // A connection being made to there, or by way
                        // of there, will never be.
                        for m in 0..TCP_CONNECTIONS {
                            if let Some(remote) = self.connections[m].as_ref().map(|slot| slot.remote) {
                                if self.next_hop(remote) == Some(ip) {
                                    if let Some(slot) = self.connections[m].as_mut() {
                                        slot.connection.unreachable();
                                    }
                                }
                            }
                        }
                        gave_up(ip);
                    } else {
                        self.neighbours[n] = Neighbour::Asking { ip, on, tries: tries + 1, next: now + ARP_RETRY_MS };
                        self.ask(ip, on, wire);
                    }
                }
                Neighbour::Known { until, .. } if now >= until => self.neighbours[n] = Neighbour::Free,
                _ => {}
            }
        }
        for n in 0..TCP_CONNECTIONS {
            if let Some(slot) = self.connections[n].as_mut() {
                slot.connection.tick(now);
                self.tcp_flush(n, now, wire);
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

    // TCP.

    /// Where a new connection's numbering starts: different for every
    /// pair of ends, moving on with the clock (so that a connection
    /// made again between the same ends does not take the old one's
    /// late segments for its own), and not to be guessed without
    /// `secret`. RFC 6528's way (K29): a keyed hash of the two ends -
    /// BLAKE2s here - plus the clock. Seeing one connection's number
    /// says nothing of another's.
    fn first_number(&self, local_port: u16, remote: Ip, remote_port: u16, now: u64) -> u32 {
        // The two addresses, of either kind, then the two ports.
        let mut ends = [0u8; 36];
        let mut at = 0;
        for address in [self.source_for(remote), remote] {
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
        let _ = crypto::blake2::blake2s(&mut hash, &self.secret, &ends[..at + 4]);
        // One step every four microseconds, as the standard has it.
        u32::from_le_bytes(hash).wrapping_add((now as u32).wrapping_mul(250))
    }

    fn is_listening(&self, port: u16) -> bool {
        port != 0 && self.listening.contains(&port)
    }

    /// The connection between `local_port` here and `remote_port` on
    /// `remote`, if there is one (and it has not ended).
    fn tcp_find(&self, local_port: u16, remote: Ip, remote_port: u16) -> Option<usize> {
        self.connections.iter().position(|slot| {
            slot.as_ref().is_some_and(|slot| {
                slot.local_port == local_port && slot.remote == remote && slot.remote_port == remote_port && slot.connection.state() != State::Closed
            })
        })
    }

    /// Nothing is using `port` on this machine: no connection, and
    /// nobody listening.
    pub fn tcp_port_free(&self, port: u16) -> bool {
        !self.is_listening(port) && !self.connections.iter().flatten().any(|slot| slot.local_port == port)
    }

    /// Connections to `port` are accepted from now on (`tcp_accept`
    /// hands them out). False if the port is in use, or too many are
    /// listened on.
    pub fn tcp_listen(&mut self, port: u16) -> bool {
        if port == 0 || !self.tcp_port_free(port) {
            return false;
        }
        match self.listening.iter_mut().find(|listened| **listened == 0) {
            Some(place) => {
                *place = port;
                true
            }
            None => false,
        }
    }

    /// No more connections to `port`; those nobody took are cut off.
    pub fn tcp_unlisten(&mut self, port: u16, now: u64, wire: &mut dyn Wire) {
        for listened in self.listening.iter_mut().filter(|listened| **listened == port) {
            *listened = 0;
        }
        for n in 0..TCP_CONNECTIONS {
            if let Some(slot) = self.connections[n].as_mut().filter(|slot| slot.waiting && slot.local_port == port) {
                slot.connection.abort();
                self.tcp_flush(n, now, wire);
            }
        }
    }

    /// A connection to `port` that has been made and not handed out
    /// yet: its number, and who it is with. It is the caller's from
    /// now on, until `tcp_close`.
    pub fn tcp_accept(&mut self, port: u16) -> Option<(usize, Ip, u16)> {
        let n = self.connections.iter().position(|slot| {
            slot.as_ref().is_some_and(|slot| {
                slot.waiting && slot.local_port == port && !matches!(slot.connection.state(), State::SynReceived | State::Closed)
            })
        })?;
        let slot = self.connections[n].as_mut()?;
        slot.waiting = false;
        Some((n, slot.remote, slot.remote_port))
    }

    /// Starts a connection from `local_port` (which must be free:
    /// `tcp_port_free`) to `remote_port` on `remote`: its number, to
    /// ask about with `tcp`. `NoRoute` if no packet can be sent there,
    /// `NoRoom` if there are too many connections already.
    pub fn tcp_connect(&mut self, local_port: u16, remote: impl Into<Ip>, remote_port: u16, now: u64, wire: &mut dyn Wire) -> Result<usize, Sent> {
        let remote = remote.into();
        if (self.next_hop(remote).is_none() && !self.is_mine_ip(remote)) || remote_port == 0 || remote.is_unspecified() {
            return Err(Sent::NoRoute);
        }
        let n = self.connections.iter().position(Option::is_none).ok_or(Sent::NoRoom)?;
        let mut connection = Connection::connect(self.first_number(local_port, remote, remote_port, now), TCP_BUFFERS);
        // Probed after two hours of quiet (K35, RFC 1122), so that a
        // connection whose other end is gone does not stay for ever.
        connection.set_keepalive(Some(crate::tcp::Keepalive::USUAL));
        if matches!(remote, Ip::V6(_)) {
            connection.set_mss_ours(MSS6);
        }
        self.connections[n] = Some(Slot { connection, local_port, remote, remote_port, waiting: false, released: false });
        self.tcp_flush(n, now, wire);
        Ok(n)
    }

    /// Connection `n`, to ask how it is: its state, why it failed, how
    /// much can be read or written.
    pub fn tcp(&self, n: usize) -> Option<&Connection> {
        self.connections.get(n)?.as_ref().map(|slot| &slot.connection)
    }

    /// Takes as much of `data` as connection `n` has room for, and
    /// sends what can be sent; how much was taken.
    pub fn tcp_write(&mut self, n: usize, data: &[u8], now: u64, wire: &mut dyn Wire) -> usize {
        let Some(slot) = self.connections.get_mut(n).and_then(Option::as_mut) else { return 0 };
        let taken = slot.connection.write(data);
        self.tcp_flush(n, now, wire);
        taken
    }

    /// Copies what has arrived on connection `n` to `out`, without
    /// taking it; how much.
    pub fn tcp_peek(&self, n: usize, out: &mut [u8]) -> usize {
        self.tcp(n).map_or(0, |connection| connection.peek(out))
    }

    /// Takes `count` bytes that `tcp_peek` showed.
    pub fn tcp_consume(&mut self, n: usize, count: usize, now: u64, wire: &mut dyn Wire) {
        if let Some(slot) = self.connections.get_mut(n).and_then(Option::as_mut) {
            slot.connection.consume(count);
            self.tcp_flush(n, now, wire);
        }
    }

    /// Connection `n` has no more to send (the other direction stays
    /// open).
    pub fn tcp_shutdown(&mut self, n: usize, now: u64, wire: &mut dyn Wire) {
        if let Some(slot) = self.connections.get_mut(n).and_then(Option::as_mut) {
            slot.connection.shutdown();
            self.tcp_flush(n, now, wire);
        }
    }

    /// The program is done with connection `n`: it is closed in order
    /// (or cut off, if something was left unread), and its number is
    /// free for another once that is over.
    pub fn tcp_close(&mut self, n: usize, now: u64, wire: &mut dyn Wire) {
        if let Some(slot) = self.connections.get_mut(n).and_then(Option::as_mut) {
            slot.released = true;
            slot.connection.close(now);
            self.tcp_flush(n, now, wire);
        }
    }

    /// The program is done with connection `n` and wants nothing more
    /// of it: cut off (a RST), and forgotten.
    pub fn tcp_abort(&mut self, n: usize, now: u64, wire: &mut dyn Wire) {
        if let Some(slot) = self.connections.get_mut(n).and_then(Option::as_mut) {
            slot.released = true;
            slot.connection.abort();
            self.tcp_flush(n, now, wire);
        }
    }

    /// The port of this machine that connection `n` uses.
    pub fn tcp_local_port(&self, n: usize) -> Option<u16> {
        self.connections.get(n)?.as_ref().map(|slot| slot.local_port)
    }

    /// Sends everything connection `n` has to send now - and forgets
    /// the connection if it has ended and nobody will ask about it.
    fn tcp_flush(&mut self, n: usize, now: u64, wire: &mut dyn Wire) {
        // Whatever it sends answers what it held back (K228).
        if !self.deferred.is_empty() {
            self.deferred.retain(|&(m, _, _)| m != n);
        }
        let Some(at) = self.connections[n].as_ref().map(|slot| inner_at(slot.remote)) else { return };
        let data_at = at + tcp::HEADER;
        loop {
            // To this machine itself (K203): a segment as long as for a
            // card that cuts them up, and not cut - nothing on the way
            // has a frame's limit - and not summed.
            let (large, card_large, local) = self.connections[n].as_ref().map_or((false, false, false), |slot| {
                let offloads = self.offloads_to(slot.remote);
                let local = matches!(self.route(slot.remote), Route::Local);
                let cuts = offloads.segment && offloads.checksum;
                (cuts || local, cuts && offloads.large, local)
            });
            let Some(slot) = self.connections[n].as_mut() else { return };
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
            let Some(out) = slot.connection.poll(now, &mut self.out[data_at..data_at + room]) else { break };
            // Options make the header longer than DATA_AT allows for
            // (K35): the data moves up behind it. (The connection made
            // the data short enough for the frame.)
            let header = tcp::header_length(out.mss, &out.options);
            if header > tcp::HEADER {
                self.out.copy_within(data_at..data_at + out.payload, at + header);
            }
            let segment = slot.connection.segment_size();
            self.counters.segments_again += u64::from(slot.connection.retransmitted() - again);
            let (remote, described) = (
                slot.remote,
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
            let source = self.source_for(remote);
            let partial = self.card_sums(remote);
            // To this machine itself (K203): no sum at all - the segment
            // goes back in as checked (`take_looped_checked`), and the
            // bytes are not read twice for a sum nobody needs. (Through
            // loopback, the sums were a quarter of the service's time.)
            let cut = large && !local && out.payload > segment;
            let length = if cut {
                tcp::write_segmented(&mut self.out[at..], source, remote, &described, out.payload)
            } else {
                tcp::write_with(&mut self.out[at..], source, remote, &described, out.payload, partial || local)
            };
            self.unsummed = local;
            if partial {
                let segment = if cut { segment as u16 } else { 0 };
                self.hint = Some(Hint { checksum_start: INNER_AT as u16, checksum_offset: tcp::CHECKSUM_AT as u16, segment });
            }
            // Not sent - held back for an address, or dropped for want
            // of room - is the same as lost on the way: the connection
            // sends it again.
            self.dispatch(remote, ipv4::PROTOCOL_TCP, length, now, wire);
        }
        if self.connections[n].as_ref().is_some_and(|slot| slot.connection.state() == State::Closed && (slot.released || slot.waiting)) {
            self.connections[n] = None;
        }
    }

    fn receive_tcp(&mut self, from: Ip, segment: &tcp::Segment<'_>, now: u64, wire: &mut dyn Wire) {
        // (Nothing held back outlives its batch, K228 - even if a batch
        // was never ended.)
        if !self.batching && !self.deferred.is_empty() {
            self.end_of_batch(now, wire);
        }
        if let Some(n) = self.tcp_find(segment.destination_port, from, segment.source_port) {
            if let Some(slot) = self.connections[n].as_mut() {
                let had_gap = slot.connection.has_gap();
                slot.connection.segment(segment, now);
                // In a batch (K228): the first segment of data in order
                // is answered at the batch's end; the second at once,
                // for both (`tcp_flush` takes it off the list) - or the
                // first already, if it alone is ACK_EVERY full-sized
                // segments' bytes (a joined one).
                let in_order = !had_gap && !slot.connection.has_gap();
                if self.batching && !segment.payload.is_empty() && slot.connection.state() == State::Established && in_order {
                    let bytes = segment.payload.len();
                    let full = ACK_EVERY * usize::from(slot.connection.mss_ours());
                    match self.deferred.iter_mut().find(|(m, _, _)| *m == n) {
                        None if ACK_EVERY > 1 && bytes < full => {
                            self.deferred.push((n, 1, bytes));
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
            return self.tcp_flush(n, now, wire);
        }
        // No such connection. A SYN for a port that is listened on
        // makes one - if there is a place, and not too many are
        // waiting there already. If not, nothing is said: the other
        // side will ask again, and there may be room then.
        let opening = segment.flags & (tcp::SYN | tcp::ACK | tcp::RST | tcp::FIN) == tcp::SYN;
        if opening && self.is_listening(segment.destination_port) {
            let waiting = self.connections.iter().flatten().filter(|slot| slot.waiting && slot.local_port == segment.destination_port).count();
            let place = self.connections.iter().position(Option::is_none);
            if let (Some(n), true) = (place, waiting < TCP_BACKLOG) {
                let first = self.first_number(segment.destination_port, from, segment.source_port, now);
                let mut connection = Connection::accept(first, segment, TCP_BUFFERS);
                connection.set_keepalive(Some(crate::tcp::Keepalive::USUAL));
                if matches!(from, Ip::V6(_)) {
                    connection.set_mss_ours(MSS6);
                }
                self.connections[n] = Some(Slot {
                    connection,
                    local_port: segment.destination_port,
                    remote: from,
                    remote_port: segment.source_port,
                    waiting: true,
                    released: false,
                });
                self.tcp_flush(n, now, wire);
            }
            return;
        }
        // Everything else is answered "no such connection": a RST made
        // so that the other side believes it - with the number it
        // expects next (the one it acknowledged), or, if it
        // acknowledged nothing, acknowledging all of its segment.
        // Except a RST itself: two machines could say "no" to each
        // other for ever.
        let nobody = match from {
            Ip::V4(from) => from == Ipv4::NONE || self.is_broadcast(from),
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
        let source = self.source_for(from);
        let length = tcp::write(&mut self.out[inner_at(from)..], source, from, &answer, 0);
        self.counters.refused += 1;
        self.dispatch(from, ipv4::PROTOCOL_TCP, length, now, wire);
    }
}

