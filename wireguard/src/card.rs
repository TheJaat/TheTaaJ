//! The tunnel as the network service sees it: an Ethernet card
//! (wireguard-1). net sends it Ethernet frames and asks DHCP and ARP as
//! it does any card; this module answers those itself, and turns the
//! rest into the IP packets the tunnel carries - and the packets that
//! come out of the tunnel back into frames. Nothing here touches the
//! network: it is tested on the host.
//!
//! - ARP: every request for an address that is not the card's own is
//!   answered with the far end's MAC (`FAR`): whatever net sends to, it
//!   sends to the tunnel, which routes by AllowedIPs.
//! - DHCP: DISCOVER and REQUEST are answered with the configuration's
//!   IPv4 address (`Lease`), a network around it, no router (a default
//!   route through the tunnel is `wg up`'s to set), and as server the
//!   lease's gateway - an address in that network that is nobody's, the
//!   one route every AllowedIP is set by way of (`Lease::gateway`), so
//!   that net's neighbour table holds one entry for the whole tunnel.
//! - IPv4: handed on; TCP's MSS clamped to what fits the tunnel.
//! - anything else (IPv6, other Ethernet types): dropped - the tunnel
//!   carries IPv4 only for now.

use alloc::vec;
use alloc::vec::Vec;

use crate::ip;

pub type Mac = [u8; 6];

/// The card's own address (locally administered: 02, then "wg").
pub const OURS: Mac = [0x02, 0x77, 0x67, 0x00, 0x00, 0x01];
/// The far end's, as ARP answers it.
pub const FAR: Mac = [0x02, 0x77, 0x67, 0x00, 0x00, 0x02];

const ARP: u16 = 0x0806;
const IPV4: u16 = 0x0800;
const UDP: u8 = 17;
/// How long a lease is, in seconds: a day - the card is asked again
/// when the link comes back anyway.
pub const LEASE_SECONDS: u32 = 86_400;
/// The default MTU of a WireGuard interface (wg-quick's for IPv4 and
/// IPv6 endpoints alike: 1500 - 80).
pub const MTU: u16 = 1420;

/// The address net is given for the tunnel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lease {
    pub address: [u8; 4],
    /// The network's prefix as given to net: the configuration's; for a
    /// /31 or /32 (most providers give a /32), the longest prefix from
    /// /30 on in which the address is a host's - its network's number
    /// and broadcast excluded - so that a gateway fits beside it
    /// (10.64.1.5/32 is given as a /30; 10.64.1.4/32, the /30's number,
    /// as a /29).
    pub prefix: u8,
    /// The address every route through the tunnel goes by way of: in the
    /// network, neither the address, its network's number nor its
    /// broadcast.
    pub gateway: [u8; 4],
}

impl Lease {
    /// `address`/`prefix` as the configuration says; None for a prefix
    /// of 0 or over 32, or an address that is its network's number or
    /// broadcast (in a network of /30 or wider, as given).
    pub fn new(address: [u8; 4], prefix: u8) -> Option<Lease> {
        if prefix == 0 || prefix > 32 {
            return None;
        }
        let own = u32::from_be_bytes(address);
        let host = |prefix: u8| {
            let mask = u32::MAX << (32 - prefix);
            let network = own & mask;
            (own != network && own != network | !mask).then_some(network)
        };
        let (prefix, network) = if prefix <= 30 {
            (prefix, host(prefix)?)
        } else {
            // A host in some network of at least 2 bits: 0.0.0.0 alone is
            // in none (refused at /1).
            (1..=30).rev().find_map(|p| host(p).map(|network| (p, network)))?
        };
        // The first host address that is not ours.
        let gateway = if network + 1 != own { network + 1 } else { network + 2 };
        Some(Lease { address, prefix, gateway: gateway.to_be_bytes() })
    }

    fn mask(&self) -> [u8; 4] {
        (u32::MAX << (32 - self.prefix)).to_be_bytes()
    }
}

/// What a frame from net comes to.
#[derive(Debug, PartialEq, Eq)]
pub enum FromNet<'a> {
    /// An IPv4 packet for the tunnel (its MSS clamped already).
    Packet(&'a [u8]),
    /// A frame to hand back to net: an ARP or DHCP answer.
    Answer(Vec<u8>),
    /// Nothing to do: not for the tunnel (IPv6, another type), or an ARP
    /// for the card's own address (net's check that it is free).
    Dropped,
}

fn ethernet(to: Mac, kind: u16, payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(14 + payload.len());
    frame.extend_from_slice(&to);
    frame.extend_from_slice(&FAR);
    frame.extend_from_slice(&kind.to_be_bytes());
    frame.extend_from_slice(payload);
    frame
}

fn checksum(data: &[u8], start: u32) -> u16 {
    let mut sum = start;
    for pair in data.chunks(2) {
        sum += u32::from(u16::from_be_bytes([pair[0], *pair.get(1).unwrap_or(&0)]));
    }
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

fn ipv4_udp(from: [u8; 4], to: [u8; 4], from_port: u16, to_port: u16, data: &[u8]) -> Vec<u8> {
    let length = 28 + data.len();
    let mut p = vec![0u8; length];
    p[0] = 0x45;
    p[2..4].copy_from_slice(&(length as u16).to_be_bytes());
    p[8] = 64;
    p[9] = UDP;
    p[12..16].copy_from_slice(&from);
    p[16..20].copy_from_slice(&to);
    let sum = checksum(&p[..20], 0);
    p[10..12].copy_from_slice(&sum.to_be_bytes());
    p[20..22].copy_from_slice(&from_port.to_be_bytes());
    p[22..24].copy_from_slice(&to_port.to_be_bytes());
    p[24..26].copy_from_slice(&((8 + data.len()) as u16).to_be_bytes());
    p[28..].copy_from_slice(data);
    // (A UDP checksum of zero: none, which IPv4 allows.)
    p
}

/// A frame net sent the card. `lease`: the address net is to have -
/// None while the tunnel is down, when DHCP is not answered.
/// `most_segment`: TCP's largest segment through the tunnel.
pub fn from_net<'a>(frame: &'a mut [u8], lease: Option<&Lease>, most_segment: u16) -> FromNet<'a> {
    if frame.len() < 14 {
        return FromNet::Dropped;
    }
    let kind = u16::from_be_bytes([frame[12], frame[13]]);
    let source: Mac = frame[6..12].try_into().expect("6 bytes");
    match kind {
        ARP => {
            let p = &frame[14..];
            // A request (1) for IPv4 over Ethernet.
            if p.len() < 28 || p[0..8] != [0, 1, 8, 0, 6, 4, 0, 1] {
                return FromNet::Dropped;
            }
            let asked: [u8; 4] = p[24..28].try_into().expect("4 bytes");
            if lease.is_none_or(|lease| asked == lease.address) || asked == [0; 4] {
                return FromNet::Dropped;
            }
            let mut answer = Vec::with_capacity(28);
            answer.extend_from_slice(&[0, 1, 8, 0, 6, 4, 0, 2]);
            answer.extend_from_slice(&FAR);
            answer.extend_from_slice(&asked);
            answer.extend_from_slice(&p[8..18]);
            FromNet::Answer(ethernet(source, ARP, &answer))
        }
        IPV4 => {
            let packet = &mut frame[14..];
            let Some(read) = ip::read(packet) else { return FromNet::Dropped };
            if let (Some((68, 67)), Some(lease)) = (ip::udp_ports(&packet[..read.length]), lease) {
                let ihl = usize::from(packet[0] & 0x0f) * 4;
                // (A UDP header cut short by the IP length: dropped.)
                let Some(body) = packet.get(ihl + 8..read.length) else { return FromNet::Dropped };
                return match dhcp(body, lease) {
                    Some(answer) => FromNet::Answer(ethernet([0xff; 6], IPV4, &ipv4_udp(lease.gateway, [255; 4], 67, 68, &answer))),
                    None => FromNet::Dropped,
                };
            }
            let packet = &mut packet[..read.length];
            ip::clamp_mss(packet, most_segment);
            FromNet::Packet(packet)
        }
        _ => FromNet::Dropped,
    }
}

/// A packet out of the tunnel as net's frame (its MSS clamped).
pub fn to_net(packet: &mut [u8], most_segment: u16) -> Vec<u8> {
    ip::clamp_mss(packet, most_segment);
    let mut frame = Vec::with_capacity(14 + packet.len());
    frame.extend_from_slice(&OURS);
    frame.extend_from_slice(&FAR);
    frame.extend_from_slice(&IPV4.to_be_bytes());
    frame.extend_from_slice(packet);
    frame
}

/// A DHCP DISCOVER or REQUEST (RFC 2131): an OFFER or ACK of `lease`.
fn dhcp(message: &[u8], lease: &Lease) -> Option<Vec<u8>> {
    if message.len() < 240 || message[0] != 1 || message[236..240] != [99, 130, 83, 99] {
        return None;
    }
    let mut kind = 0;
    let mut at = 240;
    while at + 1 < message.len() && message[at] != 255 {
        if message[at] == 0 {
            at += 1;
            continue;
        }
        let length = usize::from(message[at + 1]);
        if message[at] == 53 && length == 1 {
            kind = *message.get(at + 2)?;
        }
        at += 2 + length;
    }
    let answer = match kind {
        1 => 2, // DISCOVER: OFFER
        3 => 5, // REQUEST: ACK
        _ => return None,
    };
    let mut out = vec![0u8; 240];
    out[0] = 2;
    out[1] = 1;
    out[2] = 6;
    out[4..8].copy_from_slice(&message[4..8]);
    out[10..12].copy_from_slice(&0x8000u16.to_be_bytes());
    out[16..20].copy_from_slice(&lease.address);
    out[20..24].copy_from_slice(&lease.gateway);
    out[28..44].copy_from_slice(&message[28..44]);
    out[236..240].copy_from_slice(&[99, 130, 83, 99]);
    for (option, value) in [(53u8, &[answer][..]), (54, &lease.gateway[..]), (51, &LEASE_SECONDS.to_be_bytes()[..]), (1, &lease.mask()[..])] {
        out.push(option);
        out.push(value.len() as u8);
        out.extend_from_slice(value);
    }
    out.push(255);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leases_keep_a_gateway_beside_the_address() {
        assert_eq!(Lease::new([10, 99, 0, 2], 24), Some(Lease { address: [10, 99, 0, 2], prefix: 24, gateway: [10, 99, 0, 1] }));
        assert_eq!(Lease::new([10, 99, 0, 1], 24).unwrap().gateway, [10, 99, 0, 2]);
        assert_eq!(Lease::new([10, 64, 1, 5], 32), Some(Lease { address: [10, 64, 1, 5], prefix: 30, gateway: [10, 64, 1, 6] }));
        assert_eq!(Lease::new([10, 64, 1, 6], 32).unwrap().gateway, [10, 64, 1, 5]);
        // A /32 that is a /30's number or broadcast: widened until it is a
        // host's (it was refused - a quarter of providers' addresses).
        assert_eq!(Lease::new([10, 64, 1, 4], 32), Some(Lease { address: [10, 64, 1, 4], prefix: 29, gateway: [10, 64, 1, 1] }));
        assert_eq!(Lease::new([10, 64, 1, 7], 31), Some(Lease { address: [10, 64, 1, 7], prefix: 28, gateway: [10, 64, 1, 1] }));
        assert_eq!(Lease::new([10, 64, 2, 0], 32), Some(Lease { address: [10, 64, 2, 0], prefix: 22, gateway: [10, 64, 0, 1] }));
        assert_eq!(Lease::new([0, 0, 0, 0], 32), None);
        assert_eq!(Lease::new([10, 0, 0, 1], 0), None);
        assert_eq!(Lease::new([10, 99, 0, 0], 24), None);
        assert_eq!(Lease::new([10, 99, 0, 255], 24), None);
        assert_eq!(Lease::new([1, 2, 3, 4], 33), None);
        // A whole /8: still one gateway.
        assert_eq!(Lease::new([10, 0, 0, 7], 8).unwrap().gateway, [10, 0, 0, 1]);
    }

    fn arp_request(asked: [u8; 4]) -> Vec<u8> {
        let mut frame = vec![0xff; 6];
        frame.extend_from_slice(&[0x52, 0x54, 0, 0, 0, 1]);
        frame.extend_from_slice(&ARP.to_be_bytes());
        frame.extend_from_slice(&[0, 1, 8, 0, 6, 4, 0, 1, 0x52, 0x54, 0, 0, 0, 1, 10, 99, 0, 2, 0, 0, 0, 0, 0, 0]);
        frame.extend_from_slice(&asked);
        frame
    }

    #[test]
    fn arp_is_answered_for_every_address_but_ours() {
        let lease = Lease::new([10, 99, 0, 2], 24).unwrap();
        let mut frame = arp_request([10, 99, 0, 1]);
        let FromNet::Answer(answer) = from_net(&mut frame, Some(&lease), 1380) else { panic!() };
        assert_eq!(&answer[..6], &[0x52, 0x54, 0, 0, 0, 1]);
        assert_eq!(&answer[22..28], &FAR, "the far end's MAC");
        assert_eq!(&answer[28..32], &[10, 99, 0, 1]);
        assert_eq!(&answer[38..42], &[10, 99, 0, 2], "to the asker");
        let mut own = arp_request([10, 99, 0, 2]);
        assert_eq!(from_net(&mut own, Some(&lease), 1380), FromNet::Dropped, "its own address: nobody else has it");
        let mut down = arp_request([10, 99, 0, 1]);
        assert_eq!(from_net(&mut down, None, 1380), FromNet::Dropped, "the tunnel down: nothing answered");
    }

    #[test]
    fn dhcp_gives_the_lease_with_no_router() {
        let lease = Lease::new([10, 64, 1, 5], 32).unwrap();
        let mac = [0x52, 0x54, 0, 0x12, 0x34, 0x56];
        for (kind, length) in [(1u8, 0usize), (3, 1)] {
            let mut message = [0u8; 600];
            let n = if kind == 1 { crate_dhcp::discover(&mut message, mac, 77) } else { crate_dhcp::request(&mut message, mac, 77) };
            let udp = ipv4_udp([0; 4], [255; 4], 68, 67, &message[..n]);
            let mut frame = ethernet([0xff; 6], IPV4, &udp);
            let FromNet::Answer(answer) = from_net(&mut frame, Some(&lease), 1380) else { panic!() };
            let reply = &answer[14 + 28..];
            assert_eq!(&reply[4..8], &77u32.to_be_bytes());
            assert_eq!(&reply[16..20], &[10, 64, 1, 5]);
            let options = &reply[240..];
            assert_eq!(options[..3], [53, 1, if kind == 1 { 2 } else { 5 }]);
            assert!(options.windows(6).any(|w| w == [1, 4, 255, 255, 255, 252]), "a /30");
            assert!(!options.windows(2).any(|w| w == [3, 4]), "no router");
            let _ = length;
        }
    }

    /// DHCP messages as net's client writes them (net/src/dhcp.rs), here
    /// by hand: the crate does not depend on net.
    mod crate_dhcp {
        fn header(out: &mut [u8], mac: [u8; 6], xid: u32) -> usize {
            out[..240].fill(0);
            out[0] = 1;
            out[1] = 1;
            out[2] = 6;
            out[4..8].copy_from_slice(&xid.to_be_bytes());
            out[28..34].copy_from_slice(&mac);
            out[236..240].copy_from_slice(&[99, 130, 83, 99]);
            240
        }
        pub fn discover(out: &mut [u8], mac: [u8; 6], xid: u32) -> usize {
            let at = header(out, mac, xid);
            out[at..at + 4].copy_from_slice(&[53, 1, 1, 255]);
            at + 4
        }
        pub fn request(out: &mut [u8], mac: [u8; 6], xid: u32) -> usize {
            let at = header(out, mac, xid);
            out[at..at + 4].copy_from_slice(&[53, 1, 3, 255]);
            at + 4
        }
    }

    #[test]
    fn packets_pass_and_others_drop() {
        let lease = Lease::new([10, 99, 0, 2], 24).unwrap();
        let udp = ipv4_udp([10, 99, 0, 2], [10, 98, 0, 1], 1000, 53, b"query");
        let mut frame = ethernet(FAR, IPV4, &udp);
        assert_eq!(from_net(&mut frame, Some(&lease), 1380), FromNet::Packet(&udp[..]));
        // IPv6: dropped.
        let mut six = ethernet(FAR, 0x86dd, &[0x60; 60]);
        assert_eq!(from_net(&mut six, Some(&lease), 1380), FromNet::Dropped);
        // Short or broken frames.
        for bytes in [&[][..], &[0; 13][..], &[0; 20][..]] {
            let mut frame = bytes.to_vec();
            assert_eq!(from_net(&mut frame, Some(&lease), 1380), FromNet::Dropped);
        }
        let mut back = udp.clone();
        let frame = to_net(&mut back, 1380);
        assert_eq!(&frame[..6], &OURS);
        assert_eq!(&frame[14..], &udp[..]);
    }
}
