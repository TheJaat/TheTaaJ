//! Segments coming in joined (net-fast-1): what Linux calls GRO, done
//! by the card's driver for a card that joins nothing itself.
//!
//! A card hands the driver one frame at a time, and a stream of TCP
//! data in arrives as one 1460-byte segment a frame. Each frame then
//! costs a record in the ring to the network service, a pass of the
//! stack, and an acknowledgment every second one. Linux joins the
//! segments of one connection that arrive together into one before its
//! stack sees them (`tcp_gro_receive`); a virtio card on a tap does the
//! same for TheTaaJ since K228 step 3 (GUEST_TSO4), but QEMU's own
//! network and every other card here do not. `Joiner` does it in the
//! driver, after the card and before the ring: in order, data after
//! data, one connection's - and only what the rules below allow, so the
//! stack gets exactly the bytes it would have got, in the same order,
//! with the same headers but for the lengths.
//!
//! A segment is joined to the one held only if all of this holds (Linux's
//! rules, a little stricter):
//!
//!   - IPv4 without options, not a fragment, TCP, at least one byte of
//!     data, and no SYN, FIN, RST, URG, CWR or ECE: ACK, perhaps PSH;
//!   - its checksums right (the IPv4 header's and the TCP segment's),
//!     summed here if the card did not check them;
//!   - the same Ethernet header, the same IPv4 header but for the
//!     length, the number and the checksum, the same ports,
//!     acknowledgment, window, flags (but PSH) and options - timestamps
//!     included;
//!   - its first byte the one after the last held (no gap, nothing
//!     sent again), and no more data than the first segment held (each
//!     full-sized; a shorter one, or one with PSH, ends the join);
//!   - the whole within an IPv4 packet's 65535 bytes.
//!
//! Anything else first lets go of what is held, then goes on alone, as
//! it came. So nothing is ever held back past a frame that is not
//! joined, and the driver lets go of the rest at the end of each batch
//! from the card (`flush`): no frame waits for one that has not come.
//!
//! A joined frame goes on as checked: every piece's sums were right. Its
//! IPv4 header is made right (the length and the sum), its TCP sum is
//! the first piece's - not the whole's - as a card's joined segments
//! come (virtio's DATA_VALID): whoever reads it must take it as checked,
//! which the ring's CHECKED tag says. A frame not joined goes on as it
//! came, checked if the card or this checked it; a frame whose sums are
//! wrong goes on unchecked, for the stack to count and drop.

use crate::checksum;
use crate::wire::pseudo;
use crate::{Ip, Ipv4};
use alloc::boxed::Box;

/// The longest frame a join makes: the Ethernet header and an IPv4
/// packet's most (as abi::nic::JOINED_MAX, which the driver asserts).
pub const JOINED_MAX: usize = ETHERNET + 65535;

const ETHERNET: usize = 14;
const IP: usize = 20;
const TCP: usize = 20;
const IPV4: [u8; 2] = [0x08, 0x00];
const PROTOCOL_TCP: u8 = 6;
const FIN: u8 = 0x01;
const SYN: u8 = 0x02;
const RST: u8 = 0x04;
const PSH: u8 = 0x08;
const URG: u8 = 0x20;
const ECE: u8 = 0x40;
const CWR: u8 = 0x80;

/// What was learnt of a frame that may be joined: where its parts are.
#[derive(Clone, Copy)]
struct Segment {
    /// Where the data starts (the headers' length) and ends (the IPv4
    /// packet's end: any padding after it is not data).
    data: usize,
    end: usize,
    sequence: u32,
    flags: u8,
}

impl Segment {
    /// The frame's parts, if it is a segment the rules let be joined -
    /// every length checked against the frame, as it came from outside.
    fn of(frame: &[u8]) -> Option<Segment> {
        let ip = frame.get(ETHERNET..ETHERNET + IP)?;
        if frame[12..14] != IPV4 || ip[0] != 0x45 || ip[9] != PROTOCOL_TCP {
            return None;
        }
        // Not a fragment: no "more fragments", no offset (DF may be set).
        if u16::from_be_bytes([ip[6], ip[7]]) & 0x3FFF != 0 {
            return None;
        }
        let length = usize::from(u16::from_be_bytes([ip[2], ip[3]]));
        let end = ETHERNET + length;
        if length < IP + TCP || end > frame.len() {
            return None;
        }
        let tcp = &frame[ETHERNET + IP..end];
        let header = usize::from(tcp[12] >> 4) * 4;
        if header < TCP || header > tcp.len() {
            return None;
        }
        let flags = tcp[13];
        let data = ETHERNET + IP + header;
        if data == end || flags & (SYN | FIN | RST | URG | CWR | ECE) != 0 {
            return None;
        }
        Some(Segment { data, end, sequence: u32::from_be_bytes([tcp[4], tcp[5], tcp[6], tcp[7]]), flags })
    }
}

/// Whether the IPv4 header's sum is right (`Segment::of` checked that
/// the header is there).
fn ip_sum_right(frame: &[u8]) -> bool {
    checksum::of(&frame[ETHERNET..ETHERNET + IP]) == 0
}

/// Whether the TCP segment's sum is right.
fn tcp_sum_right(frame: &[u8], segment: &Segment) -> bool {
    let ip = &frame[ETHERNET..ETHERNET + IP];
    let (source, destination) = (Ipv4([ip[12], ip[13], ip[14], ip[15]]), Ipv4([ip[16], ip[17], ip[18], ip[19]]));
    let tcp = &frame[ETHERNET + IP..segment.end];
    checksum::finish(checksum::add(pseudo(Ip::V4(source), Ip::V4(destination), PROTOCOL_TCP, tcp.len()), tcp)) == 0
}

/// Whether the headers of a segment (`next`, whose data starts at
/// `data`) match those held (`held`) but for what joining changes: the
/// IPv4 length (2-3), number (4-5) and sum (10-11), the TCP sequence
/// number (4-7), sum (16-17) and PSH.
fn same_headers(held: &[u8], next: &[u8], data: usize) -> bool {
    let tcp = ETHERNET + IP;
    held.len() >= data
        && next.len() >= data
        && held[..ETHERNET + 2] == next[..ETHERNET + 2]
        && held[ETHERNET + 6..ETHERNET + 10] == next[ETHERNET + 6..ETHERNET + 10]
        && held[ETHERNET + 12..tcp + 4] == next[ETHERNET + 12..tcp + 4]
        && held[tcp + 8..tcp + 13] == next[tcp + 8..tcp + 13]
        && held[tcp + 13] & !PSH == next[tcp + 13] & !PSH
        && held[tcp + 14..tcp + 16] == next[tcp + 14..tcp + 16]
        && held[tcp + 18..data] == next[tcp + 18..data]
}

/// What `Joiner::feed` and `flush` hand on, in order: a frame, and
/// whether its checksums are known to be right.
pub type Pass<'a> = dyn FnMut(&[u8], bool) + 'a;

/// One connection's segments being joined: the frame so far.
pub struct Joiner {
    /// The frame being joined (JOINED_MAX bytes, on the heap), and how
    /// much of it is held: 0, nothing.
    held: Box<[u8]>,
    length: usize,
    /// Where its data starts; the data of its first segment (each next
    /// one may have as much, no more); the sequence number its next
    /// byte must have; how many segments it holds.
    data: usize,
    size: usize,
    next: u32,
    count: u32,
    /// The most data one join holds (`with_limit`).
    limit: usize,
    /// Frames joined, and the segments that went into them (for a
    /// driver's counters).
    pub joined: u64,
    pub segments: u64,
}

impl Default for Joiner {
    fn default() -> Joiner {
        Joiner::new()
    }
}

impl Joiner {
    pub fn new() -> Joiner {
        Joiner::with_limit(JOINED_MAX)
    }

    /// A joiner that joins at most `limit` bytes of data into one frame
    /// (and never more than JOINED_MAX bytes in all).
    pub fn with_limit(limit: usize) -> Joiner {
        Joiner { held: alloc::vec![0u8; JOINED_MAX].into_boxed_slice(), length: 0, data: 0, size: 0, next: 0, count: 0, limit, joined: 0, segments: 0 }
    }

    /// Whether a frame is held.
    pub fn holding(&self) -> bool {
        self.length > 0
    }

    /// One frame from the card; `checked` if the card checked its sums.
    /// Everything that goes on, goes to `pass`, in order.
    pub fn feed(&mut self, frame: &[u8], checked: bool, pass: &mut Pass<'_>) {
        let Some(segment) = Segment::of(frame) else {
            self.flush(pass);
            pass(frame, checked);
            return;
        };
        // The IPv4 header's sum always (a card that checked "the sums"
        // may have checked only TCP's, as virtio's DATA_VALID says, and a
        // joined frame gets a new one); TCP's unless the card checked it.
        if !ip_sum_right(frame) || (!checked && !tcp_sum_right(frame, &segment)) {
            self.flush(pass);
            pass(frame, checked);
            return;
        }
        let size = segment.end - segment.data;
        // (While a frame is held, `length` >= `data`.)
        let joins = self.length > 0
            && segment.data == self.data
            && segment.sequence == self.next
            && size <= self.size
            && self.length + size <= JOINED_MAX
            && self.length - self.data + size <= self.limit
            && same_headers(&self.held[..self.length], frame, self.data);
        if joins {
            self.held[self.length..self.length + size].copy_from_slice(&frame[segment.data..segment.end]);
            self.length += size;
            self.next = self.next.wrapping_add(size as u32);
            self.count += 1;
            self.held[ETHERNET + IP + 13] |= segment.flags & PSH;
            // A shorter segment, or one with PSH, is the last; so is one
            // after which no other full one would fit.
            if size < self.size || segment.flags & PSH != 0 || !self.room_for_another() {
                self.flush(pass);
            }
            return;
        }
        self.flush(pass);
        // One that ends a join anyway goes on at once, as it is: with
        // PSH, or so long that no other could join it (a segment the
        // card joined already, K228) - not copied for nothing.
        if segment.flags & PSH != 0 || size + size > self.limit || segment.end + size > JOINED_MAX {
            pass(&frame[..segment.end], true);
            return;
        }
        self.held[..segment.end].copy_from_slice(&frame[..segment.end]);
        self.length = segment.end;
        self.data = segment.data;
        self.size = size;
        self.next = segment.sequence.wrapping_add(size as u32);
        self.count = 1;
    }

    /// Whether another segment as long as the first fits what is held
    /// (only asked while one is held).
    fn room_for_another(&self) -> bool {
        self.length + self.size <= JOINED_MAX && self.length - self.data + self.size <= self.limit
    }

    /// Lets go of the frame held, if any: one segment as it came, several
    /// as one with its IPv4 length and sum made right.
    pub fn flush(&mut self, pass: &mut Pass<'_>) {
        if self.length == 0 {
            return;
        }
        if self.count > 1 {
            let total = (self.length - ETHERNET) as u16;
            let ip = &mut self.held[ETHERNET..ETHERNET + IP];
            ip[2..4].copy_from_slice(&total.to_be_bytes());
            ip[10..12].copy_from_slice(&[0, 0]);
            let sum = checksum::of(ip);
            ip[10..12].copy_from_slice(&sum.to_be_bytes());
            self.joined += 1;
            self.segments += u64::from(self.count);
        }
        let length = core::mem::take(&mut self.length);
        pass(&self.held[..length], true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    const FROM: Ipv4 = Ipv4([10, 0, 2, 2]);
    const TO: Ipv4 = Ipv4([10, 0, 2, 15]);

    /// A segment as a card hands it over: Ethernet, IPv4, TCP with the
    /// timestamps option (12 bytes), `data`, right sums - and `pad`
    /// bytes of Ethernet padding after the packet.
    fn segment(sequence: u32, data: &[u8], flags: u8, pad: usize) -> Vec<u8> {
        let header = TCP + 12;
        let length = IP + header + data.len();
        let mut f = alloc::vec![0u8; ETHERNET + length + pad];
        f[..6].copy_from_slice(&[0x52, 0x54, 0, 0x12, 0x34, 0x56]);
        f[6..12].copy_from_slice(&[0x52, 0x55, 10, 0, 2, 2]);
        f[12..14].copy_from_slice(&IPV4);
        let ip = &mut f[ETHERNET..ETHERNET + IP];
        ip[0] = 0x45;
        ip[2..4].copy_from_slice(&(length as u16).to_be_bytes());
        ip[4..6].copy_from_slice(&(sequence as u16).to_be_bytes());
        ip[6] = 0x40; // DF
        ip[8] = 64;
        ip[9] = PROTOCOL_TCP;
        ip[12..16].copy_from_slice(&FROM.0);
        ip[16..20].copy_from_slice(&TO.0);
        let sum = checksum::of(ip);
        ip[10..12].copy_from_slice(&sum.to_be_bytes());
        let t = ETHERNET + IP;
        f[t..t + 2].copy_from_slice(&80u16.to_be_bytes());
        f[t + 2..t + 4].copy_from_slice(&40000u16.to_be_bytes());
        f[t + 4..t + 8].copy_from_slice(&sequence.to_be_bytes());
        f[t + 8..t + 12].copy_from_slice(&7777u32.to_be_bytes());
        f[t + 12] = ((header / 4) as u8) << 4;
        f[t + 13] = flags;
        f[t + 14..t + 16].copy_from_slice(&502u16.to_be_bytes());
        f[t + 20..t + 32].copy_from_slice(&[1, 1, 8, 10, 0, 0, 0, 9, 0, 0, 0, 3]);
        f[t + header..t + header + data.len()].copy_from_slice(data);
        let sum = checksum::finish(checksum::add(pseudo(Ip::V4(FROM), Ip::V4(TO), PROTOCOL_TCP, header + data.len()), &f[t..ETHERNET + length]));
        f[t + 16..t + 18].copy_from_slice(&sum.to_be_bytes());
        f
    }

    /// Both sums of a segment (no padding) made right again after a change.
    fn reseal(f: &mut [u8]) {
        f[ETHERNET + 10..ETHERNET + 12].fill(0);
        let sum = checksum::of(&f[ETHERNET..ETHERNET + IP]);
        f[ETHERNET + 10..ETHERNET + 12].copy_from_slice(&sum.to_be_bytes());
        let t = ETHERNET + IP;
        f[t + 16..t + 18].fill(0);
        let ip = &f[ETHERNET..t];
        let (from, to) = (Ipv4([ip[12], ip[13], ip[14], ip[15]]), Ipv4([ip[16], ip[17], ip[18], ip[19]]));
        let sum = checksum::finish(checksum::add(pseudo(Ip::V4(from), Ip::V4(to), PROTOCOL_TCP, f.len() - t), &f[t..]));
        f[t + 16..t + 18].copy_from_slice(&sum.to_be_bytes());
    }

    #[test]
    fn a_short_segment_after_a_join_is_taken_alone() {
        // After a join is let go, a segment shorter than the headers
        // held (a keystroke) - and a one-byte one with PSH.
        let mut joiner = Joiner::new();
        let frames = [
            (segment(0, &bytes(0, 1448), ACK, 0), false),
            (segment(1448, &bytes(1448, 1448), ACK, 0), false),
            (segment(2896, &bytes(2896, 10), ACK, 0), false),
            (segment(2906, &bytes(2906, 1), ACK | PSH, 0), false),
        ];
        let out = run(&mut joiner, &frames);
        let sizes: Vec<usize> = out.iter().map(|(f, _)| parts(f).1.len()).collect();
        assert_eq!(sizes, [2906, 1]);
        joiner.flush(&mut |_, _| panic!("nothing held"));
        let out = run(&mut joiner, &[(segment(5000, &bytes(0, 5), ACK, 0), false)]);
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn a_wrong_ipv4_sum_is_never_joined_even_if_the_card_checked() {
        // A card's "checked" may cover TCP's sum only (virtio's
        // DATA_VALID): the IPv4 header's is summed here anyway, before a
        // joined frame gets a new one.
        let mut joiner = Joiner::new();
        let mut bad = segment(1448, &bytes(1448, 1448), ACK, 0);
        bad[ETHERNET + 4] ^= 1; // the number, with the sum not made again
        let out = run(&mut joiner, &[(segment(0, &bytes(0, 1448), ACK, 0), true), (bad.clone(), true), (segment(2896, &bytes(2896, 1448), ACK, 0), true)]);
        assert_eq!(out.len(), 3);
        assert_eq!(out[1], (bad, true), "as it came: the stack sums the IPv4 header itself");
        assert_eq!(joiner.joined, 0);
    }

    #[test]
    fn a_segment_no_other_could_join_goes_straight_on() {
        // A segment the card joined already (K228), longer than half the
        // limit: passed on as it came, not held.
        let mut joiner = Joiner::with_limit(16 * 1024);
        let mut passed = Vec::new();
        joiner.feed(&segment(0, &bytes(0, 9000), ACK, 0), true, &mut |f, c| passed.push((f.to_vec(), c)));
        assert_eq!(passed.len(), 1, "not held");
        assert!(!joiner.holding());
        assert_eq!(parts(&passed[0].0).1.len(), 9000);
    }

    const ACK: u8 = 0x10;

    fn bytes(from: usize, n: usize) -> Vec<u8> {
        (from..from + n).map(|i| (i * 7 + i / 251) as u8).collect()
    }

    /// Feeds `frames` (each checked or not), then flushes: what went on.
    fn run(joiner: &mut Joiner, frames: &[(Vec<u8>, bool)]) -> Vec<(Vec<u8>, bool)> {
        let mut out = Vec::new();
        for (frame, checked) in frames {
            joiner.feed(frame, *checked, &mut |f, c| out.push((f.to_vec(), c)));
        }
        joiner.flush(&mut |f, c| out.push((f.to_vec(), c)));
        out
    }

    /// A joined frame's parts: its sequence number, data, flags, and
    /// whether its IPv4 header is whole.
    fn parts(frame: &[u8]) -> (u32, Vec<u8>, u8, bool) {
        let s = Segment::of(frame).expect("a segment");
        let ip_ok = checksum::of(&frame[ETHERNET..ETHERNET + IP]) == 0 && ETHERNET + usize::from(u16::from_be_bytes([frame[16], frame[17]])) == frame.len();
        (s.sequence, frame[s.data..s.end].to_vec(), s.flags, ip_ok)
    }

    #[test]
    fn full_segments_in_order_are_joined_into_one() {
        let mut joiner = Joiner::new();
        let frames: Vec<_> = (0..10).map(|n| (segment(1000 + n * 1448, &bytes(n as usize * 1448, 1448), ACK, 0), false)).collect();
        let out = run(&mut joiner, &frames);
        assert_eq!(out.len(), 1);
        let (sequence, data, flags, ip_ok) = parts(&out[0].0);
        assert!(out[0].1, "checked");
        assert_eq!(sequence, 1000);
        assert_eq!(data, bytes(0, 14480));
        assert_eq!(flags, ACK);
        assert!(ip_ok, "the IPv4 length and sum made right");
        assert_eq!((joiner.joined, joiner.segments), (1, 10));
        // The headers but the lengths as the first segment's.
        assert_eq!(out[0].0[..ETHERNET + 2], frames[0].0[..ETHERNET + 2]);
        assert_eq!(out[0].0[ETHERNET + IP..ETHERNET + IP + 16], frames[0].0[ETHERNET + IP..ETHERNET + IP + 16]);
    }

    #[test]
    fn a_short_segment_or_psh_ends_the_join() {
        let mut joiner = Joiner::new();
        let frames = [
            (segment(0, &bytes(0, 1448), ACK, 0), true),
            (segment(1448, &bytes(1448, 100), ACK, 0), true),
            (segment(1548, &bytes(1548, 1448), ACK, 0), true),
            (segment(2996, &bytes(2996, 1448), ACK | PSH, 0), true),
            (segment(4444, &bytes(4444, 1448), ACK | PSH, 0), true),
        ];
        let out = run(&mut joiner, &frames);
        let got: Vec<_> = out.iter().map(|(f, _)| parts(f)).collect();
        assert_eq!(got.len(), 3);
        assert_eq!((got[0].0, got[0].1.len(), got[0].2), (0, 1548, ACK));
        assert_eq!((got[1].0, got[1].1.len(), got[1].2), (1548, 2896, ACK | PSH), "PSH carried to the joined frame");
        assert_eq!((got[2].0, got[2].1.len(), got[2].2), (4444, 1448, ACK | PSH), "one with PSH alone goes on at once");
        assert!(!joiner.holding());
        let all: Vec<u8> = got.iter().flat_map(|g| g.1.clone()).collect();
        assert_eq!(all, bytes(0, 5892), "every byte, in order");
        // A bigger one than the first ends it too, and starts the next.
        let frames = [(segment(0, &bytes(0, 500), ACK, 0), true), (segment(500, &bytes(500, 1448), ACK, 0), true)];
        let out = run(&mut joiner, &frames);
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn a_gap_a_resend_or_another_connection_is_not_joined() {
        let mut joiner = Joiner::new();
        let mut other = segment(1448, &bytes(1448, 1448), ACK, 0);
        other[ETHERNET + IP + 1] ^= 1; // another port: its sum is now wrong, so checked
        let frames = [
            (segment(0, &bytes(0, 1448), ACK, 0), true),
            (segment(2896, &bytes(2896, 1448), ACK, 0), true), // past a gap (reordered)
            (segment(1448, &bytes(1448, 1448), ACK, 0), true), // the gap filled: behind
            (segment(1448, &bytes(1448, 1448), ACK, 0), true), // sent again
            (other, true),
        ];
        let out = run(&mut joiner, &frames);
        let sequences: Vec<u32> = out.iter().map(|(f, _)| parts(f).0).collect();
        assert_eq!(sequences, [0, 2896, 1448, 1448, 1448], "each alone, in the order they came");
        assert_eq!(joiner.joined, 0);
    }

    #[test]
    fn different_headers_are_not_joined() {
        // Each change to the second segment's headers that must keep it
        // apart, with both sums made right after the change: refused for
        // the header, not for a sum.
        let changes: &[(&str, fn(&mut Vec<u8>))] = &[
            ("acknowledgment", |f| f[ETHERNET + IP + 11] ^= 1),
            ("window", |f| f[ETHERNET + IP + 15] ^= 1),
            ("timestamp", |f| f[ETHERNET + IP + 27] ^= 1),
            ("source port", |f| f[ETHERNET + IP + 1] ^= 1),
            ("TTL", |f| f[ETHERNET + 8] ^= 1),
            ("TOS", |f| f[ETHERNET + 1] ^= 4),
            ("source address", |f| f[ETHERNET + 15] ^= 1),
            ("Ethernet source", |f| f[11] ^= 1),
            ("DF", |f| f[ETHERNET + 6] ^= 0x40),
            ("ACK cleared", |f| f[ETHERNET + IP + 13] &= !ACK),
            ("a reserved bit", |f| f[ETHERNET + IP + 12] |= 1),
            ("the urgent pointer", |f| f[ETHERNET + IP + 19] ^= 1),
        ];
        for (what, change) in changes {
            let mut second = segment(1448, &bytes(1448, 1448), ACK, 0);
            change(&mut second);
            reseal(&mut second);
            assert!(ip_sum_right(&second) && tcp_sum_right(&second, &Segment::of(&second).unwrap()), "{what}");
            let mut joiner = Joiner::new();
            let out = run(&mut joiner, &[(segment(0, &bytes(0, 1448), ACK, 0), false), (second, false)]);
            assert_eq!(out.len(), 2, "{what}");
            assert_eq!(joiner.joined, 0, "{what}");
        }
    }

    #[test]
    fn what_may_not_be_joined_goes_on_as_it_came() {
        let mut joiner = Joiner::new();
        let mut options = segment(0, &bytes(0, 100), ACK, 0);
        options[ETHERNET] = 0x46; // IPv4 options
        let mut fragment = segment(0, &bytes(0, 100), ACK, 0);
        fragment[ETHERNET + 6] |= 0x20; // more fragments
        let mut last_fragment = segment(0, &bytes(0, 100), ACK, 0);
        last_fragment[ETHERNET + 7] = 1; // an offset, and no more
        // Its IPv4 sum made again: refused for the offset, not the sum.
        last_fragment[ETHERNET + 10..ETHERNET + 12].fill(0);
        let sum = checksum::of(&last_fragment[ETHERNET..ETHERNET + IP]);
        last_fragment[ETHERNET + 10..ETHERNET + 12].copy_from_slice(&sum.to_be_bytes());
        let mut udp = segment(0, &bytes(0, 100), ACK, 0);
        udp[ETHERNET + 9] = 17;
        let mut arp = segment(0, &bytes(0, 100), ACK, 0);
        arp[12..14].copy_from_slice(&[0x08, 0x06]);
        let mut short = segment(0, &bytes(0, 100), ACK, 0);
        short.truncate(ETHERNET + IP + 10);
        let mut long_length = segment(0, &bytes(0, 100), ACK, 0);
        long_length[ETHERNET + 2..ETHERNET + 4].copy_from_slice(&2000u16.to_be_bytes());
        let mut offset = segment(0, &bytes(0, 10), ACK, 0);
        offset[ETHERNET + IP + 12] = 0xF0; // 60-byte TCP header, past the packet's 42
        let mut tiny_offset = segment(0, &bytes(0, 100), ACK, 0);
        tiny_offset[ETHERNET + IP + 12] = 0x40; // 16 bytes: less than a header
        let held = segment(5000, &bytes(0, 1448), ACK, 0);
        for (what, frame) in [
            ("no data", segment(0, &[], ACK, 0)),
            ("SYN", segment(0, &bytes(0, 10), SYN | ACK, 0)),
            ("FIN", segment(0, &bytes(0, 10), FIN | ACK, 0)),
            ("RST", segment(0, &bytes(0, 10), RST, 0)),
            ("URG", segment(0, &bytes(0, 10), URG | ACK, 0)),
            ("ECE", segment(0, &bytes(0, 10), ECE | ACK, 0)),
            ("CWR", segment(0, &bytes(0, 10), CWR | ACK, 0)),
            ("IPv4 options", options),
            ("a fragment", fragment),
            ("the last fragment", last_fragment),
            ("UDP", udp),
            ("not IPv4", arp),
            ("shorter than its headers", short),
            ("shorter than its IPv4 length", long_length),
            ("a TCP header past the packet", offset),
            ("a TCP header too short", tiny_offset),
        ] {
            for checked in [false, true] {
                let out = run(&mut joiner, &[(held.clone(), true), (frame.clone(), checked)]);
                assert_eq!(out.len(), 2, "{what}");
                assert_eq!(out[0].0, held, "{what}: the one held let go first");
                assert_eq!(out[1], (frame.clone(), checked), "{what}: as it came");
            }
        }
    }

    #[test]
    fn wrong_sums_go_on_unchecked_and_alone() {
        let mut joiner = Joiner::new();
        let mut bad_tcp = segment(1448, &bytes(1448, 1448), ACK, 0);
        bad_tcp[ETHERNET + IP + 40] ^= 1; // a byte of data
        let mut bad_ip = segment(1448, &bytes(1448, 1448), ACK, 0);
        bad_ip[ETHERNET + 8] ^= 1; // TTL, with the IPv4 sum not made again
        for bad in [bad_tcp, bad_ip] {
            let out = run(&mut joiner, &[(segment(0, &bytes(0, 1448), ACK, 0), false), (bad.clone(), false), (segment(2896, &bytes(2896, 1448), ACK, 0), false)]);
            assert_eq!(out.len(), 3);
            assert_eq!(out[1], (bad, false), "unchecked, as it came");
            assert!(out[0].1 && out[2].1, "the right ones checked");
            // The card's word is taken: checked by the card, not summed.
            let mut wrong = segment(1448, &bytes(1448, 1448), ACK, 0);
            wrong[ETHERNET + IP + 16] ^= 1;
            let out = run(&mut joiner, &[(segment(0, &bytes(0, 1448), ACK, 0), true), (wrong, true)]);
            assert_eq!(out.len(), 1, "checked by the card: joined");
        }
    }

    #[test]
    fn padding_is_not_data() {
        let mut joiner = Joiner::new();
        let out = run(&mut joiner, &[(segment(0, &bytes(0, 6), ACK, 40), false), (segment(6, &bytes(6, 6), ACK, 40), false)]);
        assert_eq!(out.len(), 1);
        let (_, data, _, ip_ok) = parts(&out[0].0);
        assert_eq!(data, bytes(0, 12));
        assert!(ip_ok);
    }

    #[test]
    fn a_join_stops_at_an_ipv4_packets_most_and_sequence_numbers_wrap() {
        let mut joiner = Joiner::new();
        let start = u32::MAX - 3000;
        let frames: Vec<_> = (0..60).map(|n| (segment(start.wrapping_add(n * 1448), &bytes(n as usize * 1448, 1448), ACK, 0), true)).collect();
        let out = run(&mut joiner, &frames);
        assert!(out.len() >= 2);
        let mut next = start;
        let mut all = Vec::new();
        for (frame, checked) in &out {
            assert!(*checked);
            assert!(frame.len() <= JOINED_MAX);
            let (sequence, data, _, ip_ok) = parts(frame);
            assert!(ip_ok);
            assert_eq!(sequence, next, "no gap, across the wrap");
            next = next.wrapping_add(data.len() as u32);
            all.extend(data);
        }
        assert_eq!(all, bytes(0, 60 * 1448));
        // The first holds as many whole segments as fit: 45 of 1448.
        assert_eq!(parts(&out[0].0).1.len(), (65535 - IP - TCP - 12) / 1448 * 1448);
    }

    #[test]
    fn a_limit_lets_go_as_soon_as_it_is_reached() {
        // 4 x 1448 at most: let go as soon as the fourth is in, without
        // waiting for the fifth - and a limit under two segments joins
        // nothing.
        let mut joiner = Joiner::with_limit(4 * 1448);
        let mut out = Vec::new();
        for n in 0..9u32 {
            joiner.feed(&segment(n * 1448, &bytes(n as usize * 1448, 1448), ACK, 0), true, &mut |f, c| out.push((f.to_vec(), c)));
            if n == 3 {
                assert_eq!(out.len(), 1, "let go with the fourth");
            }
        }
        joiner.flush(&mut |f, c| out.push((f.to_vec(), c)));
        let sizes: Vec<usize> = out.iter().map(|(f, _)| parts(f).1.len()).collect();
        assert_eq!(sizes, [5792, 5792, 1448]);
        let mut joiner = Joiner::with_limit(1448 * 2 - 1);
        let out = run(&mut joiner, &[(segment(0, &bytes(0, 1448), ACK, 0), true), (segment(1448, &bytes(1448, 1448), ACK, 0), true)]);
        assert_eq!(out.len(), 2);
        assert_eq!(joiner.joined, 0);
    }

    #[test]
    fn hostile_frames_never_panic() {
        // Random bytes, and real segments with random bytes changed:
        // nothing panics, every frame goes on, nothing longer than
        // JOINED_MAX - and, with nothing taken on the card's word, any
        // frame that goes on checked is a segment whose IPv4 header is
        // whole and as long as the frame.
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for trusting in [false, true] {
            let mut joiner = Joiner::new();
            let mut fed = 0usize;
            for round in 0..20_000u32 {
                let mut frame = if round % 3 == 0 {
                    (0..(next() % 200) as usize).map(|_| next() as u8).collect()
                } else {
                    segment(round / 3 * 100, &bytes(0, 100), ACK, (next() % 3) as usize)
                };
                for _ in 0..(next() % 4) {
                    if !frame.is_empty() {
                        let at = (next() as usize) % frame.len();
                        frame[at] = next() as u8;
                    }
                }
                let checked = trusting && next() % 4 == 0;
                fed += 1;
                let mut out = Vec::new();
                joiner.feed(&frame, checked, &mut |f, c| out.push((f.to_vec(), c)));
                for (f, c) in &out {
                    assert!(f.len() <= JOINED_MAX);
                    if *c && !trusting {
                        let s = Segment::of(f).expect("a checked frame is a segment");
                        assert_eq!(s.end, f.len());
                        assert_eq!(checksum::of(&f[ETHERNET..ETHERNET + IP]), 0);
                    }
                }
            }
            let mut rest = 0;
            joiner.flush(&mut |_, _| rest += 1);
            assert!(fed > 0 && rest <= 1);
        }
    }
}
