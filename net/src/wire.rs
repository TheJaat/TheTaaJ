//! Each protocol's header: read from bytes, and written to bytes.
//!
//! Reading never trusts a length the packet states about itself: every
//! one is checked against the bytes that are really there, and a
//! packet that lies is no packet (`None`, or a `Bad` that says how).
//! Numbers on a network are big-endian - the most significant byte
//! first - whatever the machine: `from_be_bytes` / `to_be_bytes`.

use crate::{checksum, Ip, Ipv4, Ipv6, Mac};

fn be16(bytes: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([bytes[at], bytes[at + 1]])
}

fn mac(bytes: &[u8], at: usize) -> Mac {
    let mut mac = [0u8; 6];
    mac.copy_from_slice(&bytes[at..at + 6]);
    mac
}

fn ip(bytes: &[u8], at: usize) -> Ipv4 {
    Ipv4([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn ip6(bytes: &[u8], at: usize) -> Ipv6 {
    let mut address = [0u8; 16];
    address.copy_from_slice(&bytes[at..at + 16]);
    Ipv6(address)
}

/// The sum of the "pseudo-header" UDP's, TCP's and ICMPv6's checksums
/// also cover: the two addresses, the protocol and the length, which
/// are not in their own headers - so a packet delivered to the wrong
/// machine fails it. IPv4's (RFC 768) and IPv6's (RFC 8200 8.1) have
/// the same sum, the addresses being of either length.
pub fn pseudo(source: Ip, destination: Ip, protocol: u8, length: usize) -> u32 {
    let mut sum = 0;
    for address in [source, destination] {
        sum = match address {
            Ip::V4(v4) => checksum::add(sum, &v4.0),
            Ip::V6(v6) => checksum::add(sum, &v6.0),
        };
    }
    sum + u32::from(protocol) + (length as u32 >> 16) + (length as u32 & 0xFFFF)
}

/// What was wrong with a packet.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bad {
    /// Shorter than its own header, or than it says it is.
    Length,
    /// Not the version, or the kind, this code reads.
    Kind,
    /// The checksum does not match the bytes.
    Checksum,
}

/// Ethernet: who a frame is for, who it is from, what is in it.
pub mod ethernet {
    use super::*;

    pub const HEADER: usize = 14;
    pub const TYPE_IPV4: u16 = 0x0800;
    pub const TYPE_ARP: u16 = 0x0806;

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub struct Frame<'a> {
        pub to: Mac,
        pub from: Mac,
        pub kind: u16,
        pub payload: &'a [u8],
    }

    pub fn parse(frame: &[u8]) -> Option<Frame<'_>> {
        (frame.len() >= HEADER).then(|| Frame { to: mac(frame, 0), from: mac(frame, 6), kind: be16(frame, 12), payload: &frame[HEADER..] })
    }

    /// Writes the header at the start of `frame`.
    pub fn write(frame: &mut [u8], to: Mac, from: Mac, kind: u16) {
        frame[..6].copy_from_slice(&to);
        frame[6..12].copy_from_slice(&from);
        frame[12..14].copy_from_slice(&kind.to_be_bytes());
    }
}

/// ARP (RFC 826): finding the card that has an IPv4 address.
///
/// A question is sent to every card: "who has `target_ip`? Tell
/// `sender_ip`, at `sender_mac`." The one that has it answers, to the
/// asker alone, with itself as the sender.
pub mod arp {
    use super::*;

    pub const SIZE: usize = 28;
    pub const REQUEST: u16 = 1;
    pub const REPLY: u16 = 2;

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub struct Packet {
        pub operation: u16,
        pub sender_mac: Mac,
        pub sender_ip: Ipv4,
        pub target_mac: Mac,
        pub target_ip: Ipv4,
    }

    /// `payload` is an Ethernet frame's: it may be longer than the
    /// packet (a short frame is filled up).
    pub fn parse(payload: &[u8]) -> Option<Packet> {
        if payload.len() < SIZE {
            return None;
        }
        // Card addresses of Ethernet (1), six bytes; machine addresses
        // of IPv4, four. ARP could carry others; nothing here does.
        if be16(payload, 0) != 1 || be16(payload, 2) != ethernet::TYPE_IPV4 || payload[4] != 6 || payload[5] != 4 {
            return None;
        }
        Some(Packet {
            operation: be16(payload, 6),
            sender_mac: mac(payload, 8),
            sender_ip: ip(payload, 14),
            target_mac: mac(payload, 18),
            target_ip: ip(payload, 24),
        })
    }

    impl Packet {
        pub fn write(&self, out: &mut [u8]) {
            out[0..2].copy_from_slice(&1u16.to_be_bytes());
            out[2..4].copy_from_slice(&ethernet::TYPE_IPV4.to_be_bytes());
            out[4] = 6;
            out[5] = 4;
            out[6..8].copy_from_slice(&self.operation.to_be_bytes());
            out[8..14].copy_from_slice(&self.sender_mac);
            out[14..18].copy_from_slice(&self.sender_ip.0);
            out[18..24].copy_from_slice(&self.target_mac);
            out[24..28].copy_from_slice(&self.target_ip.0);
        }
    }
}

/// IPv4 (RFC 791): a packet from one machine to another.
pub mod ipv4 {
    use super::*;

    /// The header this code writes: no options.
    pub const HEADER: usize = 20;
    pub const PROTOCOL_ICMP: u8 = 1;
    pub const PROTOCOL_TCP: u8 = 6;
    pub const PROTOCOL_UDP: u8 = 17;
    /// How many routers a packet sent from here may pass.
    pub const TTL: u8 = 64;

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub struct Header {
        /// In bytes: 20, or more with options.
        pub header_length: usize,
        pub identification: u16,
        /// A piece of a packet that was cut up on the way: more pieces
        /// follow, or this one does not begin at the beginning.
        pub fragment: bool,
        /// Where a piece's payload belongs in the whole packet's, in
        /// bytes (a multiple of 8); 0 for a packet not cut up.
        pub offset: usize,
        /// More pieces follow this one.
        pub more: bool,
        pub ttl: u8,
        pub protocol: u8,
        pub source: Ipv4,
        pub destination: Ipv4,
    }

    /// The header and the payload of `packet` - an Ethernet frame's
    /// payload, which may be longer than the packet says it is (short
    /// frames are filled up); what is beyond is not the packet's.
    pub fn parse(packet: &[u8]) -> Result<(Header, &[u8]), Bad> {
        if packet.len() < HEADER {
            return Err(Bad::Length);
        }
        if packet[0] >> 4 != 4 {
            return Err(Bad::Kind);
        }
        let header_length = usize::from(packet[0] & 0xF) * 4;
        let total = usize::from(be16(packet, 2));
        if header_length < HEADER || total < header_length || total > packet.len() {
            return Err(Bad::Length);
        }
        if checksum::of(&packet[..header_length]) != 0 {
            return Err(Bad::Checksum);
        }
        let flags_and_offset = be16(packet, 6);
        let header = Header {
            header_length,
            identification: be16(packet, 4),
            // Bit 13 is "more fragments"; the low 13 bits are where
            // this piece belongs.
            fragment: flags_and_offset & 0x3FFF != 0,
            offset: usize::from(flags_and_offset & 0x1FFF) * 8,
            more: flags_and_offset & 0x2000 != 0,
            ttl: packet[8],
            protocol: packet[9],
            source: ip(packet, 12),
            destination: ip(packet, 16),
        };
        Ok((header, &packet[header_length..total]))
    }

    /// Writes a header at the start of `packet`, for a payload of
    /// `payload` bytes after it.
    pub fn write(packet: &mut [u8], protocol: u8, source: Ipv4, destination: Ipv4, identification: u16, payload: usize) {
        // "Do not fragment": a packet that fits the wire here is sent
        // whole, and one too big for a router's should come back as an
        // error rather than in pieces.
        write_flags(packet, protocol, source, destination, identification, payload, 0x4000);
    }

    /// Writes the header of one piece (K34) of a packet too big for a
    /// frame: its payload, `payload` bytes, is the whole packet's from
    /// `offset` (a multiple of 8) on; `more` if more pieces follow.
    pub fn write_piece(packet: &mut [u8], protocol: u8, source: Ipv4, destination: Ipv4, identification: u16, payload: usize, offset: usize, more: bool) {
        let flags = if more { 0x2000 } else { 0 } | (offset / 8) as u16;
        write_flags(packet, protocol, source, destination, identification, payload, flags);
    }

    /// The header at the start of `packet` with TTL `ttl`, its checksum
    /// made again (mdns-1: Multicast DNS sends with 255, RFC 6762 11).
    pub fn set_ttl(packet: &mut [u8], ttl: u8) {
        packet[8] = ttl;
        packet[10..12].copy_from_slice(&[0, 0]);
        let sum = checksum::of(&packet[..HEADER]);
        packet[10..12].copy_from_slice(&sum.to_be_bytes());
    }

    fn write_flags(packet: &mut [u8], protocol: u8, source: Ipv4, destination: Ipv4, identification: u16, payload: usize, flags_and_offset: u16) {
        packet[0] = 0x45; // version 4, a header of 5 words
        packet[1] = 0;
        packet[2..4].copy_from_slice(&((HEADER + payload) as u16).to_be_bytes());
        packet[4..6].copy_from_slice(&identification.to_be_bytes());
        packet[6..8].copy_from_slice(&flags_and_offset.to_be_bytes());
        packet[8] = TTL;
        packet[9] = protocol;
        packet[10..12].copy_from_slice(&[0, 0]);
        packet[12..16].copy_from_slice(&source.0);
        packet[16..20].copy_from_slice(&destination.0);
        let sum = checksum::of(&packet[..HEADER]);
        packet[10..12].copy_from_slice(&sum.to_be_bytes());
    }

    /// What an ICMP error quotes (K34): the start of a packet this
    /// machine sent - its header and at least the first 8 bytes of its
    /// payload, which for UDP and TCP are the ports (and TCP's first
    /// number). The protocol, both addresses, and those bytes.
    pub fn quoted(data: &[u8]) -> Option<(u8, Ipv4, Ipv4, &[u8])> {
        let header_length = usize::from(*data.first()? & 0xF) * 4;
        if data[0] >> 4 != 4 || header_length < HEADER {
            return None;
        }
        let first = data.get(header_length..header_length + 8)?;
        Some((data[9], ip(data, 12), ip(data, 16), first))
    }
}

/// ICMP (RFC 792): the network's own messages.
pub mod icmp {
    use super::*;

    pub const HEADER: usize = 8;
    pub const ECHO_REPLY: u8 = 0;
    pub const UNREACHABLE: u8 = 3;
    /// With UNREACHABLE: the machine is there, no program has the port.
    pub const CODE_PORT: u8 = 3;
    /// With UNREACHABLE: the machine does not speak the protocol.
    pub const CODE_PROTOCOL: u8 = 2;
    /// With UNREACHABLE: the packet was too big for a router, which was
    /// told not to cut it up (Path MTU discovery: not done here).
    pub const CODE_TOO_BIG: u8 = 4;
    /// A packet's time to live ran out on the way, or its pieces were
    /// never all put together.
    pub const TIME_EXCEEDED: u8 = 11;
    pub const ECHO_REQUEST: u8 = 8;

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub struct Message<'a> {
        pub kind: u8,
        pub code: u8,
        /// Four bytes whose meaning depends on the kind: for an echo,
        /// an identifier and a sequence number.
        pub rest: [u8; 4],
        pub data: &'a [u8],
    }

    impl Message<'_> {
        pub fn identifier(&self) -> u16 {
            u16::from_be_bytes([self.rest[0], self.rest[1]])
        }

        pub fn sequence(&self) -> u16 {
            u16::from_be_bytes([self.rest[2], self.rest[3]])
        }
    }

    pub fn parse(message: &[u8]) -> Result<Message<'_>, Bad> {
        if message.len() < HEADER {
            return Err(Bad::Length);
        }
        if checksum::of(message) != 0 {
            return Err(Bad::Checksum);
        }
        Ok(Message { kind: message[0], code: message[1], rest: [message[4], message[5], message[6], message[7]], data: &message[HEADER..] })
    }

    /// Writes the header at the start of `message`, whose data - `data`
    /// bytes after the header - is already there. Returns the length.
    pub fn write(message: &mut [u8], kind: u8, code: u8, rest: [u8; 4], data: usize) -> usize {
        message[0] = kind;
        message[1] = code;
        message[2..4].copy_from_slice(&[0, 0]);
        message[4..8].copy_from_slice(&rest);
        let sum = checksum::of(&message[..HEADER + data]);
        message[2..4].copy_from_slice(&sum.to_be_bytes());
        HEADER + data
    }
}

/// IPv6 (RFC 8200): a header of fixed length, addresses of 16 bytes,
/// no checksum of its own (the layers above have theirs), and no
/// cutting up by routers.
pub mod ipv6 {
    use super::*;

    pub const HEADER: usize = 40;
    /// The Ethernet type of a frame that carries IPv6.
    pub const ETHERTYPE: u16 = 0x86DD;
    pub const NEXT_HOP_BY_HOP: u8 = 0;
    pub const NEXT_TCP: u8 = 6;
    pub const NEXT_UDP: u8 = 17;
    pub const NEXT_ROUTING: u8 = 43;
    pub const NEXT_FRAGMENT: u8 = 44;
    pub const NEXT_ICMP: u8 = 58;
    pub const NEXT_NONE: u8 = 59;
    pub const NEXT_DESTINATION: u8 = 60;
    /// How many routers a packet sent from here may pass.
    pub const HOP_LIMIT: u8 = 64;
    /// The least a link carries: every IPv6 link must take packets of
    /// 1280 bytes (RFC 8200 5).
    pub const MTU_MIN: usize = 1280;

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub struct Header {
        /// What follows the header and the options skipped: TCP, UDP,
        /// ICMPv6, or an extension this code does not read (a fragment).
        pub next: u8,
        pub hop_limit: u8,
        pub source: Ipv6,
        pub destination: Ipv6,
    }

    /// The header and the payload of `packet` (an Ethernet frame's
    /// payload, perhaps filled up beyond the packet). Options for each
    /// router and for the destination are skipped (RFC 8200 4: ones
    /// that ask to be understood are not, and are only skipped - none
    /// is sent today); a routing header is skipped when it has no hops
    /// left, and otherwise stops the packet; a fragment header is left
    /// as `next`, for the caller to drop.
    pub fn parse(packet: &[u8]) -> Result<(Header, &[u8]), Bad> {
        if packet.len() < HEADER {
            return Err(Bad::Length);
        }
        if packet[0] >> 4 != 6 {
            return Err(Bad::Kind);
        }
        let length = usize::from(be16(packet, 4));
        if HEADER + length > packet.len() {
            return Err(Bad::Length);
        }
        let mut next = packet[6];
        let mut payload = &packet[HEADER..HEADER + length];
        let mut first = true;
        loop {
            match next {
                // Hop by hop only first (RFC 8200 4.1).
                NEXT_HOP_BY_HOP if !first => return Err(Bad::Kind),
                NEXT_HOP_BY_HOP | NEXT_DESTINATION | NEXT_ROUTING => {
                    if payload.len() < 8 {
                        return Err(Bad::Length);
                    }
                    let skip = (usize::from(payload[1]) + 1) * 8;
                    if skip > payload.len() {
                        return Err(Bad::Length);
                    }
                    // Segments left: a route through others, not taken.
                    if next == NEXT_ROUTING && payload[3] != 0 {
                        return Err(Bad::Kind);
                    }
                    next = payload[0];
                    payload = &payload[skip..];
                }
                _ => break,
            }
            first = false;
        }
        let header = Header { next, hop_limit: packet[7], source: ip6(packet, 8), destination: ip6(packet, 24) };
        Ok((header, payload))
    }

    /// Writes a header at the start of `packet`, for a payload of
    /// `payload` bytes of kind `next` after it.
    pub fn write(packet: &mut [u8], next: u8, source: Ipv6, destination: Ipv6, hop_limit: u8, payload: usize) {
        packet[0..4].copy_from_slice(&[0x60, 0, 0, 0]); // version 6, no class, no flow
        packet[4..6].copy_from_slice(&(payload as u16).to_be_bytes());
        packet[6] = next;
        packet[7] = hop_limit;
        packet[8..24].copy_from_slice(&source.0);
        packet[24..40].copy_from_slice(&destination.0);
    }

    /// What an ICMPv6 error quotes: the start of a packet this machine
    /// sent - its header and the first 8 bytes of its payload (the
    /// ports, for UDP and TCP). What it carried, both addresses, and
    /// those bytes. Only packets with no extension headers: none is
    /// sent from here.
    pub fn quoted(data: &[u8]) -> Option<(u8, Ipv6, Ipv6, &[u8])> {
        if data.len() < HEADER + 8 || data[0] >> 4 != 6 {
            return None;
        }
        Some((data[6], ip6(data, 8), ip6(data, 24), &data[HEADER..HEADER + 8]))
    }
}

/// ICMPv6 (RFC 4443): IPv6's own messages - ping, errors, and Neighbour
/// Discovery's (`ndp`). Its checksum covers a pseudo-header, as UDP's.
pub mod icmpv6 {
    use super::*;

    /// The type, the code, the checksum and four bytes more: an echo's
    /// identifier and sequence, or Neighbour Discovery's flags.
    pub const HEADER: usize = 8;
    pub const UNREACHABLE: u8 = 1;
    /// With UNREACHABLE: no route to the destination.
    pub const CODE_NO_ROUTE: u8 = 0;
    /// With UNREACHABLE: the neighbour did not answer.
    pub const CODE_ADDRESS: u8 = 3;
    /// With UNREACHABLE: the machine is there, no program has the port.
    pub const CODE_PORT: u8 = 4;
    pub const TOO_BIG: u8 = 2;
    pub const TIME_EXCEEDED: u8 = 3;
    pub const PARAMETER: u8 = 4;
    pub const ECHO_REQUEST: u8 = 128;
    pub const ECHO_REPLY: u8 = 129;
    pub const ROUTER_SOLICIT: u8 = 133;
    pub const ROUTER_ADVERT: u8 = 134;
    pub const NEIGHBOUR_SOLICIT: u8 = 135;
    pub const NEIGHBOUR_ADVERT: u8 = 136;

    pub use super::icmp::Message;

    /// `message` is an IPv6 packet's payload; the addresses are that
    /// packet's.
    pub fn parse(source: Ipv6, destination: Ipv6, message: &[u8]) -> Result<Message<'_>, Bad> {
        if message.len() < HEADER {
            return Err(Bad::Length);
        }
        let sum = checksum::add(pseudo(source.into(), destination.into(), ipv6::NEXT_ICMP, message.len()), message);
        if checksum::finish(sum) != 0 {
            return Err(Bad::Checksum);
        }
        Ok(Message { kind: message[0], code: message[1], rest: [message[4], message[5], message[6], message[7]], data: &message[HEADER..] })
    }

    /// Writes the header at the start of `message`, whose data - `data`
    /// bytes after the header - is already there. Returns the length.
    pub fn write(message: &mut [u8], source: Ipv6, destination: Ipv6, kind: u8, code: u8, rest: [u8; 4], data: usize) -> usize {
        let length = HEADER + data;
        message[0] = kind;
        message[1] = code;
        message[2..4].copy_from_slice(&[0, 0]);
        message[4..8].copy_from_slice(&rest);
        let sum = checksum::finish(checksum::add(pseudo(source.into(), destination.into(), ipv6::NEXT_ICMP, length), &message[..length]));
        message[2..4].copy_from_slice(&sum.to_be_bytes());
        length
    }
}

/// Neighbour Discovery (RFC 4861): ICMPv6 messages that do ARP's work
/// ("who has fe80::1?" - "I, card 52:55:..."), and routers saying
/// which network this is and that they are its way out. Each message
/// ends in options of 8-byte units; the ones read here are the card
/// addresses, a network's prefix, the link's MTU, and (RFC 8106) a name
/// server.
pub mod ndp {
    use super::icmpv6::Message;
    use super::*;

    pub const OPTION_SOURCE_MAC: u8 = 1;
    pub const OPTION_TARGET_MAC: u8 = 2;
    pub const OPTION_PREFIX: u8 = 3;
    pub const OPTION_MTU: u8 = 5;
    pub const OPTION_DNS: u8 = 25;
    /// Every message Neighbour Discovery believes was sent from the
    /// same wire: with this hop limit, which no router lets through.
    pub const HOP_LIMIT: u8 = 255;
    /// The flags of a neighbour advertisement, in its first byte.
    pub const ROUTER: u8 = 0x80;
    pub const SOLICITED: u8 = 0x40;
    pub const OVERRIDE: u8 = 0x20;
    /// Prefixes kept from one advertisement at most.
    pub const PREFIXES_MAX: usize = 4;

    /// The options in `data`: each one's kind and bytes (without the
    /// two that give the kind and the length). None if one says it is
    /// longer than the bytes there, or of length 0 (RFC 4861 4.6).
    fn options(data: &[u8], mut each: impl FnMut(u8, &[u8])) -> Option<()> {
        let mut at = 0;
        while at < data.len() {
            if data.len() - at < 2 {
                return None;
            }
            let length = usize::from(data[at + 1]) * 8;
            if length == 0 || at + length > data.len() {
                return None;
            }
            each(data[at], &data[at + 2..at + length]);
            at += length;
        }
        Some(())
    }

    fn mac_of(option: &[u8]) -> Option<Mac> {
        (option.len() >= 6).then(|| mac(option, 0))
    }

    /// A network a router says this wire is on.
    #[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
    pub struct Prefix {
        pub prefix: Ipv6,
        pub length: u8,
        /// Its addresses can be reached on the wire itself.
        pub on_link: bool,
        /// A machine may make its own address in it (SLAAC).
        pub autonomous: bool,
        /// For how long, in seconds (0xFFFFFFFF: for ever).
        pub valid: u32,
        pub preferred: u32,
    }

    /// What a router says of itself and the wire.
    #[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
    pub struct RouterAdvert {
        /// The hop limit to send with, 0 if it does not say.
        pub hop_limit: u8,
        /// For how long it is a way out, in seconds: 0, it is not one.
        pub lifetime: u16,
        pub mac: Option<Mac>,
        pub mtu: Option<u32>,
        pub prefixes: [Prefix; PREFIXES_MAX],
        pub prefix_count: usize,
        pub dns: Option<Ipv6>,
    }

    pub fn parse_router_advert(message: &Message<'_>) -> Option<RouterAdvert> {
        if message.kind != icmpv6::ROUTER_ADVERT || message.code != 0 || message.data.len() < 8 {
            return None;
        }
        let mut advert = RouterAdvert {
            hop_limit: message.rest[0],
            lifetime: u16::from_be_bytes([message.rest[2], message.rest[3]]),
            ..RouterAdvert::default()
        };
        options(&message.data[8..], |kind, option| match kind {
            OPTION_SOURCE_MAC => advert.mac = mac_of(option),
            OPTION_MTU if option.len() >= 6 => advert.mtu = Some(u32::from_be_bytes([option[2], option[3], option[4], option[5]])),
            OPTION_PREFIX if option.len() >= 30 && advert.prefix_count < PREFIXES_MAX => {
                advert.prefixes[advert.prefix_count] = Prefix {
                    length: option[0],
                    on_link: option[1] & 0x80 != 0,
                    autonomous: option[1] & 0x40 != 0,
                    valid: u32::from_be_bytes([option[2], option[3], option[4], option[5]]),
                    preferred: u32::from_be_bytes([option[6], option[7], option[8], option[9]]),
                    prefix: ip6(option, 14),
                };
                advert.prefix_count += 1;
            }
            // The first name server only.
            OPTION_DNS if option.len() >= 22 && advert.dns.is_none() => advert.dns = Some(ip6(option, 6)),
            _ => {}
        })?;
        Some(advert)
    }

    /// "Who has `target`?" - and the asker's card, if it has an address
    /// to be answered at.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub struct Solicit {
        pub target: Ipv6,
        pub mac: Option<Mac>,
    }

    pub fn parse_solicit(message: &Message<'_>) -> Option<Solicit> {
        if message.kind != icmpv6::NEIGHBOUR_SOLICIT || message.code != 0 || message.data.len() < 16 {
            return None;
        }
        let target = ip6(message.data, 0);
        if target.is_multicast() {
            return None;
        }
        let mut mac = None;
        options(&message.data[16..], |kind, option| {
            if kind == OPTION_SOURCE_MAC {
                mac = mac_of(option);
            }
        })?;
        Some(Solicit { target, mac })
    }

    /// "`target` is at card `mac`."
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub struct Advert {
        pub target: Ipv6,
        pub mac: Option<Mac>,
        pub router: bool,
        pub solicited: bool,
        pub override_: bool,
    }

    pub fn parse_advert(message: &Message<'_>) -> Option<Advert> {
        if message.kind != icmpv6::NEIGHBOUR_ADVERT || message.code != 0 || message.data.len() < 16 {
            return None;
        }
        let target = ip6(message.data, 0);
        if target.is_multicast() {
            return None;
        }
        let mut mac = None;
        options(&message.data[16..], |kind, option| {
            if kind == OPTION_TARGET_MAC {
                mac = mac_of(option);
            }
        })?;
        let flags = message.rest[0];
        Some(Advert { target, mac, router: flags & ROUTER != 0, solicited: flags & SOLICITED != 0, override_: flags & OVERRIDE != 0 })
    }

    /// Writes a card-address option at `at` in `out`: 8 bytes.
    fn write_mac(out: &mut [u8], kind: u8, mac: Mac) -> usize {
        out[0] = kind;
        out[1] = 1;
        out[2..8].copy_from_slice(&mac);
        8
    }

    /// The data (after ICMPv6's 8 bytes) of a router solicitation, with
    /// this card's address if it has an address of its own to be
    /// answered at (`mac`): its length.
    pub fn write_router_solicit(data: &mut [u8], mac: Option<Mac>) -> usize {
        mac.map_or(0, |mac| write_mac(data, OPTION_SOURCE_MAC, mac))
    }

    /// The data of a neighbour solicitation for `target`: its length.
    /// No card address when asked from "::" (whether an address is
    /// taken, RFC 4862 5.4.2).
    pub fn write_solicit(data: &mut [u8], target: Ipv6, mac: Option<Mac>) -> usize {
        data[..16].copy_from_slice(&target.0);
        16 + mac.map_or(0, |mac| write_mac(&mut data[16..], OPTION_SOURCE_MAC, mac))
    }

    /// The data of a neighbour advertisement for `target`: its length.
    /// (Its flags go in ICMPv6's four bytes: `flags`.)
    pub fn write_advert(data: &mut [u8], target: Ipv6, mac: Mac) -> usize {
        data[..16].copy_from_slice(&target.0);
        16 + write_mac(&mut data[16..], OPTION_TARGET_MAC, mac)
    }

    /// The four bytes after the checksum of an advertisement.
    pub fn flags(router: bool, solicited: bool, override_: bool) -> [u8; 4] {
        [if router { ROUTER } else { 0 } | if solicited { SOLICITED } else { 0 } | if override_ { OVERRIDE } else { 0 }, 0, 0, 0]
    }

    /// A router advertisement's data, for tests and a router written
    /// one day: `prefix`/64 for SLAAC, the router's card, an MTU.
    pub fn write_router_advert(data: &mut [u8], mac: Mac, prefix: Ipv6, mtu: u32, dns: Option<Ipv6>) -> usize {
        data[..8].fill(0); // reachable time, retransmit timer: unsaid
        let mut at = 8;
        at += write_mac(&mut data[at..], OPTION_SOURCE_MAC, mac);
        data[at..at + 4].copy_from_slice(&[OPTION_MTU, 1, 0, 0]);
        data[at + 4..at + 8].copy_from_slice(&mtu.to_be_bytes());
        at += 8;
        let option = &mut data[at..at + 32];
        option.fill(0);
        option[0] = OPTION_PREFIX;
        option[1] = 4;
        option[2] = 64;
        option[3] = 0xC0; // on the link, and addresses may be made in it
        option[4..8].copy_from_slice(&86400u32.to_be_bytes());
        option[8..12].copy_from_slice(&14400u32.to_be_bytes());
        option[16..32].copy_from_slice(&prefix.0);
        at += 32;
        if let Some(dns) = dns {
            let option = &mut data[at..at + 24];
            option.fill(0);
            option[0] = OPTION_DNS;
            option[1] = 3;
            option[4..8].copy_from_slice(&3600u32.to_be_bytes());
            option[8..24].copy_from_slice(&dns.0);
            at += 24;
        }
        at
    }
}

/// UDP (RFC 768): a datagram from a port on one machine to a port on
/// another. Nothing more: no order, no promise that it arrives.
pub mod udp {
    use super::*;

    pub const HEADER: usize = 8;

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub struct Datagram<'a> {
        pub source_port: u16,
        pub destination_port: u16,
        pub payload: &'a [u8],
    }

    fn pseudo(source: Ip, destination: Ip, length: usize) -> u32 {
        super::pseudo(source, destination, ipv4::PROTOCOL_UDP, length)
    }

    /// `segment` is an IP packet's payload; the addresses are that
    /// packet's, IPv4 or IPv6.
    pub fn parse(source: impl Into<Ip>, destination: impl Into<Ip>, segment: &[u8]) -> Result<Datagram<'_>, Bad> {
        parse_checked(source, destination, segment, false)
    }

    /// As `parse`; `checked`: the card checked the checksum already
    /// (K58), and it is not added up again here.
    pub fn parse_checked(source: impl Into<Ip>, destination: impl Into<Ip>, segment: &[u8], checked: bool) -> Result<Datagram<'_>, Bad> {
        let (source, destination) = (source.into(), destination.into());
        if segment.len() < HEADER {
            return Err(Bad::Length);
        }
        let length = usize::from(be16(segment, 4));
        if length < HEADER || length > segment.len() {
            return Err(Bad::Length);
        }
        let segment = &segment[..length];
        // A checksum of zero means the sender made none: allowed over
        // IPv4, not over IPv6 (RFC 8200 8.1), which has no checksum of
        // its own to fall back on.
        if !checked && be16(segment, 6) == 0 && matches!(source, Ip::V6(_)) {
            return Err(Bad::Checksum);
        }
        if !checked && be16(segment, 6) != 0 && checksum::finish(checksum::add(pseudo(source, destination, length), segment)) != 0 {
            return Err(Bad::Checksum);
        }
        Ok(Datagram { source_port: be16(segment, 0), destination_port: be16(segment, 2), payload: &segment[HEADER..] })
    }

    /// Writes the header at the start of `segment`, whose payload -
    /// `payload` bytes after the header - is already there. Returns
    /// the length.
    pub fn write(segment: &mut [u8], source: impl Into<Ip>, destination: impl Into<Ip>, source_port: u16, destination_port: u16, payload: usize) -> usize {
        write_with(segment, source, destination, source_port, destination_port, payload, false)
    }

    /// Where a datagram's checksum is, from its start.
    pub const CHECKSUM_AT: usize = 6;

    /// As `write`; `partial` (K58): only the pseudo-header's sum in the
    /// checksum field, not inverted - the card finishes it.
    pub fn write_with(segment: &mut [u8], source: impl Into<Ip>, destination: impl Into<Ip>, source_port: u16, destination_port: u16, payload: usize, partial: bool) -> usize {
        let (source, destination) = (source.into(), destination.into());
        let length = HEADER + payload;
        segment[0..2].copy_from_slice(&source_port.to_be_bytes());
        segment[2..4].copy_from_slice(&destination_port.to_be_bytes());
        segment[4..6].copy_from_slice(&(length as u16).to_be_bytes());
        segment[6..8].copy_from_slice(&[0, 0]);
        if partial {
            let sum = !checksum::finish(pseudo(source, destination, length));
            segment[6..8].copy_from_slice(&sum.to_be_bytes());
            return length;
        }
        let sum = checksum::finish(checksum::add(pseudo(source, destination, length), &segment[..length]));
        // Zero is taken: it means "no checksum". A sum that comes out
        // zero is sent as 0xFFFF, which adds up to the same.
        let sum = if sum == 0 { 0xFFFF } else { sum };
        segment[6..8].copy_from_slice(&sum.to_be_bytes());
        length
    }
}

/// TCP (RFC 9293): a segment of a connection - a stream of bytes in
/// each direction between a port on one machine and a port on another,
/// every byte numbered.
pub mod tcp {
    use super::*;

    /// The header without options.
    pub const HEADER: usize = 20;
    /// The longest header: the length is counted in 4-byte words, in 4
    /// bits.
    pub const HEADER_MAX: usize = 60;

    /// The sender has no more to send.
    pub const FIN: u8 = 0x01;
    /// The first segment of a connection: "my numbering starts here".
    pub const SYN: u8 = 0x02;
    /// There is no such connection: forget it.
    pub const RST: u8 = 0x04;
    /// Hand this to the program now, do not wait for more.
    pub const PSH: u8 = 0x08;
    /// The acknowledgment field means something.
    pub const ACK: u8 = 0x10;

    /// The options read and written here: the longest segment the
    /// sender is willing to receive (kind 2, only in a SYN); and K35's -
    /// a window scale (3) and "selective acknowledgments may be sent"
    /// (4), only in a SYN; the selective acknowledgments themselves (5);
    /// timestamps (8).
    const OPTION_END: u8 = 0;
    const OPTION_NOTHING: u8 = 1;
    const OPTION_MSS: u8 = 2;
    const OPTION_WINDOW_SCALE: u8 = 3;
    const OPTION_SACK_PERMITTED: u8 = 4;
    const OPTION_SACK: u8 = 5;
    const OPTION_TIMESTAMPS: u8 = 8;

    /// Blocks a segment may carry in a SACK option: four in the forty
    /// bytes options have, three beside timestamps.
    pub const SACK_MAX: usize = 4;
    /// The most bytes of options.
    pub const OPTIONS_MAX: usize = 40;

    /// K35's options (RFC 7323, RFC 2018).
    #[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
    pub struct Options {
        /// The sender's window is to be read shifted left this much,
        /// from the SYN on (only said in a SYN).
        pub window_scale: Option<u8>,
        /// The sender takes selective acknowledgments (only in a SYN).
        pub sack_permitted: bool,
        /// (the sender's clock, the last clock heard from the other
        /// side), in whatever unit the sender counts.
        pub timestamps: Option<(u32, u32)>,
        /// Blocks of numbers that arrived past a gap: (from, to).
        pub sack: [(u32, u32); SACK_MAX],
        pub sack_count: u8,
    }

    impl Options {
        pub const NONE: Options = Options { window_scale: None, sack_permitted: false, timestamps: None, sack: [(0, 0); SACK_MAX], sack_count: 0 };

        /// The SACK blocks.
        pub fn blocks(&self) -> &[(u32, u32)] {
            &self.sack[..usize::from(self.sack_count).min(SACK_MAX)]
        }

        /// How many bytes they take, written (each laid out to whole
        /// words, as `write_with` does), the SACK blocks cut to what fits.
        pub fn length(&self) -> usize {
            let mut length = 0;
            if self.window_scale.is_some() {
                length += 4;
            }
            length += match (self.sack_permitted, self.timestamps.is_some()) {
                (true, true) | (false, true) => 12,
                (true, false) => 4,
                (false, false) => 0,
            };
            if self.sack_count > 0 {
                length += 4 + 8 * self.blocks_that_fit();
            }
            length
        }

        /// SACK blocks that fit beside the rest.
        fn blocks_that_fit(&self) -> usize {
            let room = if self.timestamps.is_some() { 3 } else { SACK_MAX };
            usize::from(self.sack_count).min(room)
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub struct Segment<'a> {
        pub source_port: u16,
        pub destination_port: u16,
        /// The number of this segment's first byte.
        pub sequence: u32,
        /// The number of the next byte the sender expects (if ACK).
        pub acknowledgment: u32,
        pub flags: u8,
        /// How many more bytes the sender has room for.
        pub window: u16,
        /// From a "maximum segment size" option, if there was one.
        pub mss: Option<u16>,
        /// K35's options.
        pub options: Options,
        pub payload: &'a [u8],
    }

    impl Segment<'_> {
        pub fn has(&self, flag: u8) -> bool {
            self.flags & flag != 0
        }

        /// How many numbers the segment takes up: one for each byte,
        /// and one each for SYN and FIN - which is what lets those two
        /// be acknowledged, and sent again if they are lost.
        pub fn length(&self) -> u32 {
            self.payload.len() as u32 + u32::from(self.has(SYN)) + u32::from(self.has(FIN))
        }
    }

    /// As UDP's: the two addresses, the protocol and the length.
    fn pseudo(source: Ip, destination: Ip, length: usize) -> u32 {
        super::pseudo(source, destination, ipv4::PROTOCOL_TCP, length)
    }

    /// `segment` is an IP packet's payload; the addresses are that
    /// packet's, IPv4 or IPv6. (Unlike UDP there is no length field: a
    /// segment is as long as the packet says its payload is.)
    pub fn parse(source: impl Into<Ip>, destination: impl Into<Ip>, segment: &[u8]) -> Result<Segment<'_>, Bad> {
        parse_checked(source, destination, segment, false)
    }

    /// As `parse`; `checked`: the card checked the checksum already
    /// (K58), and it is not added up again here.
    pub fn parse_checked(source: impl Into<Ip>, destination: impl Into<Ip>, segment: &[u8], checked: bool) -> Result<Segment<'_>, Bad> {
        let (source, destination) = (source.into(), destination.into());
        if segment.len() < HEADER {
            return Err(Bad::Length);
        }
        let header = usize::from(segment[12] >> 4) * 4;
        if header < HEADER || header > segment.len() {
            return Err(Bad::Length);
        }
        // The checksum is not optional here.
        if !checked && checksum::finish(checksum::add(pseudo(source, destination, segment.len()), segment)) != 0 {
            return Err(Bad::Checksum);
        }
        // The options: a kind, a length (which counts both), the rest.
        // Two kinds are a single byte. One that does not fit ends the
        // reading; the segment is still good.
        let mut mss = None;
        let mut found = Options::NONE;
        let mut options = &segment[HEADER..header];
        while let [kind, rest @ ..] = options {
            match *kind {
                OPTION_END => break,
                OPTION_NOTHING => options = rest,
                kind => {
                    let Some(&length) = rest.first() else { break };
                    let length = usize::from(length);
                    if length < 2 || length > options.len() {
                        break;
                    }
                    let value = &options[2..length];
                    match (kind, length) {
                        (OPTION_MSS, 4) => mss = Some(be16(options, 2)),
                        (OPTION_WINDOW_SCALE, 3) => found.window_scale = Some(value[0]),
                        (OPTION_SACK_PERMITTED, 2) => found.sack_permitted = true,
                        (OPTION_TIMESTAMPS, 10) => {
                            let word = |at: usize| u32::from_be_bytes([value[at], value[at + 1], value[at + 2], value[at + 3]]);
                            found.timestamps = Some((word(0), word(4)));
                        }
                        (OPTION_SACK, _) if (length - 2) % 8 == 0 => {
                            for block in value.chunks_exact(8).take(SACK_MAX) {
                                let word = |at: usize| u32::from_be_bytes([block[at], block[at + 1], block[at + 2], block[at + 3]]);
                                found.sack[usize::from(found.sack_count)] = (word(0), word(4));
                                found.sack_count += 1;
                            }
                        }
                        _ => {}
                    }
                    options = &options[length..];
                }
            }
        }
        Ok(Segment {
            source_port: be16(segment, 0),
            destination_port: be16(segment, 2),
            sequence: u32::from_be_bytes([segment[4], segment[5], segment[6], segment[7]]),
            acknowledgment: u32::from_be_bytes([segment[8], segment[9], segment[10], segment[11]]),
            flags: segment[13] & 0x3F,
            window: be16(segment, 14),
            mss,
            options: found,
            payload: &segment[header..],
        })
    }

    /// How long the header of a segment will be: 20 bytes, and its
    /// options' - 4 for the MSS, K35's laid out to whole words.
    pub fn header_length(mss: Option<u16>, options: &Options) -> usize {
        HEADER + if mss.is_some() { 4 } else { 0 } + options.length()
    }

    /// Writes the header of `described` at the start of `segment`; its
    /// payload - `payload` bytes after the header (see
    /// `header_length`) - is already there. `described.payload` is not
    /// looked at. Returns the length of the whole.
    pub fn write(segment: &mut [u8], source: impl Into<Ip>, destination: impl Into<Ip>, described: &Segment<'_>, payload: usize) -> usize {
        write_with(segment, source, destination, described, payload, false)
    }

    /// Where a segment's checksum is, from its start.
    pub const CHECKSUM_AT: usize = 16;

    /// As `write`; `partial` (K58): only the pseudo-header's sum in the
    /// checksum field, not inverted - the card finishes it (for every
    /// frame, if it cuts the segment up: the length in the pseudo-
    /// header is then left out, as cards want).
    pub fn write_with(segment: &mut [u8], source: impl Into<Ip>, destination: impl Into<Ip>, described: &Segment<'_>, payload: usize, partial: bool) -> usize {
        let (source, destination) = (source.into(), destination.into());
        let header = header_length(described.mss, &described.options);
        let length = header + payload;
        segment[0..2].copy_from_slice(&described.source_port.to_be_bytes());
        segment[2..4].copy_from_slice(&described.destination_port.to_be_bytes());
        segment[4..8].copy_from_slice(&described.sequence.to_be_bytes());
        segment[8..12].copy_from_slice(&described.acknowledgment.to_be_bytes());
        segment[12] = ((header / 4) as u8) << 4;
        segment[13] = described.flags;
        segment[14..16].copy_from_slice(&described.window.to_be_bytes());
        segment[16..20].copy_from_slice(&[0; 4]); // the checksum, and "urgent": not used
        let mut at = HEADER;
        let mut put = |bytes: &[u8]| {
            segment[at..at + bytes.len()].copy_from_slice(bytes);
            at += bytes.len();
        };
        if let Some(mss) = described.mss {
            let [high, low] = mss.to_be_bytes();
            put(&[OPTION_MSS, 4, high, low]);
        }
        let options = &described.options;
        if let Some(shift) = options.window_scale {
            put(&[OPTION_NOTHING, OPTION_WINDOW_SCALE, 3, shift]);
        }
        match (options.sack_permitted, options.timestamps) {
            (sack, Some((value, echo))) => {
                put(if sack { &[OPTION_SACK_PERMITTED, 2] } else { &[OPTION_NOTHING, OPTION_NOTHING] });
                put(&[OPTION_TIMESTAMPS, 10]);
                put(&value.to_be_bytes());
                put(&echo.to_be_bytes());
            }
            (true, None) => put(&[OPTION_NOTHING, OPTION_NOTHING, OPTION_SACK_PERMITTED, 2]),
            (false, None) => {}
        }
        let blocks = options.blocks_that_fit();
        if blocks > 0 {
            put(&[OPTION_NOTHING, OPTION_NOTHING, OPTION_SACK, (2 + 8 * blocks) as u8]);
            for &(from, to) in &options.sack[..blocks] {
                put(&from.to_be_bytes());
                put(&to.to_be_bytes());
            }
        }
        if partial {
            let sum = !checksum::finish(pseudo(source, destination, length));
            segment[16..18].copy_from_slice(&sum.to_be_bytes());
            return length;
        }
        let sum = checksum::finish(checksum::add(pseudo(source, destination, length), &segment[..length]));
        segment[16..18].copy_from_slice(&sum.to_be_bytes());
        length
    }

    /// As `write_with`, partial, for a segment the card cuts into frames
    /// (K58): the pseudo-header's sum without the length, which the
    /// card adds for each frame (as every TSO card wants).
    pub fn write_segmented(segment: &mut [u8], source: impl Into<Ip>, destination: impl Into<Ip>, described: &Segment<'_>, payload: usize) -> usize {
        let (source, destination) = (source.into(), destination.into());
        let length = write_with(segment, source, destination, described, payload, true);
        let sum = !checksum::finish(pseudo(source, destination, 0));
        segment[16..18].copy_from_slice(&sum.to_be_bytes());
        length
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A ping as `tcpdump -x` shows one: an Ethernet frame from
    // 52:54:00:12:34:56 to 52:55:0a:00:02:02, carrying an IPv4 packet
    // from 10.0.2.15 to 10.0.2.2, carrying an ICMP echo request with
    // identifier 0x1234, sequence 1 and the data "abcdefgh". Written
    // out by hand, its two checksums worked out apart from this code
    // (a few lines of Python), so that the code is checked against the
    // standards and not against itself.
    const PING: [u8; 50] = [
        0x52, 0x55, 0x0a, 0x00, 0x02, 0x02, 0x52, 0x54, 0x00, 0x12, 0x34, 0x56, 0x08, 0x00, // Ethernet
        0x45, 0x00, 0x00, 0x24, 0x00, 0x01, 0x40, 0x00, 0x40, 0x01, 0x22, 0xc8, // IPv4 ...
        0x0a, 0x00, 0x02, 0x0f, 0x0a, 0x00, 0x02, 0x02, // ... its addresses
        0x08, 0x00, 0x54, 0x35, 0x12, 0x34, 0x00, 0x01, // ICMP
        b'a', b'b', b'c', b'd', b'e', b'f', b'g', b'h',
    ];

    #[test]
    fn a_ping_is_read_layer_by_layer() {
        let frame = ethernet::parse(&PING).unwrap();
        assert_eq!(frame.to, [0x52, 0x55, 0x0a, 0x00, 0x02, 0x02]);
        assert_eq!(frame.from, [0x52, 0x54, 0x00, 0x12, 0x34, 0x56]);
        assert_eq!(frame.kind, ethernet::TYPE_IPV4);
        let (header, payload) = ipv4::parse(frame.payload).unwrap();
        assert_eq!(header.source, Ipv4([10, 0, 2, 15]));
        assert_eq!(header.destination, Ipv4([10, 0, 2, 2]));
        assert_eq!((header.protocol, header.ttl, header.header_length, header.fragment), (ipv4::PROTOCOL_ICMP, 64, 20, false));
        let message = icmp::parse(payload).unwrap();
        assert_eq!((message.kind, message.code), (icmp::ECHO_REQUEST, 0));
        assert_eq!((message.identifier(), message.sequence()), (0x1234, 1));
        assert_eq!(message.data, b"abcdefgh");
    }

    #[test]
    fn a_ping_is_written_byte_for_byte() {
        let mut frame = [0u8; 50];
        frame[42..].copy_from_slice(b"abcdefgh");
        let length = icmp::write(&mut frame[34..], icmp::ECHO_REQUEST, 0, [0x12, 0x34, 0x00, 0x01], 8);
        ipv4::write(&mut frame[14..], ipv4::PROTOCOL_ICMP, Ipv4([10, 0, 2, 15]), Ipv4([10, 0, 2, 2]), 1, length);
        ethernet::write(&mut frame, [0x52, 0x55, 0x0a, 0x00, 0x02, 0x02], [0x52, 0x54, 0x00, 0x12, 0x34, 0x56], ethernet::TYPE_IPV4);
        assert_eq!(frame, PING);
    }

    #[test]
    fn a_frame_too_short_is_no_frame() {
        assert!(ethernet::parse(&PING[..13]).is_none());
        assert_eq!(ethernet::parse(&PING[..14]).unwrap().payload, &[] as &[u8]);
    }

    #[test]
    fn arp_there_and_back() {
        let question = arp::Packet {
            operation: arp::REQUEST,
            sender_mac: [2, 0, 0, 0, 0, 1],
            sender_ip: Ipv4([10, 0, 2, 2]),
            target_mac: [0; 6],
            target_ip: Ipv4([10, 0, 2, 15]),
        };
        let mut bytes = [0u8; 46]; // as in a frame: filled up
        question.write(&mut bytes);
        // "Who has 10.0.2.15? Tell 10.0.2.2", by the book.
        assert_eq!(bytes[..arp::SIZE], [0, 1, 8, 0, 6, 4, 0, 1, 2, 0, 0, 0, 0, 1, 10, 0, 2, 2, 0, 0, 0, 0, 0, 0, 10, 0, 2, 15]);
        assert_eq!(arp::parse(&bytes), Some(question));
        assert_eq!(arp::parse(&bytes[..27]), None);
        // Not Ethernet, not IPv4, wrong address lengths: not read.
        for (at, value) in [(1, 6), (3, 0xDD), (4, 8), (5, 16)] {
            let mut wrong = bytes;
            wrong[at] = value;
            assert_eq!(arp::parse(&wrong), None, "byte {at}");
        }
    }

    fn packet(payload: &[u8]) -> Vec<u8> {
        let mut packet = vec![0u8; ipv4::HEADER + payload.len()];
        packet[ipv4::HEADER..].copy_from_slice(payload);
        ipv4::write(&mut packet, ipv4::PROTOCOL_UDP, Ipv4([10, 0, 2, 2]), Ipv4([10, 0, 2, 15]), 7, payload.len());
        packet
    }

    /// Sets bytes of a header and makes its checksum right again.
    fn patched(mut packet: Vec<u8>, changes: &[(usize, u8)]) -> Vec<u8> {
        for &(at, value) in changes {
            packet[at] = value;
        }
        let header = usize::from(packet[0] & 0xF) * 4;
        if header >= 20 && header <= packet.len() {
            packet[10..12].copy_from_slice(&[0, 0]);
            let sum = checksum::of(&packet[..header]);
            packet[10..12].copy_from_slice(&sum.to_be_bytes());
        }
        packet
    }

    #[test]
    fn an_ipv4_packet_must_be_what_it_says() {
        let good = packet(b"hello");
        let (header, payload) = ipv4::parse(&good).unwrap();
        assert_eq!(payload, b"hello");
        assert_eq!((header.identification, header.protocol), (7, ipv4::PROTOCOL_UDP));

        // In a frame that was filled up: what is beyond is not its.
        let mut padded = good.clone();
        padded.extend_from_slice(&[0; 21]);
        assert_eq!(ipv4::parse(&padded).unwrap().1, b"hello");

        assert_eq!(ipv4::parse(&good[..19]), Err(Bad::Length));
        assert_eq!(ipv4::parse(&good[..24]), Err(Bad::Length), "says 25 bytes, has 24");
        assert_eq!(ipv4::parse(&patched(good.clone(), &[(0, 0x65)])), Err(Bad::Kind), "version 6");
        assert_eq!(ipv4::parse(&patched(good.clone(), &[(0, 0x44)])), Err(Bad::Length), "a header of 16 bytes");
        assert_eq!(ipv4::parse(&patched(good.clone(), &[(2, 0), (3, 19)])), Err(Bad::Length), "shorter than its header");
        assert_eq!(ipv4::parse(&patched(good.clone(), &[(0, 0x4F)])), Err(Bad::Length), "a header longer than the packet");
        // One bit anywhere in the header.
        for at in 0..ipv4::HEADER {
            let mut wrong = good.clone();
            wrong[at] ^= 0x10;
            assert!(ipv4::parse(&wrong).is_err(), "byte {at}");
        }
        // The payload is not the header's to check.
        let mut other = good.clone();
        other[22] ^= 0xFF;
        assert!(ipv4::parse(&other).is_ok());
    }

    #[test]
    fn options_are_stepped_over_and_fragments_are_named() {
        // A header of 24 bytes: four bytes of options ("no operation").
        let mut long = vec![0u8; 24 + 3];
        long[..20].copy_from_slice(&packet(b"")[..20]);
        long[20..24].copy_from_slice(&[1, 1, 1, 1]);
        long[24..].copy_from_slice(b"abc");
        let long = patched(long, &[(0, 0x46), (3, 27)]);
        let (header, payload) = ipv4::parse(&long).unwrap();
        assert_eq!((header.header_length, payload), (24, &b"abc"[..]));

        let whole = packet(b"x");
        assert!(!ipv4::parse(&whole).unwrap().0.fragment, "'do not fragment' is not a fragment");
        assert!(ipv4::parse(&patched(whole.clone(), &[(6, 0x20)])).unwrap().0.fragment, "more follow");
        assert!(ipv4::parse(&patched(whole.clone(), &[(6, 0), (7, 5)])).unwrap().0.fragment, "not the beginning");
    }

    #[test]
    fn icmp_is_checked_whole() {
        let mut message = [0u8; 8 + 5];
        message[8..].copy_from_slice(b"12345"); // an odd length
        let length = icmp::write(&mut message, icmp::ECHO_REPLY, 0, [0, 9, 0, 3], 5);
        let read = icmp::parse(&message[..length]).unwrap();
        assert_eq!((read.kind, read.identifier(), read.sequence(), read.data), (icmp::ECHO_REPLY, 9, 3, &b"12345"[..]));
        for at in 0..length {
            let mut wrong = message;
            wrong[at] ^= 1;
            assert_eq!(icmp::parse(&wrong[..length]), Err(Bad::Checksum), "byte {at}");
        }
        assert_eq!(icmp::parse(&message[..7]), Err(Bad::Length));
    }

    #[test]
    fn udp_is_checked_with_its_addresses() {
        let (from, to) = (Ipv4([10, 0, 2, 2]), Ipv4([10, 0, 2, 15]));
        let mut segment = [0u8; 8 + 5 + 3];
        segment[8..13].copy_from_slice(b"hello");
        let length = udp::write(&mut segment, from, to, 5000, 7, 5);
        assert_eq!(length, 13);
        // By hand: ports 5000 and 7, length 13.
        assert_eq!(segment[..6], [0x13, 0x88, 0x00, 0x07, 0x00, 0x0d]);
        // The segment may be followed by a frame's filling.
        let read = udp::parse(from, to, &segment).unwrap();
        assert_eq!((read.source_port, read.destination_port, read.payload), (5000, 7, &b"hello"[..]));

        // Any bit changed - and either address.
        for at in 0..length {
            let mut wrong = segment;
            wrong[at] ^= 0x40;
            assert!(udp::parse(from, to, &wrong).is_err(), "byte {at}");
        }
        assert_eq!(udp::parse(from, Ipv4([10, 0, 2, 16]), &segment), Err(Bad::Checksum));
        assert_eq!(udp::parse(Ipv4([10, 0, 2, 3]), to, &segment), Err(Bad::Checksum));

        // No checksum at all is allowed.
        let mut unchecked = segment;
        unchecked[6..8].copy_from_slice(&[0, 0]);
        assert_eq!(udp::parse(from, Ipv4([1, 2, 3, 4]), &unchecked).unwrap().payload, b"hello");

        // Lengths that lie.
        let mut long = segment;
        long[5] = 17;
        assert_eq!(udp::parse(from, to, &long), Err(Bad::Length));
        let mut short = segment;
        short[5] = 7;
        assert_eq!(udp::parse(from, to, &short), Err(Bad::Length));
        assert_eq!(udp::parse(from, to, &segment[..7]), Err(Bad::Length));
    }

    #[test]
    fn a_udp_checksum_is_never_sent_as_zero() {
        // Search for a payload whose sum comes out zero: it must go out
        // as 0xFFFF, and be accepted.
        let (from, to) = (Ipv4([0, 0, 0, 0]), Ipv4([0, 0, 0, 0]));
        let mut found = false;
        for value in 0..=0xFFFFu16 {
            let mut segment = [0u8; 10];
            segment[8..].copy_from_slice(&value.to_be_bytes());
            udp::write(&mut segment, from, to, 0, 0, 2);
            assert_ne!(segment[6..8], [0, 0]);
            assert!(udp::parse(from, to, &segment).is_ok());
            found |= segment[6..8] == [0xFF, 0xFF];
        }
        assert!(found, "no payload reached the case");
    }

    // Three TCP segments from 10.0.2.15 to 10.0.2.2, made by a few
    // lines of Python that know nothing of this code: a SYN with the
    // option "my longest segment is 1460", a segment carrying "hello",
    // and a SYN+ACK whose options are padding, "536", one this code
    // does not read (window scale), the end mark and two bytes to fill
    // the last word.
    const SYN_SEGMENT: [u8; 24] = [
        0xc0, 0x00, 0x00, 0x50, 0x01, 0x02, 0x03, 0x04, 0x00, 0x00, 0x00, 0x00, 0x60, 0x02, 0x40, 0x00, 0x7b, 0xbf, 0x00, 0x00, 0x02, 0x04, 0x05,
        0xb4,
    ];
    const HELLO_SEGMENT: [u8; 25] = [
        0xc0, 0x00, 0x00, 0x50, 0xff, 0xff, 0xff, 0xfe, 0x0a, 0x0b, 0x0c, 0x0d, 0x50, 0x18, 0x10, 0x00, 0x6d, 0x7d, 0x00, 0x00, 0x68, 0x65, 0x6c,
        0x6c, 0x6f,
    ];
    const OPTIONS_SEGMENT: [u8; 32] = [
        0x00, 0x50, 0xc0, 0x00, 0x00, 0x00, 0x00, 0x07, 0x00, 0x00, 0x00, 0x09, 0x80, 0x12, 0xff, 0xff, 0x98, 0x35, 0x00, 0x00, 0x01, 0x01, 0x02,
        0x04, 0x02, 0x18, 0x03, 0x03, 0x07, 0x00, 0x00, 0x00,
    ];
    const FROM: Ipv4 = Ipv4([10, 0, 2, 15]);
    const TO: Ipv4 = Ipv4([10, 0, 2, 2]);

    #[test]
    fn tcp_segments_are_read_as_the_standard_writes_them() {
        let syn = tcp::parse(FROM, TO, &SYN_SEGMENT).unwrap();
        assert_eq!(
            syn,
            tcp::Segment {
                source_port: 49152,
                destination_port: 80,
                sequence: 0x0102_0304,
                acknowledgment: 0,
                flags: tcp::SYN,
                window: 16384,
                mss: Some(1460),
                options: tcp::Options::NONE,
                payload: &[]
            }
        );
        assert_eq!(syn.length(), 1); // the SYN itself takes a number
        let hello = tcp::parse(FROM, TO, &HELLO_SEGMENT).unwrap();
        assert_eq!((hello.sequence, hello.acknowledgment), (0xFFFF_FFFE, 0x0A0B_0C0D));
        assert_eq!((hello.flags, hello.window, hello.mss, hello.payload), (tcp::PSH | tcp::ACK, 4096, None, &b"hello"[..]));
        assert_eq!(hello.length(), 5);
        let options = tcp::parse(FROM, TO, &OPTIONS_SEGMENT).unwrap();
        assert_eq!((options.flags, options.mss, options.payload.len()), (tcp::SYN | tcp::ACK, Some(536), 0));
    }

    #[test]
    fn tcp_segments_are_written_as_the_standard_reads_them() {
        let mut out = [0xEEu8; 64];
        let syn = tcp::parse(FROM, TO, &SYN_SEGMENT).unwrap();
        assert_eq!(tcp::header_length(syn.mss, &syn.options), 24);
        assert_eq!(tcp::write(&mut out, FROM, TO, &syn, 0), 24);
        assert_eq!(out[..24], SYN_SEGMENT);
        let hello = tcp::parse(FROM, TO, &HELLO_SEGMENT).unwrap();
        out[20..25].copy_from_slice(b"hello");
        assert_eq!(tcp::write(&mut out, FROM, TO, &hello, 5), 25);
        assert_eq!(out[..25], HELLO_SEGMENT);
    }

    #[test]
    fn a_tcp_segment_must_be_what_it_says() {
        // Any one byte changed: the checksum says so.
        for at in 0..HELLO_SEGMENT.len() {
            let mut damaged = HELLO_SEGMENT;
            damaged[at] ^= 0x10;
            assert!(tcp::parse(FROM, TO, &damaged).is_err(), "byte {at}");
        }
        // Delivered to another machine: the same.
        assert_eq!(tcp::parse(FROM, Ipv4([10, 0, 2, 3]), &HELLO_SEGMENT), Err(Bad::Checksum));
        // Too short for a header; a header longer than the segment;
        // a header shorter than a header.
        assert_eq!(tcp::parse(FROM, TO, &HELLO_SEGMENT[..19]), Err(Bad::Length));
        let mut long = SYN_SEGMENT;
        long[12] = 0x70;
        assert_eq!(tcp::parse(FROM, TO, &long), Err(Bad::Length));
        let mut short = SYN_SEGMENT;
        short[12] = 0x40;
        assert_eq!(tcp::parse(FROM, TO, &short), Err(Bad::Length));
    }

    #[test]
    fn tcp_options_that_lie_end_the_reading_and_nothing_else() {
        // An option that says it is longer than what is left, one of
        // length 0 (which would never be stepped past), one cut off
        // after its kind: the segment is read, without them.
        for options in [[9u8, 40, 0, 0], [9, 0, 2, 4], [1, 1, 1, 2]] {
            let mut segment = SYN_SEGMENT;
            segment[20..24].copy_from_slice(&options);
            segment[16..18].copy_from_slice(&[0, 0]);
            let sum = checksum::finish(checksum::add(checksum::add(checksum::add(0, &FROM.0), &TO.0) + 6 + 24, &segment));
            segment[16..18].copy_from_slice(&sum.to_be_bytes());
            let read = tcp::parse(FROM, TO, &segment).unwrap();
            assert_eq!((read.mss, read.flags, read.sequence), (None, tcp::SYN, 0x0102_0304), "{options:?}");
        }
    }

    #[test]
    fn tcp_options_are_written_and_read_back() {
        let mut options = tcp::Options { window_scale: Some(7), sack_permitted: true, timestamps: Some((123_456, 654_321)), ..tcp::Options::NONE };
        let syn = tcp::Segment { source_port: 1, destination_port: 2, sequence: 9, acknowledgment: 0, flags: tcp::SYN, window: 100, mss: Some(1460), options, payload: &[] };
        let mut bytes = [0u8; 80];
        let length = tcp::write(&mut bytes, FROM, TO, &syn, 0);
        assert_eq!(length, tcp::HEADER + 4 + 4 + 12);
        assert_eq!(tcp::parse(FROM, TO, &bytes[..length]).unwrap().options, options);
        // SACK blocks: four alone, three beside the timestamps.
        options = tcp::Options { sack: [(1, 2), (3, 4), (5, 6), (7, 8)], sack_count: 4, ..tcp::Options::NONE };
        let data = tcp::Segment { flags: tcp::ACK, mss: None, options, ..syn };
        let length = tcp::write(&mut bytes, FROM, TO, &data, 0);
        assert_eq!((length, tcp::parse(FROM, TO, &bytes[..length]).unwrap().options.blocks()), (tcp::HEADER + 36, &[(1, 2), (3, 4), (5, 6), (7, 8)][..]));
        options.timestamps = Some((1, 1));
        let data = tcp::Segment { options, ..data };
        let length = tcp::write(&mut bytes, FROM, TO, &data, 0);
        assert_eq!(length, tcp::HEADER + tcp::OPTIONS_MAX);
        assert_eq!(tcp::parse(FROM, TO, &bytes[..length]).unwrap().options.blocks().len(), 3);
    }

    // A ping over IPv6 (K36), from fe80::5054:ff:fe12:3456 to fe80::2,
    // identifier 0x1234, sequence 1, "abcdefgh": its ICMPv6 checksum
    // (0x5b2a, over the pseudo-header) worked out apart from this code,
    // in Python, as PING's were.
    const PING6: [u8; 70] = [
        0x52, 0x55, 0x00, 0x00, 0x02, 0x02, 0x52, 0x54, 0x00, 0x12, 0x34, 0x56, 0x86, 0xdd, 0x60, 0x00, 0x00, 0x00, 0x00, 0x10, 0x3a, 0x40, 0xfe,
        0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x50, 0x54, 0x00, 0xff, 0xfe, 0x12, 0x34, 0x56, 0xfe, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x80, 0x00, 0x5b, 0x2a, 0x12, 0x34, 0x00, 0x01, 0x61, 0x62, 0x63, 0x64, 0x65, 0x66, 0x67,
        0x68,
    ];

    fn v6(text: &str) -> Ipv6 {
        Ipv6::parse(text).unwrap()
    }

    #[test]
    fn a_ping_over_ipv6_read_and_written() {
        let frame = ethernet::parse(&PING6).unwrap();
        assert_eq!(frame.kind, ipv6::ETHERTYPE);
        let (header, payload) = ipv6::parse(frame.payload).unwrap();
        assert_eq!((header.next, header.hop_limit), (ipv6::NEXT_ICMP, 64));
        assert_eq!((header.source, header.destination), (v6("fe80::5054:ff:fe12:3456"), v6("fe80::2")));
        let message = icmpv6::parse(header.source, header.destination, payload).unwrap();
        assert_eq!((message.kind, message.identifier(), message.sequence(), message.data), (icmpv6::ECHO_REQUEST, 0x1234, 1, &b"abcdefgh"[..]));
        // The same bytes, written.
        let mut out = [0u8; 70];
        out[..14].copy_from_slice(&PING6[..14]);
        out[14 + 48..].copy_from_slice(b"abcdefgh");
        let length = icmpv6::write(&mut out[14 + 40..], header.source, header.destination, icmpv6::ECHO_REQUEST, 0, [0x12, 0x34, 0, 1], 8);
        ipv6::write(&mut out[14..], ipv6::NEXT_ICMP, header.source, header.destination, 64, length);
        assert_eq!(out, PING6);
        // Delivered to another machine, or a bit changed: the checksum
        // says so - IPv6's header has none of its own.
        assert_eq!(icmpv6::parse(header.source, v6("fe80::3"), payload), Err(Bad::Checksum));
        let mut changed = PING6;
        changed[69] ^= 1;
        assert_eq!(icmpv6::parse(header.source, header.destination, &changed[54..]), Err(Bad::Checksum));
    }

    #[test]
    fn an_ipv6_header_that_lies_or_has_extensions() {
        let packet = &PING6[14..];
        assert_eq!(ipv6::parse(&packet[..39]), Err(Bad::Length));
        assert_eq!(ipv6::parse(&packet[..55]), Err(Bad::Length), "shorter than its payload length");
        let mut four = packet.to_vec();
        four[0] = 0x45;
        assert_eq!(ipv6::parse(&four), Err(Bad::Kind));
        // Filled up beyond the packet (a short frame): not the packet's.
        let mut longer = packet.to_vec();
        longer.extend_from_slice(&[0; 10]);
        assert_eq!(ipv6::parse(&longer).unwrap().1.len(), 16);
        // Options for each router, then for the destination: skipped.
        let with = |headers: &[[u8; 8]]| {
            let mut out = packet[..40].to_vec();
            let first = headers.first().map_or(ipv6::NEXT_ICMP, |h| h[7]);
            out[6] = first;
            for (i, h) in headers.iter().enumerate() {
                let next = headers.get(i + 1).map_or(ipv6::NEXT_ICMP, |n| n[7]);
                out.extend_from_slice(&[next, 0, h[2], h[3], 1, 4, 0, 0]);
            }
            out.extend_from_slice(&packet[40..]);
            let length = (out.len() - 40) as u16;
            out[4..6].copy_from_slice(&length.to_be_bytes());
            out
        };
        // (Each fake header's own kind is in its byte 7, for `with`;
        // byte 2 and 3 are its routing type and segments left.)
        let hop = [0, 0, 0, 0, 0, 0, 0, ipv6::NEXT_HOP_BY_HOP];
        let destination = [0, 0, 0, 0, 0, 0, 0, ipv6::NEXT_DESTINATION];
        let routed = [0, 0, 0, 0, 0, 0, 0, ipv6::NEXT_ROUTING];
        let routing = [0, 0, 4, 1, 0, 0, 0, ipv6::NEXT_ROUTING];
        let fragment = [0, 0, 0, 0, 0, 0, 0, ipv6::NEXT_FRAGMENT];
        let extended = with(&[hop, destination, routed]);
        let (header, payload) = ipv6::parse(&extended).unwrap();
        assert_eq!((header.next, payload.len()), (ipv6::NEXT_ICMP, 16));
        assert_eq!(ipv6::parse(&with(&[destination, hop])), Err(Bad::Kind), "hop by hop not first");
        assert_eq!(ipv6::parse(&with(&[routing])), Err(Bad::Kind), "a route through others");
        let piece = with(&[fragment]);
        let (header, _) = ipv6::parse(&piece).unwrap();
        assert_eq!(header.next, ipv6::NEXT_FRAGMENT, "a piece: left to the caller");
        let mut cut = with(&[hop]);
        cut[41] = 9; // longer than the packet
        assert_eq!(ipv6::parse(&cut), Err(Bad::Length));
    }

    #[test]
    fn udp_over_ipv6_must_have_its_checksum() {
        let (from, to) = (v6("fe80::5054:ff:fe12:3456"), v6("fe80::2"));
        let mut segment = [0u8; 13];
        segment[8..].copy_from_slice(b"hello");
        let length = udp::write(&mut segment, from, to, 5000, 53, 5);
        // Worked out in Python.
        assert_eq!(u16::from_be_bytes([segment[6], segment[7]]), 0x2785);
        assert_eq!(udp::parse(from, to, &segment[..length]).unwrap().payload, b"hello");
        assert_eq!(udp::parse(from, v6("fe80::3"), &segment[..length]), Err(Bad::Checksum));
        segment[6..8].copy_from_slice(&[0, 0]);
        assert_eq!(udp::parse(from, to, &segment[..length]), Err(Bad::Checksum), "no checksum: over IPv4 allowed, not over IPv6");
        assert!(udp::parse_checked(from, to, &segment[..length], true).is_ok(), "unless the card checked it");
        // TCP's sum over IPv6 differs from the same addresses' IPv4 one.
        let data = tcp::Segment { source_port: 1, destination_port: 2, sequence: 9, acknowledgment: 0, flags: tcp::SYN, window: 100, mss: Some(1440), options: tcp::Options::NONE, payload: &[] };
        let mut bytes = [0u8; 64];
        let length = tcp::write(&mut bytes, from, to, &data, 0);
        assert!(tcp::parse(from, to, &bytes[..length]).is_ok());
        assert_eq!(tcp::parse(to, from, &bytes[..length]).map(|_| ()), Ok(()), "the sum does not depend on the order");
        assert_eq!(tcp::parse(from, v6("fe80::3"), &bytes[..length]).map(|_| ()), Err(Bad::Checksum));
    }

    fn message<'a>(kind: u8, rest: [u8; 4], data: &'a [u8]) -> icmpv6::Message<'a> {
        icmpv6::Message { kind, code: 0, rest, data }
    }

    #[test]
    fn neighbour_discovery_written_and_read_back() {
        let mac = [0x52, 0x54, 0, 0x12, 0x34, 0x56];
        let target = v6("fec0::5054:ff:fe12:3456");
        let mut data = [0u8; 128];
        let length = ndp::write_solicit(&mut data, target, Some(mac));
        assert_eq!(length, 24);
        let solicit = ndp::parse_solicit(&message(icmpv6::NEIGHBOUR_SOLICIT, [0; 4], &data[..length])).unwrap();
        assert_eq!(solicit, ndp::Solicit { target, mac: Some(mac) });
        let length = ndp::write_solicit(&mut data, target, None);
        assert_eq!(ndp::parse_solicit(&message(icmpv6::NEIGHBOUR_SOLICIT, [0; 4], &data[..length])).unwrap().mac, None);
        assert_eq!(ndp::parse_solicit(&message(icmpv6::NEIGHBOUR_SOLICIT, [0; 4], &data[..10])), None, "too short");
        let length = ndp::write_solicit(&mut data, Ipv6::ALL_NODES, None);
        assert_eq!(ndp::parse_solicit(&message(icmpv6::NEIGHBOUR_SOLICIT, [0; 4], &data[..length])), None, "a group is nobody's address");

        let length = ndp::write_advert(&mut data, target, mac);
        let advert = ndp::parse_advert(&message(icmpv6::NEIGHBOUR_ADVERT, ndp::flags(false, true, true), &data[..length])).unwrap();
        assert_eq!(advert, ndp::Advert { target, mac: Some(mac), router: false, solicited: true, override_: true });
        assert_eq!(ndp::parse_advert(&message(icmpv6::NEIGHBOUR_SOLICIT, [0; 4], &data[..length])), None, "not an advertisement");

        let length = ndp::write_router_advert(&mut data, mac, v6("fec0::"), 1500, Some(v6("fec0::3")));
        let mut rest = [64, 0, 0, 0];
        rest[2..].copy_from_slice(&1800u16.to_be_bytes());
        let advert = ndp::parse_router_advert(&message(icmpv6::ROUTER_ADVERT, rest, &data[..length])).unwrap();
        assert_eq!((advert.hop_limit, advert.lifetime, advert.mac, advert.mtu, advert.dns), (64, 1800, Some(mac), Some(1500), Some(v6("fec0::3"))));
        assert_eq!(advert.prefix_count, 1);
        let prefix = advert.prefixes[0];
        assert_eq!((prefix.prefix, prefix.length, prefix.on_link, prefix.autonomous, prefix.valid, prefix.preferred), (v6("fec0::"), 64, true, true, 86400, 14400));

        // An option of length 0 would never end: the message is refused
        // (RFC 4861 4.6); so is one longer than the message.
        let mut bad = data;
        bad[8 + 1] = 0;
        assert_eq!(ndp::parse_router_advert(&message(icmpv6::ROUTER_ADVERT, rest, &bad[..length])), None);
        let mut bad = data;
        bad[8 + 1] = 200;
        assert_eq!(ndp::parse_router_advert(&message(icmpv6::ROUTER_ADVERT, rest, &bad[..length])), None);
        // Options it does not know are passed over.
        let mut more = data;
        more[length..length + 8].copy_from_slice(&[200, 1, 0, 0, 0, 0, 0, 0]);
        assert!(ndp::parse_router_advert(&message(icmpv6::ROUTER_ADVERT, rest, &more[..length + 8])).is_some());
    }
}
