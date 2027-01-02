//! The network protocols, as arithmetic on bytes.
//!
//! Nothing here touches a card, a clock or a channel. `wire` reads and
//! writes the headers of each protocol; `stack` is what a machine on a
//! network does with them - answers "who has this address?", answers
//! pings, finds out which card a packet must go to. It is handed
//! frames and the time, and hands back frames to send and what
//! arrived for the programs above. So all of it runs in a host test,
//! and the service that owns the card (`user/src/bin/net.rs`) is only
//! the plumbing around it.
//!
//! The layers, outermost first - each is the payload of the one before:
//!
//!   Ethernet   from one card to another on the same wire
//!     ARP        "who has address 10.0.2.2?" - "I, card 52:55:..."
//!     IPv4       from one machine to another, across networks
//!       ICMP       the network's own messages: ping, "nobody there"
//!     IPv6       the same, with addresses of 16 bytes (K36)
//!       ICMPv6     ping and errors, and Neighbour Discovery: ARP's
//!                  work, and the router saying which network this is
//!       UDP        from one program to another: a port number each
//!       TCP        a connection: bytes that arrive, in order, or are
//!                  sent again (`tcp`)
//!         HTTP       a request for a page, and its answer (`http`)

#![cfg_attr(not(test), no_std)]

extern crate alloc;

// settings-net-1: an interface's address by hand or DHCP's, on trial;
// and the Settings app's Network page as text.
pub mod addressing;
pub mod checksum;
pub mod dhcp;
pub mod dns;
// K305 (firewall-1): the stateful firewall, judged inside the stack.
pub mod firewall;
pub mod gro;
pub mod hosts;
pub mod hotplug;
pub mod kept;
pub mod ntp;
pub mod page;
pub mod ports;
pub mod siphash;
pub mod toeplitz;
pub mod http;
pub mod stack;
pub mod sync;
// K203 step 3 (k203-threads-1): the stack with a shard served by
// another `Stack` does what the whole one does, frame for frame; and
// served on threads, it carries every byte and leaves nothing behind.
#[cfg(test)]
mod threads_check;
pub mod tcp;

pub mod wire;

/// A card's address.
pub type Mac = [u8; 6];

/// Multicast DNS's port (RFC 6762 3): only the mDNS socket has it
/// (mdns-1, `Stack::set_mdns`).
pub const MDNS_PORT: u16 = 5353;

/// The card address that means every card on the wire.
pub const EVERYONE: Mac = [0xFF; 6];

/// A machine's address: four bytes, written "10.0.2.15".
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct Ipv4(pub [u8; 4]);

impl Ipv4 {
    /// Not an address: "I have none yet", or "any".
    pub const NONE: Ipv4 = Ipv4([0; 4]);
    /// Every machine on this wire.
    pub const BROADCAST: Ipv4 = Ipv4([255; 4]);
    /// 224.0.0.251: Multicast DNS's group (RFC 6762 3), mdns-1.
    pub const MDNS: Ipv4 = Ipv4([224, 0, 0, 251]);

    /// From text: four numbers, 0 to 255, with dots between.
    pub fn parse(text: &str) -> Option<Ipv4> {
        let mut bytes = [0u8; 4];
        let mut parts = text.split('.');
        for byte in &mut bytes {
            let part = parts.next()?;
            // (`u8::from_str` would take "+1": only digits are an address.)
            if part.is_empty() || part.len() > 3 || !part.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            *byte = part.parse().ok()?;
        }
        parts.next().is_none().then_some(Ipv4(bytes))
    }

    pub fn to_u32(self) -> u32 {
        u32::from_be_bytes(self.0)
    }

    /// 224.0.0.0/4 (RFC 5771).
    pub fn is_multicast(self) -> bool {
        self.0[0] & 0xF0 == 224
    }

    /// The card address a packet to this multicast address goes to:
    /// 01:00:5e and its low 23 bits (RFC 1112 6.4).
    pub fn multicast_mac(self) -> Mac {
        [0x01, 0x00, 0x5E, self.0[1] & 0x7F, self.0[2], self.0[3]]
    }

    pub fn from_u32(value: u32) -> Ipv4 {
        Ipv4(value.to_be_bytes())
    }

    /// The bits that name the network, for a prefix of `prefix` bits:
    /// 24 gives 255.255.255.0.
    pub fn mask(prefix: u8) -> u32 {
        match prefix {
            0 => 0,
            1..=31 => !0u32 << (32 - prefix),
            _ => !0,
        }
    }

    /// Whether `other` is on the same network as this address - can be
    /// reached on the wire itself, without a router.
    pub fn same_network(self, other: Ipv4, prefix: u8) -> bool {
        (self.to_u32() ^ other.to_u32()) & Ipv4::mask(prefix) == 0
    }

    /// The address that means every machine on this address's network.
    pub fn network_broadcast(self, prefix: u8) -> Ipv4 {
        Ipv4::from_u32(self.to_u32() | !Ipv4::mask(prefix))
    }
}

impl core::fmt::Display for Ipv4 {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        let [a, b, c, d] = self.0;
        write!(f, "{a}.{b}.{c}.{d}")
    }
}

/// A machine's IPv6 address (K36): sixteen bytes, written as eight
/// groups of four hex digits, "fe80::5054:ff:fe12:3456" - "::" for the
/// longest run of zero groups.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct Ipv6(pub [u8; 16]);

impl Ipv6 {
    /// "::": no address yet (the source of a packet sent while finding
    /// out whether an address is taken), or "any".
    pub const UNSPECIFIED: Ipv6 = Ipv6([0; 16]);
    /// "::1", this machine.
    pub const LOOPBACK: Ipv6 = Ipv6([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
    /// ff02::1: every machine on this wire.
    pub const ALL_NODES: Ipv6 = Ipv6([0xFF, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
    /// ff02::fb: Multicast DNS's group (RFC 6762 3), mdns-1.
    pub const MDNS: Ipv6 = Ipv6([0xFF, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFB]);
    /// ff02::2: every router on this wire.
    pub const ALL_ROUTERS: Ipv6 = Ipv6([0xFF, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2]);

    pub fn groups(self) -> [u16; 8] {
        core::array::from_fn(|i| u16::from_be_bytes([self.0[2 * i], self.0[2 * i + 1]]))
    }

    pub fn from_groups(groups: [u16; 8]) -> Ipv6 {
        let mut bytes = [0u8; 16];
        for (i, group) in groups.iter().enumerate() {
            bytes[2 * i..2 * i + 2].copy_from_slice(&group.to_be_bytes());
        }
        Ipv6(bytes)
    }

    /// From text (RFC 4291 2.2): eight groups of one to four hex digits
    /// with colons between, "::" once at most for one or more groups
    /// of zeros, and the last two groups may be an IPv4 address
    /// ("::ffff:10.0.2.15"). No zone ("%eth0").
    pub fn parse(text: &str) -> Option<Ipv6> {
        if text.is_empty() || text.len() > 45 {
            return None;
        }
        let (head, tail) = match text.find("::") {
            Some(at) => (&text[..at], Some(&text[at + 2..])),
            None => (text, None),
        };
        if tail.is_some_and(|tail| tail.contains("::")) {
            return None;
        }
        // Each side's groups; an IPv4 address only at the very end.
        fn side(text: &str, last: bool, groups: &mut [u16; 8], count: &mut usize) -> Option<()> {
            if text.is_empty() {
                return Some(());
            }
            let parts: alloc::vec::Vec<&str> = text.split(':').collect();
            for (i, part) in parts.iter().enumerate() {
                if last && i == parts.len() - 1 && part.contains('.') {
                    let v4 = Ipv4::parse(part)?;
                    if *count + 2 > 8 {
                        return None;
                    }
                    groups[*count] = u16::from_be_bytes([v4.0[0], v4.0[1]]);
                    groups[*count + 1] = u16::from_be_bytes([v4.0[2], v4.0[3]]);
                    *count += 2;
                    continue;
                }
                if part.is_empty() || part.len() > 4 || !part.bytes().all(|c| c.is_ascii_hexdigit()) || *count == 8 {
                    return None;
                }
                groups[*count] = u16::from_str_radix(part, 16).ok()?;
                *count += 1;
            }
            Some(())
        }
        let mut front = [0u16; 8];
        let mut back = [0u16; 8];
        let (mut nf, mut nb) = (0, 0);
        side(head, tail.is_none(), &mut front, &mut nf)?;
        match tail {
            None => (nf == 8).then(|| Ipv6::from_groups(front)),
            Some(tail) => {
                side(tail, true, &mut back, &mut nb)?;
                // "::" stands for one group at least.
                if nf + nb > 7 {
                    return None;
                }
                let mut groups = [0u16; 8];
                groups[..nf].copy_from_slice(&front[..nf]);
                groups[8 - nb..].copy_from_slice(&back[..nb]);
                Some(Ipv6::from_groups(groups))
            }
        }
    }

    pub fn is_unspecified(self) -> bool {
        self == Ipv6::UNSPECIFIED
    }

    pub fn is_loopback(self) -> bool {
        self == Ipv6::LOOPBACK
    }

    /// ff00::/8.
    pub fn is_multicast(self) -> bool {
        self.0[0] == 0xFF
    }

    /// fe80::/10: an address that means something on one wire only.
    pub fn is_link_local(self) -> bool {
        self.0[0] == 0xFE && self.0[1] & 0xC0 == 0x80
    }

    /// The IPv4 address in "::ffff:a.b.c.d", the form a program's IPv6
    /// socket sees an IPv4 machine's address in.
    pub fn to_ipv4_mapped(self) -> Option<Ipv4> {
        (self.0[..10] == [0; 10] && self.0[10..12] == [0xFF, 0xFF]).then(|| Ipv4([self.0[12], self.0[13], self.0[14], self.0[15]]))
    }

    pub fn ipv4_mapped(v4: Ipv4) -> Ipv6 {
        let mut bytes = [0u8; 16];
        bytes[10] = 0xFF;
        bytes[11] = 0xFF;
        bytes[12..].copy_from_slice(&v4.0);
        Ipv6(bytes)
    }

    /// The last 64 bits made from a card's address (EUI-64, RFC 4291
    /// appendix A): ff:fe in its middle, and the bit that says "this
    /// address is the maker's" turned over.
    pub fn interface_id(mac: Mac) -> [u8; 8] {
        [mac[0] ^ 0x02, mac[1], mac[2], 0xFF, 0xFE, mac[3], mac[4], mac[5]]
    }

    /// The first `64` bits of `prefix`, and the card's interface id.
    pub fn from_prefix(prefix: Ipv6, mac: Mac) -> Ipv6 {
        let mut bytes = prefix.0;
        bytes[8..].copy_from_slice(&Ipv6::interface_id(mac));
        Ipv6(bytes)
    }

    /// fe80:: and the card's interface id: the address every IPv6 card
    /// has on its wire, before any router speaks.
    pub fn link_local(mac: Mac) -> Ipv6 {
        let mut prefix = [0u8; 16];
        prefix[0] = 0xFE;
        prefix[1] = 0x80;
        Ipv6::from_prefix(Ipv6(prefix), mac)
    }

    /// ff02::1:ffXX:XXXX, with this address's last three bytes: where
    /// "who has this address?" is asked (RFC 4291 2.7.1), so that only
    /// the few machines whose addresses end the same are woken.
    pub fn solicited_node(self) -> Ipv6 {
        let mut bytes = [0xFF, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0xFF, 0, 0, 0];
        bytes[13..].copy_from_slice(&self.0[13..]);
        Ipv6(bytes)
    }

    /// The card address a packet to this multicast address goes to:
    /// 33:33 and its last four bytes (RFC 2464 7).
    pub fn multicast_mac(self) -> Mac {
        [0x33, 0x33, self.0[12], self.0[13], self.0[14], self.0[15]]
    }

    /// Whether the first `prefix` bits of the two are the same.
    pub fn same_network(self, other: Ipv6, prefix: u8) -> bool {
        let prefix = usize::from(prefix.min(128));
        let whole = prefix / 8;
        if self.0[..whole] != other.0[..whole] {
            return false;
        }
        let bits = prefix % 8;
        bits == 0 || (self.0[whole] ^ other.0[whole]) & (0xFF << (8 - bits)) == 0
    }
}

impl core::fmt::Display for Ipv6 {
    /// RFC 5952: lower case, no leading zeros, the longest run of two or
    /// more zero groups as "::" (the first, if two are as long), and an
    /// IPv4-mapped address with its IPv4 part as such.
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        if let Some(v4) = self.to_ipv4_mapped() {
            return write!(f, "::ffff:{v4}");
        }
        let groups = self.groups();
        let (mut best, mut best_length) = (8, 0);
        let mut i = 0;
        while i < 8 {
            if groups[i] == 0 {
                let start = i;
                while i < 8 && groups[i] == 0 {
                    i += 1;
                }
                if i - start > best_length {
                    (best, best_length) = (start, i - start);
                }
            } else {
                i += 1;
            }
        }
        if best_length < 2 {
            best = 8;
        }
        let mut i = 0;
        while i < 8 {
            if i == best {
                write!(f, "::")?;
                i += best_length;
                continue;
            }
            if i != 0 && i != best + best_length {
                write!(f, ":")?;
            }
            write!(f, "{:x}", groups[i])?;
            i += 1;
        }
        Ok(())
    }
}

/// An address of either kind: what a socket, a connection or a ping
/// is to or from.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Ip {
    V4(Ipv4),
    V6(Ipv6),
}

impl Ip {
    /// As text: an IPv6 address if it has a colon, else IPv4.
    pub fn parse(text: &str) -> Option<Ip> {
        if text.contains(':') {
            Ipv6::parse(text).map(Ip::V6)
        } else {
            Ipv4::parse(text).map(Ip::V4)
        }
    }

    /// In the sixteen bytes an IPv6 socket speaks: an IPv4 address as
    /// "::ffff:a.b.c.d".
    pub fn to_ipv6(self) -> Ipv6 {
        match self {
            Ip::V4(v4) => Ipv6::ipv4_mapped(v4),
            Ip::V6(v6) => v6,
        }
    }

    /// From an IPv6 socket's sixteen bytes: "::ffff:a.b.c.d" is IPv4.
    pub fn from_ipv6(v6: Ipv6) -> Ip {
        v6.to_ipv4_mapped().map_or(Ip::V6(v6), Ip::V4)
    }

    pub fn is_unspecified(self) -> bool {
        match self {
            Ip::V4(v4) => v4 == Ipv4::NONE,
            Ip::V6(v6) => v6.is_unspecified(),
        }
    }
}

impl From<Ipv4> for Ip {
    fn from(v4: Ipv4) -> Ip {
        Ip::V4(v4)
    }
}

impl From<Ipv6> for Ip {
    fn from(v6: Ipv6) -> Ip {
        Ip::V6(v6)
    }
}

impl core::fmt::Display for Ip {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        match self {
            Ip::V4(v4) => v4.fmt(f),
            Ip::V6(v6) => v6.fmt(f),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ipv6_address_is_read_in_every_form_rfc_4291_allows() {
        let full = Ipv6::from_groups([0x2001, 0xdb8, 0, 0, 8, 0x800, 0x200c, 0x417a]);
        for text in ["2001:DB8:0:0:8:800:200C:417A", "2001:db8::8:800:200c:417a", "2001:0db8:0000:0000:0008:0800:200c:417a"] {
            assert_eq!(Ipv6::parse(text), Some(full), "{text}");
        }
        assert_eq!(Ipv6::parse("::"), Some(Ipv6::UNSPECIFIED));
        assert_eq!(Ipv6::parse("::1"), Some(Ipv6::LOOPBACK));
        assert_eq!(Ipv6::parse("ff02::1"), Some(Ipv6::ALL_NODES));
        assert_eq!(Ipv6::parse("1::"), Some(Ipv6::from_groups([1, 0, 0, 0, 0, 0, 0, 0])));
        assert_eq!(Ipv6::parse("::ffff:10.0.2.15"), Some(Ipv6::ipv4_mapped(Ipv4([10, 0, 2, 15]))));
        assert_eq!(Ipv6::parse("1:2:3:4:5:6:1.2.3.4"), Some(Ipv6::from_groups([1, 2, 3, 4, 5, 6, 0x102, 0x304])));
        assert_eq!(Ipv6::parse("1:2:3:4:5:6:7::"), Some(Ipv6::from_groups([1, 2, 3, 4, 5, 6, 7, 0])));
        for wrong in [
            "", ":", ":::", "1:2:3:4:5:6:7", "1:2:3:4:5:6:7:8:9", "1::2::3", "12345::", "g::", "1:2:3:4:5:6:7:8::", "::1:2:3:4:5:6:7:8",
            "1.2.3.4::", "::1.2.3", ":1::", "1::2:", "fe80::1%eth0", " ::1", "1:2:3:4:5:6:7:1.2.3.4",
        ] {
            assert_eq!(Ipv6::parse(wrong), None, "{wrong:?}");
        }
    }

    #[test]
    fn an_ipv6_address_is_written_as_rfc_5952_says() {
        for (text, written) in [
            ("2001:db8:0:0:8:800:200c:417a", "2001:db8::8:800:200c:417a"),
            ("2001:db8:0:1:1:1:1:1", "2001:db8:0:1:1:1:1:1"),
            ("2001:0:0:1:0:0:0:1", "2001:0:0:1::1"),
            ("2001:db8:0:0:1:0:0:1", "2001:db8::1:0:0:1"),
            ("0:0:0:0:0:0:0:0", "::"),
            ("0:0:0:0:0:0:0:1", "::1"),
            ("1:0:0:0:0:0:0:0", "1::"),
            ("FE80::0204:61FF:FE9D:F156", "fe80::204:61ff:fe9d:f156"),
            ("::ffff:10.0.2.15", "::ffff:10.0.2.15"),
        ] {
            assert_eq!(Ipv6::parse(text).map(|a| format!("{a}")).as_deref(), Some(written), "{text}");
        }
    }

    #[test]
    fn a_card_gives_its_link_local_address_and_its_groups() {
        let mac = [0x52, 0x54, 0x00, 0x12, 0x34, 0x56];
        let own = Ipv6::link_local(mac);
        assert_eq!(format!("{own}"), "fe80::5054:ff:fe12:3456");
        assert!(own.is_link_local() && !own.is_multicast());
        assert_eq!(format!("{}", own.solicited_node()), "ff02::1:ff12:3456");
        assert_eq!(own.solicited_node().multicast_mac(), [0x33, 0x33, 0xFF, 0x12, 0x34, 0x56]);
        assert_eq!(Ipv6::ALL_NODES.multicast_mac(), [0x33, 0x33, 0, 0, 0, 1]);
        let global = Ipv6::from_prefix(Ipv6::parse("fec0::").unwrap(), mac);
        assert_eq!(format!("{global}"), "fec0::5054:ff:fe12:3456");
        assert!(global.same_network(Ipv6::parse("fec0::2").unwrap(), 64));
        assert!(!global.same_network(Ipv6::parse("fec0:0:0:1::2").unwrap(), 64));
        assert!(global.same_network(Ipv6::parse("fec1::").unwrap(), 15));
        assert!(!global.same_network(Ipv6::parse("fec1::").unwrap(), 16));
        assert!(global.same_network(Ipv6::LOOPBACK, 0));
    }

    #[test]
    fn either_kind_of_address() {
        assert_eq!(Ip::parse("10.0.2.15"), Some(Ip::V4(Ipv4([10, 0, 2, 15]))));
        assert_eq!(Ip::parse("fec0::2"), Some(Ip::V6(Ipv6::from_groups([0xfec0, 0, 0, 0, 0, 0, 0, 2]))));
        assert_eq!(Ip::parse("10.0.2"), None);
        let v4 = Ip::V4(Ipv4([10, 0, 2, 2]));
        assert_eq!(Ip::from_ipv6(v4.to_ipv6()), v4, "an IPv4 address through an IPv6 socket and back");
        assert_eq!(format!("{}", v4.to_ipv6()), "::ffff:10.0.2.2");
        assert_eq!(format!("{}", Ip::V6(Ipv6::LOOPBACK)), "::1");
    }

    #[test]
    fn an_address_is_four_numbers_with_dots() {
        assert_eq!(Ipv4::parse("10.0.2.15"), Some(Ipv4([10, 0, 2, 15])));
        assert_eq!(Ipv4::parse("255.255.255.255"), Some(Ipv4::BROADCAST));
        assert_eq!(Ipv4::parse("0.0.0.0"), Some(Ipv4::NONE));
        for wrong in ["", "10.0.2", "10.0.2.15.1", "10.0.2.256", "10..2.15", "10.0.2.+5", "a.b.c.d", "10.0.2.15 ", "1000.0.0.1", ".1.2.3"] {
            assert_eq!(Ipv4::parse(wrong), None, "{wrong:?}");
        }
        assert_eq!(format!("{}", Ipv4([192, 168, 1, 20])), "192.168.1.20");
    }

    #[test]
    fn a_prefix_says_which_addresses_are_neighbours() {
        let ours = Ipv4([10, 0, 2, 15]);
        assert!(ours.same_network(Ipv4([10, 0, 2, 2]), 24));
        assert!(!ours.same_network(Ipv4([10, 0, 3, 2]), 24));
        assert!(ours.same_network(Ipv4([10, 0, 3, 2]), 16));
        assert!(ours.same_network(Ipv4([8, 8, 8, 8]), 0));
        assert!(!ours.same_network(Ipv4([10, 0, 2, 14]), 32));
        assert_eq!(ours.network_broadcast(24), Ipv4([10, 0, 2, 255]));
        assert_eq!(ours.network_broadcast(20), Ipv4([10, 0, 15, 255]));
        assert_eq!(Ipv4::mask(24), 0xFFFF_FF00);
    }
}
