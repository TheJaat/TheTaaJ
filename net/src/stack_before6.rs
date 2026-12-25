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
#[derive(Default)]
pub(super) struct Six {
    enabled: bool,
    addresses: Vec<Address6>,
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
        let Some(mac) = self.interfaces.get(on).map(|config| config.mac) else { return };
        let six = &mut self.six[on];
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
        let Some(six) = self.six.get_mut(on) else { return };
        let generation = six.generation.wrapping_add(1);
        *six = Six::default();
        six.generation = generation;
    }

    /// Interface `on`'s IPv6 addresses, of every state.
    pub fn addresses6(&self, on: usize) -> &[Address6] {
        self.six.get(on).map_or(&[], |six| &six.addresses)
    }

    /// Interface `on`'s router, if a router said it is one.
    pub fn router6(&self, on: usize) -> Option<Ipv6> {
        self.six.get(on)?.router.map(|(router, _)| router)
    }

    /// A name server a router named (RFC 8106), on any interface.
    pub fn dns6(&self) -> Option<Ipv6> {
        self.six.iter().find_map(|six| six.dns)
    }

    /// The card addresses of the groups interface `on`'s card is to take
    /// frames for: every IPv6 machine's, and each address's
    /// solicited-node group. Empty while IPv6 is off.
    pub fn groups6(&self, on: usize) -> Vec<Mac> {
        let Some(six) = self.six.get(on).filter(|six| six.enabled) else { return Vec::new() };
        let mut groups = alloc::vec![Ipv6::ALL_NODES.multicast_mac()];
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
        self.six.iter().fold(0, |sum, six| sum.wrapping_add(six.generation))
    }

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
    pub(super) fn route6(&self, to: Ipv6) -> Route {
        if self.is_mine6(to) {
            return Route::Local;
        }
        if to.is_unspecified() {
            return Route::None;
        }
        let Some(first) = self.first6() else { return Route::None };
        if to.is_multicast() {
            return Route::Group(first, to.multicast_mac());
        }
        if to.is_link_local() {
            return Route::Via(first, Ip::V6(to));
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
    pub(super) fn source_for6(&self, to: Ipv6) -> Ipv6 {
        if to.is_loopback() {
            return Ipv6::LOOPBACK;
        }
        if self.is_mine6(to) {
            return to;
        }
        let on = match self.route6(to) {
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

    /// Writes an ICMPv6 message (its data already at INNER6_AT +
    /// icmpv6::HEADER) from `source` to `to`, to card `to_mac`, and puts
    /// it on the wire of interface `on`: Neighbour Discovery's messages,
    /// which go to groups or to a card already known.
    #[allow(clippy::too_many_arguments)]
    fn put6(&mut self, on: usize, to_mac: Mac, source: Ipv6, to: Ipv6, kind: u8, rest: [u8; 4], data: usize, wire: &mut dyn Wire) {
        let length = icmpv6::write(&mut self.out[INNER6_AT..], source, to, kind, 0, rest, data);
        ipv6::write(&mut self.out[IP_AT..], ipv6::NEXT_ICMP, source, to, ndp::HOP_LIMIT, length);
        let mac = self.interfaces[on].mac;
        ethernet::write(&mut self.out, to_mac, mac, ipv6::ETHERTYPE);
        let frame = self.out[..INNER6_AT + length].to_vec();
        self.put(on, &frame, wire);
    }

    /// "Who has `target`?", to its solicited-node group, from an address
    /// of this machine's (none yet: not asked).
    pub(super) fn solicit(&mut self, on: usize, target: Ipv6, wire: &mut dyn Wire) {
        let source = self.source_for6(target);
        if source.is_unspecified() {
            return;
        }
        let mac = self.interfaces[on].mac;
        let length = ndp::write_solicit(&mut self.out[INNER6_AT + icmpv6::HEADER..], target, Some(mac));
        let group = target.solicited_node();
        self.put6(on, group.multicast_mac(), source, group, icmpv6::NEIGHBOUR_SOLICIT, [0; 4], length, wire);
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
        self.out[INNER6_AT + udp::HEADER..][..payload.len()].copy_from_slice(payload);
        let length = udp::write(&mut self.out[INNER6_AT..], source, to, from_port, to_port, payload.len());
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
        self.out[INNER6_AT + icmpv6::HEADER..][..data.len()].copy_from_slice(data);
        let [i0, i1] = identifier.to_be_bytes();
        let [s0, s1] = sequence.to_be_bytes();
        let length = icmpv6::write(&mut self.out[INNER6_AT..], source, to, icmpv6::ECHO_REQUEST, 0, [i0, i1, s0, s1], data.len());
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
        self.out[INNER6_AT + icmpv6::HEADER..][..quoted].copy_from_slice(&packet[..quoted]);
        let source = header.destination;
        let length = icmpv6::write(&mut self.out[INNER6_AT..], source, header.source, icmpv6::UNREACHABLE, icmpv6::CODE_PORT, [0; 4], quoted);
        self.dispatch(Ip::V6(header.source), ipv6::NEXT_ICMP, length, now, wire);
    }

    /// Whether interface `on` takes packets to `to`: its addresses (a
    /// tentative one only for Neighbour Discovery), ::1, every machine's
    /// group, and its addresses' solicited-node groups.
    fn takes6(&self, on: usize, to: Ipv6) -> bool {
        if to.is_loopback() {
            return true;
        }
        let Some(six) = self.six.get(on).filter(|six| six.enabled) else { return false };
        to == Ipv6::ALL_NODES || six.addresses.iter().any(|a| a.state != State6::Duplicate && (a.address == to || a.address.solicited_node() == to))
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
        if header.source.is_multicast() || (header.source.is_loopback() && from_mac != self.interfaces[on].mac) {
            return Received::Dropped(Why::Malformed);
        }
        // To an address still being checked: Neighbour Discovery only.
        let tentative = !self.is_mine6(header.destination) && !to_group;
        if header.next == ipv6::NEXT_FRAGMENT {
            return Received::Dropped(Why::Unsupported);
        }
        // The filter (K56): its rules name IPv4 networks; those for
        // packets from anywhere hold for IPv6 too.
        if header.next != ipv6::NEXT_ICMP && self.rules.iter().any(|rule| rule.prefix == 0 && rule.matches(Ipv4::NONE, header.next, payload)) {
            return Received::Dropped(Why::Filtered);
        }
        // The packet as it says it is, for an answer that quotes it.
        let packet = &packet[..ipv6::HEADER + usize::from(u16::from_be_bytes([packet[4], packet[5]]))];
        match header.next {
            ipv6::NEXT_ICMP => {
                let message = match icmpv6::parse(header.source, header.destination, payload) {
                    Ok(message) => message,
                    Err(Bad::Checksum) => return Received::Dropped(Why::BadChecksum),
                    Err(_) => return Received::Dropped(Why::Malformed),
                };
                let neighbourly = header.hop_limit == ndp::HOP_LIMIT;
                match message.kind {
                    icmpv6::NEIGHBOUR_SOLICIT if neighbourly => self.heard_solicit(on, &header, from_mac, &message, now, wire),
                    icmpv6::NEIGHBOUR_ADVERT if neighbourly => self.heard_advert(on, &message, now, wire),
                    icmpv6::ROUTER_ADVERT if neighbourly && header.source.is_link_local() => self.heard_router(on, header.source, &message, now, wire),
                    _ if tentative => Received::Dropped(Why::NotForUs),
                    // A ping to a group is not answered, as one to
                    // everyone over IPv4 is not.
                    icmpv6::ECHO_REQUEST if !to_group && message.data.len() <= ECHO6_DATA_MAX => {
                        self.out[INNER6_AT + icmpv6::HEADER..][..message.data.len()].copy_from_slice(message.data);
                        let length = icmpv6::write(&mut self.out[INNER6_AT..], header.destination, header.source, icmpv6::ECHO_REPLY, 0, message.rest, message.data.len());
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
                        self.transport_error(next, Ip::V6(destination), first, refused)
                    }
                    _ => Received::Dropped(Why::Unsupported),
                }
            }
            _ if tentative => Received::Dropped(Why::NotForUs),
            ipv6::NEXT_TCP => match tcp::parse_checked(header.source, header.destination, payload, checked) {
                Ok(_) if to_group => Received::Dropped(Why::NotForUs),
                Ok(segment) => {
                    self.counters.segments_in += 1;
                    self.receive_tcp(Ip::V6(header.source), &segment, now, wire);
                    Received::Handled
                }
                Err(Bad::Checksum) => Received::Dropped(Why::BadChecksum),
                Err(_) => Received::Dropped(Why::Malformed),
            },
            ipv6::NEXT_UDP => match udp::parse_checked(header.source, header.destination, payload, checked) {
                Ok(datagram) => {
                    self.counters.datagrams_in += 1;
                    Received::Udp { from: Ip::V6(header.source), from_port: datagram.source_port, to_port: datagram.destination_port, payload: datagram.payload, packet }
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
        let Some(n) = self.six[on].addresses.iter().position(|a| a.address == solicit.target) else {
            return Received::Dropped(Why::NotForUs);
        };
        let state = self.six[on].addresses[n].state;
        if header.source.is_unspecified() {
            // (Its own probe, seen again on a wire that echoes: not
            // another machine.)
            if from_mac == self.interfaces[on].mac {
                return Received::Handled;
            }
            match state {
                State6::Tentative { .. } => self.duplicate(on, n),
                // Ours already: said so, to everyone (RFC 4861 7.2.4).
                State6::Preferred => {
                    let mac = self.interfaces[on].mac;
                    let length = ndp::write_advert(&mut self.out[INNER6_AT + icmpv6::HEADER..], solicit.target, mac);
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
        let mac = self.interfaces[on].mac;
        let length = ndp::write_advert(&mut self.out[INNER6_AT + icmpv6::HEADER..], solicit.target, mac);
        self.counters.arp_answered += 1;
        self.put6(on, to_mac, solicit.target, header.source, icmpv6::NEIGHBOUR_ADVERT, ndp::flags(false, true, true), length, wire);
        Received::Handled
    }

    /// "This address is at that card." Believed for an address being
    /// asked for or known (as ARP's answers are); for an address this
    /// machine is checking, someone has it already.
    fn heard_advert<'a>(&mut self, on: usize, message: &icmpv6::Message<'_>, now: u64, wire: &mut dyn Wire) -> Received<'a> {
        let Some(advert) = ndp::parse_advert(message) else { return Received::Dropped(Why::Malformed) };
        if let Some(n) = self.six[on].addresses.iter().position(|a| a.address == advert.target) {
            if matches!(self.six[on].addresses[n].state, State6::Tentative { .. }) {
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
        let six = &mut self.six[on];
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
        let card = self.interfaces[on].mac;
        let six = &mut self.six[on];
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
        for six in self.six.iter().filter(|six| six.enabled) {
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
        for on in 0..self.six.len() {
            if !self.six[on].enabled {
                continue;
            }
            for n in 0..self.six[on].addresses.len() {
                match self.six[on].addresses[n].state {
                    State6::Tentative { next, sent: false } if now >= next => {
                        let target = self.six[on].addresses[n].address;
                        let length = ndp::write_solicit(&mut self.out[INNER6_AT + icmpv6::HEADER..], target, None);
                        let group = target.solicited_node();
                        self.put6(on, group.multicast_mac(), Ipv6::UNSPECIFIED, group, icmpv6::NEIGHBOUR_SOLICIT, [0; 4], length, wire);
                        self.six[on].addresses[n].state = State6::Tentative { next: now + DAD_WAIT_MS, sent: true };
                    }
                    State6::Tentative { next, sent: true } if now >= next => {
                        let six = &mut self.six[on];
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
            if self.six[on].next_solicit.is_some_and(|time| now >= time) {
                let six = &mut self.six[on];
                six.solicits += 1;
                six.next_solicit = (six.solicits < SOLICITS_MAX).then_some(now + SOLICIT_WAIT_MS);
                if let Some(source) = six.link_local() {
                    let mac = self.interfaces[on].mac;
                    let length = ndp::write_router_solicit(&mut self.out[INNER6_AT + icmpv6::HEADER..], Some(mac));
                    self.put6(on, Ipv6::ALL_ROUTERS.multicast_mac(), source, Ipv6::ALL_ROUTERS, icmpv6::ROUTER_SOLICIT, [0; 4], length, wire);
                }
            }
            let six = &mut self.six[on];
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

