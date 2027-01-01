//! Cryptokey routing (the whitepaper's 2): which peer an address belongs
//! to - for a packet to send, its destination; for a packet received, its
//! source must be the sender's. Longest prefix wins. A network belongs to
//! one peer only: adding it for another moves it (as `wg set` does), and
//! a network is kept masked to its prefix (192.95.5.65/27 is
//! 192.95.5.64/27), as Linux keeps it.
//!
//! A list, longest prefix first, not Linux's trie: a tunnel has a few
//! networks (the config parser allows ALLOWED_MAX), and a scan of them is
//! plain to check. Checked with Linux's own self-test cases and against a
//! naive table on random networks.

use alloc::vec::Vec;

/// An address of either family.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Address {
    V4([u8; 4]),
    V6([u8; 16]),
}

impl Address {
    /// Bits in the family's addresses.
    pub fn bits(&self) -> u8 {
        match self {
            Address::V4(_) => 32,
            Address::V6(_) => 128,
        }
    }

    fn value(&self) -> u128 {
        match self {
            Address::V4(a) => u128::from(u32::from_be_bytes(*a)),
            Address::V6(a) => u128::from_be_bytes(*a),
        }
    }

    fn masked(&self, prefix: u8) -> Address {
        let bits = self.bits();
        let keep = if prefix == 0 { 0 } else { (!0u128) << (128 - u32::from(prefix)) >> (128 - u32::from(bits)) };
        let value = self.value() & keep;
        match self {
            Address::V4(_) => Address::V4((value as u32).to_be_bytes()),
            Address::V6(_) => Address::V6(value.to_be_bytes()),
        }
    }

    fn same_family(&self, other: &Address) -> bool {
        self.bits() == other.bits()
    }
}

/// A network: an address masked to `prefix` bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Network {
    pub address: Address,
    pub prefix: u8,
}

impl Network {
    /// `address`/`prefix`, masked; None if the prefix is longer than the
    /// family's addresses.
    pub fn new(address: Address, prefix: u8) -> Option<Network> {
        (prefix <= address.bits()).then(|| Network { address: address.masked(prefix), prefix })
    }

    pub fn contains(&self, address: &Address) -> bool {
        self.address.same_family(address) && address.masked(self.prefix) == self.address
    }
}

/// Networks and whose each is.
pub struct AllowedIps<T> {
    /// Longest prefix first; within a prefix, in the order added.
    entries: Vec<(Network, T)>,
}

impl<T> Default for AllowedIps<T> {
    fn default() -> Self {
        AllowedIps { entries: Vec::new() }
    }
}

impl<T: Copy + PartialEq> AllowedIps<T> {
    pub fn new() -> Self {
        AllowedIps::default()
    }

    /// `network` is `owner`'s from now on - whoever's it was.
    pub fn insert(&mut self, network: Network, owner: T) {
        if let Some(entry) = self.entries.iter_mut().find(|(there, _)| *there == network) {
            entry.1 = owner;
            return;
        }
        let at = self.entries.iter().position(|(there, _)| there.prefix < network.prefix).unwrap_or(self.entries.len());
        self.entries.insert(at, (network, owner));
    }

    /// Whose `address` is, if anyone's.
    pub fn lookup(&self, address: &Address) -> Option<T> {
        self.entries.iter().find(|(network, _)| network.contains(address)).map(|(_, owner)| *owner)
    }

    /// Every network of `owner`'s taken away.
    pub fn remove_owner(&mut self, owner: T) {
        self.entries.retain(|(_, there)| *there != owner);
    }

    /// `owner`'s networks.
    pub fn of(&self, owner: T) -> impl Iterator<Item = Network> + '_ {
        self.entries.iter().filter(move |(_, there)| *there == owner).map(|(network, _)| *network)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v4(a: u8, b: u8, c: u8, d: u8) -> Address {
        Address::V4([a, b, c, d])
    }

    fn v6(a: u32, b: u32, c: u32, d: u32) -> Address {
        let mut bytes = [0u8; 16];
        for (n, word) in [a, b, c, d].iter().enumerate() {
            bytes[n * 4..n * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        Address::V6(bytes)
    }

    /// Linux's allowedips self-test (drivers/net/wireguard/selftest/
    /// allowedips.c, v6.6, `wg_allowedips_selftest`): the same inserts in
    /// the same order, the same lookups and answers - peers a to h as
    /// the characters 'a' to 'h'.
    #[test]
    fn linux_allowedips_selftest() {
        let mut t = AllowedIps::new();
        let insert = |t: &mut AllowedIps<char>, peer: char, address: Address, prefix: u8| t.insert(Network::new(address, prefix).unwrap(), peer);
        insert(&mut t, 'a', v4(192, 168, 4, 0), 24);
        insert(&mut t, 'b', v4(192, 168, 4, 4), 32);
        insert(&mut t, 'c', v4(192, 168, 0, 0), 16);
        insert(&mut t, 'd', v4(192, 95, 5, 64), 27);
        // Replaces the previous entry, and masking is required.
        insert(&mut t, 'c', v4(192, 95, 5, 65), 27);
        insert(&mut t, 'd', v6(0x26075300, 0x60006b00, 0, 0xc05f0543), 128);
        insert(&mut t, 'c', v6(0x26075300, 0x60006b00, 0, 0), 64);
        insert(&mut t, 'e', v4(0, 0, 0, 0), 0);
        insert(&mut t, 'e', v6(0, 0, 0, 0), 0);
        // Replaces the previous entry.
        insert(&mut t, 'f', v6(0, 0, 0, 0), 0);
        insert(&mut t, 'g', v6(0x24046800, 0, 0, 0), 32);
        // Masking is required.
        insert(&mut t, 'h', v6(0x24046800, 0x40040800, 0xdeadbeef, 0xdeadbeef), 64);
        insert(&mut t, 'a', v6(0x24046800, 0x40040800, 0xdeadbeef, 0xdeadbeef), 128);
        insert(&mut t, 'c', v6(0x24446800, 0x40e40800, 0xdeaebeef, 0xdefbeef), 128);
        insert(&mut t, 'b', v6(0x24446800, 0xf0e40800, 0xeeaebeef, 0), 98);
        insert(&mut t, 'g', v4(64, 15, 112, 0), 20);
        // Masking is required.
        insert(&mut t, 'h', v4(64, 15, 123, 211), 25);
        insert(&mut t, 'a', v4(10, 0, 0, 0), 25);
        insert(&mut t, 'b', v4(10, 0, 0, 128), 25);
        insert(&mut t, 'a', v4(10, 1, 0, 0), 30);
        insert(&mut t, 'b', v4(10, 1, 0, 4), 30);
        insert(&mut t, 'c', v4(10, 1, 0, 8), 29);
        insert(&mut t, 'd', v4(10, 1, 0, 16), 29);

        let tests: [(char, Address); 28] = [
            ('a', v4(192, 168, 4, 20)),
            ('a', v4(192, 168, 4, 0)),
            ('b', v4(192, 168, 4, 4)),
            ('c', v4(192, 168, 200, 182)),
            ('c', v4(192, 95, 5, 68)),
            ('e', v4(192, 95, 5, 96)),
            ('d', v6(0x26075300, 0x60006b00, 0, 0xc05f0543)),
            ('c', v6(0x26075300, 0x60006b00, 0, 0xc02e01ee)),
            ('f', v6(0x26075300, 0x60006b01, 0, 0)),
            ('g', v6(0x24046800, 0x40040806, 0, 0x1006)),
            ('g', v6(0x24046800, 0x40040806, 0x1234, 0x5678)),
            ('f', v6(0x240467ff, 0x40040806, 0x1234, 0x5678)),
            ('f', v6(0x24046801, 0x40040806, 0x1234, 0x5678)),
            ('h', v6(0x24046800, 0x40040800, 0x1234, 0x5678)),
            ('h', v6(0x24046800, 0x40040800, 0, 0)),
            ('h', v6(0x24046800, 0x40040800, 0x10101010, 0x10101010)),
            ('a', v6(0x24046800, 0x40040800, 0xdeadbeef, 0xdeadbeef)),
            ('g', v4(64, 15, 116, 26)),
            ('g', v4(64, 15, 127, 3)),
            ('g', v4(64, 15, 123, 1)),
            ('h', v4(64, 15, 123, 128)),
            ('h', v4(64, 15, 123, 129)),
            ('a', v4(10, 0, 0, 52)),
            ('b', v4(10, 0, 0, 220)),
            ('a', v4(10, 1, 0, 2)),
            ('b', v4(10, 1, 0, 6)),
            ('c', v4(10, 1, 0, 10)),
            ('d', v4(10, 1, 0, 20)),
        ];
        for (peer, address) in tests {
            assert_eq!(t.lookup(&address), Some(peer), "{address:?}");
        }

        for first in [1, 64, 128, 192, 255] {
            insert(&mut t, 'a', v4(first, 0, 0, 0), 32);
        }
        t.remove_owner('a');
        for first in [1, 64, 128, 192, 255] {
            assert_ne!(t.lookup(&v4(first, 0, 0, 0)), Some('a'));
        }

        let mut t = AllowedIps::new();
        insert(&mut t, 'a', v4(192, 168, 0, 0), 16);
        insert(&mut t, 'a', v4(192, 168, 0, 0), 24);
        t.remove_owner('a');
        assert_eq!(t.lookup(&v4(192, 168, 0, 1)), None);

        // What is kept is masked: Linux's read-back case.
        let mut t = AllowedIps::new();
        insert(&mut t, 'a', v4(192, 95, 5, 93), 27);
        insert(&mut t, 'a', v6(0x26075300, 0x60006b00, 0, 0xc05f0543), 128);
        insert(&mut t, 'a', v4(10, 1, 0, 20), 29);
        insert(&mut t, 'a', v6(0x26075300, 0x6d8a6bf8, 0xdab1f1df, 0xc05f1523), 83);
        insert(&mut t, 'a', v6(0x26075300, 0x6d8a6bf8, 0xdab1f1df, 0xc05f1523), 21);
        let mut kept: Vec<Network> = t.of('a').collect();
        kept.sort();
        let mut expected = [
            Network { address: v4(192, 95, 5, 64), prefix: 27 },
            Network { address: v6(0x26075300, 0x60006b00, 0, 0xc05f0543), prefix: 128 },
            Network { address: v4(10, 1, 0, 16), prefix: 29 },
            Network { address: v6(0x26075300, 0x6d8a6bf8, 0xdab1e000, 0), prefix: 83 },
            Network { address: v6(0x26075000, 0, 0, 0), prefix: 21 },
        ];
        expected.sort();
        assert_eq!(kept, expected);
    }

    #[test]
    fn prefixes_longer_than_the_family_are_refused() {
        assert!(Network::new(v4(1, 2, 3, 4), 33).is_none());
        assert!(Network::new(v6(1, 2, 3, 4), 129).is_none());
        assert!(Network::new(v6(1, 2, 3, 4), 128).is_some());
        // A v4 network never matches a v6 address of the same bits.
        let n = Network::new(v4(0, 0, 0, 0), 0).unwrap();
        assert!(!n.contains(&v6(0, 0, 0, 0)));
    }

    /// Against a naive table (the longest matching prefix over all
    /// entries, the latest insert of a network winning), on random
    /// networks in a small space so that they overlap.
    #[test]
    fn against_a_naive_table() {
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..20 {
            let mut t = AllowedIps::new();
            let mut naive: Vec<(Network, u8)> = Vec::new();
            for _ in 0..200 {
                let r = next();
                let address = if r & 1 == 0 { Address::V4([10, (r >> 8) as u8 & 3, (r >> 16) as u8, (r >> 24) as u8]) } else { v6(0x20010db8, (r >> 8) as u32 & 3, (r >> 16) as u32, (r >> 24) as u32) };
                let prefix = (r >> 40) as u8 % (address.bits() + 1);
                let owner = (r >> 48) as u8 % 8;
                let network = Network::new(address, prefix).unwrap();
                t.insert(network, owner);
                naive.retain(|(n, _)| *n != network);
                naive.push((network, owner));
            }
            for _ in 0..2000 {
                let r = next();
                let address = if r & 1 == 0 { Address::V4([10, (r >> 8) as u8 & 3, (r >> 16) as u8, (r >> 24) as u8]) } else { v6(0x20010db8, (r >> 8) as u32 & 3, (r >> 16) as u32, (r >> 24) as u32) };
                let expected = naive.iter().filter(|(n, _)| n.contains(&address)).max_by_key(|(n, _)| n.prefix).map(|(_, o)| *o);
                assert_eq!(t.lookup(&address), expected);
            }
        }
    }
}
