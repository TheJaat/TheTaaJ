//! The firewall (K305, firewall-1; docs/design/firewall.md): a stateful
//! filter for a machine that forwards nothing. Every packet not on
//! loopback is judged here, in one of the stack's threads, in order:
//!
//!   1. classified against the flows tracked: new, established,
//!      related, or invalid (dropped);
//!   2. the rules for its direction, in order: the first to match
//!      decides - accept, drop or reject;
//!   3. no rule matched: established and related pass; a new flow out
//!      passes; a new flow in passes only by an implicit allow (the
//!      design's section 6) or the listener policy (section 5);
//!   4. passed: its flow made or moved on - and if there is no room for
//!      a new one, dropped (fail closed).
//!
//! Nothing here touches a card, a clock or a channel: the stack hands
//! in a `Packet` (what it parsed, checksum checked), the time and a
//! `Host` (who listens where, which networks are on which interface),
//! and gets a `Verdict`. So all of it runs in host tests.

use crate::sync::Mutex;
use crate::{Ip, Ipv4, Ipv6};
use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};

pub mod text;
#[cfg(test)]
mod tests;

/// The most rules (the design's 3.1).
pub const RULES_MAX: usize = 64;
/// The most flows tracked at once (4.4).
pub const FLOWS_MAX: usize = STRIPES * PER_STRIPE;
/// The table's stripes, each behind its own lock.
const STRIPES: usize = 16;
/// Flows in a stripe.
const PER_STRIPE: usize = 256;
/// Hash chains in a stripe: twice its flows, so chains stay short.
const BUCKETS: usize = 2 * PER_STRIPE;
/// No flow: the end of a chain or a list.
const NIL: u16 = u16::MAX;
/// Of a stripe, flows opened from outside may hold this many while
/// opening...
const IN_OPENING_MAX: usize = PER_STRIPE / 2;
/// ... and this many in all.
const IN_MAX: usize = PER_STRIPE * 3 / 4;
/// Flows opened from here may hold this many: the rest is kept for
/// flows from outside, so a local program spraying datagrams cannot
/// shut new connections in out (review B5).
const OUT_MAX: usize = PER_STRIPE * 3 / 4;

/// The protocols' numbers, as IPv4 and IPv6 both name them.
pub const TCP: u8 = 6;
pub const UDP: u8 = 17;
pub const ICMP: u8 = 1;
pub const ICMP6: u8 = 58;

/// TCP's flags, as on the wire.
pub const FIN: u8 = 0x01;
pub const SYN: u8 = 0x02;
pub const RST: u8 = 0x04;
pub const ACK: u8 = 0x10;

/// mDNS's port (RFC 6762), taken by the implicit allow of the design's
/// section 6.
pub const MDNS_PORT: u16 = 5353;
/// DHCP's ports, for the log's words only: their answers pass as
/// related (4.3), by no rule of their own.
pub const DHCP_SERVER_PORT: u16 = 67;

/// Timeouts, in ms (4.2, 4.3).
const SECOND: u64 = 1000;
const MINUTE: u64 = 60 * SECOND;
const TCP_OPENING: u64 = 30 * SECOND;
const TCP_ESTABLISHED: u64 = 5 * 24 * 60 * MINUTE;
// (Half closed, a side may go on sending for hours: as long as
// established. The flow ends with the stack's connection anyway -
// `ended` - review S2.)
const TCP_FIN_WAIT: u64 = TCP_ESTABLISHED;
const TCP_CLOSE_WAIT: u64 = TCP_ESTABLISHED;
const TCP_LAST_ACK: u64 = 30 * SECOND;
const TCP_TIME_WAIT: u64 = 2 * MINUTE;
const TCP_CLOSE: u64 = 10 * SECOND;
const UDP_UNANSWERED: u64 = 30 * SECOND;
const UDP_ANSWERED: u64 = 2 * MINUTE;
const ECHO: u64 = 30 * SECOND;
const GROUP: u64 = 30 * SECOND;

/// Rejects answered, for the whole machine: this many at once, then
/// REJECTS_PER_SECOND.
const REJECTS_BURST: u64 = 20;
const REJECTS_PER_SECOND: u64 = 20;
/// Log lines: this many at once, then one a second (8).
const LOG_BURST: u64 = 10;
const LOG_PER_SECOND: u64 = 1;
/// Lines waiting for the service to print them.
const LOG_QUEUE: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Direction {
    /// To this machine.
    In,
    /// From it.
    Out,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Accept,
    Drop,
    /// Dropped, and answered: a RST for TCP, ICMP "port unreachable"
    /// for anything else (in only; out, as Drop).
    Reject,
}

/// A network a rule names: any address, or the first `prefix` bits of
/// an IPv4 or an IPv6 one. An IPv4 network never holds an IPv6 address,
/// nor the other way.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Net {
    Any,
    V4(Ipv4, u8),
    V6(Ipv6, u8),
}

impl Net {
    pub fn holds(&self, ip: Ip) -> bool {
        match (*self, ip) {
            (Net::Any, _) => true,
            (Net::V4(network, prefix), Ip::V4(ip)) => network.same_network(ip, prefix),
            (Net::V6(network, prefix), Ip::V6(ip)) => network.same_network(ip, prefix),
            _ => false,
        }
    }

    /// No bits set past the prefix, and a prefix the family has.
    fn is_exact(&self) -> bool {
        match *self {
            Net::Any => true,
            Net::V4(network, prefix) => prefix <= 32 && network.to_u32() & !Ipv4::mask(prefix) == 0,
            Net::V6(network, prefix) => prefix <= 128 && (usize::from(prefix)..128).all(|bit| network.0[bit / 8] & (0x80 >> (bit % 8)) == 0),
        }
    }
}

/// How often a limit counts.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Per {
    Second,
    Minute,
    Hour,
}

impl Per {
    fn ms(self) -> u64 {
        match self {
            Per::Second => SECOND,
            Per::Minute => MINUTE,
            Per::Hour => 60 * MINUTE,
        }
    }
}

/// At most `count` new flows `per` - and as many at once.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Limit {
    pub count: u16,
    pub per: Per,
}

/// One rule (the design's 3.1). `protocol` 0 is any; `sport` and
/// `port` are ranges, both ends in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rule {
    pub direction: Direction,
    pub interface: Option<u8>,
    pub protocol: u8,
    pub from: Net,
    pub to: Net,
    pub sport: Option<(u16, u16)>,
    pub port: Option<(u16, u16)>,
    pub action: Action,
    pub limit: Option<Limit>,
    pub log: bool,
}

impl Rule {
    /// A rule with nothing but its direction and action: every packet.
    pub const fn new(direction: Direction, action: Action) -> Rule {
        Rule { direction, interface: None, protocol: 0, from: Net::Any, to: Net::Any, sport: None, port: None, action, limit: None, log: false }
    }

    /// Why the rule cannot be, if it cannot: what FirewallSet answers
    /// BAD_REQUEST, and netfilter says.
    pub fn check(&self) -> Result<(), &'static str> {
        if !matches!(self.protocol, 0 | TCP | UDP | ICMP | ICMP6) {
            return Err("a protocol is tcp, udp, icmp or icmp6");
        }
        // (Ports with no protocol: TCP's and UDP's, as K56's were.)
        if (self.sport.is_some() || self.port.is_some()) && matches!(self.protocol, ICMP | ICMP6) {
            return Err("icmp has no ports");
        }
        for (low, high) in [self.sport, self.port].into_iter().flatten() {
            if low == 0 || low > high {
                return Err("a port range is LOW-HIGH, from 1, the low first");
            }
        }
        if !self.from.is_exact() || !self.to.is_exact() {
            return Err("a network has no bits set past its prefix");
        }
        let family = |net: Net| match net {
            Net::Any => 0,
            Net::V4(..) => 4,
            Net::V6(..) => 6,
        };
        let families = (family(self.from), family(self.to));
        if families.0 != 0 && families.1 != 0 && families.0 != families.1 {
            return Err("from and to are of one family, IPv4 or IPv6");
        }
        if (self.protocol == ICMP && (families.0 == 6 || families.1 == 6)) || (self.protocol == ICMP6 && (families.0 == 4 || families.1 == 4)) {
            return Err("icmp is IPv4's, icmp6 IPv6's");
        }
        if let Some(limit) = self.limit {
            if self.action != Action::Accept {
                return Err("a limit is for accept rules");
            }
            if limit.count == 0 {
                return Err("a limit is at least 1");
            }
        }
        Ok(())
    }

    /// Whether the rule is `packet`'s.
    pub fn matches(&self, packet: &Packet) -> bool {
        if self.direction != packet.direction || self.interface.is_some_and(|on| usize::from(on) != packet.on) {
            return false;
        }
        if self.protocol != 0 && self.protocol != packet.protocol {
            return false;
        }
        // (For "in", from is the other machine; for "out", this one.)
        let (source, destination) = match packet.direction {
            Direction::In => (packet.remote, packet.local),
            Direction::Out => (packet.local, packet.remote),
        };
        if !self.from.holds(source) || !self.to.holds(destination) {
            return false;
        }
        if self.sport.is_none() && self.port.is_none() {
            return true;
        }
        // Ports: TCP's and UDP's only.
        if !matches!(packet.protocol, TCP | UDP) {
            return false;
        }
        let (source_port, destination_port) = match packet.direction {
            Direction::In => (packet.remote_port, packet.local_port),
            Direction::Out => (packet.local_port, packet.remote_port),
        };
        let within = |range: Option<(u16, u16)>, port: u16| range.is_none_or(|(low, high)| (low..=high).contains(&port));
        within(self.sport, source_port) && within(self.port, destination_port)
    }

    /// Whether K56's FilterGet can say it (the design's 3.2): in, drop,
    /// any interface, from any or an IPv4 network, to any, protocol any,
    /// TCP, UDP or ICMP, one destination port or none, no source port,
    /// no limit, no log.
    pub fn is_old(&self) -> bool {
        self.direction == Direction::In
            && self.action == Action::Drop
            && self.interface.is_none()
            && matches!(self.from, Net::Any | Net::V4(..))
            && self.to == Net::Any
            && matches!(self.protocol, 0 | TCP | UDP | ICMP)
            && self.sport.is_none()
            && self.port.is_none_or(|(low, high)| low == high)
            && (self.port.is_none() || self.protocol != ICMP)
            && self.limit.is_none()
            && !self.log
    }

    /// K56's rule: packets from `from`/`prefix` (0: anywhere), of
    /// `protocol` (0: any), to `port` here (0: any; a port is TCP's or
    /// UDP's) dropped.
    pub fn from_old(from: Ipv4, prefix: u8, protocol: u8, port: u16) -> Rule {
        let mut rule = Rule::new(Direction::In, Action::Drop);
        let prefix = prefix.min(32);
        rule.from = if prefix == 0 { Net::Any } else { Net::V4(Ipv4::from_u32(from.to_u32() & Ipv4::mask(prefix)), prefix) };
        rule.protocol = protocol;
        if port != 0 {
            rule.port = Some((port, port));
        }
        rule
    }

    /// K56's four numbers, for a rule `is_old` says it can be.
    pub fn old(&self) -> (Ipv4, u8, u8, u16) {
        let (from, prefix) = match self.from {
            Net::V4(network, prefix) => (network, prefix),
            _ => (Ipv4::NONE, 0),
        };
        (from, prefix, self.protocol, self.port.map_or(0, |(port, _)| port))
    }

    /// FirewallRule's bytes (idl/net.idl, FirewallSet 40): RULE_SIZE.
    pub fn to_bytes(&self) -> [u8; RULE_SIZE] {
        let mut bytes = [0u8; RULE_SIZE];
        bytes[0] = match self.direction {
            Direction::In => 0,
            Direction::Out => 1,
        };
        bytes[1] = match self.action {
            Action::Accept => 0,
            Action::Drop => 1,
            Action::Reject => 2,
        };
        bytes[2] = self.protocol;
        bytes[3] = u8::from(self.log);
        bytes[4] = self.interface.unwrap_or(ANY_INTERFACE);
        let mut net = |at: usize, net: Net| match net {
            Net::Any => {}
            Net::V4(address, prefix) => {
                bytes[at] = 4;
                bytes[at + 1] = prefix;
                bytes[at + 2..at + 18].copy_from_slice(&Ipv6::ipv4_mapped(address).0);
            }
            Net::V6(address, prefix) => {
                bytes[at] = 6;
                bytes[at + 1] = prefix;
                bytes[at + 2..at + 18].copy_from_slice(&address.0);
            }
        };
        net(5, self.from);
        net(23, self.to);
        let (low, high) = self.sport.unwrap_or((0, 0));
        bytes[41..43].copy_from_slice(&low.to_le_bytes());
        bytes[43..45].copy_from_slice(&high.to_le_bytes());
        let (low, high) = self.port.unwrap_or((0, 0));
        bytes[45..47].copy_from_slice(&low.to_le_bytes());
        bytes[47..49].copy_from_slice(&high.to_le_bytes());
        if let Some(limit) = self.limit {
            bytes[49..51].copy_from_slice(&limit.count.to_le_bytes());
            bytes[51] = match limit.per {
                Per::Second => 1,
                Per::Minute => 2,
                Per::Hour => 3,
            };
        }
        bytes
    }

    /// From FirewallRule's bytes: None if they are not a rule - a field
    /// out of its range, bytes set that mean nothing, or a rule `check`
    /// refuses.
    pub fn from_bytes(bytes: &[u8]) -> Option<Rule> {
        if bytes.len() != RULE_SIZE || bytes[52..].iter().any(|&byte| byte != 0) {
            return None;
        }
        let direction = match bytes[0] {
            0 => Direction::In,
            1 => Direction::Out,
            _ => return None,
        };
        let action = match bytes[1] {
            0 => Action::Accept,
            1 => Action::Drop,
            2 => Action::Reject,
            _ => return None,
        };
        let log = match bytes[3] {
            0 => false,
            1 => true,
            _ => return None,
        };
        let interface = (bytes[4] != ANY_INTERFACE).then_some(bytes[4]);
        let net = |at: usize| -> Option<Net> {
            let address: [u8; 16] = bytes[at + 2..at + 18].try_into().ok()?;
            match bytes[at] {
                0 if bytes[at + 1] == 0 && address == [0; 16] => Some(Net::Any),
                4 => Some(Net::V4(Ipv6(address).to_ipv4_mapped()?, bytes[at + 1])),
                6 if Ipv6(address).to_ipv4_mapped().is_none() => Some(Net::V6(Ipv6(address), bytes[at + 1])),
                _ => None,
            }
        };
        let word = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
        let range = |low: u16, high: u16| if low == 0 && high == 0 { Ok(None) } else if low == 0 { Err(()) } else { Ok(Some((low, high))) };
        let limit = match (word(49), bytes[51]) {
            (0, 0) => None,
            (count, 1) => Some(Limit { count, per: Per::Second }),
            (count, 2) => Some(Limit { count, per: Per::Minute }),
            (count, 3) => Some(Limit { count, per: Per::Hour }),
            _ => return None,
        };
        let rule = Rule {
            direction,
            interface,
            protocol: bytes[2],
            from: net(5)?,
            to: net(23)?,
            sport: range(word(41), word(43)).ok()?,
            port: range(word(45), word(47)).ok()?,
            action,
            limit,
            log,
        };
        rule.check().ok()?;
        Some(rule)
    }
}

/// A rule's bytes in FirewallSet and FirewallGet.
pub const RULE_SIZE: usize = 56;
/// A rule for every interface, in its bytes.
const ANY_INTERFACE: u8 = 0xFF;

/// Which listeners are reachable from the network with no rule (the
/// design's section 5).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Listeners {
    /// None: only rules open ports.
    Closed,
    /// Those made through "net.admin" or "net.ssh".
    Admin,
    /// All.
    All,
}

/// What is judged when no rule decides, and whether its drops are
/// logged.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Policy {
    pub listeners: Listeners,
    pub log: bool,
}

impl Policy {
    /// FirewallSet's policy byte.
    pub fn to_byte(self) -> u8 {
        let listeners = match self.listeners {
            Listeners::Closed => 0,
            Listeners::Admin => 1,
            Listeners::All => 2,
        };
        listeners | if self.log { 0x80 } else { 0 }
    }

    pub fn from_byte(byte: u8) -> Option<Policy> {
        let listeners = match byte & 0x7F {
            0 => Listeners::Closed,
            1 => Listeners::Admin,
            2 => Listeners::All,
            _ => return None,
        };
        Some(Policy { listeners, log: byte & 0x80 != 0 })
    }
}

/// The rules and the policy: the built-in default (the design's
/// section 5), or an administrator's.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Config {
    pub policy: Policy,
    pub rules: Vec<Rule>,
}

impl Config {
    /// What a machine has with no /etc/firewall.
    pub fn default_config() -> Config {
        // (No SSH rule: the machine's sshd listens through "net.ssh", let
        // in by the listener policy; a limit for all sources together
        // would let forged SYNs shut every administrator out - review S1.)
        let mut ping = Rule::new(Direction::In, Action::Accept);
        ping.protocol = ICMP;
        let mut ping6 = Rule::new(Direction::In, Action::Accept);
        ping6.protocol = ICMP6;
        Config { policy: Policy { listeners: Listeners::Admin, log: true }, rules: alloc::vec![ping, ping6] }
    }

    /// What a damaged /etc/firewall leaves (the design's section 9):
    /// nothing new comes in.
    pub fn closed() -> Config {
        Config { policy: Policy { listeners: Listeners::Closed, log: true }, rules: Vec::new() }
    }

    /// Whether every rule checks, and there are not too many.
    pub fn check(&self) -> Result<(), &'static str> {
        if self.rules.len() > RULES_MAX {
            return Err("more rules than the firewall has room for (64)");
        }
        self.rules.iter().try_for_each(Rule::check)
    }
}

/// A token bucket: `count` at once, then `count` each `per`. Kept in
/// thousandths of a token, so a slow rate (30 an hour) still refills.
#[derive(Clone, Copy, Debug)]
struct Bucket {
    milli: u64,
    at: u64,
}

impl Bucket {
    fn full(count: u64) -> Bucket {
        Bucket { milli: count * 1000, at: 0 }
    }

    /// One token, if there is one, at `now` (ms).
    fn take(&mut self, count: u64, per_ms: u64, now: u64) -> bool {
        let most = count * 1000;
        if now > self.at {
            let more = (now - self.at).saturating_mul(count).saturating_mul(1000) / per_ms.max(1);
            self.milli = self.milli.saturating_add(more).min(most);
            self.at = now;
        }
        if self.milli >= 1000 {
            self.milli -= 1000;
            true
        } else {
            false
        }
    }
}

/// The rules as a shard has them (in the stack's `Tables`), with each
/// rule's counter and limit's bucket - shared by every thread that has
/// this set, so the counts and limits are the machine's.
pub struct RuleSet {
    pub config: Config,
    hits: Vec<AtomicU64>,
    buckets: Vec<Mutex<Bucket>>,
    /// Whether any rule is for packets in, and any for out: a direction
    /// with none skips the rules.
    any_in: bool,
    any_out: bool,
}

impl RuleSet {
    pub fn new(config: Config) -> RuleSet {
        let hits = config.rules.iter().map(|_| AtomicU64::new(0)).collect();
        let buckets = config.rules.iter().map(|rule| Mutex::new(Bucket::full(rule.limit.map_or(0, |limit| u64::from(limit.count))))).collect();
        let any_in = config.rules.iter().any(|rule| rule.direction == Direction::In);
        let any_out = config.rules.iter().any(|rule| rule.direction == Direction::Out);
        RuleSet { config, hits, buckets, any_in, any_out }
    }

    /// Each rule's count of the packets it decided.
    pub fn hits(&self) -> Vec<u64> {
        self.hits.iter().map(|hit| hit.load(Ordering::Relaxed)).collect()
    }
}

/// Who holds a port open (TCP listening, or a UDP socket bound).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Opened {
    /// Nobody.
    No,
    /// A program on "net".
    Net,
    /// A program on "net.admin" or "net.ssh".
    Admin,
}

/// What the firewall asks of the stack.
pub trait Host {
    /// Who holds `port` of `protocol` (TCP or UDP) open.
    fn opened(&self, protocol: u8, port: u16) -> Opened;
    /// Whether `remote` is on interface `on`'s own network (IPv4), or
    /// link-local or on one of its prefixes (IPv6).
    fn on_link(&self, on: usize, remote: Ip) -> bool;
}

/// TCP's part of a packet.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Tcp {
    pub flags: u8,
    pub sequence: u32,
    pub acknowledgment: u32,
    pub window: u16,
    /// The window scale option, in a SYN.
    pub scale: Option<u8>,
    /// What the segment takes of the sequence numbers: its data, and
    /// one for a SYN and one for a FIN.
    pub length: u32,
}

/// What an ICMP error quotes: the start of a packet it is about.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Quoted {
    pub protocol: u8,
    pub source: Ip,
    pub destination: Ip,
    /// Its ports (TCP, UDP), or an echo's identifier as the first.
    pub source_port: u16,
    pub destination_port: u16,
}

/// What kind of packet it is, beyond its protocol.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Tcp(Tcp),
    Udp,
    /// An echo request or reply (ICMP or ICMPv6), with its identifier in
    /// `local_port`... as the flow's key has it.
    EchoRequest,
    EchoReply,
    /// An ICMP or ICMPv6 error about a packet this machine sent (in), or
    /// one this machine sends (out).
    Error(Quoted),
    /// Neighbour Discovery (ICMPv6 133-137, hop limit 255).
    Neighbour,
    /// Any other ICMP message.
    Other,
}

/// A packet as the firewall judges it: from this machine's side.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Packet {
    pub direction: Direction,
    /// The interface it came on or goes out of.
    pub on: usize,
    /// TCP, UDP, ICMP or ICMP6 (what rules name).
    pub protocol: u8,
    pub local: Ip,
    pub remote: Ip,
    /// TCP's and UDP's ports; an echo's identifier as `local_port`.
    pub local_port: u16,
    pub remote_port: u16,
    pub kind: Kind,
    /// To a group or to everyone (in), or sent to one (out).
    pub group: bool,
    /// It came with a TTL or hop limit of 255: from this link, as mDNS
    /// asks (RFC 6762 11). Packets out: true.
    pub hop255: bool,
}

/// Why a packet was dropped.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cause {
    /// Rule n (from 0).
    Rule(usize),
    /// No rule, and a new flow in that the policy does not let in.
    Policy,
    /// Fits no flow and starts none (4).
    Invalid,
    /// Rule n's limit (an accept rule's) was reached.
    Limited(usize),
    /// No room in the table (4.4).
    NoRoom,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    Pass,
    Drop(Cause),
    /// Dropped, and to be answered (in only).
    Reject(Cause),
}

/// The firewall's counts (the design's section 8).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Counts {
    pub new_in: u64,
    pub new_out: u64,
    pub policy: u64,
    pub rules: u64,
    pub invalid: u64,
    pub limited: u64,
    pub no_room: u64,
    pub rejected: u64,
    pub evicted: u64,
    pub flows: u64,
    pub opening: u64,
}

/// How many counts `Counts::to_bytes` writes, u64 each.
pub const COUNTS: usize = 11;

impl Counts {
    pub fn to_array(self) -> [u64; COUNTS] {
        [self.new_in, self.new_out, self.policy, self.rules, self.invalid, self.limited, self.no_room, self.rejected, self.evicted, self.flows, self.opening]
    }

    pub fn from_array(a: [u64; COUNTS]) -> Counts {
        Counts { new_in: a[0], new_out: a[1], policy: a[2], rules: a[3], invalid: a[4], limited: a[5], no_room: a[6], rejected: a[7], evicted: a[8], flows: a[9], opening: a[10] }
    }
}

#[derive(Default)]
struct Counters {
    new_in: AtomicU64,
    new_out: AtomicU64,
    policy: AtomicU64,
    rules: AtomicU64,
    invalid: AtomicU64,
    limited: AtomicU64,
    no_room: AtomicU64,
    rejected: AtomicU64,
    evicted: AtomicU64,
}

/// A TCP flow's state (the design's 4.2), from the opener's view.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TcpState {
    SynSent,
    SynSent2,
    SynRecv,
    Established,
    FinWait,
    CloseWait,
    LastAck,
    TimeWait,
    Close,
}

impl TcpState {
    fn timeout(self) -> u64 {
        match self {
            TcpState::SynSent | TcpState::SynSent2 | TcpState::SynRecv => TCP_OPENING,
            TcpState::Established => TCP_ESTABLISHED,
            TcpState::FinWait => TCP_FIN_WAIT,
            TcpState::CloseWait => TCP_CLOSE_WAIT,
            TcpState::LastAck => TCP_LAST_ACK,
            TcpState::TimeWait => TCP_TIME_WAIT,
            TcpState::Close => TCP_CLOSE,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            TcpState::SynSent => "syn-sent",
            TcpState::SynSent2 => "syn-sent2",
            TcpState::SynRecv => "syn-received",
            TcpState::Established => "established",
            TcpState::FinWait => "fin-wait",
            TcpState::CloseWait => "close-wait",
            TcpState::LastAck => "last-ack",
            TcpState::TimeWait => "time-wait",
            TcpState::Close => "closed",
        }
    }

    fn opening(self) -> bool {
        matches!(self, TcpState::SynSent | TcpState::SynSent2 | TcpState::SynRecv)
    }

    fn from_byte(byte: u8) -> Option<TcpState> {
        [TcpState::SynSent, TcpState::SynSent2, TcpState::SynRecv, TcpState::Established, TcpState::FinWait, TcpState::CloseWait, TcpState::LastAck, TcpState::TimeWait, TcpState::Close].get(usize::from(byte)).copied()
    }

    fn to_byte(self) -> u8 {
        self as u8
    }
}

/// One side of a TCP flow, as seen (4.2).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct Side {
    /// Whether `end` is known yet.
    known: bool,
    /// The highest sequence number + length this side sent.
    end: u32,
    /// Its largest window, scaled.
    maxwin: u32,
    /// The window scale its SYN offered.
    scale: Option<u8>,
    /// Its FIN: sent, and the number just after it.
    fin: Option<u32>,
    /// Its FIN acknowledged by the other side.
    fin_acked: bool,
    /// Its SYN acknowledged by the other side: the handshake is over
    /// when both are (the fourth code review - an ACK from either side,
    /// of anything, no longer ends it).
    syn_acked: bool,
    /// Its SYN acknowledged the other side's, so it is no blind forgery:
    /// from then on a SYN of its in the handshake moves `end` only if it
    /// acknowledges the same (a forged SYN+ACK after the real one).
    syn_proven: bool,
    /// The other side's: the number this machine last said it expects
    /// of it (the highest acknowledgment sent from here). A RST from
    /// outside is judged by it - the stack's own `receive_next` - and
    /// not by `end`, which what comes from outside moves: forged
    /// segments far apart, or a forged SYN in the handshake, once moved
    /// it where a blind RST then closed a live connection's flow (the
    /// fifth code review).
    heard: Option<u32>,
    /// A SYN of its seen: so whether windows are scaled is known.
    synced: bool,
}

/// After, in TCP's numbers (a wraps past b).
fn after(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) > 0
}

/// A flow's key: protocol, local address, local port (or an echo's
/// identifier), remote address, remote port, and whether it is a group's
/// answers' (local and remote then all zeros, 4.3).
type Key = [u8; 38];

/// `group`: the interface a group flow's datagram went out of - its
/// answers come back there, and two cards asking for DHCP at once each
/// need their own (the second code review: one flow for both, and the
/// second card's OFFER was dropped).
fn key(protocol: u8, local: Ip, local_port: u16, remote: Ip, remote_port: u16, group: Option<usize>) -> Key {
    let mut key = [0u8; 38];
    key[0] = protocol;
    if group.is_none() {
        key[1..17].copy_from_slice(&local.to_ipv6().0);
        key[19..35].copy_from_slice(&remote.to_ipv6().0);
    }
    key[17..19].copy_from_slice(&local_port.to_be_bytes());
    key[35..37].copy_from_slice(&remote_port.to_be_bytes());
    // (0: not a group flow; 1 + the interface: one.)
    key[37] = group.map_or(0, |on| u8::try_from(on).unwrap_or(u8::MAX - 1).saturating_add(1));
    key
}

/// What a flow is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Tcp(TcpState),
    /// UDP: whether the other side has answered.
    Udp { answered: bool },
    Echo { answered: bool },
    /// Answers to a datagram sent to a group or to everyone (4.3).
    Group,
}

#[derive(Clone, Copy)]
struct Flow {
    key: Key,
    /// The next in its hash chain, or the next free place.
    chain: u16,
    /// Its neighbours on its stripe's opening list.
    previous: u16,
    next: u16,
    used: bool,
    /// On an opening list.
    opening: bool,
    /// Opened from outside (the first packet came in).
    from_outside: bool,
    on: u8,
    state: State,
    expires: u64,
    /// TCP: this machine's side and the other's.
    local: Side,
    remote: Side,
    packets: u64,
}

impl Flow {
    const EMPTY: Flow = Flow {
        key: [0; 38],
        chain: NIL,
        previous: NIL,
        next: NIL,
        used: false,
        opening: false,
        from_outside: false,
        on: 0,
        state: State::Group,
        expires: 0,
        local: Side { known: false, end: 0, maxwin: 0, scale: None, fin: None, fin_acked: false, syn_acked: false, syn_proven: false, heard: None, synced: false },
        remote: Side { known: false, end: 0, maxwin: 0, scale: None, fin: None, fin_acked: false, syn_acked: false, syn_proven: false, heard: None, synced: false },
        packets: 0,
    };

    /// On an eviction list: opening, or opened from outside and not an
    /// established TCP connection - a datagram's flow from outside is
    /// earned by nothing (a forged source gets this machine's answer
    /// too), so it never holds its place against a new one (review B5).
    /// Nor does a TCP flow that is over (LAST-ACK, TIME-WAIT, closed):
    /// forged SYNs to a port a rule opens but nobody listens on each
    /// leave a closed flow behind (the stack's RST), and 3072 of them
    /// held every place from outside for their 10 s - sshd's SYN then
    /// found no room (the second code review). Losing one costs only its
    /// last late segments, dropped as invalid.
    fn evictable(&self) -> bool {
        self.is_opening()
            || (self.from_outside && !matches!(self.state, State::Tcp(_)))
            || matches!(self.state, State::Tcp(TcpState::LastAck | TcpState::TimeWait | TcpState::Close))
    }

    fn is_opening(&self) -> bool {
        match self.state {
            State::Tcp(state) => state.opening(),
            State::Udp { answered } | State::Echo { answered } => !answered,
            State::Group => true,
        }
    }
}

/// A list of flows, oldest first (by the order they were put on it).
#[derive(Clone, Copy)]
struct List {
    head: u16,
    tail: u16,
    length: usize,
}

impl List {
    const EMPTY: List = List { head: NIL, tail: NIL, length: 0 };
}

/// A stripe of the table: its flows, their hash chains, the free places,
/// and the opening flows, from outside and from here, oldest first.
struct Stripe {
    flows: Vec<Flow>,
    buckets: Vec<u16>,
    free: u16,
    used: usize,
    opening_in: List,
    opening_out: List,
    /// Flows opened from outside, in all.
    from_outside: usize,
}

impl Stripe {
    fn new() -> Stripe {
        let mut flows = alloc::vec![Flow::EMPTY; PER_STRIPE];
        for (n, flow) in flows.iter_mut().enumerate() {
            flow.chain = if n + 1 < PER_STRIPE { (n + 1) as u16 } else { NIL };
        }
        Stripe { flows, buckets: alloc::vec![NIL; BUCKETS], free: 0, used: 0, opening_in: List::EMPTY, opening_out: List::EMPTY, from_outside: 0 }
    }

    /// The place of the flow with `key` in chain `bucket`, if any.
    fn find(&self, bucket: usize, key: &Key) -> Option<u16> {
        let mut at = self.buckets[bucket];
        while at != NIL {
            let flow = &self.flows[usize::from(at)];
            if flow.key == *key {
                return Some(at);
            }
            at = flow.chain;
        }
        None
    }

    fn list(&mut self, from_outside: bool) -> &mut List {
        if from_outside {
            &mut self.opening_in
        } else {
            &mut self.opening_out
        }
    }

    fn unlist(&mut self, at: u16) {
        let flow = self.flows[usize::from(at)];
        if !flow.opening {
            return;
        }
        let (previous, next) = (flow.previous, flow.next);
        if previous != NIL {
            self.flows[usize::from(previous)].next = next;
        } else {
            self.list(flow.from_outside).head = next;
        }
        if next != NIL {
            self.flows[usize::from(next)].previous = previous;
        } else {
            self.list(flow.from_outside).tail = previous;
        }
        self.list(flow.from_outside).length -= 1;
        let flow = &mut self.flows[usize::from(at)];
        flow.opening = false;
        flow.previous = NIL;
        flow.next = NIL;
    }

    fn enlist(&mut self, at: u16) {
        let from_outside = self.flows[usize::from(at)].from_outside;
        let tail = self.list(from_outside).tail;
        {
            let flow = &mut self.flows[usize::from(at)];
            flow.opening = true;
            flow.previous = tail;
            flow.next = NIL;
        }
        if tail != NIL {
            self.flows[usize::from(tail)].next = at;
        } else {
            self.list(from_outside).head = at;
        }
        let list = self.list(from_outside);
        list.tail = at;
        list.length += 1;
    }

    /// Keeps a flow's place on the opening lists as its state says.
    fn relist(&mut self, at: u16) {
        let flow = self.flows[usize::from(at)];
        match (flow.opening, flow.evictable()) {
            (true, false) => self.unlist(at),
            (false, true) => self.enlist(at),
            _ => {}
        }
    }

    /// The flow at `at` let go.
    fn remove(&mut self, bucket: usize, at: u16) {
        self.unlist(at);
        let mut link = self.buckets[bucket];
        if link == at {
            self.buckets[bucket] = self.flows[usize::from(at)].chain;
        } else {
            while link != NIL {
                let next = self.flows[usize::from(link)].chain;
                if next == at {
                    self.flows[usize::from(link)].chain = self.flows[usize::from(at)].chain;
                    break;
                }
                link = next;
            }
        }
        if self.flows[usize::from(at)].from_outside {
            self.from_outside -= 1;
        }
        self.flows[usize::from(at)] = Flow { chain: self.free, ..Flow::EMPTY };
        self.free = at;
        self.used -= 1;
    }

    /// A free place for a new flow: from outside (`from_outside`) only
    /// within IN_OPENING_MAX and IN_MAX, taking the oldest opening flow
    /// from outside if it must; from here, a free place, else the
    /// oldest opening flow from outside, else from here. None: no room
    /// (fail closed). `hash_of` finds an evicted flow's chain.
    fn place(&mut self, from_outside: bool, evicted: &mut u64, hash_of: &dyn Fn(&Key) -> u64) -> Option<u16> {
        let evict = |stripe: &mut Stripe, list_of_outside: bool, evicted: &mut u64| -> bool {
            let head = stripe.list(list_of_outside).head;
            if head == NIL {
                return false;
            }
            let bucket = bucket_of(hash_of(&stripe.flows[usize::from(head)].key));
            stripe.remove(bucket, head);
            *evicted += 1;
            true
        };
        if from_outside {
            let full = self.free == NIL || self.opening_in.length >= IN_OPENING_MAX || self.from_outside >= IN_MAX;
            if full && !evict(self, true, evicted) {
                return None;
            }
            // (Evicting one from outside freed a place, and made room
            // within both limits.)
        } else if self.used - self.from_outside >= OUT_MAX {
            // Its own share full: only its own oldest opening flow goes.
            if !evict(self, false, evicted) {
                return None;
            }
        } else if self.free == NIL && !evict(self, true, evicted) && !evict(self, false, evicted) {
            return None;
        }
        let at = self.free;
        if at == NIL {
            return None;
        }
        self.free = self.flows[usize::from(at)].chain;
        self.used += 1;
        Some(at)
    }
}

fn bucket_of(hash: u64) -> usize {
    ((hash >> 8) as usize) % BUCKETS
}

fn stripe_of(hash: u64) -> usize {
    (hash as usize) % STRIPES
}

/// A log line waiting, and the log's own limit.
struct Log {
    lines: VecDeque<String>,
    bucket: Bucket,
    /// Lines not logged since the last that was.
    unsaid: u64,
}

/// One flow, as `netfilter flows` shows it (FirewallFlow's bytes).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FlowView {
    pub protocol: u8,
    /// "tcp established", "udp answered", ...: the state's byte.
    pub state: u8,
    pub from_outside: bool,
    pub group: bool,
    pub on: u8,
    pub local: Ip,
    pub local_port: u16,
    pub remote: Ip,
    pub remote_port: u16,
    /// ms left.
    pub left: u64,
    pub packets: u64,
}

/// A flow's bytes in FirewallFlowList.
pub const FLOW_SIZE: usize = 56;

impl FlowView {
    /// The state in words.
    pub fn state_name(&self) -> &'static str {
        match self.protocol {
            TCP => TcpState::from_byte(self.state).map_or("?", TcpState::name),
            _ if self.group => "group-answers",
            _ if self.state == 1 => "answered",
            _ => "unanswered",
        }
    }

    pub fn to_bytes(&self) -> [u8; FLOW_SIZE] {
        let mut bytes = [0u8; FLOW_SIZE];
        bytes[0] = self.protocol;
        bytes[1] = self.state;
        bytes[2] = u8::from(self.from_outside) | u8::from(self.group) << 1;
        bytes[3] = self.on;
        bytes[4..20].copy_from_slice(&self.local.to_ipv6().0);
        bytes[20..22].copy_from_slice(&self.local_port.to_le_bytes());
        bytes[22..38].copy_from_slice(&self.remote.to_ipv6().0);
        bytes[38..40].copy_from_slice(&self.remote_port.to_le_bytes());
        bytes[40..48].copy_from_slice(&self.left.to_le_bytes());
        bytes[48..56].copy_from_slice(&self.packets.to_le_bytes());
        bytes
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<FlowView> {
        if bytes.len() != FLOW_SIZE {
            return None;
        }
        let ip = |at: usize| Ip::from_ipv6(Ipv6(bytes[at..at + 16].try_into().unwrap_or([0; 16])));
        let word = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
        let long = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap_or([0; 8]));
        Some(FlowView {
            protocol: bytes[0],
            state: bytes[1],
            from_outside: bytes[2] & 1 != 0,
            group: bytes[2] & 2 != 0,
            on: bytes[3],
            local: ip(4),
            local_port: word(20),
            remote: ip(22),
            remote_port: word(38),
            left: long(40),
            packets: long(48),
        })
    }
}

/// The firewall: its flows and counters, shared by the stack's threads
/// (in the stack's `Common`). The rules are the caller's (`RuleSet`).
///
/// Locks: a stripe, then a rule's bucket, then the rejects' bucket,
/// then the log - in that order when more than one is held; and, with a
/// stripe held, the `Host`'s answers may take the stack's open ports'
/// lock (never held while a stripe is taken).
pub struct Firewall {
    stripes: Vec<Mutex<Stripe>>,
    /// SipHash's key, from the stack's secret (`seed`).
    key: [AtomicU64; 2],
    counters: Counters,
    rejects: Mutex<Bucket>,
    log: Mutex<Log>,
    /// The next stripe `sweep` looks at.
    sweep_at: AtomicU64,
}

impl Default for Firewall {
    fn default() -> Firewall {
        Firewall::new()
    }
}

impl Firewall {
    pub fn new() -> Firewall {
        Firewall {
            stripes: (0..STRIPES).map(|_| Mutex::new(Stripe::new())).collect(),
            key: [AtomicU64::new(0x0123_4567_89ab_cdef), AtomicU64::new(0xfedc_ba98_7654_3210)],
            counters: Counters::default(),
            rejects: Mutex::new(Bucket::full(REJECTS_BURST)),
            log: Mutex::new(Log { lines: VecDeque::new(), bucket: Bucket::full(LOG_BURST), unsaid: 0 }),
            sweep_at: AtomicU64::new(0),
        }
    }

    /// The hash's key, from the stack's secret: before any flow is made
    /// (a key changed under flows would lose them; so the table is
    /// emptied).
    pub fn seed(&self, key: [u64; 2]) {
        self.key[0].store(key[0], Ordering::Relaxed);
        self.key[1].store(key[1], Ordering::Relaxed);
        for stripe in &self.stripes {
            *stripe.lock() = Stripe::new();
        }
    }

    fn hash(&self, key: &Key) -> u64 {
        crate::siphash::siphash24(&[self.key[0].load(Ordering::Relaxed), self.key[1].load(Ordering::Relaxed)], key)
    }

    /// Judges `packet` at `now` (ms) by `rules`, and moves its flow on
    /// if it passes. See the module's words for the order.
    pub fn judge(&self, rules: &RuleSet, host: &dyn Host, packet: &Packet, now: u64) -> Verdict {
        let verdict = self.judged(rules, host, packet, now);
        match verdict {
            Verdict::Pass => {}
            Verdict::Drop(cause) | Verdict::Reject(cause) => {
                let counter = match cause {
                    Cause::Rule(_) => &self.counters.rules,
                    Cause::Policy => &self.counters.policy,
                    Cause::Invalid => &self.counters.invalid,
                    Cause::Limited(_) => &self.counters.limited,
                    Cause::NoRoom => &self.counters.no_room,
                };
                counter.fetch_add(1, Ordering::Relaxed);
                let logged = match cause {
                    Cause::Rule(n) | Cause::Limited(n) => rules.config.rules.get(n).is_some_and(|rule| rule.log) || (matches!(cause, Cause::Limited(_)) && rules.config.policy.log),
                    Cause::Policy | Cause::NoRoom => rules.config.policy.log,
                    // (The wire's noise - late segments of closed
                    // connections - would fill the log: counted only.)
                    Cause::Invalid => false,
                };
                // (Not what came to a group or to everyone: a network's
                // broadcasts would fill the log.)
                if logged && !(packet.direction == Direction::In && packet.group) {
                    self.say(packet, verdict, now);
                }
            }
        }
        // A reject is answered only within the machine's limit; past it,
        // a plain drop (so it is no way to make this machine send).
        if let Verdict::Reject(cause) = verdict {
            if !self.rejects.lock().take(REJECTS_BURST, SECOND * REJECTS_BURST / REJECTS_PER_SECOND, now) {
                return Verdict::Drop(cause);
            }
            self.counters.rejected.fetch_add(1, Ordering::Relaxed);
        }
        verdict
    }

    fn judged(&self, rules: &RuleSet, host: &dyn Host, packet: &Packet, now: u64) -> Verdict {
        // An ICMP error is about the flow it quotes; it never makes one.
        if let Kind::Error(quoted) = packet.kind {
            let related = packet.direction == Direction::Out || self.quotes_a_flow(&quoted, now);
            if !related {
                return Verdict::Drop(Cause::Invalid);
            }
            return match self.rules(rules, packet, false, now) {
                Some(verdict) => verdict,
                None => Verdict::Pass,
            };
        }
        // Neighbour Discovery and other ICMP: no flow.
        if matches!(packet.kind, Kind::Neighbour) {
            return self.rules(rules, packet, false, now).unwrap_or(Verdict::Pass);
        }
        if matches!(packet.kind, Kind::Other) {
            return match self.rules(rules, packet, true, now) {
                Some(verdict) => verdict,
                None if packet.direction == Direction::Out => Verdict::Pass,
                // (What the stack does not take - router solicitations,
                // MLD, timestamps: the wire's noise, not logged.)
                None => Verdict::Drop(Cause::Invalid),
            };
        }
        let group = packet.direction == Direction::Out && packet.group && packet.kind == Kind::Udp && answers_awaited(packet);
        let exact = key(packet.protocol, packet.local, packet.local_port, packet.remote, packet.remote_port, group.then_some(packet.on));
        let hash = self.hash(&exact);
        let mut stripe = self.stripes[stripe_of(hash)].lock();
        let bucket = bucket_of(hash);
        let mut found = stripe.find(bucket, &exact);
        // Expired: as if not there.
        if let Some(at) = found {
            if stripe.flows[usize::from(at)].expires <= now {
                stripe.remove(bucket, at);
                found = None;
            }
        }
        match found {
            Some(at) => {
                // What the flow would become; a TCP flow that ended and is
                // opened again is a new flow (4.2).
                let mut flow = stripe.flows[usize::from(at)];
                match step(&mut flow, packet, now) {
                    Step::Invalid => Verdict::Drop(Cause::Invalid),
                    Step::Reopen => {
                        let verdict = self.new_flow_verdict(rules, host, packet, now);
                        if verdict != Verdict::Pass {
                            return verdict;
                        }
                        stripe.remove(bucket, at);
                        self.make(&mut stripe, bucket, exact, packet, now)
                    }
                    Step::Fits => {
                        if let Some(verdict) = self.rules(rules, packet, false, now) {
                            if verdict != Verdict::Pass {
                                return verdict;
                            }
                        }
                        stripe.flows[usize::from(at)] = flow;
                        stripe.relist(at);
                        Verdict::Pass
                    }
                }
            }
            None => {
                drop(stripe);
                // Answers to a datagram sent to a group (4.3).
                if packet.direction == Direction::In && packet.kind == Kind::Udp && self.group_answer(host, packet, now) {
                    return self.rules(rules, packet, false, now).unwrap_or(Verdict::Pass);
                }
                // Sent to a group or to everyone: judged, and never a
                // flow - so the wire's broadcasts fill no table.
                if packet.direction == Direction::In && packet.group {
                    return self.new_flow_verdict(rules, host, packet, now);
                }
                match packet.kind {
                    Kind::Tcp(tcp) => {
                        let opening = tcp.flags & (SYN | ACK | RST | FIN) == SYN;
                        match packet.direction {
                            Direction::In if !opening => return Verdict::Drop(Cause::Invalid),
                            // A RST from here needs no flow, and makes none.
                            Direction::Out if tcp.flags & RST != 0 => return self.rules(rules, packet, false, now).unwrap_or(Verdict::Pass),
                            _ => {}
                        }
                    }
                    // A reply nobody asked for.
                    Kind::EchoReply if packet.direction == Direction::In => return Verdict::Drop(Cause::Invalid),
                    // A ping in: judged, and no flow - a forged ping's
                    // answered flow would hold a place nobody earned
                    // (review B5); the answer out needs none.
                    Kind::EchoRequest if packet.direction == Direction::In => return self.new_flow_verdict(rules, host, packet, now),
                    Kind::EchoReply => return self.rules(rules, packet, false, now).unwrap_or(Verdict::Pass),
                    _ => {}
                }
                let verdict = self.new_flow_verdict(rules, host, packet, now);
                if verdict != Verdict::Pass {
                    return verdict;
                }
                let mut stripe = self.stripes[stripe_of(hash)].lock();
                // (Another thread may have made it meanwhile.)
                if let Some(at) = stripe.find(bucket, &exact) {
                    let mut flow = stripe.flows[usize::from(at)];
                    if step(&mut flow, packet, now) == Step::Fits {
                        stripe.flows[usize::from(at)] = flow;
                        stripe.relist(at);
                    }
                    return Verdict::Pass;
                }
                self.make(&mut stripe, bucket, exact, packet, now)
            }
        }
    }

    /// A new flow's packet: the rules, then the policy.
    fn new_flow_verdict(&self, rules: &RuleSet, host: &dyn Host, packet: &Packet, now: u64) -> Verdict {
        if let Some(verdict) = self.rules(rules, packet, true, now) {
            return verdict;
        }
        if packet.direction == Direction::Out || implicitly_allowed(rules.config.policy, host, packet) {
            Verdict::Pass
        } else {
            Verdict::Drop(Cause::Policy)
        }
    }

    /// The first rule that matches, if any, as a verdict; `new`: the
    /// packet starts a flow (a limit counts only those).
    fn rules(&self, rules: &RuleSet, packet: &Packet, new: bool, now: u64) -> Option<Verdict> {
        let any = match packet.direction {
            Direction::In => rules.any_in,
            Direction::Out => rules.any_out,
        };
        if !any {
            return None;
        }
        // Neighbour Discovery is judged only by rules that name icmp6
        // (review of the code, 4a): K56's "drop from anywhere" never held
        // for ICMPv6, and a rule for any protocol would cut this machine
        // off its IPv6 link.
        let neighbourly = matches!(packet.kind, Kind::Neighbour);
        let n = rules.config.rules.iter().position(|rule| (!neighbourly || rule.protocol == ICMP6) && rule.matches(packet))?;
        let rule = &rules.config.rules[n];
        rules.hits[n].fetch_add(1, Ordering::Relaxed);
        Some(match rule.action {
            Action::Accept => match rule.limit {
                Some(limit) if new => {
                    if rules.buckets[n].lock().take(u64::from(limit.count), limit.per.ms(), now) {
                        Verdict::Pass
                    } else {
                        Verdict::Drop(Cause::Limited(n))
                    }
                }
                _ => Verdict::Pass,
            },
            Action::Drop => Verdict::Drop(Cause::Rule(n)),
            Action::Reject if packet.direction == Direction::In => Verdict::Reject(Cause::Rule(n)),
            Action::Reject => Verdict::Drop(Cause::Rule(n)),
        })
    }

    /// A new flow made for `packet` at `bucket` of `stripe`, if there is
    /// room: Pass, or Drop(NoRoom).
    fn make(&self, stripe: &mut Stripe, bucket: usize, key: Key, packet: &Packet, now: u64) -> Verdict {
        let from_outside = packet.direction == Direction::In;
        let mut evicted = 0;
        let place = stripe.place(from_outside, &mut evicted, &|key| self.hash(key));
        self.counters.evicted.fetch_add(evicted, Ordering::Relaxed);
        let Some(at) = place else { return Verdict::Drop(Cause::NoRoom) };
        let state = match packet.kind {
            // (From the opener's view: its SYN sent, whichever side it is.)
            Kind::Tcp(_) => State::Tcp(TcpState::SynSent),
            Kind::Udp if packet.group && packet.direction == Direction::Out && answers_awaited(packet) => State::Group,
            Kind::Udp => State::Udp { answered: false },
            _ => State::Echo { answered: false },
        };
        let mut flow = Flow { key, chain: stripe.buckets[bucket], used: true, from_outside, on: packet.on.min(255) as u8, state, expires: 0, ..Flow::EMPTY };
        if let Kind::Tcp(tcp) = packet.kind {
            // A segment from here that is no SYN: picked up (4.2), as
            // established.
            if packet.direction == Direction::Out && tcp.flags & SYN == 0 {
                flow.state = State::Tcp(TcpState::Established);
            } else if packet.direction == Direction::Out && tcp.flags & (SYN | ACK) == SYN | ACK {
                // A SYN+ACK from here whose SYN's flow was evicted: the
                // answer's state, from outside.
                flow.state = State::Tcp(TcpState::SynRecv);
                flow.from_outside = true;
            }
        }
        flow.expires = now + timeout_of(flow.state);
        // The first packet's own marks: TCP's windows.
        let _ = step(&mut flow, packet, now);
        flow.packets = 1;
        stripe.flows[usize::from(at)] = flow;
        stripe.buckets[bucket] = at;
        if flow.from_outside {
            stripe.from_outside += 1;
        }
        stripe.relist(at);
        let counter = if from_outside { &self.counters.new_in } else { &self.counters.new_out };
        counter.fetch_add(1, Ordering::Relaxed);
        Verdict::Pass
    }

    /// Whether an ICMP error quotes a packet of a flow (4.3): one this
    /// machine sent, its source local.
    fn quotes_a_flow(&self, quoted: &Quoted, now: u64) -> bool {
        let protocol = match quoted.protocol {
            ICMP | ICMP6 => quoted.protocol,
            other => other,
        };
        let (remote_port, local_port) = match protocol {
            ICMP | ICMP6 => (0, quoted.source_port),
            _ => (quoted.destination_port, quoted.source_port),
        };
        let exact = key(protocol, quoted.source, local_port, quoted.destination, remote_port, None);
        let hash = self.hash(&exact);
        let stripe = self.stripes[stripe_of(hash)].lock();
        stripe.find(bucket_of(hash), &exact).is_some_and(|at| stripe.flows[usize::from(at)].expires > now)
    }

    /// Whether `packet` (UDP, in) answers a datagram this machine sent
    /// to a group or to everyone, out of the interface it came on.
    fn group_answer(&self, host: &dyn Host, packet: &Packet, now: u64) -> bool {
        // From this interface's own network only (review S3): a DHCP
        // server or an mDNS answerer is on the link.
        if !host.on_link(packet.on, packet.remote) {
            return false;
        }
        let wild = key(UDP, packet.local, packet.local_port, packet.remote, packet.remote_port, Some(packet.on));
        let hash = self.hash(&wild);
        let stripe = self.stripes[stripe_of(hash)].lock();
        stripe.find(bucket_of(hash), &wild).is_some_and(|at| {
            let flow = &stripe.flows[usize::from(at)];
            flow.expires > now && usize::from(flow.on) == packet.on
        })
    }

    /// Flows past their time let go: one stripe a call (the stack's
    /// clock calls it about every 100 ms).
    pub fn sweep(&self, now: u64) {
        let s = (self.sweep_at.fetch_add(1, Ordering::Relaxed) as usize) % STRIPES;
        let mut stripe = self.stripes[s].lock();
        for at in 0..PER_STRIPE {
            let flow = stripe.flows[at];
            if flow.used && flow.expires <= now {
                let bucket = bucket_of(self.hash(&flow.key));
                stripe.remove(bucket, at as u16);
            }
        }
    }

    /// The stack let its TCP connection between these ends go (review
    /// S2): its flow, if any, is closed - 10 s for the last segments
    /// on the way, then gone. So a flow never outlives its connection by
    /// the days an established one may wait.
    pub fn ended(&self, local: Ip, local_port: u16, remote: Ip, remote_port: u16, now: u64) {
        let exact = key(TCP, local, local_port, remote, remote_port, None);
        let hash = self.hash(&exact);
        let mut stripe = self.stripes[stripe_of(hash)].lock();
        if let Some(at) = stripe.find(bucket_of(hash), &exact) {
            let flow = &mut stripe.flows[usize::from(at)];
            if matches!(flow.state, State::Tcp(state) if state != TcpState::Close) {
                flow.state = State::Tcp(TcpState::Close);
                flow.expires = flow.expires.min(now + TCP_CLOSE);
                // (Closed: evictable now.)
                stripe.relist(at);
            }
        }
    }

    /// Every flow let go (tests).
    pub fn forget(&self) {
        for stripe in &self.stripes {
            *stripe.lock() = Stripe::new();
        }
    }

    /// The counts.
    pub fn counts(&self) -> Counts {
        let c = &self.counters;
        let (mut flows, mut opening) = (0, 0);
        for stripe in &self.stripes {
            let stripe = stripe.lock();
            flows += stripe.used as u64;
            opening += (stripe.opening_in.length + stripe.opening_out.length) as u64;
        }
        let load = |counter: &AtomicU64| counter.load(Ordering::Relaxed);
        Counts {
            new_in: load(&c.new_in),
            new_out: load(&c.new_out),
            policy: load(&c.policy),
            rules: load(&c.rules),
            invalid: load(&c.invalid),
            limited: load(&c.limited),
            no_room: load(&c.no_room),
            rejected: load(&c.rejected),
            evicted: load(&c.evicted),
            flows,
            opening,
        }
    }

    /// The flows from place `from` on (places run over every stripe's),
    /// at most `most`, and the place to go on from (None: no more).
    pub fn flows(&self, from: usize, most: usize, now: u64) -> (Vec<FlowView>, Option<usize>) {
        let mut out = Vec::new();
        for place in from..FLOWS_MAX {
            let (s, at) = (place / PER_STRIPE, place % PER_STRIPE);
            let stripe = self.stripes[s].lock();
            let flow = stripe.flows[at];
            drop(stripe);
            if !flow.used || flow.expires <= now {
                continue;
            }
            if out.len() == most {
                return (out, Some(place));
            }
            let ip = |bytes: &[u8]| Ip::from_ipv6(Ipv6(bytes.try_into().unwrap_or([0; 16])));
            let (state, group) = match flow.state {
                State::Tcp(state) => (state.to_byte(), false),
                State::Udp { answered } | State::Echo { answered } => (u8::from(answered), false),
                State::Group => (0, true),
            };
            out.push(FlowView {
                protocol: flow.key[0],
                state,
                from_outside: flow.from_outside,
                group,
                on: flow.on,
                local: ip(&flow.key[1..17]),
                local_port: u16::from_be_bytes([flow.key[17], flow.key[18]]),
                remote: ip(&flow.key[19..35]),
                remote_port: u16::from_be_bytes([flow.key[35], flow.key[36]]),
                left: flow.expires - now,
                packets: flow.packets,
            });
        }
        (out, None)
    }

    /// A drop or reject put in the log, within the log's limit.
    fn say(&self, packet: &Packet, verdict: Verdict, now: u64) {
        let mut log = self.log.lock();
        if log.lines.len() >= LOG_QUEUE || !log.bucket.take(LOG_BURST, SECOND * LOG_BURST / LOG_PER_SECOND, now) {
            log.unsaid += 1;
            return;
        }
        let mut line = describe(packet, verdict);
        if log.unsaid > 0 {
            line.push_str(&alloc::format!(" (and {} more not logged)", log.unsaid));
            log.unsaid = 0;
        }
        log.lines.push_back(line);
    }

    /// The log's lines waiting, for the service to print.
    pub fn take_log(&self) -> Vec<String> {
        self.log.lock().lines.drain(..).collect()
    }
}

/// A log line's words: "dropped in tcp 10.0.2.2:40000 > 10.0.2.15:8080
/// on 0 (policy)".
pub fn describe(packet: &Packet, verdict: Verdict) -> String {
    let (what, cause) = match verdict {
        Verdict::Pass => ("passed", None),
        Verdict::Drop(cause) => ("dropped", Some(cause)),
        Verdict::Reject(cause) => ("rejected", Some(cause)),
    };
    let protocol = match packet.protocol {
        TCP => "tcp",
        UDP => "udp",
        ICMP => "icmp",
        ICMP6 => "icmp6",
        _ => "ip",
    };
    let end = |ip: Ip, port: u16| match (ip, matches!(packet.protocol, TCP | UDP)) {
        (Ip::V4(v4), true) => alloc::format!("{v4}:{port}"),
        (Ip::V6(v6), true) => alloc::format!("[{v6}]:{port}"),
        (ip, false) => alloc::format!("{ip}"),
    };
    let (source, destination, direction) = match packet.direction {
        Direction::In => (end(packet.remote, packet.remote_port), end(packet.local, packet.local_port), "in"),
        Direction::Out => (end(packet.local, packet.local_port), end(packet.remote, packet.remote_port), "out"),
    };
    let why = match cause {
        None => String::new(),
        Some(Cause::Rule(n)) => alloc::format!(" (rule {})", n + 1),
        Some(Cause::Limited(n)) => alloc::format!(" (rule {}'s limit)", n + 1),
        Some(Cause::Policy) => String::from(" (policy)"),
        Some(Cause::Invalid) => String::from(" (no flow)"),
        Some(Cause::NoRoom) => String::from(" (no room for the flow)"),
    };
    alloc::format!("{what} {direction} {protocol} {source} > {destination} on {}{why}", packet.on)
}

/// Whether a new flow in that no rule decided passes anyway (the
/// design's sections 5 and 6).
fn implicitly_allowed(policy: Policy, host: &dyn Host, packet: &Packet) -> bool {
    match packet.kind {
        Kind::Tcp(_) | Kind::Udp => {}
        _ => return false,
    }
    // mDNS (6.4): to the group, or from the interface's own network.
    // (A source address anyone can forge; a hop limit of 255 nobody off
    // the link can send - review S4.)
    if packet.kind == Kind::Udp && packet.local_port == MDNS_PORT && packet.hop255 && (is_mdns_group(packet.local) || host.on_link(packet.on, packet.remote)) {
        return true;
    }
    // The listener policy (5); never for what came to a group or to
    // everyone - a listener is for this machine alone.
    if packet.group {
        return false;
    }
    match (policy.listeners, host.opened(packet.protocol, packet.local_port)) {
        (_, Opened::No) | (Listeners::Closed, _) => false,
        (Listeners::Admin, opened) => opened == Opened::Admin,
        (Listeners::All, _) => true,
    }
}

/// Whether a datagram to a group or to everyone waits for answers from
/// anyone on the link (4.3): DHCP's (68 to 67) and mDNS's (5353) only -
/// any other program's broadcast would otherwise open its port to every
/// machine on the link, round the listener policy (review S3).
fn answers_awaited(packet: &Packet) -> bool {
    matches!((packet.local_port, packet.remote_port), (68, 67) | (MDNS_PORT, MDNS_PORT))
}

/// mDNS's groups: 224.0.0.251 and ff02::fb.
fn is_mdns_group(ip: Ip) -> bool {
    match ip {
        Ip::V4(v4) => v4 == Ipv4([224, 0, 0, 251]),
        Ip::V6(v6) => v6 == Ipv6([0xff, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xfb]),
    }
}

fn timeout_of(state: State) -> u64 {
    match state {
        State::Tcp(state) => state.timeout(),
        State::Udp { answered: false } => UDP_UNANSWERED,
        State::Udp { answered: true } => UDP_ANSWERED,
        State::Echo { .. } => ECHO,
        State::Group => GROUP,
    }
}

/// What a packet does to the flow it is of.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    /// It fits; the flow (a copy, the caller's) moved on.
    Fits,
    /// It does not: dropped.
    Invalid,
    /// A SYN for a TCP flow that ended: a new flow.
    Reopen,
}

/// `packet` applied to `flow` (a copy, kept only if the packet passes).
fn step(flow: &mut Flow, packet: &Packet, now: u64) -> Step {
    let from_here = packet.direction == Direction::Out;
    flow.packets = flow.packets.saturating_add(1);
    match (&mut flow.state, packet.kind) {
        (State::Tcp(_), Kind::Tcp(tcp)) => {
            let step = tcp_step(flow, from_here, &tcp);
            if step == Step::Fits {
                if let State::Tcp(state) = flow.state {
                    flow.expires = now + state.timeout();
                }
            }
            step
        }
        (State::Udp { answered }, Kind::Udp) => {
            // An answer: from the side that did not open it.
            if from_here == flow.from_outside {
                *answered = true;
            }
            flow.expires = now + timeout_of(flow.state);
            Step::Fits
        }
        (State::Echo { answered }, Kind::EchoRequest | Kind::EchoReply) => {
            // Requests from the opener, replies from the other side.
            let reply = packet.kind == Kind::EchoReply;
            let from_opener = from_here != flow.from_outside;
            if reply == from_opener {
                return Step::Invalid;
            }
            if reply {
                *answered = true;
            }
            flow.expires = now + ECHO;
            Step::Fits
        }
        (State::Group, Kind::Udp) => {
            // Another datagram to the group: the answers' time renewed.
            flow.expires = now + GROUP;
            Step::Fits
        }
        _ => Step::Invalid,
    }
}

/// TCP's part of `step` (the design's 4.2).
fn tcp_step(flow: &mut Flow, from_here: bool, tcp: &Tcp) -> Step {
    let State::Tcp(state) = flow.state else { return Step::Invalid };
    let from_opener = from_here != flow.from_outside;
    let flags = tcp.flags;
    let syn = flags & SYN != 0;
    let ack = flags & ACK != 0;
    let end = tcp.sequence.wrapping_add(tcp.length);
    if from_here && ack && flow.remote.heard.is_none_or(|heard| !after(heard, tcp.acknowledgment)) {
        flow.remote.heard = Some(tcp.acknowledgment);
    }

    if flags & RST != 0 {
        // A RST from here without ACK during the handshake is the stack's
        // answer to a SYN+ACK or ACK of a number it never sent (tcp.rs,
        // Reset::Reply), and the stack keeps its connection: so does the
        // flow (the second code review - it was closed, and the real
        // connection's flow expired after 10 s quiet). So does the stack's
        // "no connection" to an ACK in the handshake (the same form): the
        // flow then ends by its opening timeout, or is evicted. Every
        // other RST from here ends it: an abort (RST+ACK), a refused SYN
        // (RST+ACK), any RST after the handshake.
        if from_here && flags & ACK == 0 && state.opening() {
            return Step::Fits;
        }
        if !from_here {
            if !rst_in_window(flow, state, tcp) {
                return Step::Invalid;
            }
            // In the window but not the very number expected: the stack
            // answers it with a challenge ACK and keeps the connection
            // (RFC 5961, tcp.rs) - so the flow stays as it is (review B2).
            // (Or this machine's SYN still waiting after a forged SYN+ACK:
            // a RST+ACK of it - the fourth code review.)
            let waiting_syn = !flow.from_outside
                && (matches!(state, TcpState::SynSent) || (state.opening() && flags & ACK != 0 && flow.local.known && tcp.acknowledgment == flow.local.end));
            if !waiting_syn && Some(tcp.sequence) != flow.remote.heard {
                return Step::Fits;
            }
        }
        flow.state = State::Tcp(TcpState::Close);
        return Step::Fits;
    }
    // A new SYN on a flow that is over: a new flow.
    if syn && !ack && matches!(state, TcpState::TimeWait | TcpState::Close) {
        return Step::Reopen;
    }
    // Closed stays closed: a late segment must not bring it back as
    // close-wait or fin-wait, days long and not evictable (the seventh
    // code review). The stack answers it "no connection".
    if state == TcpState::Close {
        return Step::Fits;
    }
    let (me, other) = if from_here { (&mut flow.local, &mut flow.remote) } else { (&mut flow.remote, &mut flow.local) };
    if syn {
        // (Only in the handshake: a forged SYN on a flow picked up would
        // otherwise narrow its RST window - the seventh code review.)
        if state.opening() {
            me.synced = true;
        }
        me.scale = tcp.scale;
        // A SYN's window is never scaled.
        me.maxwin = me.maxwin.max(u32::from(tcp.window));
        // In the handshake a SYN says where its side starts. Until one of
        // its SYNs has acknowledged the other side's (`syn_proven`), the
        // last one seen wins, so a forged SYN+ACK's number is put right by
        // the real one (the third code review); after, only another that
        // acknowledges the same is taken, so a forged one after the real
        // one moves nothing (the fourth).
        let proves = ack && other.known && tcp.acknowledgment == other.end;
        if state.opening() {
            if (!me.syn_proven || proves) && me.end != end {
                me.end = end;
                // (Acknowledged was another number: not this one.)
                me.syn_acked = false;
            }
            me.syn_proven |= proves;
        } else if !me.known || after(end, me.end) {
            me.end = end;
        }
        me.known = true;
        let new = match (state, ack, from_opener) {
            // The opener's SYN again.
            (TcpState::SynSent | TcpState::SynSent2, false, true) => state,
            // Simultaneous open: the other side's own SYN.
            (TcpState::SynSent, false, false) => TcpState::SynSent2,
            // The answer: SYN+ACK from the other side, or, in a
            // simultaneous open, from either.
            (TcpState::SynSent | TcpState::SynRecv, true, false) | (TcpState::SynSent2 | TcpState::SynRecv, true, _) => TcpState::SynRecv,
            // Anything else: the stack's to answer (a SYN on an
            // established connection is answered with an ACK, RFC 5961).
            _ => state,
        };
        if ack {
            note_ack(other, tcp, state.opening(), from_here);
        }
        // (Simultaneous open: both SYN+ACKs may end it.)
        let new = if new.opening() && me.syn_acked && other.syn_acked { TcpState::Established } else { new };
        flow.state = State::Tcp(new);
        return Step::Fits;
    }
    // Not a SYN.
    let scale = match (me.scale, other.scale) {
        (Some(mine), Some(_)) => mine.min(14),
        _ => 0,
    };
    me.maxwin = me.maxwin.max(u32::from(tcp.window) << scale);
    if !me.known || after(end, me.end) {
        me.end = end;
    }
    me.known = true;
    if ack {
        note_ack(other, tcp, state.opening(), from_here);
    }
    if flags & FIN != 0 && me.fin.is_none() {
        me.fin = Some(end);
    }
    // The other side's FIN acknowledged.
    if ack && other.fin.is_some_and(|their_fin| !after(their_fin, tcp.acknowledgment)) {
        other.fin_acked = true;
    }
    let mut new = state;
    // Only when each side's SYN is acknowledged (`note_ack`): an ACK of
    // a number never sent is answered by the stack with a RST it keeps
    // its connection through (tcp.rs Reset::Reply) - established here,
    // that RST would have closed the flow under a live connection (the
    // third code review); and the stack's challenge ACK to a blind
    // forger's ACK acknowledges only the forger's SYN (the fourth).
    if state.opening() && flow_acked(me, other) {
        new = TcpState::Established;
    }
    // Closing: by the FINs seen and acknowledged.
    let fins = (me.fin.is_some(), other.fin.is_some());
    if fins.0 || fins.1 {
        let acked = (me.fin.is_none() || me.fin_acked) && (other.fin.is_none() || other.fin_acked);
        new = match (fins, acked) {
            ((true, true), true) => TcpState::TimeWait,
            ((true, true), false) => TcpState::LastAck,
            (_, true) => TcpState::CloseWait,
            (_, false) => TcpState::FinWait,
        };
    }
    flow.state = State::Tcp(new);
    Step::Fits
}

/// An ACK from `me` tells where `other` is: the next number it expects
/// of it (a flow picked up learns the other side's position so, 4.2).
///
/// In the handshake, only while `other`'s own SYN is not yet seen: its
/// SYN says where it is, and an ACK of a number never sent (answered by
/// the stack with a RST, the connection kept) must not move it - the
/// handshake's real ACK would then not be the one expected (the third
/// code review).
fn note_ack(other: &mut Side, tcp: &Tcp, opening: bool, from_here: bool) {
    // Its SYN acknowledged. The other side's, by this machine: any ACK
    // from here says the stack took its SYN (the stack never takes a
    // second one in the handshake, and never acknowledges one it did not
    // take). This machine's, from outside: only an ACK of exactly its
    // SYN's number - never one learnt from outside (the fifth code
    // review: a forger's ACK before the SYN+ACK once counted).
    if from_here || (other.known && tcp.acknowledgment == other.end) {
        other.syn_acked = true;
    }
    if opening && other.known {
        return;
    }
    if !other.known || after(tcp.acknowledgment, other.end) {
        other.end = tcp.acknowledgment;
        other.known = true;
    }
}

fn flow_acked(a: &Side, b: &Side) -> bool {
    a.syn_acked && b.syn_acked
}

/// Whether a RST from the other side is in the window (4.2): while
/// this machine's SYN waits, it must acknowledge the SYN (RFC 793);
/// after, its number within this machine's largest window of where this
/// machine last said the other side has got to (`heard`).
fn rst_in_window(flow: &Flow, state: TcpState, tcp: &Tcp) -> bool {
    let acks_our_syn = tcp.flags & ACK != 0 && flow.local.known && tcp.acknowledgment == flow.local.end;
    if matches!(state, TcpState::SynSent) && !flow.from_outside {
        return acks_our_syn;
    }
    // (This machine's SYN waiting, a forged SYN+ACK seen: the server's
    // real refusal still acknowledges the SYN - the fourth code review.)
    if state.opening() && !flow.from_outside && acks_our_syn {
        return true;
    }
    // (Nothing acknowledged from here yet: no number to judge it by.)
    let Some(heard) = flow.remote.heard else { return false };
    // With no SYN seen (a flow picked up), whether windows are scaled
    // is not known: the window may be up to 2^14 times what its field
    // says, and is judged so, not dropped (the sixth code review: a
    // picked-up flow's real RST+ACK dropped). Only the exact number
    // closes the flow; the rest the stack answers with a challenge ACK.
    let window = if flow.local.synced || flow.remote.synced {
        flow.local.maxwin.max(1)
    } else {
        flow.local.maxwin.max(1).saturating_mul(1 << 14).min(1 << 30)
    };
    let low = heard.wrapping_sub(window);
    let high = heard.wrapping_add(window);
    !after(low, tcp.sequence) && !after(tcp.sequence, high)
}

/// The firewall's view of a packet this machine sends: `ip` is the IP
/// packet (its header first), written by the stack - so trusted to be
/// well formed; None if it is not one the firewall judges (not TCP,
/// UDP or ICMP; a piece of a datagram after the first).
pub fn read_out(ip: &[u8], on: usize) -> Option<Packet> {
    let version = ip.first()? >> 4;
    let (protocol, local, remote, payload) = match version {
        4 => {
            if ip.len() < 20 {
                return None;
            }
            let header = usize::from(ip[0] & 0x0F) * 4;
            let total = usize::from(u16::from_be_bytes([ip[2], ip[3]])).min(ip.len());
            let offset = u16::from_be_bytes([ip[6], ip[7]]) & 0x1FFF;
            if offset != 0 || header < 20 || total < header {
                return None;
            }
            let local = Ip::V4(Ipv4([ip[12], ip[13], ip[14], ip[15]]));
            let remote = Ip::V4(Ipv4([ip[16], ip[17], ip[18], ip[19]]));
            (ip[9], local, remote, &ip[header..total])
        }
        6 => {
            if ip.len() < 40 {
                return None;
            }
            let length = usize::from(u16::from_be_bytes([ip[4], ip[5]]));
            let local = Ip::V6(Ipv6(ip[8..24].try_into().ok()?));
            let remote = Ip::V6(Ipv6(ip[24..40].try_into().ok()?));
            (ip[6], local, remote, &ip[40..(40 + length).min(ip.len())])
        }
        _ => return None,
    };
    let group = match remote {
        Ip::V4(v4) => v4.0[0] >= 224,
        Ip::V6(v6) => v6.is_multicast(),
    };
    read_transport(Direction::Out, on, protocol, local, remote, payload, group, 0)
}

/// The firewall's view of a transport header: `payload` is what follows
/// the IP header(s); `hop_limit` is the IP header's (ICMPv6's
/// Neighbour Discovery needs 255). For packets in, the stack calls this
/// only after it has checked the checksum.
#[allow(clippy::too_many_arguments)]
pub fn read_transport(direction: Direction, on: usize, protocol: u8, local: Ip, remote: Ip, payload: &[u8], group: bool, hop_limit: u8) -> Option<Packet> {
    let mut packet = Packet { direction, on, protocol, local, remote, local_port: 0, remote_port: 0, kind: Kind::Other, group, hop255: direction == Direction::Out || hop_limit == 255 };
    let ports = payload.get(..4)?;
    let first = u16::from_be_bytes([ports[0], ports[1]]);
    let second = u16::from_be_bytes([ports[2], ports[3]]);
    // (The packet's source port is this machine's when it goes out.)
    let (ours, theirs) = match direction {
        Direction::In => (second, first),
        Direction::Out => (first, second),
    };
    match protocol {
        TCP => {
            if payload.len() < 20 {
                return None;
            }
            let offset = usize::from(payload[12] >> 4) * 4;
            if offset < 20 || offset > payload.len() {
                return None;
            }
            let flags = payload[13];
            let mut scale = None;
            if flags & SYN != 0 {
                scale = window_scale(&payload[20..offset]);
            }
            let data = (payload.len() - offset) as u32;
            let length = data + u32::from(flags & SYN != 0) + u32::from(flags & FIN != 0);
            packet.local_port = ours;
            packet.remote_port = theirs;
            packet.kind = Kind::Tcp(Tcp {
                flags,
                sequence: u32::from_be_bytes([payload[4], payload[5], payload[6], payload[7]]),
                acknowledgment: u32::from_be_bytes([payload[8], payload[9], payload[10], payload[11]]),
                window: u16::from_be_bytes([payload[14], payload[15]]),
                scale,
                length,
            });
        }
        UDP => {
            packet.local_port = ours;
            packet.remote_port = theirs;
            packet.kind = Kind::Udp;
        }
        ICMP | ICMP6 => {
            let v6 = protocol == ICMP6;
            let kind = payload[0];
            let identifier = u16::from_be_bytes([*payload.get(4)?, *payload.get(5)?]);
            let (request, reply) = if v6 { (128, 129) } else { (8, 0) };
            packet.kind = if kind == request || kind == reply {
                packet.local_port = identifier;
                if kind == request { Kind::EchoRequest } else { Kind::EchoReply }
            } else if is_error(v6, kind) {
                match quoted(v6, payload.get(8..)?) {
                    Some(quoted) => Kind::Error(quoted),
                    None => Kind::Other,
                }
            } else if v6 && (133..=137).contains(&kind) && (direction == Direction::Out || hop_limit == 255) {
                Kind::Neighbour
            } else {
                Kind::Other
            };
        }
        _ => {}
    }
    Some(packet)
}

/// The ICMP errors (4.3).
fn is_error(v6: bool, kind: u8) -> bool {
    if v6 {
        matches!(kind, 1..=4)
    } else {
        matches!(kind, 3 | 11 | 12)
    }
}

/// What an ICMP error quotes: an IP header and the first 8 bytes after
/// it (with no IPv6 extension headers: the stack sends none).
fn quoted(v6: bool, data: &[u8]) -> Option<Quoted> {
    let (protocol, source, destination, first) = if v6 {
        let header = data.get(..40)?;
        (header[6], Ip::V6(Ipv6(header[8..24].try_into().ok()?)), Ip::V6(Ipv6(header[24..40].try_into().ok()?)), data.get(40..48)?)
    } else {
        let length = usize::from(*data.first()? & 0x0F) * 4;
        if length < 20 || *data.first()? >> 4 != 4 {
            return None;
        }
        let header = data.get(..length)?;
        (header[9], Ip::V4(Ipv4(header[12..16].try_into().ok()?)), Ip::V4(Ipv4(header[16..20].try_into().ok()?)), data.get(length..length + 8)?)
    };
    let word = |at: usize| u16::from_be_bytes([first[at], first[at + 1]]);
    let (source_port, destination_port) = match protocol {
        TCP | UDP => (word(0), word(2)),
        // An echo request quoted: its identifier.
        ICMP | ICMP6 => (word(4), 0),
        _ => return None,
    };
    Some(Quoted { protocol, source, destination, source_port, destination_port })
}

/// The window scale option in a SYN's options, if there.
fn window_scale(options: &[u8]) -> Option<u8> {
    let mut at = 0;
    while at < options.len() {
        match options[at] {
            0 => return None,
            1 => at += 1,
            kind => {
                let length = usize::from(*options.get(at + 1)?);
                if length < 2 || at + length > options.len() {
                    return None;
                }
                if kind == 3 && length == 3 {
                    return Some(options[at + 2].min(14));
                }
                at += length;
            }
        }
    }
    None
}
