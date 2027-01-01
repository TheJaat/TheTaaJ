//! What the tunnel reads of the IP packets it carries: the version, the
//! two addresses, the length the header says (a received packet is cut
//! to it - the padding goes), and TCP's MSS option in a SYN, clamped.

use crate::allowedips::Address;

/// What a packet is, as far as the tunnel cares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packet {
    pub source: Address,
    pub destination: Address,
    /// Its length as its header says (at most the bytes there are).
    pub length: usize,
}

/// The packet at the start of `data`: IPv4 with a header of at least 20
/// bytes and a total length within `data`, or IPv6 with its 40 and its
/// payload within. None for anything else.
pub fn read(data: &[u8]) -> Option<Packet> {
    match data.first()? >> 4 {
        4 => {
            if data.len() < 20 {
                return None;
            }
            let header = usize::from(data[0] & 0xf) * 4;
            let length = usize::from(u16::from_be_bytes([data[2], data[3]]));
            if header < 20 || length < header || length > data.len() {
                return None;
            }
            Some(Packet { source: Address::V4(data[12..16].try_into().ok()?), destination: Address::V4(data[16..20].try_into().ok()?), length })
        }
        6 => {
            if data.len() < 40 {
                return None;
            }
            let length = 40 + usize::from(u16::from_be_bytes([data[4], data[5]]));
            if length > data.len() {
                return None;
            }
            Some(Packet { source: Address::V6(data[8..24].try_into().ok()?), destination: Address::V6(data[24..40].try_into().ok()?), length })
        }
        _ => None,
    }
}

/// An address no packet from a tunnel may carry (review 2, finding 2;
/// Linux's "martians"): a peer with AllowedIPs 0.0.0.0/0 - every VPN
/// provider's - passes the source check with any source, so without
/// this it could send as 127.0.0.1 or to it, and reach what listens on
/// the machine's loopback alone. As a source: "this network" (0/8),
/// loopback (127/8), multicast and the reserved block with the
/// broadcast (224/3), and IPv6's unspecified, loopback and multicast.
/// As a destination: 0/8 and loopback, either family.
pub fn martian(packet: &Packet) -> bool {
    let source = match packet.source {
        Address::V4(a) => a[0] == 0 || a[0] == 127 || a[0] >= 224,
        Address::V6(a) => a == [0; 16] || a == LOOPBACK6 || a[0] == 0xff,
    };
    let destination = match packet.destination {
        Address::V4(a) => a[0] == 0 || a[0] == 127,
        Address::V6(a) => a == [0; 16] || a == LOOPBACK6,
    };
    source || destination
}

const LOOPBACK6: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];

/// A UDP datagram's source and destination ports, if `data` is an IPv4
/// packet carrying the first bytes of one (not a later fragment).
pub fn udp_ports(data: &[u8]) -> Option<(u16, u16)> {
    let packet = read(data)?;
    if !matches!(packet.source, Address::V4(_)) || data[9] != 17 || u16::from_be_bytes([data[6], data[7]]) & 0x1fff != 0 {
        return None;
    }
    let at = usize::from(data[0] & 0xf) * 4;
    let udp = data.get(at..at + 4)?;
    Some((u16::from_be_bytes([udp[0], udp[1]]), u16::from_be_bytes([udp[2], udp[3]])))
}

/// One's-complement sum's incremental update (RFC 1624, eqn. 3): the
/// checksum `sum` after a 16-bit word changed from `old` to `new`.
fn adjust(sum: u16, old: u16, new: u16) -> u16 {
    let mut total = u32::from(!sum) + u32::from(!old) + u32::from(new);
    total = (total & 0xffff) + (total >> 16);
    total = (total & 0xffff) + (total >> 16);
    !(total as u16)
}

/// If `packet` (an IPv4 or IPv6 packet, whole) is a TCP SYN with an MSS
/// option greater than `most`, the option set to `most` and the TCP
/// checksum mended; true if it changed. Everything else is left alone:
/// a fragment, options that do not parse, a packet cut short.
pub fn clamp_mss(packet: &mut [u8], most: u16) -> bool {
    let Some(read) = read(packet) else { return false };
    let (protocol, at) = match read.source {
        Address::V4(_) => {
            // Only the first piece of a packet has the TCP header.
            if u16::from_be_bytes([packet[6], packet[7]]) & 0x1fff != 0 {
                return false;
            }
            (packet[9], usize::from(packet[0] & 0xf) * 4)
        }
        Address::V6(_) => (packet[6], 40),
    };
    if protocol != 6 {
        return false;
    }
    let packet = &mut packet[..read.length];
    if packet.len() < at + 20 || packet[at + 13] & 0x02 == 0 {
        return false;
    }
    let offset = usize::from(packet[at + 12] >> 4) * 4;
    if offset < 20 || at + offset > packet.len() {
        return false;
    }
    let mut option = at + 20;
    while option < at + offset {
        match packet[option] {
            0 => return false,
            1 => option += 1,
            kind => {
                let Some(&length) = packet.get(option + 1) else { return false };
                let length = usize::from(length);
                if length < 2 || option + length > at + offset {
                    return false;
                }
                if kind == 2 && length == 4 {
                    let old = u16::from_be_bytes([packet[option + 2], packet[option + 3]]);
                    if old <= most {
                        return false;
                    }
                    packet[option + 2..option + 4].copy_from_slice(&most.to_be_bytes());
                    // The option's word sits at an even offset from the
                    // TCP header only if `option` is even there; an odd
                    // one straddles two words of the sum - mend both.
                    let sum = u16::from_be_bytes([packet[at + 16], packet[at + 17]]);
                    let sum = if (option + 2 - at) % 2 == 0 {
                        adjust(sum, old, most)
                    } else {
                        let before = [old >> 8, old & 0xff];
                        let after = [most >> 8, most & 0xff];
                        // Bytes at option+2 (low half of the word that
                        // starts at option+1) and option+3 (high half of
                        // the next).
                        let first_old = u16::from_be_bytes([packet[option + 1], before[0] as u8]);
                        let first_new = u16::from_be_bytes([packet[option + 1], after[0] as u8]);
                        let second_old = u16::from_be_bytes([before[1] as u8, packet.get(option + 4).copied().unwrap_or(0)]);
                        let second_new = u16::from_be_bytes([after[1] as u8, packet.get(option + 4).copied().unwrap_or(0)]);
                        adjust(adjust(sum, first_old, first_new), second_old, second_new)
                    };
                    packet[at + 16..at + 18].copy_from_slice(&sum.to_be_bytes());
                    return true;
                }
                option += length;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn martians() {
        let v4 = |s: [u8; 4], d: [u8; 4]| Packet { source: Address::V4(s), destination: Address::V4(d), length: 20 };
        assert!(!martian(&v4([198, 51, 100, 7], [10, 99, 0, 2])));
        for source in [[127, 0, 0, 1], [0, 1, 2, 3], [224, 0, 0, 1], [255, 255, 255, 255], [240, 0, 0, 1]] {
            assert!(martian(&v4(source, [10, 99, 0, 2])), "{source:?}");
        }
        for destination in [[127, 0, 0, 1], [0, 0, 0, 0]] {
            assert!(martian(&v4([10, 99, 0, 1], destination)), "{destination:?}");
        }
        let v6 = |s: [u8; 16], d: [u8; 16]| Packet { source: Address::V6(s), destination: Address::V6(d), length: 40 };
        let mut global = [0u8; 16];
        global[0] = 0x20;
        global[15] = 1;
        assert!(!martian(&v6(global, global)));
        assert!(martian(&v6(LOOPBACK6, global)));
        assert!(martian(&v6(global, LOOPBACK6)));
        let mut multicast = [0u8; 16];
        multicast[0] = 0xff;
        assert!(martian(&v6(multicast, global)));
        assert!(martian(&v6([0; 16], global)));
    }

    /// The full one's-complement sum over a TCP segment and its IPv4
    /// pseudo-header - what the checksum field must make zero.
    fn tcp_sum_v4(packet: &[u8]) -> u16 {
        let at = usize::from(packet[0] & 0xf) * 4;
        let length = usize::from(u16::from_be_bytes([packet[2], packet[3]]));
        let segment = &packet[at..length];
        let mut total: u32 = 0;
        let mut add = |bytes: &[u8]| {
            for pair in bytes.chunks(2) {
                total += u32::from(u16::from_be_bytes([pair[0], *pair.get(1).unwrap_or(&0)]));
            }
        };
        add(&packet[12..20]);
        add(&[0, 6]);
        add(&(segment.len() as u16).to_be_bytes());
        add(segment);
        while total > 0xffff {
            total = (total & 0xffff) + (total >> 16);
        }
        !(total as u16)
    }

    fn syn(options: &[u8]) -> Vec<u8> {
        let tcp_length = 20 + options.len();
        let mut p = vec![0u8; 20 + tcp_length];
        p[0] = 0x45;
        p[2..4].copy_from_slice(&((20 + tcp_length) as u16).to_be_bytes());
        p[8] = 64;
        p[9] = 6;
        p[12..16].copy_from_slice(&[10, 99, 0, 2]);
        p[16..20].copy_from_slice(&[10, 99, 0, 1]);
        p[20..22].copy_from_slice(&49152u16.to_be_bytes());
        p[22..24].copy_from_slice(&80u16.to_be_bytes());
        p[32] = ((tcp_length / 4) as u8) << 4;
        p[33] = 0x02;
        p[40..].copy_from_slice(options);
        let sum = tcp_sum_v4(&p);
        p[36..38].copy_from_slice(&sum.to_be_bytes());
        assert_eq!(tcp_sum_v4(&p), 0);
        p
    }

    #[test]
    fn mss_clamped_and_the_checksum_still_right() {
        // MSS first, aligned.
        let mut p = syn(&[2, 4, 0x05, 0xb4, 1, 1, 1, 0]);
        assert!(clamp_mss(&mut p, 1380));
        assert_eq!(u16::from_be_bytes([p[42], p[43]]), 1380);
        assert_eq!(tcp_sum_v4(&p), 0);
        // After a NOP: the value at an odd offset, across two words.
        let mut p = syn(&[1, 2, 4, 0x05, 0xb4, 1, 1, 0]);
        assert!(clamp_mss(&mut p, 1380));
        assert_eq!(u16::from_be_bytes([p[43], p[44]]), 1380);
        assert_eq!(tcp_sum_v4(&p), 0);
        // Already small enough: untouched.
        let mut p = syn(&[2, 4, 0x02, 0x18, 0, 0, 0, 0]);
        let before = p.clone();
        assert!(!clamp_mss(&mut p, 1380));
        assert_eq!(p, before);
        // Not a SYN.
        let mut p = syn(&[2, 4, 0x05, 0xb4, 0, 0, 0, 0]);
        p[33] = 0x10;
        assert!(!clamp_mss(&mut p, 1380));
        // Options that run past the header: left alone.
        let mut p = syn(&[1, 1, 2, 9, 0, 0, 0, 0]);
        assert!(!clamp_mss(&mut p, 1380));
    }

    #[test]
    fn read_refuses_lengths_past_the_data() {
        let p = syn(&[2, 4, 5, 0xb4, 0, 0, 0, 0]);
        let packet = read(&p).unwrap();
        assert_eq!(packet.length, p.len());
        assert_eq!(packet.source, Address::V4([10, 99, 0, 2]));
        // Padding after the packet is not part of it.
        let mut padded = p.clone();
        padded.extend_from_slice(&[0; 12]);
        assert_eq!(read(&padded).unwrap().length, p.len());
        let mut long = p.clone();
        long[2..4].copy_from_slice(&1000u16.to_be_bytes());
        assert_eq!(read(&long), None);
        assert_eq!(read(&p[..19]), None);
        assert_eq!(read(&[0x60; 39]), None);
        assert_eq!(read(&[]), None);
        let mut bad_header = p.clone();
        bad_header[0] = 0x44;
        assert_eq!(read(&bad_header), None);
    }

    #[test]
    fn nothing_panics_on_any_short_input() {
        let mut state = 7u64;
        for _ in 0..200_000 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let length = (state % 80) as usize;
            let mut data: Vec<u8> = (0..length).map(|i| (state >> (i % 56)) as u8).collect();
            if let Some(first) = data.first_mut() {
                *first = if state & 1 == 0 { 0x45 } else { 0x60 };
            }
            let _ = read(&data);
            let _ = udp_ports(&data);
            let _ = clamp_mss(&mut data, 1380);
        }
    }
}
