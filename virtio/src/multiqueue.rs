//! A network card's several queue pairs (K228 step 4, virtio 1.2's
//! 5.1.6.5.5 "Automatic receive steering in multiqueue mode"): the
//! numbers and messages, with no device in them, tested on the host.
//!
//! With VIRTIO_NET_F_MQ a card offers up to `max_virtqueue_pairs`
//! receive/transmit pairs; the driver turns on as many as it wants by a
//! command on the control queue (VIRTIO_NET_F_CTRL_VQ, which MQ needs).
//! The host then steers each flow's incoming frames to the receive queue
//! of the pair its last outgoing frame went through - so a connection
//! sent on one pair comes back on it, and each pair can be served by its
//! own CPU. `pair_for_flow` keeps a connection on one pair both ways.
//!
//! Queue numbers: receive queue `2p`, transmit queue `2p + 1` for pair
//! `p`; the control queue comes after every pair the card could have
//! (`2 * max_virtqueue_pairs`), not only those turned on.

/// Feature bit: the card has a control queue.
pub const FEATURE_CTRL_VQ: u32 = 1 << 17;
/// Feature bit: the card has more than one queue pair (needs CTRL_VQ).
pub const FEATURE_MQ: u32 = 1 << 22;
/// In the configuration, after the address (6) and the status (2): the
/// most pairs the card offers, 16 bits little-endian, read only with MQ.
pub const CONFIG_MAX_PAIRS: u32 = 8;
/// The range the specification gives `max_virtqueue_pairs`
/// (VIRTIO_NET_CTRL_MQ_VQ_PAIRS_MIN and _MAX).
pub const PAIRS_MIN: u16 = 1;
pub const PAIRS_MAX: u16 = 0x8000;

/// The control command's class and command for turning pairs on
/// (VIRTIO_NET_CTRL_MQ, VIRTIO_NET_CTRL_MQ_VQ_PAIRS_SET).
pub const CTRL_MQ: u8 = 4;
pub const CTRL_MQ_VQ_PAIRS_SET: u8 = 0;
/// The byte the card writes after a command: done, or refused.
pub const ACK_OK: u8 = 0;
pub const ACK_ERR: u8 = 1;

/// The multi-queue features to accept of what a card offers: MQ and
/// CTRL_VQ together, or neither (MQ without the control queue is not
/// allowed, and the control queue alone is of no use here).
pub const fn accepted(offered: u32) -> u32 {
    let both = FEATURE_CTRL_VQ | FEATURE_MQ;
    if offered & both == both {
        both
    } else {
        0
    }
}

/// How many pairs to turn on: one without MQ; with it, the card's most
/// (refused as one if outside the specification's range), no more than
/// the CPUs that would serve them and the driver's own limit.
pub fn pairs(accepted: u32, max_pairs: u16, cpus: usize, driver_max: u16) -> u16 {
    if accepted & FEATURE_MQ == 0 || !(PAIRS_MIN..=PAIRS_MAX).contains(&max_pairs) {
        return 1;
    }
    let cpus = u16::try_from(cpus).unwrap_or(u16::MAX);
    max_pairs.min(cpus).min(driver_max).max(1)
}

/// The pairs a driver may take, from its options (the kernel's command
/// line's `nic.queues=N`, as init passes a driver's words on): 1 unless
/// asked - several pairs are taken only on request until K203's threads
/// serve them (one thread serving four pairs measured no faster, and
/// TCP in with vhost-net slower). The last word counts; digits only,
/// 1 to PAIRS_MAX; anything else is 1.
pub fn queues_option(options: &str) -> u16 {
    match options.split(' ').filter_map(|w| w.strip_prefix("nic.queues=")).last() {
        Some(digits) if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) => {
            digits.parse::<u16>().ok().filter(|n| (PAIRS_MIN..=PAIRS_MAX).contains(n)).unwrap_or(1)
        }
        _ => 1,
    }
}

/// How many pairs a driver should set up (K228 step 4): `pairs`, and
/// only on a card whose queues each have an interrupt of their own to
/// be (`msix`) and whose DMA sees the caches (`coherent`: a driver that
/// syncs its memory by hand syncs one DMA memory, K164) - else one.
pub fn wanted_pairs(offered: u32, max_pairs: u16, msix: bool, coherent: bool, driver_max: u16) -> u16 {
    if !msix || !coherent {
        return 1;
    }
    pairs(accepted(offered), max_pairs, usize::MAX, driver_max)
}

/// Pair `pair`'s receive queue.
pub const fn receive_queue(pair: u16) -> u16 {
    2 * pair
}

/// Pair `pair`'s transmit queue.
pub const fn transmit_queue(pair: u16) -> u16 {
    2 * pair + 1
}

/// The control queue's number: after every pair the card offers (with
/// MQ), else after the one pair.
pub fn control_queue(accepted: u32, max_pairs: u16) -> u16 {
    if accepted & FEATURE_MQ != 0 && (PAIRS_MIN..=PAIRS_MAX).contains(&max_pairs) {
        2 * max_pairs
    } else {
        2
    }
}

/// The command that turns `pairs` pairs on: class, command, then the
/// count (16 bits little-endian). The card answers with one byte in a
/// buffer of its own (`ACK_OK` or `ACK_ERR`).
pub fn pairs_set_command(pairs: u16) -> [u8; 4] {
    let [low, high] = pairs.to_le_bytes();
    [CTRL_MQ, CTRL_MQ_VQ_PAIRS_SET, low, high]
}

/// Whether the card's answer byte says the command was done.
pub const fn acked(answer: u8) -> bool {
    answer == ACK_OK
}

/// The pair a TCP or UDP flow is sent on: the same for both directions
/// of one connection (the two ends are ordered before hashing), spread
/// over `pairs` by FNV-1a and MurmurHash3's finish. With one pair,
/// pair 0.
pub fn pair_for_flow(a: ([u8; 4], u16), b: ([u8; 4], u16), pairs: u16) -> u16 {
    if pairs <= 1 {
        return 0;
    }
    let (first, second) = if a <= b { (a, b) } else { (b, a) };
    let mut hash: u32 = 0x811C_9DC5;
    for byte in first.0.iter().chain(&first.1.to_be_bytes()).chain(&second.0).chain(&second.1.to_be_bytes()) {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    // FNV-1a's low bits mix poorly (by odd multipliers alone, nearly
    // the XOR of the bytes' low bits): MurmurHash3's finish spreads
    // every bit over the ones `%` keeps.
    hash ^= hash >> 16;
    hash = hash.wrapping_mul(0x85EB_CA6B);
    hash ^= hash >> 13;
    hash = hash.wrapping_mul(0xC2B2_AE35);
    hash ^= hash >> 16;
    (hash % u32::from(pairs)) as u16
}

/// The MSI-X entry for pair `pair`'s receive queue, or its transmit
/// queue, when `entries` entries could be had (K228 step 4, the driver).
/// The kernel raises entry `n` on CPU `n` (K79), so receive queues - the
/// ones that interrupt - take entries 0 to pairs - 1, one CPU each, and
/// transmit queues the next `pairs`: with one pair, receive on 0 and
/// transmit on 1, as before. Fewer entries than queues: a pair's two
/// queues share its entry; fewer than pairs: every queue on entry 0.
pub fn vector(pair: u16, transmit: bool, pairs: u16, entries: u16) -> u16 {
    if pair >= pairs {
        return 0;
    }
    if u32::from(entries) >= 2 * u32::from(pairs) {
        if transmit {
            pairs + pair
        } else {
            pair
        }
    } else if entries >= pairs {
        pair
    } else {
        0
    }
}

/// The Ethernet frame's flow, for `pair_for_flow`: its two ends' addresses
/// and ports, IPv4 or IPv6 (an IPv6 address folded to four bytes by its
/// words' XOR, the same for both ends). Ports 0 for a protocol other than
/// TCP or UDP, and for any IPv4 fragment - every fragment of a datagram,
/// the first too, so that they go on one pair. None for anything else
/// (ARP, a VLAN's tag): pair 0.
pub fn flow_of(frame: &[u8]) -> Option<(([u8; 4], u16), ([u8; 4], u16))> {
    let ether = u16::from_be_bytes([*frame.get(12)?, *frame.get(13)?]);
    let ip = frame.get(14..)?;
    let ports = |at: usize, has: bool| -> (u16, u16) {
        match ip.get(at..at + 4) {
            Some(&[a, b, c, d]) if has => (u16::from_be_bytes([a, b]), u16::from_be_bytes([c, d])),
            _ => (0, 0),
        }
    };
    let transport = |protocol: u8| protocol == 6 || protocol == 17;
    match ether {
        0x0800 => {
            let header = ip.first().map(|&b| usize::from(b & 0xF) * 4)?;
            if header < 20 || ip.len() < 20 {
                return None;
            }
            let fragment = u16::from_be_bytes([ip[6], ip[7]]) & 0x3FFF != 0;
            let (from, to) = ports(header, transport(ip[9]) && !fragment);
            let address = |at: usize| [ip[at], ip[at + 1], ip[at + 2], ip[at + 3]];
            Some(((address(12), from), (address(16), to)))
        }
        0x86DD => {
            if ip.len() < 40 {
                return None;
            }
            let fold = |at: usize| {
                let mut folded = [0u8; 4];
                for (n, byte) in ip[at..at + 16].iter().enumerate() {
                    folded[n % 4] ^= byte;
                }
                folded
            };
            let (from, to) = ports(40, transport(ip[6]));
            Some(((fold(8), from), (fold(24), to)))
        }
        _ => None,
    }
}

/// The pair an outgoing Ethernet frame goes on: its flow's
/// (`pair_for_flow`), so that one connection keeps one pair - and the
/// card, which steers a flow's incoming frames to the pair its last
/// outgoing one took, answers on it. Anything without a flow: pair 0.
pub fn pair_for_frame(frame: &[u8], pairs: u16) -> u16 {
    if pairs <= 1 {
        return 0;
    }
    flow_of(frame).map_or(0, |(a, b)| pair_for_flow(a, b, pairs))
}

/// Feature bit (of the high 32, so the modern interface only): the card
/// steers received frames by a hash (RSS, virtio 1.2's 5.1.6.5.7) -
/// K228, k228-rest-1. Needs CTRL_VQ.
pub const FEATURE_RSS: u64 = 1 << 60;
/// The control command that sets steering up
/// (VIRTIO_NET_CTRL_MQ_RSS_CONFIG), in class CTRL_MQ.
pub const CTRL_MQ_RSS_CONFIG: u8 = 1;
/// In the configuration (with RSS): the longest key the card takes (u8),
/// the longest table (u16), and the hashes it computes (u32), all
/// little-endian; the configuration is RSS_CONFIG_END bytes long then.
pub const CONFIG_RSS_MAX_KEY: u32 = 17;
pub const CONFIG_RSS_MAX_TABLE: u32 = 18;
pub const CONFIG_RSS_HASH_TYPES: u32 = 20;
pub const RSS_CONFIG_END: u32 = 24;
/// The hashes (VIRTIO_NET_RSS_HASH_TYPE_*): of an IPv4 packet's
/// addresses, of a TCP segment's addresses and ports, the same for IPv6.
pub const HASH_IPV4: u32 = 1 << 0;
pub const HASH_TCPV4: u32 = 1 << 1;
pub const HASH_IPV6: u32 = 1 << 3;
pub const HASH_TCPV6: u32 = 1 << 4;

/// What a card's configuration says of its RSS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rss {
    pub max_key: u8,
    pub max_table: u16,
    pub types: u32,
}

impl Rss {
    /// The hashes to ask of a card that computes `self.types`: TCP over
    /// IPv4 at least (a connection's frames on one queue), and with it
    /// IPv4's, IPv6's and TCP over IPv6's where it has them - None if it
    /// cannot hash TCP over IPv4, or takes no key of `key` bytes or no
    /// table of `table` entries.
    pub fn types_for(&self, key: usize, table: usize) -> Option<u32> {
        if self.types & HASH_TCPV4 == 0 || usize::from(self.max_key) < key || usize::from(self.max_table) < table {
            return None;
        }
        Some(self.types & (HASH_IPV4 | HASH_TCPV4 | HASH_IPV6 | HASH_TCPV6))
    }
}

/// The RSS_CONFIG command, into `into`: class and command, then
/// `virtio_net_rss_config` - the hashes, the table's mask, the queue for
/// frames no hash takes (`unclassified`), the table (each entry a queue
/// pair's number; a power of two of them), the transmit queues to use,
/// the key's length and the key. Its length; None if `into` is too
/// short, the table not a power of two or a key longer than 255.
pub fn rss_config_command(types: u32, table: &[u16], unclassified: u16, transmit_queues: u16, key: &[u8], into: &mut [u8]) -> Option<usize> {
    if !table.len().is_power_of_two() || table.len() > usize::from(u16::MAX) + 1 || key.len() > 255 {
        return None;
    }
    let length = 2 + 4 + 2 + 2 + 2 * table.len() + 2 + 1 + key.len();
    let into = into.get_mut(..length)?;
    into[0] = CTRL_MQ;
    into[1] = CTRL_MQ_RSS_CONFIG;
    into[2..6].copy_from_slice(&types.to_le_bytes());
    into[6..8].copy_from_slice(&((table.len() - 1) as u16).to_le_bytes());
    into[8..10].copy_from_slice(&unclassified.to_le_bytes());
    let mut at = 10;
    for entry in table {
        into[at..at + 2].copy_from_slice(&entry.to_le_bytes());
        at += 2;
    }
    into[at..at + 2].copy_from_slice(&transmit_queues.to_le_bytes());
    into[at + 2] = key.len() as u8;
    into[at + 3..].copy_from_slice(key);
    Some(length)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rss_command_as_the_specification_lays_it_out() {
        let mut into = [0u8; 64];
        let key = [0xA0, 0xA1, 0xA2];
        let n = rss_config_command(HASH_TCPV4 | HASH_IPV4, &[0, 1, 1, 0], 0, 2, &key, &mut into).unwrap();
        assert_eq!(n, 2 + 4 + 2 + 2 + 8 + 2 + 1 + 3);
        assert_eq!(&into[..n], &[4, 1, 3, 0, 0, 0, 3, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 2, 0, 3, 0xA0, 0xA1, 0xA2]);
        assert_eq!(rss_config_command(0, &[0, 1, 2], 0, 2, &key, &mut into), None, "a table of 3");
        assert_eq!(rss_config_command(0, &[0; 128], 0, 2, &key, &mut into), None, "no room");
        assert_eq!(rss_config_command(0, &[0; 4], 0, 2, &[0; 256], &mut [0u8; 400]), None, "a key past 255");
        let rss = Rss { max_key: 40, max_table: 128, types: 0x1FF };
        assert_eq!(rss.types_for(40, 128), Some(HASH_IPV4 | HASH_TCPV4 | HASH_IPV6 | HASH_TCPV6));
        assert_eq!(Rss { types: HASH_TCPV4, ..rss }.types_for(40, 128), Some(HASH_TCPV4));
        assert_eq!(Rss { types: HASH_IPV4 | HASH_TCPV6, ..rss }.types_for(40, 128), None, "no TCP over IPv4");
        assert_eq!(rss.types_for(41, 128), None, "the key too long");
        assert_eq!(rss.types_for(40, 256), None, "the table too long");
    }

    #[test]
    fn mq_needs_the_control_queue() {
        assert_eq!(accepted(FEATURE_MQ | FEATURE_CTRL_VQ | 1), FEATURE_MQ | FEATURE_CTRL_VQ);
        assert_eq!(accepted(FEATURE_MQ), 0);
        assert_eq!(accepted(FEATURE_CTRL_VQ), 0);
        assert_eq!(accepted(0), 0);
    }

    #[test]
    fn pairs_are_bounded_by_the_card_the_cpus_and_the_driver() {
        let mq = FEATURE_MQ | FEATURE_CTRL_VQ;
        assert_eq!(pairs(mq, 8, 4, 16), 4, "the CPUs");
        assert_eq!(pairs(mq, 2, 4, 16), 2, "the card");
        assert_eq!(pairs(mq, 8, 16, 4), 4, "the driver");
        assert_eq!(pairs(mq, 8, 0, 4), 1, "never none");
        assert_eq!(pairs(0, 8, 4, 16), 1, "without MQ: one");
        assert_eq!(pairs(mq, 0, 4, 16), 1, "a card saying 0: one");
        assert_eq!(pairs(mq, 0x8001, 4, 16), 1, "past the specification's range: one");
        assert_eq!(pairs(mq, PAIRS_MAX, 100_000, u16::MAX), PAIRS_MAX);
    }

    #[test]
    fn one_pair_unless_the_options_ask_for_more() {
        assert_eq!(queues_option(""), 1, "the default");
        assert_eq!(queues_option("dmi.sys_vendor=QEMU"), 1);
        assert_eq!(queues_option("nic.queues=4"), 4);
        assert_eq!(queues_option("nic.queues=4 dmi.sys_vendor=QEMU"), 4);
        assert_eq!(queues_option("nic.queues=2 nic.queues=8"), 8, "the last counts");
        assert_eq!(queues_option("nic.queues=0"), 1);
        assert_eq!(queues_option("nic.queues=+4"), 1);
        assert_eq!(queues_option("nic.queues="), 1);
        assert_eq!(queues_option("nic.queues=many"), 1);
        assert_eq!(queues_option("nic.queues=32769"), 1, "past the specification's range");
        assert_eq!(queues_option("nic.queues=99999"), 1, "past u16");
        assert_eq!(queues_option("xnic.queues=4"), 1);
    }

    #[test]
    fn several_pairs_only_with_msix_and_caches_seen() {
        let mq = FEATURE_MQ | FEATURE_CTRL_VQ;
        assert_eq!(wanted_pairs(mq, 4, true, true, 4), 4);
        assert_eq!(wanted_pairs(mq, 8, true, true, 4), 4, "the driver's limit");
        assert_eq!(wanted_pairs(mq, 4, false, true, 4), 1, "polled, or on its pin");
        assert_eq!(wanted_pairs(mq, 4, true, false, 4), 1, "DMA that does not see the caches");
        assert_eq!(wanted_pairs(FEATURE_MQ, 4, true, true, 4), 1, "MQ without the control queue");
        assert_eq!(wanted_pairs(0, 4, true, true, 4), 1);
    }

    #[test]
    fn queue_numbers_follow_the_specification() {
        assert_eq!((receive_queue(0), transmit_queue(0)), (0, 1));
        assert_eq!((receive_queue(3), transmit_queue(3)), (6, 7));
        let mq = FEATURE_MQ | FEATURE_CTRL_VQ;
        // After every pair the card offers, not only those turned on.
        assert_eq!(control_queue(mq, 4), 8);
        assert_eq!(control_queue(FEATURE_CTRL_VQ, 4), 2);
        assert_eq!(control_queue(mq, 0), 2);
    }

    #[test]
    fn the_pairs_command_and_its_answer() {
        assert_eq!(pairs_set_command(4), [4, 0, 4, 0]);
        assert_eq!(pairs_set_command(0x1234), [4, 0, 0x34, 0x12]);
        assert!(acked(ACK_OK));
        assert!(!acked(ACK_ERR));
        assert!(!acked(7));
    }

    #[test]
    fn a_flow_keeps_one_pair_both_ways_and_flows_spread() {
        let host = ([10, 0, 2, 2], 9000);
        assert_eq!(pair_for_flow(host, ([10, 0, 2, 15], 40000), 1), 0);
        let mut used = [0u32; 4];
        for port in 40000..40400u16 {
            let guest = ([10, 0, 2, 15], port);
            let pair = pair_for_flow(guest, host, 4);
            assert_eq!(pair, pair_for_flow(host, guest, 4), "the same pair both ways");
            assert!(pair < 4);
            used[pair as usize] += 1;
        }
        // 400 flows over 4 pairs: each takes a fair part (50 to 150).
        assert!(used.iter().all(|&n| (50..=150).contains(&n)), "{used:?}");
    }

    #[test]
    fn receive_queues_take_the_first_entries_one_cpu_each() {
        // 4 pairs, 8 entries: receive 0-3, transmit 4-7.
        assert_eq!((0..4).map(|p| vector(p, false, 4, 8)).collect::<std::vec::Vec<_>>(), [0, 1, 2, 3]);
        assert_eq!((0..4).map(|p| vector(p, true, 4, 8)).collect::<std::vec::Vec<_>>(), [4, 5, 6, 7]);
        // One pair, two entries: as before multi-queue (K79).
        assert_eq!((vector(0, false, 1, 2), vector(0, true, 1, 2)), (0, 1));
        assert_eq!((vector(0, false, 1, 1), vector(0, true, 1, 1)), (0, 0));
        // Fewer entries than queues: a pair's entry; fewer than pairs: 0.
        assert_eq!((vector(3, false, 4, 7), vector(3, true, 4, 7)), (3, 3));
        assert_eq!((vector(3, false, 4, 4), vector(2, true, 4, 4)), (3, 2));
        assert_eq!((vector(3, false, 4, 3), vector(3, true, 4, 3)), (0, 0));
        assert_eq!(vector(5, false, 4, 8), 0, "no such pair");
    }

    /// An Ethernet frame: IPv4 from `a` to `b`, `protocol`, the ports.
    fn ipv4(a: [u8; 4], b: [u8; 4], protocol: u8, from: u16, to: u16, fragment: u16) -> std::vec::Vec<u8> {
        let mut frame = std::vec![0u8; 14 + 20 + 8];
        frame[12..14].copy_from_slice(&[0x08, 0x00]);
        frame[14] = 0x45;
        frame[14 + 6..14 + 8].copy_from_slice(&fragment.to_be_bytes());
        frame[14 + 9] = protocol;
        frame[14 + 12..14 + 16].copy_from_slice(&a);
        frame[14 + 16..14 + 20].copy_from_slice(&b);
        frame[34..36].copy_from_slice(&from.to_be_bytes());
        frame[36..38].copy_from_slice(&to.to_be_bytes());
        frame
    }

    #[test]
    fn a_frame_goes_on_its_connections_pair() {
        let (guest, host) = ([10, 0, 2, 15], [10, 0, 2, 2]);
        let mut used = [0u32; 4];
        for port in 40000..40400u16 {
            let out = ipv4(guest, host, 6, port, 9000, 0);
            let pair = pair_for_frame(&out, 4);
            assert_eq!(pair, pair_for_flow((guest, port), (host, 9000), 4));
            // The answer's frame names the same flow: the same pair.
            assert_eq!(pair, pair_for_frame(&ipv4(host, guest, 6, 9000, port, 0), 4));
            used[usize::from(pair)] += 1;
        }
        assert!(used.iter().all(|&n| (50..=150).contains(&n)), "{used:?}");
        // UDP too; another protocol by its addresses alone.
        assert_eq!(pair_for_frame(&ipv4(guest, host, 17, 5, 53, 0), 4), pair_for_flow((guest, 5), (host, 53), 4));
        assert_eq!(pair_for_frame(&ipv4(guest, host, 1, 5, 53, 0), 4), pair_for_flow((guest, 0), (host, 0), 4));
        // Every fragment of a datagram on one pair, the first (MF) too.
        let first = pair_for_frame(&ipv4(guest, host, 17, 5, 53, 0x2000), 4);
        assert_eq!(first, pair_for_frame(&ipv4(guest, host, 17, 0, 0, 0x0010), 4));
        assert_eq!(first, pair_for_flow((guest, 0), (host, 0), 4));
        // One pair: 0 always.
        assert_eq!(pair_for_frame(&ipv4(guest, host, 6, 40001, 9000, 0), 1), 0);
    }

    #[test]
    fn frames_without_a_flow_go_on_pair_0() {
        let mut arp = std::vec![0u8; 42];
        arp[12..14].copy_from_slice(&[0x08, 0x06]);
        assert_eq!(flow_of(&arp), None);
        assert_eq!(pair_for_frame(&arp, 4), 0);
        assert_eq!(flow_of(&[0u8; 13]), None, "too short for its type");
        let mut short = ipv4([1, 2, 3, 4], [5, 6, 7, 8], 6, 1, 2, 0);
        short.truncate(14 + 19);
        assert_eq!(flow_of(&short), None, "shorter than an IPv4 header");
        let mut bad = ipv4([1, 2, 3, 4], [5, 6, 7, 8], 6, 1, 2, 0);
        bad[14] = 0x44;
        assert_eq!(flow_of(&bad), None, "a header length under 20");
        // Ports past the frame's end: 0.
        let mut cut = ipv4([1, 2, 3, 4], [5, 6, 7, 8], 6, 1, 2, 0);
        cut.truncate(14 + 22);
        assert_eq!(flow_of(&cut), Some((([1, 2, 3, 4], 0), ([5, 6, 7, 8], 0))));
    }

    #[test]
    fn ipv6_flows_keep_one_pair_both_ways() {
        let mut frame = std::vec![0u8; 14 + 40 + 8];
        frame[12..14].copy_from_slice(&[0x86, 0xDD]);
        frame[14 + 6] = 6;
        let a: [u8; 16] = core::array::from_fn(|n| n as u8);
        let b: [u8; 16] = core::array::from_fn(|n| 0xF0 ^ (3 * n) as u8);
        let make = |frame: &mut std::vec::Vec<u8>, from: &[u8; 16], to: &[u8; 16], fp: u16, tp: u16| {
            frame[14 + 8..14 + 24].copy_from_slice(from);
            frame[14 + 24..14 + 40].copy_from_slice(to);
            frame[54..56].copy_from_slice(&fp.to_be_bytes());
            frame[56..58].copy_from_slice(&tp.to_be_bytes());
        };
        make(&mut frame, &a, &b, 1234, 22);
        let ((fa, pa), (fb, pb)) = flow_of(&frame).unwrap();
        assert_eq!((pa, pb), (1234, 22));
        assert_eq!(fa, [0 ^ 4 ^ 8 ^ 12, 1 ^ 5 ^ 9 ^ 13, 2 ^ 6 ^ 10 ^ 14, 3 ^ 7 ^ 11 ^ 15]);
        assert_ne!(fa, fb);
        let there = pair_for_frame(&frame, 4);
        make(&mut frame, &b, &a, 22, 1234);
        assert_eq!(pair_for_frame(&frame, 4), there);
    }
}
