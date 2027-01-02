//! IPv6 on each interface (K36): its addresses, Neighbour Discovery,
//! and its packets in and out.
//!
//! An interface speaks IPv6 once `enable_ipv6` is called for it:
//!   - it gives itself fe80:: and the card's interface id (its
//!     link-local address), and asks the wire once whether anyone has
//!     it already (Duplicate Address Detection, RFC 4862 5.4: a
//!     neighbour solicitation from "::"); nobody answering in a
//!     second, it is this machine's;
//!   - then it asks for routers (RFC 4861 6.3.7: up to three
//!     solicitations, four seconds apart). A router's advertisement
//!     says which networks are on the wire, and in which a machine may
//!     make its own address (SLAAC, RFC 4862): the prefix and the
//!     card's interface id, checked as the link-local one was. The
//!     router is the way out for everything not on the wire;
//!   - "who has fe80::1?" is a neighbour solicitation to the address's
//!     solicited-node group, answered by an advertisement, and kept in
//!     the same table as ARP's answers (`Neighbour`); packets wait for
//!     it as they wait for ARP's.
//!
//! Not done here: pieces (a fragment header: dropped and counted as
//! unsupported - nothing sent from here is cut up, every packet fits
//! the link's MTU); Path MTU discovery; checking that a neighbour is
//! still there (NUD's probes: an entry is believed for ARP_KEEP_MS,
//! as ARP's are); privacy addresses (RFC 8981); DHCPv6; more than one
//! router; being a router.

use super::*;
use crate::wire::{icmpv6, ndp};

/// How long to wait for an answer to "is this address taken?" (RFC
/// 4861's RetransTimer).
const DAD_WAIT_MS: u64 = 1000;
/// Router solicitations, at most, and the wait between them (RFC 4861
/// 10: MAX_RTR_SOLICITATIONS, RTR_SOLICITATION_INTERVAL).
const SOLICITS_MAX: u8 = 3;
const SOLICIT_WAIT_MS: u64 = 4000;
/// Addresses an interface has at most: its link-local one and those
/// made from routers' prefixes.
const ADDRESSES_MAX: usize = 4;
/// Networks known to be on the wire, at most.
const PREFIXES_MAX: usize = 8;
/// The most data an echo or a datagram over IPv6 carries: a frame less
/// the headers (nothing is cut up).
pub const ECHO6_DATA_MAX: usize = FRAME_MAX - INNER6_AT - icmpv6::HEADER;
pub const UDP6_PAYLOAD_MAX: usize = FRAME_MAX - INNER6_AT - udp::HEADER;

/// Where an address stands.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State6 {
    /// Being checked: nobody else may have it. Its solicitation is sent
    /// at `next` if not `sent`, else it is this machine's at `next`.
    Tentative { next: u64, sent: bool },
    /// This machine's.
    Preferred,
    /// Someone else on the wire has it: not used.
    Duplicate,
}

/// One of an interface's IPv6 addresses.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Address6 {
    pub address: Ipv6,
    /// Its network's length, in bits: 64.
    pub prefix: u8,
    pub state: State6,
    /// Until when it is valid; for ever if None (the link-local one).
    pub until: Option<u64>,
}

/// An interface's IPv6.
#[derive(Default, Clone)]
pub(super) struct Six {
    enabled: bool,
    pub(super) addresses: Vec<Address6>,
    /// The router, and until when it is one.
    router: Option<(Ipv6, u64)>,
    /// Networks on the wire: a prefix, its length, and until when.
    on_link: Vec<(Ipv6, u8, Option<u64>)>,
    /// What the router said: the link's MTU, the hop limit, a name
    /// server.
    mtu: Option<usize>,
    hop_limit: u8,
    dns: Option<Ipv6>,
    /// Router solicitations sent, and when the next is due.
    solicits: u8,
    next_solicit: Option<u64>,
    /// Moves on whenever the addresses do: the groups the card is to
    /// take frames for change with them (`groups6`).
    generation: u32,
}

impl Six {
    /// The groups may have changed (`Stack::set_mdns`): moved on.
    pub(super) fn touch(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    fn preferred(&self) -> impl Iterator<Item = &Address6> {
        self.addresses.iter().filter(|a| a.state == State6::Preferred)
    }

    fn link_local(&self) -> Option<Ipv6> {
        self.preferred().map(|a| a.address).find(|a| a.is_link_local())
    }
}

fn lifetime(now: u64, seconds: u32) -> Option<u64> {
    (seconds != u32::MAX).then(|| now + u64::from(seconds) * 1000)
}

impl Stack {
    /// IPv6 on interface `on` from now on (K36): its link-local address
    /// checked, then routers asked for (`tick` does the rest).
    pub fn enable_ipv6(&mut self, on: usize, now: u64) {
        let Some(mac) = self.tables.interfaces.get(on).map(|config| config.mac) else { return };
        let mut tables = self.tables_mut();
        let six = &mut tables.six[on];
        if six.enabled {
            return;
        }
        six.enabled = true;
        six.addresses.push(Address6 { address: Ipv6::link_local(mac), prefix: 64, state: State6::Tentative { next: now, sent: false }, until: None });
        six.generation = six.generation.wrapping_add(1);
    }

    /// Interface `on`'s IPv6 as if it had never been on (net-usb-1:
    /// another card in its place), its groups' generation moved on so
    /// that the card is told them again.
    pub(super) fn reset6(&mut self, on: usize) {
        let mut tables = self.tables_mut();
        let Some(six) = tables.six.get_mut(on) else { return };
        let generation = six.generation.wrapping_add(1);
        *six = Six::default();
        six.generation = generation;
    }

    /// Interface `on`'s IPv6 addresses, of every state.
    pub fn addresses6(&self, on: usize) -> &[Address6] {
        self.tables.six.get(on).map_or(&[], |six| &six.addresses)
    }

    /// Interface `on`'s router, if a router said it is one.
    pub fn router6(&self, on: usize) -> Option<Ipv6> {
        self.tables.six.get(on)?.router.map(|(router, _)| router)
    }

    /// A name server a router named (RFC 8106), on any interface.
    pub fn dns6(&self) -> Option<Ipv6> {
        self.tables.six.iter().find_map(|six| six.dns)
    }

    /// The card addresses of the groups interface `on`'s card is to take
    /// frames for: every IPv6 machine's, and each address's
    /// solicited-node group. Empty while IPv6 is off.
    pub fn groups6(&self, on: usize) -> Vec<Mac> {
        let Some(six) = self.tables.six.get(on).filter(|six| six.enabled) else { return Vec::new() };
        let mut groups = alloc::vec![Ipv6::ALL_NODES.multicast_mac()];
        if self.tables.mdns {
            groups.push(Ipv6::MDNS.multicast_mac());
        }
        for address in &six.addresses {
            let group = address.address.solicited_node().multicast_mac();
            if !groups.contains(&group) {
                groups.push(group);
            }
        }
        groups
    }

    /// A number that changes whenever `groups6` may have.
    pub fn generation6(&self) -> u32 {
        self.tables.six.iter().fold(0, |sum, six| sum.wrapping_add(six.generation))
    }

    /// Whether `ip` is this machine's: ::1, or an address checked and
    /// kept.
    pub fn is_mine6(&self, ip: Ipv6) -> bool {
        self.tables.is_mine6(ip)
    }

    /// The address a packet to `to` is from: `to` if it is this
    /// machine's; the link-local address of the interface it goes out of
    /// for an address or a group that means something on one wire only;
    /// else an address made from a router's prefix there - one in
    /// `to`'s network if there is one. "::" if there is none yet.
    pub(super) fn source_for6(&self, to: Ipv6) -> Ipv6 {
        self.tables.source_for6(to, self.pinned)
    }

    /// Writes an ICMPv6 message (its data already at INNER6_AT +
    /// icmpv6::HEADER) from `source` to `to`, to card `to_mac`, and puts
    /// it on the wire of interface `on`: Neighbour Discovery's messages,
    /// which go to groups or to a card already known.
    #[allow(clippy::too_many_arguments)]
    fn put6(&mut self, on: usize, to_mac: Mac, source: Ipv6, to: Ipv6, kind: u8, rest: [u8; 4], data: usize, wire: &mut dyn Wire) {
        let length = icmpv6::write(&mut self.frame.out[INNER6_AT..], source, to, kind, 0, rest, data);
        ipv6::write(&mut self.frame.out[IP_AT..], ipv6::NEXT_ICMP, source, to, ndp::HOP_LIMIT, length);
        let mac = self.tables.interfaces[on].mac;
        ethernet::write(&mut self.frame.out, to_mac, mac, ipv6::ETHERTYPE);
        let frame = self.frame.out[..INNER6_AT + length].to_vec();
        self.put(on, &frame, wire);
    }

    pub(super) fn send_udp6(&mut self, from_port: u16, to: Ipv6, to_port: u16, payload: &[u8], now: u64, wire: &mut dyn Wire) -> Sent {
        if payload.len() > UDP6_PAYLOAD_MAX {
            return Sent::TooBig;
        }
        let source = self.source_for6(to);
        if source.is_unspecified() && !to.is_loopback() {
            self.counters.undelivered += 1;
            return Sent::NoRoute;
        }
        self.frame.out[INNER6_AT + udp::HEADER..][..payload.len()].copy_from_slice(payload);
        let length = udp::write(&mut self.frame.out[INNER6_AT..], source, to, from_port, to_port, payload.len());
        self.dispatch(Ip::V6(to), ipv6::NEXT_UDP, length, now, wire)
    }

    pub(super) fn send_echo6(&mut self, to: Ipv6, identifier: u16, sequence: u16, data: &[u8], now: u64, wire: &mut dyn Wire) -> Sent {
        if data.len() > ECHO6_DATA_MAX {
            return Sent::TooBig;
        }
        let source = self.source_for6(to);
        if source.is_unspecified() {
            self.counters.undelivered += 1;
            return Sent::NoRoute;
        }
        self.frame.out[INNER6_AT + icmpv6::HEADER..][..data.len()].copy_from_slice(data);
        let [i0, i1] = identifier.to_be_bytes();
        let [s0, s1] = sequence.to_be_bytes();
        let length = icmpv6::write(&mut self.frame.out[INNER6_AT..], source, to, icmpv6::ECHO_REQUEST, 0, [i0, i1, s0, s1], data.len());
        self.dispatch(Ip::V6(to), ipv6::NEXT_ICMP, length, now, wire)
    }

    /// "No program here has that port", for a datagram over IPv6: as
    /// much of it quoted as a packet of the least MTU holds (RFC 4443
    /// 3.1).
    pub(super) fn refuse_udp6(&mut self, packet: &[u8], now: u64, wire: &mut dyn Wire) {
        let Ok((header, _)) = ipv6::parse(packet) else { return };
        if !self.is_mine6(header.destination) || header.source.is_unspecified() {
            return;
        }
        let quoted = packet.len().min(ipv6::MTU_MIN - ipv6::HEADER - icmpv6::HEADER);
        self.frame.out[INNER6_AT + icmpv6::HEADER..][..quoted].copy_from_slice(&packet[..quoted]);
        let source = header.destination;
        let length = icmpv6::write(&mut self.frame.out[INNER6_AT..], source, header.source, icmpv6::UNREACHABLE, icmpv6::CODE_PORT, [0; 4], quoted);
        self.dispatch(Ip::V6(header.source), ipv6::NEXT_ICMP, length, now, wire);
    }

    /// Whether interface `on` takes packets to `to`: its addresses (a
    /// tentative one only for Neighbour Discovery), ::1, every machine's
    /// group, and its addresses' solicited-node groups.
    fn takes6(&self, on: usize, to: Ipv6) -> bool {
        if to.is_loopback() {
            return true;
        }
        let Some(six) = self.tables.six.get(on).filter(|six| six.enabled) else { return false };
        to == Ipv6::ALL_NODES || (self.tables.mdns && to == Ipv6::MDNS) || six.addresses.iter().any(|a| a.state != State6::Duplicate && (a.address == to || a.address.solicited_node() == to))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn receive_ip6<'a>(&mut self, on: usize, from_mac: Mac, packet: &'a [u8], checked: bool, now: u64, wire: &mut dyn Wire) -> Received<'a> {
        let (header, payload) = match ipv6::parse(packet) {
            Ok(parsed) => parsed,
            Err(Bad::Kind) => return Received::Dropped(Why::Unsupported),
            Err(_) => return Received::Dropped(Why::Malformed),
        };
        if !self.takes6(on, header.destination) {
            return Received::Dropped(Why::NotForUs);
        }
        let to_group = header.destination.is_multicast();
        // From a group, or claiming ::1 from the wire: no packet is.
        if header.source.is_multicast() || (header.source.is_loopback() && from_mac != self.tables.interfaces[on].mac) {
            return Received::Dropped(Why::Malformed);
        }
        // To an address still being checked: Neighbour Discovery only.
        let tentative = !self.is_mine6(header.destination) && !to_group;
        if header.next == ipv6::NEXT_FRAGMENT {
            return Received::Dropped(Why::Unsupported);
        }
        // From a card, claiming this machine or ::1 (K305 review B1).
        // The firewall judges each packet where its sum is checked.
        if self.spoofed(Ip::V6(header.source), Ip::V6(header.destination), false) {
            return Received::Dropped(Why::Filtered);
        }
        // The packet as it says it is, for an answer that quotes it.
        let packet = &packet[..ipv6::HEADER + usize::from(u16::from_be_bytes([packet[4], packet[5]]))];
        // For a connection another thread serves (K203 step 3).
        if header.next == ipv6::NEXT_TCP && !to_group && !tentative {
            if let Some(s) = self.away(Ip::V6(header.source), Ip::V6(header.destination), payload) {
                return Received::Passed(s);
            }
        }
        match header.next {
            ipv6::NEXT_ICMP => {
                let message = match icmpv6::parse(header.source, header.destination, payload) {
                    Ok(message) => message,
                    Err(Bad::Checksum) => return Received::Dropped(Why::BadChecksum),
                    Err(_) => return Received::Dropped(Why::Malformed),
                };
                if let Some(dropped) = self.judge_icmp(crate::firewall::ICMP6, Ip::V6(header.source), Ip::V6(header.destination), payload, to_group, header.hop_limit, now) {
                    return dropped;
                }
                let neighbourly = header.hop_limit == ndp::HOP_LIMIT;
                match message.kind {
                    icmpv6::NEIGHBOUR_SOLICIT if neighbourly => self.heard_solicit(on, &header, from_mac, &message, now, wire),
                    icmpv6::NEIGHBOUR_ADVERT if neighbourly => self.heard_advert(on, &message, now, wire),
                    icmpv6::ROUTER_ADVERT if neighbourly && header.source.is_link_local() => self.heard_router(on, header.source, &message, now, wire),
                    _ if tentative => Received::Dropped(Why::NotForUs),
                    // A ping to a group is not answered, as one to
                    // everyone over IPv4 is not.
                    icmpv6::ECHO_REQUEST if !to_group && message.data.len() <= ECHO6_DATA_MAX => {
                        self.frame.out[INNER6_AT + icmpv6::HEADER..][..message.data.len()].copy_from_slice(message.data);
                        let length = icmpv6::write(&mut self.frame.out[INNER6_AT..], header.destination, header.source, icmpv6::ECHO_REPLY, 0, message.rest, message.data.len());
                        self.counters.echoes_answered += 1;
                        self.dispatch(Ip::V6(header.source), ipv6::NEXT_ICMP, length, now, wire);
                        Received::Handled
                    }
                    icmpv6::ECHO_REPLY => Received::EchoReply {
                        from: Ip::V6(header.source),
                        identifier: message.identifier(),
                        sequence: message.sequence(),
                        ttl: header.hop_limit,
                        data: message.data,
                    },
                    icmpv6::UNREACHABLE | icmpv6::TIME_EXCEEDED if !to_group => {
                        let Some((next, source, destination, first)) = ipv6::quoted(message.data) else {
                            return Received::Dropped(Why::Malformed);
                        };
                        if !self.is_mine6(source) {
                            return Received::Dropped(Why::NotForUs);
                        }
                        let refused = message.kind == icmpv6::UNREACHABLE && message.code == icmpv6::CODE_PORT;
                        self.transport_error(next, Ip::V6(source), Ip::V6(destination), first, refused)
                    }
                    _ => Received::Dropped(Why::Unsupported),
                }
            }
            _ if tentative => Received::Dropped(Why::NotForUs),
            ipv6::NEXT_TCP => match tcp::parse_checked(header.source, header.destination, payload, checked) {
                Ok(_) if to_group => Received::Dropped(Why::NotForUs),
                Ok(segment) => {
                    self.counters.segments_in += 1;
                    if !self.judge_tcp(Ip::V6(header.source), Ip::V6(header.destination), &segment, now, wire) {
                        return Received::Dropped(Why::Filtered);
                    }
                    self.receive_tcp(Ip::V6(header.source), Ip::V6(header.destination), &segment, now, wire);
                    Received::Handled
                }
                Err(Bad::Checksum) => Received::Dropped(Why::BadChecksum),
                Err(_) => Received::Dropped(Why::Malformed),
            },
            ipv6::NEXT_UDP => match udp::parse_checked(header.source, header.destination, payload, checked) {
                Ok(datagram) => {
                    if let Some(dropped) = self.judge_udp(Ip::V6(header.source), Ip::V6(header.destination), datagram.source_port, datagram.destination_port, to_group, header.hop_limit, packet, now, wire) {
                        return dropped;
                    }
                    self.counters.datagrams_in += 1;
                    Received::Udp { from: Ip::V6(header.source), from_port: datagram.source_port, to: Ip::V6(header.destination), to_port: datagram.destination_port, hops: header.hop_limit, on, payload: datagram.payload, packet }
                }
                Err(Bad::Checksum) => Received::Dropped(Why::BadChecksum),
                Err(_) => Received::Dropped(Why::Malformed),
            },
            _ => Received::Dropped(Why::Unsupported),
        }
    }

    /// "Who has this address?" Answered if it is one of this machine's.
    /// Asked from "::", it is another machine checking whether the
    /// address is taken: if this machine is checking the same one, both
    /// give it up (RFC 4862 5.4.3).
    fn heard_solicit<'a>(&mut self, on: usize, header: &ipv6::Header, from_mac: Mac, message: &icmpv6::Message<'_>, now: u64, wire: &mut dyn Wire) -> Received<'a> {
        let Some(solicit) = ndp::parse_solicit(message) else { return Received::Dropped(Why::Malformed) };
        let Some(n) = self.tables.six[on].addresses.iter().position(|a| a.address == solicit.target) else {
            return Received::Dropped(Why::NotForUs);
        };
        let state = self.tables.six[on].addresses[n].state;
        if header.source.is_unspecified() {
            // (Its own probe, seen again on a wire that echoes: not
            // another machine.)
            if from_mac == self.tables.interfaces[on].mac {
                return Received::Handled;
            }
            match state {
                State6::Tentative { .. } => self.duplicate(on, n),
                // Ours already: said so, to everyone (RFC 4861 7.2.4).
                State6::Preferred => {
                    let mac = self.tables.interfaces[on].mac;
                    let length = ndp::write_advert(&mut self.frame.out[INNER6_AT + icmpv6::HEADER..], solicit.target, mac);
                    self.put6(on, Ipv6::ALL_NODES.multicast_mac(), solicit.target, Ipv6::ALL_NODES, icmpv6::NEIGHBOUR_ADVERT, ndp::flags(false, false, true), length, wire);
                }
                State6::Duplicate => {}
            }
            return Received::Handled;
        }
        if state != State6::Preferred {
            return Received::Dropped(Why::NotForUs);
        }
        // The asker will want an answer to whatever it sends next.
        let to_mac = solicit.mac.unwrap_or(from_mac);
        if solicit.mac.is_some() {
            self.learn(Ip::V6(header.source), to_mac, true, on, now, wire);
        }
        let mac = self.tables.interfaces[on].mac;
        let length = ndp::write_advert(&mut self.frame.out[INNER6_AT + icmpv6::HEADER..], solicit.target, mac);
        self.counters.arp_answered += 1;
        self.put6(on, to_mac, solicit.target, header.source, icmpv6::NEIGHBOUR_ADVERT, ndp::flags(false, true, true), length, wire);
        Received::Handled
    }

    /// "This address is at that card." Believed for an address being
    /// asked for or known (as ARP's answers are); for an address this
    /// machine is checking, someone has it already.
    fn heard_advert<'a>(&mut self, on: usize, message: &icmpv6::Message<'_>, now: u64, wire: &mut dyn Wire) -> Received<'a> {
        let Some(advert) = ndp::parse_advert(message) else { return Received::Dropped(Why::Malformed) };
        if let Some(n) = self.tables.six[on].addresses.iter().position(|a| a.address == advert.target) {
            if matches!(self.tables.six[on].addresses[n].state, State6::Tentative { .. }) {
                self.duplicate(on, n);
            }
            // Someone else claiming an address of ours: not believed.
            return Received::Handled;
        }
        if let Some(mac) = advert.mac {
            self.learn(Ip::V6(advert.target), mac, false, on, now, wire);
        }
        Received::Handled
    }

    /// An address someone else on the wire has: given up.
    fn duplicate(&mut self, on: usize, n: usize) {
        let mut tables = self.tables_mut();
        let six = &mut tables.six[on];
        six.addresses[n].state = State6::Duplicate;
        six.generation = six.generation.wrapping_add(1);
    }

    /// A router's advertisement: the router, the networks on the wire,
    /// addresses made in those that allow it, and what it says of the
    /// link.
    fn heard_router<'a>(&mut self, on: usize, router: Ipv6, message: &icmpv6::Message<'_>, now: u64, wire: &mut dyn Wire) -> Received<'a> {
        let Some(advert) = ndp::parse_router_advert(message) else { return Received::Dropped(Why::Malformed) };
        if let Some(mac) = advert.mac {
            self.learn(Ip::V6(router), mac, true, on, now, wire);
        }
        let card = self.tables.interfaces[on].mac;
        let mut tables = self.tables_mut();
        let six = &mut tables.six[on];
        six.next_solicit = None;
        six.router = (advert.lifetime != 0).then(|| (router, now + u64::from(advert.lifetime) * 1000));
        if advert.hop_limit != 0 {
            six.hop_limit = advert.hop_limit;
        }
        if let Some(mtu) = advert.mtu.map(|mtu| mtu as usize).filter(|mtu| (ipv6::MTU_MIN..=FRAME_MAX - ethernet::HEADER).contains(mtu)) {
            six.mtu = Some(mtu);
        }
        if advert.dns.is_some() {
            six.dns = advert.dns;
        }
        for prefix in &advert.prefixes[..advert.prefix_count] {
            // RFC 4862 5.5.3: never a link-local prefix; a preferred
            // lifetime longer than the valid one is a mistake.
            if prefix.prefix.is_link_local() || prefix.preferred > prefix.valid {
                continue;
            }
            let until = lifetime(now, prefix.valid);
            if prefix.on_link {
                six.on_link.retain(|&(p, l, _)| !(p.same_network(prefix.prefix, prefix.length) && l == prefix.length));
                if prefix.valid != 0 && six.on_link.len() < PREFIXES_MAX {
                    six.on_link.push((prefix.prefix, prefix.length, until));
                }
            }
            if !prefix.autonomous || prefix.length != 64 {
                continue;
            }
            let address = Ipv6::from_prefix(prefix.prefix, card);
            let room = six.addresses.len() < ADDRESSES_MAX;
            match six.addresses.iter_mut().find(|a| a.address == address) {
                Some(known) => known.until = until,
                None if prefix.valid != 0 && room => {
                    six.addresses.push(Address6 { address, prefix: 64, state: State6::Tentative { next: now, sent: false }, until });
                    six.generation = six.generation.wrapping_add(1);
                }
                None => {}
            }
        }
        Received::Handled
    }

    /// When `tick6` next has something to do.
    pub(super) fn next_timer6(&self) -> Option<u64> {
        let mut next: Option<u64> = None;
        let mut at = |time: u64| next = Some(next.map_or(time, |n| n.min(time)));
        for six in self.tables.six.iter().filter(|six| six.enabled) {
            for address in &six.addresses {
                if let State6::Tentative { next, .. } = address.state {
                    at(next);
                }
                if let Some(until) = address.until {
                    at(until);
                }
            }
            if let Some(time) = six.next_solicit {
                at(time);
            }
            if let Some((_, until)) = six.router {
                at(until);
            }
        }
        next
    }

    /// Addresses checked, routers asked for, and what has run out
    /// forgotten.
    pub(super) fn tick6(&mut self, now: u64, wire: &mut dyn Wire) {
        for on in 0..self.tables.six.len() {
            if !self.tables.six[on].enabled {
                continue;
            }
            for n in 0..self.tables.six[on].addresses.len() {
                match self.tables.six[on].addresses[n].state {
                    State6::Tentative { next, sent: false } if now >= next => {
                        let target = self.tables.six[on].addresses[n].address;
                        let length = ndp::write_solicit(&mut self.frame.out[INNER6_AT + icmpv6::HEADER..], target, None);
                        let group = target.solicited_node();
                        self.put6(on, group.multicast_mac(), Ipv6::UNSPECIFIED, group, icmpv6::NEIGHBOUR_SOLICIT, [0; 4], length, wire);
                        self.tables_mut().six[on].addresses[n].state = State6::Tentative { next: now + DAD_WAIT_MS, sent: true };
                    }
                    State6::Tentative { next, sent: true } if now >= next => {
                        let mut tables = self.tables_mut();
                        let six = &mut tables.six[on];
                        six.addresses[n].state = State6::Preferred;
                        six.generation = six.generation.wrapping_add(1);
                        // The link-local address kept: routers asked for.
                        if six.addresses[n].address.is_link_local() && six.solicits == 0 {
                            six.next_solicit = Some(now);
                        }
                    }
                    _ => {}
                }
            }
            if self.tables.six[on].next_solicit.is_some_and(|time| now >= time) {
                let source = {
                    let mut tables = self.tables_mut();
                    let six = &mut tables.six[on];
                    six.solicits += 1;
                    six.next_solicit = (six.solicits < SOLICITS_MAX).then_some(now + SOLICIT_WAIT_MS);
                    six.link_local()
                };
                if let Some(source) = source {
                    let mac = self.tables.interfaces[on].mac;
                    let length = ndp::write_router_solicit(&mut self.frame.out[INNER6_AT + icmpv6::HEADER..], Some(mac));
                    self.put6(on, Ipv6::ALL_ROUTERS.multicast_mac(), source, Ipv6::ALL_ROUTERS, icmpv6::ROUTER_SOLICIT, [0; 4], length, wire);
                }
            }
            let mut tables = self.tables_mut();
            let six = &mut tables.six[on];
            let before = six.addresses.len();
            six.addresses.retain(|a| a.until.is_none_or(|until| now < until));
            if six.addresses.len() != before {
                six.generation = six.generation.wrapping_add(1);
            }
            six.on_link.retain(|&(_, _, until)| until.is_none_or(|until| now < until));
            if six.router.is_some_and(|(_, until)| now >= until) {
                six.router = None;
            }
        }
    }
}

/// "Who has `target`?", to its solicited-node group, from an address of
/// this machine's (none yet: not asked) - in a frame of its own, not the
/// control path's: a shard's send may ask (K203).
pub(super) fn solicit(tables: &Tables, counters: &mut Counters, on: usize, target: Ipv6, wire: &mut dyn Wire) {
    let source = tables.source_for6(target, None);
    if source.is_unspecified() {
        return;
    }
    let mac = tables.interfaces[on].mac;
    // (The target and the card's address: 24 bytes.)
    let mut frame = [0u8; INNER6_AT + icmpv6::HEADER + 32];
    let length = ndp::write_solicit(&mut frame[INNER6_AT + icmpv6::HEADER..], target, Some(mac));
    let group = target.solicited_node();
    let length = icmpv6::write(&mut frame[INNER6_AT..], source, group, icmpv6::NEIGHBOUR_SOLICIT, 0, [0; 4], length);
    ipv6::write(&mut frame[IP_AT..], ipv6::NEXT_ICMP, source, group, ndp::HOP_LIMIT, length);
    ethernet::write(&mut frame, group.multicast_mac(), mac, ipv6::ETHERTYPE);
    put(counters, on, &frame[..INNER6_AT + length], wire);
}

impl Tables {
    pub(super) fn hop_limit6(&self) -> u8 {
        match self.six.first().map(|six| six.hop_limit) {
            Some(limit) if limit != 0 => limit,
            _ => ipv6::HOP_LIMIT,
        }
    }

    /// Whether `ip` is this machine's: ::1, or an address checked and
    /// kept.
    pub fn is_mine6(&self, ip: Ipv6) -> bool {
        ip.is_loopback() || self.six.iter().any(|six| six.preferred().any(|a| a.address == ip))
    }

    /// The first interface with IPv6 on.
    fn first6(&self) -> Option<usize> {
        self.six.iter().position(|six| six.enabled)
    }

    /// Where a packet for `to` goes: this machine; a group, on the first
    /// interface with IPv6; a link-local address, on that interface; a
    /// network on the wire, by the longest prefix; else the router.
    pub(super) fn route6(&self, to: Ipv6, pinned: Option<usize>) -> Route {
        if self.is_mine6(to) {
            return Route::Local;
        }
        if to.is_unspecified() {
            return Route::None;
        }
        let Some(first) = self.first6() else { return Route::None };
        if to.is_multicast() {
            // Out of the interface a datagram is pinned to (mdns-1: the
            // mDNS group, on each interface in turn), if it has IPv6.
            return match pinned {
                Some(on) if self.six.get(on).is_some_and(|six| six.enabled) => Route::Group(on, to.multicast_mac()),
                Some(_) => Route::None,
                None => Route::Group(first, to.multicast_mac()),
            };
        }
        if to.is_link_local() {
            // A link-local address means something on one wire only: the
            // pinned interface's, if a datagram is pinned (mdns-1: a
            // unicast answer to a peer on interface N goes out of N).
            return match pinned {
                Some(on) if self.six.get(on).is_some_and(|six| six.enabled) => Route::Via(on, Ip::V6(to)),
                Some(_) => Route::None,
                None => Route::Via(first, Ip::V6(to)),
            };
        }
        let mut best: Option<(u8, usize)> = None;
        for (on, six) in self.six.iter().enumerate().filter(|(_, six)| six.enabled) {
            let networks = six.on_link.iter().map(|&(prefix, length, _)| (prefix, length));
            let own = six.preferred().filter(|a| !a.address.is_link_local()).map(|a| (a.address, a.prefix));
            for (prefix, length) in networks.chain(own) {
                if prefix.same_network(to, length) && best.is_none_or(|(l, _)| length > l) {
                    best = Some((length, on));
                }
            }
        }
        if let Some((_, on)) = best {
            return Route::Via(on, Ip::V6(to));
        }
        match self.six.iter().enumerate().find_map(|(on, six)| six.router.map(|(router, _)| (on, router))) {
            Some((on, router)) => Route::Via(on, Ip::V6(router)),
            None => Route::None,
        }
    }

    /// The address a packet to `to` is from: `to` if it is this
    /// machine's; the link-local address of the interface it goes out of
    /// for an address or a group that means something on one wire only;
    /// else an address made from a router's prefix there - one in
    /// `to`'s network if there is one. "::" if there is none yet.
    pub(super) fn source_for6(&self, to: Ipv6, pinned: Option<usize>) -> Ipv6 {
        if to.is_loopback() {
            return Ipv6::LOOPBACK;
        }
        if self.is_mine6(to) {
            return to;
        }
        let on = match self.route6(to, pinned) {
            Route::Via(on, _) | Route::Group(on, _) | Route::Everyone(on) => on,
            _ => return Ipv6::UNSPECIFIED,
        };
        let six = &self.six[on];
        let link_scope = to.is_link_local() || (to.is_multicast() && to.0[1] & 0x0F <= 2);
        if !link_scope {
            let global = six.preferred().filter(|a| !a.address.is_link_local());
            let mut best = None;
            for address in global {
                if address.address.same_network(to, address.prefix) {
                    return address.address;
                }
                best.get_or_insert(address.address);
            }
            if let Some(best) = best {
                return best;
            }
        }
        six.link_local().unwrap_or(Ipv6::UNSPECIFIED)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tcp::State;

    const A_MAC: Mac = [0x52, 0x54, 0x00, 0x12, 0x34, 0x56];
    const B_MAC: Mac = [0x52, 0x54, 0x00, 0xAB, 0xCD, 0xEF];
    const ROUTER_MAC: Mac = [0x52, 0x55, 0x0A, 0x00, 0x02, 0x02];

    fn v6(text: &str) -> Ipv6 {
        Ipv6::parse(text).unwrap()
    }

    fn stack(mac: Mac) -> Stack {
        Stack::new(Config { mac, address: Ipv4::NONE, prefix: 0, gateway: Ipv4::NONE })
    }

    #[derive(Default)]
    struct Sink(Vec<Vec<u8>>);

    impl Wire for Sink {
        fn send(&mut self, frame: &[u8]) {
            self.0.push(frame.to_vec());
        }
    }

    /// An ICMPv6 message in a frame: its card addresses, IPv6 header,
    /// and the message (data already in place after its 8 bytes).
    struct Read {
        to_mac: Mac,
        from_mac: Mac,
        header: ipv6::Header,
        kind: u8,
        rest: [u8; 4],
        data: Vec<u8>,
    }

    fn read(frame: &[u8]) -> Option<Read> {
        let ethernet = ethernet::parse(frame)?;
        if ethernet.kind != ipv6::ETHERTYPE {
            return None;
        }
        let (header, payload) = ipv6::parse(ethernet.payload).ok()?;
        if header.next != ipv6::NEXT_ICMP {
            return Some(Read { to_mac: ethernet.to, from_mac: ethernet.from, header, kind: 0, rest: [0; 4], data: payload.to_vec() });
        }
        let message = icmpv6::parse(header.source, header.destination, payload).expect("a right checksum");
        Some(Read { to_mac: ethernet.to, from_mac: ethernet.from, header, kind: message.kind, rest: message.rest, data: message.data.to_vec() })
    }

    /// A frame from another machine: ICMPv6 `kind` with `data`.
    fn icmp_frame(from_mac: Mac, to_mac: Mac, source: Ipv6, to: Ipv6, hop_limit: u8, kind: u8, rest: [u8; 4], data: &[u8]) -> Vec<u8> {
        let mut frame = vec![0u8; 14 + 40 + 8 + data.len()];
        ethernet::write(&mut frame, to_mac, from_mac, ipv6::ETHERTYPE);
        frame[62..].copy_from_slice(data);
        let length = icmpv6::write(&mut frame[54..], source, to, kind, 0, rest, data.len());
        ipv6::write(&mut frame[14..], ipv6::NEXT_ICMP, source, to, hop_limit, length);
        frame
    }

    fn router_advert(prefix: Ipv6, lifetime: u16) -> Vec<u8> {
        let mut data = [0u8; 128];
        let length = ndp::write_router_advert(&mut data, ROUTER_MAC, prefix, 1500, Some(v6("fec0::3")));
        let mut rest = [64, 0, 0, 0];
        rest[2..].copy_from_slice(&lifetime.to_be_bytes());
        icmp_frame(ROUTER_MAC, Ipv6::ALL_NODES.multicast_mac(), v6("fe80::2"), Ipv6::ALL_NODES, 255, icmpv6::ROUTER_ADVERT, rest, &data[..length])
    }

    /// Ticks from `from` to `to`, a millisecond at a time where there is
    /// something to do.
    fn run(stack: &mut Stack, wire: &mut Sink, from: u64, to: u64) {
        let mut now = from;
        while now <= to {
            stack.tick(now, wire, &mut |_| {});
            now = stack.next_timer().map_or(to + 1, |next| next.max(now + 1));
        }
    }

    #[test]
    fn a_card_checks_its_link_local_address_then_asks_for_routers() {
        let (mut stack, mut wire) = (stack(A_MAC), Sink::default());
        assert!(stack.groups6(0).is_empty(), "off until asked");
        stack.enable_ipv6(0, 0);
        let own = v6("fe80::5054:ff:fe12:3456");
        assert_eq!(stack.addresses6(0)[0].state, State6::Tentative { next: 0, sent: false });
        assert_eq!(stack.groups6(0), [[0x33, 0x33, 0, 0, 0, 1], [0x33, 0x33, 0xFF, 0x12, 0x34, 0x56]]);
        stack.tick(0, &mut wire, &mut |_| {});
        // Is it taken? Asked from "::", to its solicited-node group, with
        // no card address to answer to.
        let probe = read(&wire.0[0]).unwrap();
        assert_eq!((probe.to_mac, probe.from_mac), ([0x33, 0x33, 0xFF, 0x12, 0x34, 0x56], A_MAC));
        assert_eq!((probe.header.source, probe.header.destination, probe.header.hop_limit), (Ipv6::UNSPECIFIED, v6("ff02::1:ff12:3456"), 255));
        assert_eq!(probe.kind, icmpv6::NEIGHBOUR_SOLICIT);
        assert_eq!(probe.data.len(), 16, "no card address from '::'");
        assert!(!stack.is_mine6(own), "not before it is checked");
        // Nobody says so in a second: it is this machine's, and routers
        // are asked for, three times, four seconds apart.
        run(&mut stack, &mut wire, 1, 20_000);
        assert!(stack.is_mine6(own));
        let asked: Vec<Read> = wire.0[1..].iter().filter_map(|frame| read(frame)).collect();
        assert_eq!(asked.len(), 3);
        for question in &asked {
            assert_eq!((question.kind, question.header.source, question.header.destination), (icmpv6::ROUTER_SOLICIT, own, Ipv6::ALL_ROUTERS));
            assert_eq!(question.to_mac, [0x33, 0x33, 0, 0, 0, 2]);
            assert_eq!(&question.data[..], &[1, 1, 0x52, 0x54, 0x00, 0x12, 0x34, 0x56], "with its card's address");
        }
        assert_eq!(stack.next_timer(), None, "then quiet");
    }

    #[test]
    fn the_mdns_group_over_ipv6() {
        let (mut stack, mut wire) = (stack(A_MAC), Sink::default());
        stack.enable_ipv6(0, 0);
        run(&mut stack, &mut wire, 0, 1000);
        let own = v6("fe80::5054:ff:fe12:3456");
        let generation = stack.generation6();
        let datagram = |hop_limit: u8| {
            let mut frame = vec![0u8; 14 + 40 + 8 + 1];
            ethernet::write(&mut frame, Ipv6::MDNS.multicast_mac(), B_MAC, ipv6::ETHERTYPE);
            frame[62] = b'q';
            let length = udp::write(&mut frame[54..], v6("fe80::1"), Ipv6::MDNS, 5353, 5353, 1);
            ipv6::write(&mut frame[14..], ipv6::NEXT_UDP, v6("fe80::1"), Ipv6::MDNS, hop_limit, length);
            frame
        };
        assert_eq!(stack.receive(&datagram(255), 1000, &mut wire), Received::Dropped(Why::NotForUs));
        stack.set_mdns(true);
        assert_ne!(stack.generation6(), generation, "the card is told the new group");
        assert!(stack.groups6(0).contains(&[0x33, 0x33, 0, 0, 0, 0xFB]));
        assert!(matches!(stack.receive(&datagram(255), 1000, &mut wire), Received::Udp { to: Ip::V6(Ipv6::MDNS), hops: 255, on: 0, to_port: 5353, .. }));
        assert!(matches!(stack.receive(&datagram(7), 1000, &mut wire), Received::Udp { hops: 7, .. }));
        // Sent out of the interface asked for, from its link-local
        // address, hop limit 255; an interface without IPv6: no route.
        wire.0.clear();
        assert_eq!(stack.send_udp_as(0, 255, 5353, Ipv6::MDNS, 5353, b"a", 1000, &mut wire), Sent::Sent);
        let sent = read(&wire.0[0]).unwrap();
        assert_eq!((sent.to_mac, sent.header.source, sent.header.destination, sent.header.hop_limit), (Ipv6::MDNS.multicast_mac(), own, Ipv6::MDNS, 255));
        let second = stack.add_interface(Config { mac: B_MAC, address: Ipv4::NONE, prefix: 0, gateway: Ipv4::NONE }).unwrap();
        assert_eq!(stack.send_udp_as(second, 255, 5353, Ipv6::MDNS, 5353, b"a", 1000, &mut wire), Sent::NoRoute);
        // One machine: link-local only, out of the interface asked for -
        // not out of the first one (review 1, finding 9).
        assert_eq!(stack.send_udp_as(second, 255, 5353, v6("fe80::1"), 5353, b"a", 1000, &mut wire), Sent::NoRoute);
        assert_eq!(stack.send_udp_as(0, 255, 5353, v6("2001:db8::1"), 5353, b"a", 1000, &mut wire), Sent::NoRoute);
        stack.set_mdns(false);
        assert!(!stack.groups6(0).contains(&[0x33, 0x33, 0, 0, 0, 0xFB]));
    }

    #[test]
    fn a_router_gives_a_network_and_an_address_in_it() {
        let (mut stack, mut wire) = (stack(A_MAC), Sink::default());
        stack.enable_ipv6(0, 0);
        run(&mut stack, &mut wire, 0, 1000);
        wire.0.clear();
        assert_eq!(stack.receive(&router_advert(v6("fec0::"), 1800), 1500, &mut wire), Received::Handled);
        assert_eq!(stack.router6(0), Some(v6("fe80::2")));
        assert_eq!(stack.dns6(), Some(v6("fec0::3")));
        let made = v6("fec0::5054:ff:fe12:3456");
        assert!(matches!(stack.addresses6(0)[1], Address6 { address, prefix: 64, state: State6::Tentative { .. }, until: Some(_) } if address == made));
        assert!(stack.groups6(0).contains(&made.solicited_node().multicast_mac()));
        run(&mut stack, &mut wire, 1500, 2600);
        assert!(stack.is_mine6(made), "checked as the first was");
        // Far away: by way of the router, from the address in its
        // network; on the wire: straight there.
        assert_eq!(stack.next_hop(v6("2001:db8::1")), Some(Ip::V6(v6("fe80::2"))));
        assert_eq!(stack.next_hop(v6("fec0::99")), Some(Ip::V6(v6("fec0::99"))));
        assert_eq!(stack.source_for6(v6("2001:db8::1")), made);
        assert_eq!(stack.source_for6(v6("fe80::99")), v6("fe80::5054:ff:fe12:3456"));
        // The router's card was in its advertisement: nothing to ask.
        assert_eq!(stack.neighbour(v6("fe80::2"), 2600), Some(ROUTER_MAC));
        // A router that says it is one no longer.
        stack.receive(&router_advert(v6("fec0::"), 0), 3000, &mut wire);
        assert_eq!((stack.router6(0), stack.next_hop(v6("2001:db8::1"))), (None, None));
        // The address runs out with its prefix's valid lifetime: a day
        // from the last advertisement that named it.
        run(&mut stack, &mut wire, 3000, 3000 + 86_399_000);
        assert!(stack.is_mine6(made));
        run(&mut stack, &mut wire, 3000 + 86_399_000, 3000 + 86_400_000);
        assert!(!stack.is_mine6(made));
        assert!(stack.is_mine6(v6("fe80::5054:ff:fe12:3456")), "the link-local one does not");
    }

    #[test]
    fn an_address_someone_else_has_is_given_up() {
        let own = v6("fe80::5054:ff:fe12:3456");
        // An answer while it is being checked.
        let (mut stack, mut wire) = (stack(A_MAC), Sink::default());
        stack.enable_ipv6(0, 0);
        stack.tick(0, &mut wire, &mut |_| {});
        let mut data = [0u8; 24];
        let length = ndp::write_advert(&mut data, own, B_MAC);
        let advert = icmp_frame(B_MAC, Ipv6::ALL_NODES.multicast_mac(), v6("fe80::b"), Ipv6::ALL_NODES, 255, icmpv6::NEIGHBOUR_ADVERT, ndp::flags(false, false, true), &data[..length]);
        stack.receive(&advert, 500, &mut wire);
        assert_eq!(stack.addresses6(0)[0].state, State6::Duplicate);
        run(&mut stack, &mut wire, 500, 20_000);
        assert!(!stack.is_mine6(own));
        assert!(!wire.0.iter().filter_map(|frame| read(frame)).any(|r| r.kind == icmpv6::ROUTER_SOLICIT), "no routers asked for from an address not ours");
        // Another machine checking the same address at the same time.
        let (mut stack, mut wire) = (super::tests::stack(A_MAC), Sink::default());
        stack.enable_ipv6(0, 0);
        stack.tick(0, &mut wire, &mut |_| {});
        let probe = wire.0[0].clone();
        // (Its own question, heard back, is not someone else's.)
        stack.receive(&probe, 100, &mut wire);
        assert!(matches!(stack.addresses6(0)[0].state, State6::Tentative { .. }));
        let mut theirs = probe.clone();
        theirs[6..12].copy_from_slice(&B_MAC);
        stack.receive(&theirs, 200, &mut wire);
        assert_eq!(stack.addresses6(0)[0].state, State6::Duplicate);
        // Hop limit not 255: from beyond a router, so not believed.
        let (mut stack, mut wire) = (super::tests::stack(A_MAC), Sink::default());
        stack.enable_ipv6(0, 0);
        stack.tick(0, &mut wire, &mut |_| {});
        let far = icmp_frame(B_MAC, Ipv6::ALL_NODES.multicast_mac(), v6("fe80::b"), Ipv6::ALL_NODES, 64, icmpv6::NEIGHBOUR_ADVERT, ndp::flags(false, false, true), &data[..length]);
        stack.receive(&far, 500, &mut wire);
        assert!(matches!(stack.addresses6(0)[0].state, State6::Tentative { .. }));
    }

    /// Two machines on one wire, A and B, their link-local addresses
    /// checked: each one's frames handed to the other.
    struct Pair {
        a: Stack,
        b: Stack,
        now: u64,
    }

    impl Pair {
        fn new() -> Pair {
            let mut pair = Pair { a: stack(A_MAC), b: stack(B_MAC), now: 0 };
            pair.a.enable_ipv6(0, 0);
            pair.b.enable_ipv6(0, 0);
            pair.settle(1500);
            pair
        }

        /// Until `ms` from now: ticks, and every frame each sends given
        /// to the other (and, being a wire, to the sender's ears not).
        /// What arrived for programs, each side's.
        fn settle(&mut self, ms: u64) -> (Vec<(Ip, u16, u16, Vec<u8>)>, Vec<(Ip, u16, u16, Vec<u8>)>) {
            let end = self.now + ms;
            let (mut to_a, mut to_b) = (Vec::new(), Vec::new());
            let mut quiet = 0;
            while self.now <= end && quiet < 3 {
                let (mut wa, mut wb) = (Sink::default(), Sink::default());
                self.a.tick(self.now, &mut wa, &mut |_| {});
                self.b.tick(self.now, &mut wb, &mut |_| {});
                let mut moved = !wa.0.is_empty() || !wb.0.is_empty();
                while !wa.0.is_empty() || !wb.0.is_empty() {
                    let (fa, fb) = (core::mem::take(&mut wa.0), core::mem::take(&mut wb.0));
                    for frame in fa {
                        if let Received::Udp { from, from_port, to_port, payload, .. } = self.b.receive(&frame, self.now, &mut wb) {
                            to_b.push((from, from_port, to_port, payload.to_vec()));
                        }
                    }
                    for frame in fb {
                        if let Received::Udp { from, from_port, to_port, payload, .. } = self.a.receive(&frame, self.now, &mut wa) {
                            to_a.push((from, from_port, to_port, payload.to_vec()));
                        }
                    }
                    moved = true;
                }
                quiet = if moved { 0 } else { quiet + 1 };
                self.now = match (self.a.next_timer(), self.b.next_timer()) {
                    (Some(x), Some(y)) => x.min(y),
                    (Some(x), None) | (None, Some(x)) => x,
                    (None, None) => end + 1,
                }
                .clamp(self.now + 1, (end + 1).max(self.now + 1));
            }
            self.now = self.now.max(end);
            (to_a, to_b)
        }
    }

    const A_OWN: &str = "fe80::5054:ff:fe12:3456";
    const B_OWN: &str = "fe80::5054:ff:feab:cdef";

    #[test]
    fn two_machines_find_each_other_and_ping() {
        let mut pair = Pair::new();
        assert!(pair.a.is_mine6(v6(A_OWN)) && pair.b.is_mine6(v6(B_OWN)));
        let mut wire = Sink::default();
        // A does not know B's card: it asks, and the ping waits.
        assert_eq!(pair.a.send_echo(v6(B_OWN), 7, 1, b"hello", pair.now, &mut wire), Sent::Waiting);
        let question = read(&wire.0[0]).unwrap();
        assert_eq!((question.kind, question.header.destination, question.to_mac), (icmpv6::NEIGHBOUR_SOLICIT, v6("ff02::1:ffab:cdef"), [0x33, 0x33, 0xFF, 0xAB, 0xCD, 0xEF]));
        // B answers it (and learns A's card from the question), A sends
        // the ping, B answers that.
        let now = pair.now;
        let mut to_a = Sink::default();
        pair.b.receive(&wire.0[0], now, &mut to_a);
        let answer = read(&to_a.0[0]).unwrap();
        assert_eq!((answer.kind, answer.to_mac, answer.rest[0]), (icmpv6::NEIGHBOUR_ADVERT, A_MAC, ndp::SOLICITED | ndp::OVERRIDE));
        assert_eq!(pair.b.neighbour(v6(A_OWN), now), Some(A_MAC));
        let mut to_b = Sink::default();
        pair.a.receive(&to_a.0[0], now, &mut to_b);
        let ping = read(&to_b.0[0]).unwrap();
        assert_eq!((ping.kind, ping.to_mac, &ping.data[..]), (icmpv6::ECHO_REQUEST, B_MAC, &b"hello"[..]));
        let mut back = Sink::default();
        assert_eq!(pair.b.receive(&to_b.0[0], now, &mut back), Received::Handled);
        assert_eq!(
            pair.a.receive(&back.0[0], now, &mut Sink::default()),
            Received::EchoReply { from: Ip::V6(v6(B_OWN)), identifier: 7, sequence: 1, ttl: 64, data: b"hello" }
        );
        assert_eq!(pair.b.counters().echoes_answered, 1);
        // A ping to every machine is not answered.
        let mut to_all = Sink::default();
        pair.a.send_echo(Ipv6::ALL_NODES, 7, 2, b"all", now, &mut to_all);
        let mut answers = Sink::default();
        pair.b.receive(&to_all.0[0], now, &mut answers);
        assert!(answers.0.is_empty());
    }

    #[test]
    fn datagrams_over_ipv6_and_one_nobody_takes() {
        let mut pair = Pair::new();
        let mut wire = Sink::default();
        pair.a.send_udp(5000, v6(B_OWN), 7, b"over six", pair.now, &mut wire);
        // (Through `settle`, which hands each side's frames over.)
        let mut asked = Sink::default();
        for frame in wire.0 {
            pair.b.receive(&frame, pair.now, &mut asked);
        }
        for frame in asked.0 {
            let mut more = Sink::default();
            pair.a.receive(&frame, pair.now, &mut more);
            for frame in more.0 {
                match pair.b.receive(&frame, pair.now, &mut Sink::default()) {
                    Received::Udp { from, from_port, to_port, payload, packet, .. } => {
                        assert_eq!((from, from_port, to_port, payload), (Ip::V6(v6(A_OWN)), 5000, 7, &b"over six"[..]));
                        // Nobody has port 7 on B: A is told so.
                        let packet = packet.to_vec();
                        let mut refusal = Sink::default();
                        pair.b.refuse_udp(&packet, pair.now, &mut refusal);
                        let told = read(&refusal.0[0]).unwrap();
                        assert_eq!((told.kind, told.header.destination), (icmpv6::UNREACHABLE, v6(A_OWN)));
                        assert_eq!(
                            pair.a.receive(&refusal.0[0], pair.now, &mut Sink::default()),
                            Received::UdpError { from_port: 5000, to: Ip::V6(v6(B_OWN)), to_port: 7, refused: true }
                        );
                    }
                    other => panic!("{other:?}"),
                }
            }
        }
        assert_eq!(pair.b.counters().datagrams_in, 1);
        // Too long for one frame: nothing over IPv6 is cut up.
        assert_eq!(pair.a.send_udp(5000, v6(B_OWN), 7, &[0; UDP6_PAYLOAD_MAX + 1], pair.now, &mut Sink::default()), Sent::TooBig);
        // To this machine itself.
        let mut looped = Sink::default();
        assert_eq!(pair.a.send_udp(5000, Ipv6::LOOPBACK, 9, b"me", pair.now, &mut looped), Sent::Sent);
        assert!(looped.0.is_empty());
        let frame = pair.a.take_looped().unwrap();
        assert!(matches!(pair.a.receive(&frame, pair.now, &mut looped), Received::Udp { from: Ip::V6(from), to_port: 9, .. } if from == Ipv6::LOOPBACK));
    }

    #[test]
    fn tcp_over_ipv6_between_two_machines() {
        let mut pair = Pair::new();
        assert!(pair.b.tcp_listen(80));
        let mut wire = Sink::default();
        let n = pair.a.tcp_connect(49152, v6(B_OWN), 80, pair.now, &mut wire).unwrap();
        // (Its SYN waits for B's card; `settle` carries the rest.)
        let (mut to_a, mut to_b) = (Sink::default(), Sink::default());
        for frame in wire.0 {
            pair.b.receive(&frame, pair.now, &mut to_a);
        }
        let mut rounds = 0;
        while (!to_a.0.is_empty() || !to_b.0.is_empty()) && rounds < 20 {
            for frame in core::mem::take(&mut to_a.0) {
                if let Some(read) = read(&frame) {
                    // The SYN offers a segment that fits a frame over
                    // IPv6: 1440 bytes.
                    if read.header.next == ipv6::NEXT_TCP && read.data[13] & tcp::SYN != 0 {
                        assert_eq!(&read.data[20..24], &[2, 4, 0x05, 0xA0]);
                    }
                }
                pair.a.receive(&frame, pair.now, &mut to_b);
            }
            for frame in core::mem::take(&mut to_b.0) {
                pair.b.receive(&frame, pair.now, &mut to_a);
            }
            rounds += 1;
        }
        assert_eq!(pair.a.tcp(n).unwrap().state(), State::Established);
        let (m, from, port) = pair.b.tcp_accept(80).unwrap();
        assert_eq!((from, port), (Ip::V6(v6(A_OWN)), 49152));
        // Data, longer than a segment, both ways.
        let data: Vec<u8> = (0..5000u32).map(|i| (i * 7) as u8).collect();
        let mut wa = Sink::default();
        assert_eq!(pair.a.tcp_write(n, &data, pair.now, &mut wa), data.len());
        let mut moved = 0;
        while !wa.0.is_empty() && moved < 50 {
            let mut wb = Sink::default();
            for frame in core::mem::take(&mut wa.0) {
                if let Some(read) = read(&frame) {
                    assert!(14 + 40 + read.data.len() <= FRAME_MAX, "no frame longer than the wire takes");
                }
                pair.b.receive(&frame, pair.now, &mut wb);
            }
            for frame in wb.0 {
                pair.a.receive(&frame, pair.now, &mut wa);
            }
            moved += 1;
        }
        let mut got = vec![0u8; 6000];
        let length = pair.b.tcp_peek(m, &mut got);
        assert_eq!(&got[..length], &data[..]);
    }

    #[test]
    fn what_is_not_for_this_machine_or_cannot_be_read() {
        let mut pair = Pair::new();
        let now = pair.now;
        let mut wire = Sink::default();
        let ping = |to: Ipv6| icmp_frame(B_MAC, A_MAC, v6(B_OWN), to, 64, icmpv6::ECHO_REQUEST, [0, 1, 0, 1], b"x");
        assert_eq!(pair.a.receive(&ping(v6("fe80::99")), now, &mut wire), Received::Dropped(Why::NotForUs));
        // From a group: no packet is.
        let mut from_group = ping(v6(A_OWN));
        from_group[14 + 8..14 + 24].copy_from_slice(&Ipv6::ALL_NODES.0);
        assert_eq!(pair.a.receive(&from_group, now, &mut wire), Received::Dropped(Why::Malformed));
        // A piece of a packet: not put together here.
        let mut piece = ping(v6(A_OWN));
        piece[14 + 6] = ipv6::NEXT_FRAGMENT;
        assert_eq!(pair.a.receive(&piece, now, &mut wire), Received::Dropped(Why::Unsupported));
        // A checksum that is wrong.
        let mut bad = ping(v6(A_OWN));
        let last = bad.len() - 1;
        bad[last] ^= 1;
        assert_eq!(pair.a.receive(&bad, now, &mut wire), Received::Dropped(Why::BadChecksum));
        // Neighbour Discovery from beyond a router (hop limit not 255).
        let mut data = [0u8; 24];
        let length = ndp::write_solicit(&mut data, v6(A_OWN), Some(B_MAC));
        let far = icmp_frame(B_MAC, A_MAC, v6(B_OWN), v6(A_OWN), 64, icmpv6::NEIGHBOUR_SOLICIT, [0; 4], &data[..length]);
        assert_eq!(pair.a.receive(&far, now, &mut wire), Received::Dropped(Why::Unsupported));
        assert!(wire.0.is_empty(), "nothing answered");
        // With IPv6 off, nothing at all.
        let mut off = stack(A_MAC);
        assert_eq!(off.receive(&ping(v6(A_OWN)), now, &mut wire), Received::Dropped(Why::NotForUs));
        assert_eq!(off.send_echo(v6(B_OWN), 1, 1, b"", now, &mut wire), Sent::NoRoute);
    }

    /// A router's advertisement with these prefixes - (prefix, length,
    /// flags, valid, preferred) - an MTU and a hop limit.
    fn advert_with(prefixes: &[(Ipv6, u8, u8, u32, u32)], mtu: u32, hop_limit: u8) -> Vec<u8> {
        let mut data = vec![0u8; 8];
        data.extend_from_slice(&[ndp::OPTION_MTU, 1, 0, 0]);
        data.extend_from_slice(&mtu.to_be_bytes());
        for &(prefix, length, flags, valid, preferred) in prefixes {
            let mut option = [0u8; 32];
            option[..4].copy_from_slice(&[ndp::OPTION_PREFIX, 4, length, flags]);
            option[4..8].copy_from_slice(&valid.to_be_bytes());
            option[8..12].copy_from_slice(&preferred.to_be_bytes());
            option[16..].copy_from_slice(&prefix.0);
            data.extend_from_slice(&option);
        }
        let mut rest = [hop_limit, 0, 0, 0];
        rest[2..].copy_from_slice(&1800u16.to_be_bytes());
        icmp_frame(ROUTER_MAC, Ipv6::ALL_NODES.multicast_mac(), v6("fe80::2"), Ipv6::ALL_NODES, 255, icmpv6::ROUTER_ADVERT, rest, &data)
    }

    #[test]
    fn what_a_router_says_is_taken_with_care() {
        let (mut stack, mut wire) = (stack(A_MAC), Sink::default());
        stack.enable_ipv6(0, 0);
        let generation = stack.generation6();
        stack.enable_ipv6(0, 0);
        assert_eq!(stack.generation6(), generation, "asked twice: once");
        run(&mut stack, &mut wire, 0, 1000);
        let prefixes = [
            // A link-local prefix: never (RFC 4862 5.5.3).
            (v6("fe80::"), 64, 0xC0, 100, 50),
            // Preferred longer than valid: a mistake.
            (v6("2001:db8:1::"), 64, 0xC0, 100, 200),
            // On the wire, but not 64 bits: no address made in it.
            (v6("2001:db8:2::"), 48, 0xC0, 100, 50),
            // On the wire, addresses not to be made in it.
            (v6("2001:db8:3::"), 64, 0x80, 100, 50),
        ];
        // An MTU larger than an Ethernet frame holds: not believed.
        assert_eq!(stack.receive(&advert_with(&prefixes, 9000, 32), 1500, &mut wire), Received::Handled);
        assert_eq!(stack.addresses6(0).len(), 1, "no address made: {:?}", stack.addresses6(0));
        assert_eq!(stack.tables.hop_limit6(), 32, "the router's hop limit is the one sent with");
        assert_eq!(stack.next_hop(v6("2001:db8:2:5::1")), Some(Ip::V6(v6("2001:db8:2:5::1"))), "on the wire: straight there");
        assert_eq!(stack.next_hop(v6("2001:db8:3::7")), Some(Ip::V6(v6("2001:db8:3::7"))));
        assert_eq!(stack.next_hop(v6("2001:db8:1::7")), Some(Ip::V6(v6("fe80::2"))), "the mistaken one: by way of the router");
        // Five prefixes to make addresses in: room for three more.
        let many: Vec<(Ipv6, u8, u8, u32, u32)> = (1..=5u16).map(|n| (Ipv6::from_groups([0x2001, 0xdb8, 0x10, n, 0, 0, 0, 0]), 64, 0xC0, 100, 50)).collect();
        stack.receive(&advert_with(&many, 1280, 0), 2000, &mut wire);
        assert_eq!(stack.addresses6(0).len(), ADDRESSES_MAX);
        assert_ne!(stack.generation6(), generation);
        assert_eq!(stack.tables.hop_limit6(), 32, "0: the router does not say");
        run(&mut stack, &mut wire, 2000, 3100);
        // The address in the network asked for, of several.
        let third = Ipv6::from_prefix(Ipv6::from_groups([0x2001, 0xdb8, 0x10, 3, 0, 0, 0, 0]), A_MAC);
        assert_eq!(stack.source_for6(Ipv6::from_groups([0x2001, 0xdb8, 0x10, 3, 0, 0, 0, 9])), third);
        assert_eq!(stack.source_for6(third), third, "to itself: from itself");
        assert_eq!(stack.source_for6(Ipv6::UNSPECIFIED), Ipv6::UNSPECIFIED);
    }

    #[test]
    fn what_cannot_be_read_or_is_refused() {
        let mut pair = Pair::new();
        let now = pair.now;
        let mut wire = Sink::default();
        let (a, b) = (v6(A_OWN), v6(B_OWN));
        // Cut short: no packet.
        let ping = icmp_frame(B_MAC, A_MAC, b, a, 64, icmpv6::ECHO_REQUEST, [0, 1, 0, 1], b"x");
        assert_eq!(pair.a.receive(&ping[..14 + 30], now, &mut wire), Received::Dropped(Why::Malformed));
        // An ICMPv6 message shorter than its header.
        let mut short = vec![0u8; 14 + 40 + 4];
        ethernet::write(&mut short, A_MAC, B_MAC, ipv6::ETHERTYPE);
        ipv6::write(&mut short[14..], ipv6::NEXT_ICMP, b, a, 64, 4);
        assert_eq!(pair.a.receive(&short, now, &mut wire), Received::Dropped(Why::Malformed));
        // A protocol nobody here speaks.
        let mut other = short.clone();
        other[14 + 6] = 99;
        assert_eq!(pair.a.receive(&other, now, &mut wire), Received::Dropped(Why::Unsupported));
        // TCP and UDP whose checksums are wrong.
        for next in [ipv6::NEXT_TCP, ipv6::NEXT_UDP] {
            let mut frame = vec![0u8; 14 + 40 + 20];
            ethernet::write(&mut frame, A_MAC, B_MAC, ipv6::ETHERTYPE);
            ipv6::write(&mut frame[14..], next, b, a, 64, 20);
            frame[14 + 40 + 4..14 + 40 + 6].copy_from_slice(&20u16.to_be_bytes()); // UDP's length
            frame[14 + 40 + 12] = 0x50; // TCP's header length
            frame[14 + 40 + 6] = 0x12; // a checksum, and the wrong one
            assert_eq!(pair.a.receive(&frame, now, &mut wire), Received::Dropped(Why::BadChecksum), "{next}");
        }
        // The packet filter: a rule for any network holds for IPv6 too.
        assert!(pair.a.set_filter(&[Rule { from: Ipv4::NONE, prefix: 0, protocol: ipv6::NEXT_UDP, port: 7 }]));
        let mut datagram = vec![0u8; 14 + 40 + 8 + 2];
        ethernet::write(&mut datagram, A_MAC, B_MAC, ipv6::ETHERTYPE);
        datagram[14 + 48..].copy_from_slice(b"hi");
        let length = udp::write(&mut datagram[54..], b, a, 5000, 7, 2);
        ipv6::write(&mut datagram[14..], ipv6::NEXT_UDP, b, a, 64, length);
        assert_eq!(pair.a.receive(&datagram, now, &mut wire), Received::Dropped(Why::Filtered));
        assert!(pair.a.set_filter(&[]));
        // ICMPv6 errors: one too short to say what it is about, one about
        // a packet this machine did not send.
        let error = icmp_frame(B_MAC, A_MAC, b, a, 64, icmpv6::UNREACHABLE, [0; 4], &[0x60; 20]);
        assert_eq!(pair.a.receive(&error, now, &mut wire), Received::Dropped(Why::Malformed));
        let mut quoted = vec![0u8; 48];
        ipv6::write(&mut quoted, ipv6::NEXT_UDP, v6("fe80::99"), b, 64, 8);
        let error = icmp_frame(B_MAC, A_MAC, b, a, 64, icmpv6::UNREACHABLE, [0; 4], &quoted);
        assert_eq!(pair.a.receive(&error, now, &mut wire), Received::Dropped(Why::NotForUs));
        // Neighbour Discovery: a question about someone else; another
        // machine checking an address this one has already, which is
        // told so - to every machine.
        let mut data = [0u8; 24];
        let length = ndp::write_solicit(&mut data, v6("fe80::77"), Some(B_MAC));
        let question = icmp_frame(B_MAC, A_MAC, b, a, 255, icmpv6::NEIGHBOUR_SOLICIT, [0; 4], &data[..length]);
        assert_eq!(pair.a.receive(&question, now, &mut wire), Received::Dropped(Why::NotForUs));
        let length = ndp::write_solicit(&mut data, a, None);
        let probe = icmp_frame(B_MAC, a.solicited_node().multicast_mac(), Ipv6::UNSPECIFIED, a.solicited_node(), 255, icmpv6::NEIGHBOUR_SOLICIT, [0; 4], &data[..length]);
        assert_eq!(pair.a.receive(&probe, now, &mut wire), Received::Handled);
        let said = read(&wire.0[0]).unwrap();
        assert_eq!((said.kind, said.header.destination, said.rest[0]), (icmpv6::NEIGHBOUR_ADVERT, Ipv6::ALL_NODES, ndp::OVERRIDE));
        wire.0.clear();
        // Sent from here: to where there is no route, too long, and a
        // refusal for a datagram that was not to this machine.
        assert_eq!(pair.a.send_udp(1, v6("2001:db8::1"), 7, b"x", now, &mut wire), Sent::NoRoute);
        assert_eq!(pair.a.send_echo(b, 1, 1, &[0; ECHO6_DATA_MAX + 1], now, &mut wire), Sent::TooBig);
        assert_eq!(pair.a.send_echo(Ipv6::UNSPECIFIED, 1, 1, b"", now, &mut wire), Sent::NoRoute);
        let mut theirs = datagram.clone();
        theirs[14 + 24..14 + 40].copy_from_slice(&v6("fe80::99").0);
        pair.a.refuse_udp(&theirs[14..], now, &mut wire);
        assert!(wire.0.is_empty(), "nothing said of what was not this machine's");
        // A question about an address still being checked is not
        // answered.
        let mut fresh = stack(B_MAC);
        fresh.enable_ipv6(0, now);
        let length = ndp::write_solicit(&mut data, b, Some(A_MAC));
        let question = icmp_frame(A_MAC, b.solicited_node().multicast_mac(), a, b.solicited_node(), 255, icmpv6::NEIGHBOUR_SOLICIT, [0; 4], &data[..length]);
        assert_eq!(fresh.receive(&question, now, &mut wire), Received::Dropped(Why::NotForUs));
        assert!(wire.0.is_empty());
    }

    #[test]
    fn k56_drop_from_anywhere_leaves_neighbour_discovery_alone() {
        // K305 (the code review, 4a): K56's "drop from anywhere" never
        // held for ICMPv6; as a firewall rule of any protocol it still
        // does not reach Neighbour Discovery - a router's advert taken.
        let mut stack = stack(A_MAC);
        stack.set_firewall(crate::firewall::Config::default_config()).unwrap();
        assert!(stack.set_filter(&[crate::stack::Rule { from: Ipv4::NONE, prefix: 0, protocol: 0, port: 0 }]));
        let mut wire = Sink::default();
        stack.enable_ipv6(0, 0);
        run(&mut stack, &mut wire, 0, 1000);
        assert_eq!(stack.receive(&router_advert(v6("fec0::"), 1800), 1500, &mut wire), Received::Handled);
        assert_eq!(stack.router6(0), Some(v6("fe80::2")));
        // K56's rules taken away again: the firewall the service set stays.
        assert!(stack.set_filter(&[]));
        assert!(stack.firewall().is_some());
    }

}
