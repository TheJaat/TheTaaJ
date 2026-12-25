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

#[cfg(test)]
mod tests {
    use super::*;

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
}
