//! The Toeplitz hash (Microsoft's Receive Side Scaling, which virtio's
//! VIRTIO_NET_F_RSS follows): which of a card's receive queues - and so
//! which of the network service's shards - a flow's frames go to
//! (K228, k228-rest-1).
//!
//! A card that steers computes this over each frame it receives, under
//! a key the driver gives it; the service computes the same over a
//! connection's ends, under the same key, so that a connection is on
//! the shard whose queue its frames arrive on. The hash's input is the
//! frame as received: its source address, its destination address, its
//! source port, its destination port - so, for a connection, the remote
//! end first.
//!
//! The hash is linear in its input (each 1 bit of the input XORs in the
//! 32 bits of the key that start at that bit's place), so it is a weaker
//! keyed hash than SipHash: it is used only where a card must agree with
//! the service, and its key is random for each start and stays on the
//! machine (`stack::rss_key`).

/// The key's bytes: 40, the most every card takes (virtio's
/// `rss_max_key_size` is at least that for QEMU, and Microsoft's
/// verification key is this long).
pub const KEY: usize = 40;

/// The longest input: two IPv6 addresses and two ports.
pub const INPUT_MAX: usize = 36;

/// The 32-bit hash of `input` under `key`, bit by bit, as the
/// specification says it: for each 1 bit of the input, from the first
/// byte's highest, the key's 32 bits starting at that bit's place XORed
/// in. (The reference the tables are checked against.)
pub fn hash_bits(key: &[u8; KEY], input: &[u8]) -> u32 {
    let mut result = 0u32;
    // The key's window: its first 32 bits, then shifted one bit along
    // for each input bit.
    let mut window = u32::from_be_bytes([key[0], key[1], key[2], key[3]]);
    let mut next = 4;
    for &byte in input.iter().take(INPUT_MAX) {
        for bit in (0..8).rev() {
            if byte >> bit & 1 != 0 {
                result ^= window;
            }
            let incoming = key.get(next).map_or(0, |&k| k >> bit & 1);
            window = window << 1 | u32::from(incoming);
        }
        next += 1;
    }
    result
}

/// The hash by tables made once from the key: for each nibble of the
/// input (72 of them at most), the XOR of the key's windows of its 1
/// bits, for each of the 16 values - 4.6 KiB, so that a segment's hash
/// is a lookup a nibble (24 for IPv4's 12 bytes, 72 for IPv6's 36), not
/// a loop over every bit.
#[derive(Clone)]
pub struct Toeplitz {
    table: alloc::boxed::Box<[[u32; 16]; 2 * INPUT_MAX]>,
}

impl Toeplitz {
    pub fn new(key: &[u8; KEY]) -> Toeplitz {
        let mut table = alloc::boxed::Box::new([[0u32; 16]; 2 * INPUT_MAX]);
        // The window for input bit `n`: the key's 32 bits from bit n on.
        let window = |n: usize| -> u32 {
            let mut w = 0u32;
            for i in 0..32 {
                let at = n + i;
                let bit = key.get(at / 8).map_or(0, |&k| k >> (7 - at % 8) & 1);
                w = w << 1 | u32::from(bit);
            }
            w
        };
        for (nibble, values) in table.iter_mut().enumerate() {
            for (value, slot) in values.iter_mut().enumerate() {
                let mut x = 0;
                for bit in 0..4 {
                    // The nibble's highest bit is the input's earlier one.
                    if value >> (3 - bit) & 1 != 0 {
                        x ^= window(4 * nibble + bit);
                    }
                }
                *slot = x;
            }
        }
        Toeplitz { table }
    }

    /// The hash of `input` (INPUT_MAX bytes at most; more are not
    /// looked at).
    pub fn hash(&self, input: &[u8]) -> u32 {
        let mut result = 0;
        for (n, &byte) in input.iter().take(INPUT_MAX).enumerate() {
            result ^= self.table[2 * n][usize::from(byte >> 4)] ^ self.table[2 * n + 1][usize::from(byte & 0xF)];
        }
        result
    }
}

/// The entries of a steering table (virtio's indirection table): the
/// hash's low 7 bits pick one. 128 is what QEMU's card takes at most
/// (`rss_max_indirection_table_length`), and what Linux fills.
pub const TABLE: usize = 128;

/// The queue that entry `i` of a steering table over `queues` queues
/// sends to - the card's table and the service's choice of shard are
/// both made by this, so that they agree.
///
/// Not `i mod queues`: that is the hash's lowest bits alone, and the
/// hash is linear in its input, so a run of ports a few bits apart can
/// land on two queues of four for some keys (seen in the host tests:
/// 12 ports, shards [4, 8, 0, 0]). A fixed bijection of 0..128 first -
/// odd multiplications carry low bits up, shifts bring high bits down -
/// makes every queue depend on all 7 bits, not linearly; and, being a
/// bijection, it still gives each of 1, 2 or 4 queues an equal share.
pub fn entry(i: usize, queues: usize) -> usize {
    let mut x = (i % TABLE) as u32;
    x = (x.wrapping_mul(37) + 11) & 127;
    x ^= x >> 3;
    x = x.wrapping_mul(109) & 127;
    x ^= x >> 4;
    x = x.wrapping_mul(85) & 127;
    x ^= x >> 2;
    x as usize % queues.max(1)
}

/// The queue a frame whose hash is `hash` goes to, over `queues`.
pub fn queue(hash: u32, queues: usize) -> usize {
    entry(hash as usize % TABLE, queues)
}

/// The input for a TCP or UDP frame from `source`:`source_port` to
/// `destination`:`destination_port` (both addresses of one kind: four
/// bytes each, or sixteen), as RSS takes it: the addresses, then the
/// ports, all as on the wire. Its length.
pub fn input(source: &[u8], destination: &[u8], source_port: u16, destination_port: u16, into: &mut [u8; INPUT_MAX]) -> usize {
    let a = source.len().min(16);
    let b = destination.len().min(16);
    into[..a].copy_from_slice(&source[..a]);
    into[a..a + b].copy_from_slice(&destination[..b]);
    into[a + b..a + b + 2].copy_from_slice(&source_port.to_be_bytes());
    into[a + b + 2..a + b + 4].copy_from_slice(&destination_port.to_be_bytes());
    a + b + 4
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;

    /// Microsoft's verification key ("Verifying the RSS Hash
    /// Calculation", the RSS documentation).
    const KEY_MS: [u8; KEY] = [
        0x6d, 0x5a, 0x56, 0xda, 0x25, 0x5b, 0x0e, 0xc2, 0x41, 0x67, 0x25, 0x3d, 0x43, 0xa3, 0x8f, 0xb0, 0xd0, 0xca, 0x2b, 0xcb, 0xae, 0x7b, 0x30, 0xb4, 0x77, 0xcb, 0x2d, 0xa3, 0x80, 0x30, 0xf2,
        0x0c, 0x6a, 0x42, 0xb7, 0x3b, 0xbe, 0xac, 0x01, 0xfa,
    ];

    /// The documentation's IPv4 table: destination, source, the hash of
    /// the addresses alone, the hash with the TCP ports.
    const IPV4: [([u8; 4], u16, [u8; 4], u16, u32, u32); 5] = [
        ([161, 142, 100, 80], 1766, [66, 9, 149, 187], 2794, 0x323e8fc2, 0x51ccc178),
        ([65, 69, 140, 83], 4739, [199, 92, 111, 2], 14230, 0xd718262a, 0xc626b0ea),
        ([12, 22, 207, 184], 38024, [24, 19, 198, 95], 12898, 0xd2d0a5de, 0x5c2b394a),
        ([209, 142, 163, 6], 2217, [38, 27, 205, 30], 48228, 0x82989176, 0xafc7327f),
        ([202, 188, 127, 2], 1303, [153, 39, 163, 191], 44251, 0x5d1809c5, 0x10e828a2),
    ];

    fn v6(words: [u16; 8]) -> [u8; 16] {
        let mut bytes = [0u8; 16];
        for (n, w) in words.iter().enumerate() {
            bytes[2 * n..2 * n + 2].copy_from_slice(&w.to_be_bytes());
        }
        bytes
    }

    #[test]
    fn microsofts_ipv4_vectors() {
        let tables = Toeplitz::new(&KEY_MS);
        for (destination, dport, source, sport, addresses, with_ports) in IPV4 {
            let mut both = [0u8; 8];
            both[..4].copy_from_slice(&source);
            both[4..].copy_from_slice(&destination);
            assert_eq!(hash_bits(&KEY_MS, &both), addresses, "{source:?} -> {destination:?}");
            assert_eq!(tables.hash(&both), addresses);
            let mut into = [0u8; INPUT_MAX];
            let n = input(&source, &destination, sport, dport, &mut into);
            assert_eq!(n, 12);
            assert_eq!(hash_bits(&KEY_MS, &into[..n]), with_ports, "{source:?}:{sport} -> {destination:?}:{dport}");
            assert_eq!(tables.hash(&into[..n]), with_ports);
        }
    }

    #[test]
    fn microsofts_ipv6_vectors() {
        // Destination, source (with ports): the addresses alone, then with
        // the TCP ports.
        let rows: [([u16; 8], u16, [u16; 8], u16, u32, u32); 3] = [
            (
                [0x3ffe, 0x2501, 0x0200, 0x0003, 0, 0, 0, 1],
                1766,
                [0x3ffe, 0x2501, 0x0200, 0x1fff, 0, 0, 0, 7],
                2794,
                0x2cc18cd5,
                0x40207d3d,
            ),
            ([0xff02, 0, 0, 0, 0, 0, 0, 1], 4739, [0x3ffe, 0x0501, 0x0008, 0, 0x0260, 0x97ff, 0xfe40, 0xefab], 14230, 0x0f0c461c, 0xdde51bbf),
            ([0xfe80, 0, 0, 0, 0x0200, 0xf8ff, 0xfe21, 0x67cf], 38024, [0x3ffe, 0x1900, 0x4545, 0x0003, 0x0200, 0xf8ff, 0xfe21, 0x67cf], 44251, 0x4b61e985, 0x02d1feef),
        ];
        let tables = Toeplitz::new(&KEY_MS);
        for (destination, dport, source, sport, addresses, with_ports) in rows {
            let (d, s) = (v6(destination), v6(source));
            let mut both = [0u8; 32];
            both[..16].copy_from_slice(&s);
            both[16..].copy_from_slice(&d);
            assert_eq!(hash_bits(&KEY_MS, &both), addresses);
            assert_eq!(tables.hash(&both), addresses);
            let mut into = [0u8; INPUT_MAX];
            let n = input(&s, &d, sport, dport, &mut into);
            assert_eq!(n, 36);
            assert_eq!(hash_bits(&KEY_MS, &into[..n]), with_ports);
            assert_eq!(tables.hash(&into[..n]), with_ports);
        }
    }

    #[test]
    fn the_tables_agree_with_the_bits_for_any_key_and_input() {
        let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        for _ in 0..200 {
            let mut key = [0u8; KEY];
            key.iter_mut().for_each(|b| *b = next() as u8);
            let tables = Toeplitz::new(&key);
            let length = (next() % (INPUT_MAX as u64 + 1)) as usize;
            let input: std::vec::Vec<u8> = (0..length).map(|_| next() as u8).collect();
            assert_eq!(tables.hash(&input), hash_bits(&key, &input));
        }
    }

    #[test]
    fn the_table_is_a_fair_share_and_each_queue_depends_on_every_bit() {
        // A bijection: each of 1, 2 and 4 queues gets 128 / queues entries.
        for queues in [1usize, 2, 4] {
            let mut counts = [0usize; 4];
            (0..TABLE).for_each(|i| counts[entry(i, queues)] += 1);
            assert!(counts[..queues].iter().all(|&c| c == TABLE / queues), "{queues}: {counts:?}");
        }
        let mut seen = [false; TABLE];
        (0..TABLE).for_each(|i| seen[entry(i, TABLE)] = true);
        assert!(seen.iter().all(|&s| s), "every entry its own");
        // Each of the 7 bits changes the queue (of 4) for some entries.
        for bit in 0..7 {
            assert!((0..TABLE).any(|i| entry(i, 4) != entry(i ^ 1 << bit, 4)), "bit {bit}");
        }
        assert_eq!(queue(0x1234_5680, 4), entry(0x00, 4));
        assert_eq!(queue(0xFFFF_FFFF, 2), entry(127, 2));
    }

    /// Runs of ports from one machine: how many of 32 consecutive ports'
    /// runs reach every queue of 4, over 2000 keys - with `entry`, and
    /// with the plain `i mod 4` it replaced. Toeplitz is linear, so a run
    /// of 2^5 ports spans at most 32 hashes, and for some keys fewer
    /// entries: no table makes every run reach every queue, but `entry`
    /// misses far less often.
    #[test]
    fn runs_of_ports_reach_every_queue_for_nearly_any_key() {
        let mut x: u64 = 0xD1B5_4A32_D192_ED03;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let (mut full, mut full_plain) = (0, 0);
        let keys = 2000;
        for _ in 0..keys {
            let mut key = [0u8; KEY];
            key.iter_mut().for_each(|b| *b = next() as u8);
            let tables = Toeplitz::new(&key);
            let first = 1024 + (next() % 60000) as u16;
            let (mut counts, mut plain) = ([0usize; 4], [0usize; 4]);
            for port in first..first + 32 {
                let mut into = [0u8; INPUT_MAX];
                let n = input(&[10, 0, 2, 2], &[10, 0, 2, 15], port, 80, &mut into);
                let hash = tables.hash(&into[..n]);
                counts[queue(hash, 4)] += 1;
                plain[hash as usize % TABLE % 4] += 1;
            }
            full += usize::from(counts.iter().all(|&c| c > 0));
            full_plain += usize::from(plain.iter().all(|&c| c > 0));
        }
        std::println!("runs of 32 ports reaching all 4 queues: {full} of {keys} keys ({full_plain} with i mod 4)");
        assert!(full * 100 >= keys * 97, "{full} of {keys}");
        assert!(full > full_plain, "{full} against {full_plain}");
    }

    #[test]
    fn every_input_bit_and_the_key_matter() {
        let key = KEY_MS;
        let base = [10, 0, 2, 2, 10, 0, 2, 15, 0x1F, 0x90, 0xC0, 0x00];
        let tables = Toeplitz::new(&key);
        let h = tables.hash(&base);
        for bit in 0..base.len() * 8 {
            let mut changed = base;
            changed[bit / 8] ^= 0x80 >> (bit % 8);
            assert_ne!(tables.hash(&changed), h, "input bit {bit}");
        }
        let mut other = key;
        other[5] ^= 1;
        assert_ne!(Toeplitz::new(&other).hash(&base), h);
    }
}
