//! DHCP's client half (K30, TheTaaJ net-2): asking the network for an
//! address (RFC 2131), as bytes. The network service sends them and
//! waits; nothing here knows of cards or clocks.
//!
//! The exchange is four messages, all UDP between port 68 (the client)
//! and 67 (the server), the client's from 0.0.0.0 to everyone, as it has
//! no address yet:
//!
//!   DISCOVER  "is there an address for this card?"
//!   OFFER     a server's answer: this one (yiaddr), from me (option 54)
//!   REQUEST   "I take that one, from that server"
//!   ACK       it is yours, with the network's mask, router and name
//!             server, for so many seconds (or NAK: start again)
//!
//! Each message is BOOTP's 236 bytes, a four-byte "magic cookie", and
//! options (a kind, a length, that many bytes). The client sets BOOTP's
//! "broadcast" flag: answers come to everyone, since a card with no
//! address could not take one sent to the address being offered.

use crate::Ipv4;

pub const CLIENT_PORT: u16 = 68;
pub const SERVER_PORT: u16 = 67;

const BOOTREQUEST: u8 = 1;
const BOOTREPLY: u8 = 2;
const ETHERNET: u8 = 1;
const BROADCAST_FLAG: u16 = 0x8000;
const COOKIE: [u8; 4] = [99, 130, 83, 99];
const FIXED: usize = 236;

// Options.
const PAD: u8 = 0;
const SUBNET_MASK: u8 = 1;
const ROUTER: u8 = 3;
const DNS: u8 = 6;
/// The network's time servers (K156).
const NTP: u8 = 42;
const REQUESTED_ADDRESS: u8 = 50;
const LEASE_TIME: u8 = 51;
const MESSAGE_TYPE: u8 = 53;
const SERVER_ID: u8 = 54;
const PARAMETERS: u8 = 55;
const END: u8 = 255;

// Message types.
const DISCOVER: u8 = 1;
const OFFER: u8 = 2;
const REQUEST: u8 = 3;
const ACK: u8 = 5;
const NAK: u8 = 6;

/// The most a message here is: what is written, and the room a reply's
/// options may take that is read.
pub const MESSAGE_MAX: usize = 576;

/// What a server gave: an address, and what the network is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lease {
    pub address: Ipv4,
    /// Leading bits of the mask (24 for 255.255.255.0).
    pub prefix: u8,
    pub router: Option<Ipv4>,
    pub dns: Option<Ipv4>,
    /// The first time server the network names (K156).
    pub ntp: Option<Ipv4>,
    pub server: Ipv4,
    /// How long it is this machine's, in seconds.
    pub seconds: u32,
}

/// A server's answer, as far as this client cares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    /// `address`, offered by `server`.
    Offer { address: Ipv4, server: Ipv4 },
    Ack(Lease),
    Nak,
}

fn header(out: &mut [u8], mac: [u8; 6], xid: u32) -> usize {
    out[..FIXED + 4].fill(0);
    out[0] = BOOTREQUEST;
    out[1] = ETHERNET;
    out[2] = 6;
    out[4..8].copy_from_slice(&xid.to_be_bytes());
    out[10..12].copy_from_slice(&BROADCAST_FLAG.to_be_bytes());
    out[28..34].copy_from_slice(&mac);
    out[FIXED..FIXED + 4].copy_from_slice(&COOKIE);
    FIXED + 4
}

/// Appends option `kind` with `value`.
fn option(out: &mut [u8], at: usize, kind: u8, value: &[u8]) -> usize {
    out[at] = kind;
    out[at + 1] = value.len() as u8;
    out[at + 2..at + 2 + value.len()].copy_from_slice(value);
    at + 2 + value.len()
}

/// Ends the options, and pads to 300 bytes, which some servers want.
fn end(out: &mut [u8], at: usize) -> usize {
    out[at] = END;
    let length = (at + 1).max(300);
    out[at + 1..length].fill(PAD);
    length
}

/// A DISCOVER from the card `mac`: its length in `out` (at least
/// MESSAGE_MAX bytes).
pub fn discover(out: &mut [u8], mac: [u8; 6], xid: u32) -> usize {
    let at = header(out, mac, xid);
    let at = option(out, at, MESSAGE_TYPE, &[DISCOVER]);
    let at = option(out, at, PARAMETERS, &[SUBNET_MASK, ROUTER, DNS, NTP, LEASE_TIME]);
    end(out, at)
}

/// A REQUEST taking `address` from `server`.
pub fn request(out: &mut [u8], mac: [u8; 6], xid: u32, address: Ipv4, server: Ipv4) -> usize {
    let at = header(out, mac, xid);
    let at = option(out, at, MESSAGE_TYPE, &[REQUEST]);
    let at = option(out, at, REQUESTED_ADDRESS, &address.0);
    let at = option(out, at, SERVER_ID, &server.0);
    let at = option(out, at, PARAMETERS, &[SUBNET_MASK, ROUTER, DNS, NTP, LEASE_TIME]);
    end(out, at)
}

/// A server's message, if it is a reply to this card's `xid`.
pub fn parse(data: &[u8], mac: [u8; 6], xid: u32) -> Option<Reply> {
    if data.len() < FIXED + 4 || data[0] != BOOTREPLY || data[4..8] != xid.to_be_bytes() || data[28..34] != mac || data[FIXED..FIXED + 4] != COOKIE {
        return None;
    }
    let address = Ipv4([data[16], data[17], data[18], data[19]]);
    let (mut kind, mut mask, mut router, mut dns, mut ntp, mut server, mut seconds) = (None, None, None, None, None, None, 0u32);
    let four = |value: &[u8]| value.get(..4).map(|v| Ipv4([v[0], v[1], v[2], v[3]]));
    let mut at = FIXED + 4;
    while at < data.len() {
        match data[at] {
            PAD => at += 1,
            END => break,
            code => {
                let length = usize::from(*data.get(at + 1)?);
                let value = data.get(at + 2..at + 2 + length)?;
                match code {
                    MESSAGE_TYPE => kind = value.first().copied(),
                    SUBNET_MASK => mask = four(value),
                    ROUTER => router = four(value),
                    DNS => dns = four(value),
                    NTP => ntp = four(value),
                    SERVER_ID => server = four(value),
                    LEASE_TIME => seconds = value.get(..4).map_or(0, |v| u32::from_be_bytes([v[0], v[1], v[2], v[3]])),
                    _ => {}
                }
                at += 2 + length;
            }
        }
    }
    match kind? {
        OFFER => Some(Reply::Offer { address, server: server? }),
        ACK => {
            // A mask is leading ones; anything else is not one.
            let mask = u32::from_be_bytes(mask.unwrap_or(Ipv4([255, 255, 255, 0])).0);
            let prefix = mask.leading_ones() as u8;
            if mask.checked_shl(u32::from(prefix)).unwrap_or(0) != 0 {
                return None;
            }
            Some(Reply::Ack(Lease { address, prefix, router, dns, ntp, server: server?, seconds }))
        }
        NAK => Some(Reply::Nak),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    const MAC: [u8; 6] = [0x52, 0x54, 0, 0x12, 0x34, 0x56];
    const SERVER: Ipv4 = Ipv4([10, 0, 2, 2]);

    /// A server's reply, as QEMU's sends it.
    fn reply(kind: u8, xid: u32, options: &[(u8, &[u8])]) -> Vec<u8> {
        let mut data = alloc::vec![0u8; FIXED + 4];
        data[0] = BOOTREPLY;
        data[1] = ETHERNET;
        data[2] = 6;
        data[4..8].copy_from_slice(&xid.to_be_bytes());
        data[16..20].copy_from_slice(&[10, 0, 2, 15]);
        data[28..34].copy_from_slice(&MAC);
        data[FIXED..].copy_from_slice(&COOKIE);
        data.extend([MESSAGE_TYPE, 1, kind]);
        for (code, value) in options {
            data.push(*code);
            data.push(value.len() as u8);
            data.extend_from_slice(value);
        }
        data.push(END);
        data
    }

    #[test]
    fn the_questions_are_bootp_with_the_options() {
        let mut out = [0u8; MESSAGE_MAX];
        let n = discover(&mut out, MAC, 0x1234_5678);
        assert_eq!(n, 300);
        assert_eq!(&out[..4], &[BOOTREQUEST, ETHERNET, 6, 0]);
        assert_eq!(&out[4..8], &[0x12, 0x34, 0x56, 0x78]);
        assert_eq!(&out[10..12], &[0x80, 0], "answers to everyone");
        assert_eq!(&out[28..34], &MAC);
        assert_eq!(&out[FIXED..FIXED + 7], &[99, 130, 83, 99, MESSAGE_TYPE, 1, DISCOVER]);
        let n = request(&mut out, MAC, 7, Ipv4([10, 0, 2, 15]), SERVER);
        let options = &out[FIXED + 4..n];
        assert_eq!(&options[..3], &[MESSAGE_TYPE, 1, REQUEST]);
        assert_eq!(&options[3..9], &[REQUESTED_ADDRESS, 4, 10, 0, 2, 15]);
        assert_eq!(&options[9..15], &[SERVER_ID, 4, 10, 0, 2, 2]);
    }

    #[test]
    fn an_offer_and_an_ack_are_read() {
        let offer = reply(OFFER, 9, &[(SERVER_ID, &[10, 0, 2, 2])]);
        assert_eq!(parse(&offer, MAC, 9), Some(Reply::Offer { address: Ipv4([10, 0, 2, 15]), server: SERVER }));
        assert_eq!(parse(&offer, MAC, 10), None, "another exchange's");
        assert_eq!(parse(&offer, [0; 6], 9), None, "another card's");
        let ack = reply(ACK, 9, &[(SUBNET_MASK, &[255, 255, 255, 0]), (ROUTER, &[10, 0, 2, 2]), (DNS, &[10, 0, 2, 3]), (LEASE_TIME, &[0, 1, 0x51, 0x80]), (SERVER_ID, &[10, 0, 2, 2])]);
        assert_eq!(
            parse(&ack, MAC, 9),
            Some(Reply::Ack(Lease { address: Ipv4([10, 0, 2, 15]), prefix: 24, router: Some(SERVER), dns: Some(Ipv4([10, 0, 2, 3])), ntp: None, server: SERVER, seconds: 86400 }))
        );
        assert_eq!(parse(&reply(NAK, 9, &[]), MAC, 9), Some(Reply::Nak));
        let bad_mask = reply(ACK, 9, &[(SUBNET_MASK, &[255, 0, 255, 0]), (SERVER_ID, &[10, 0, 2, 2])]);
        assert_eq!(parse(&bad_mask, MAC, 9), None, "a mask that is not one");
        // An option that says it runs past the end: not read.
        let mut cut = ack.clone();
        cut.truncate(FIXED + 4 + 3 + 2);
        assert_eq!(parse(&cut, MAC, 9), None);
    }
}
