//! SNTP's client half (K156, TheTaaJ net-4): the time of day asked of a
//! time server (RFC 4330, NTP version 4's packet), as bytes. The network
//! service sends the question over UDP and sets the clock; nothing here
//! knows of sockets or clocks.
//!
//! A message is 48 bytes: a byte of leap indicator, version and mode,
//! the server's stratum, then four timestamps of which two matter here.
//! The client puts the time it sent the question in "transmit"; the
//! server copies that to "origin" in its answer - which is how the
//! answer is known to be this question's - and says when it received
//! the question ("receive") and when it answered ("transmit").
//!
//! A timestamp is 64 bits: seconds since 1 January 1900, and a binary
//! fraction of a second. The seconds wrap in 2036; times are taken to be
//! within 68 years of 2036's turn.

/// The port a time server listens on.
pub const PORT: u16 = 123;
/// A question or an answer: 48 bytes (no extensions, no keys).
pub const MESSAGE: usize = 48;

/// Seconds from 1900 to 1970.
const FROM_1900: u64 = 2_208_988_800;
const NANOS: u64 = 1_000_000_000;
/// Mode 3 is a client's question, 4 a server's answer.
const CLIENT: u8 = 3;
const SERVER: u8 = 4;
const VERSION: u8 = 4;
/// Leap indicator 3: the server's own clock is not set.
const UNSYNCHRONIZED: u8 = 3;

/// Nanoseconds since 1970 as an NTP timestamp.
pub fn to_timestamp(nanoseconds: u64) -> u64 {
    let seconds = nanoseconds / NANOS + FROM_1900;
    let fraction = ((nanoseconds % NANOS) << 32) / NANOS;
    (seconds & 0xFFFF_FFFF) << 32 | fraction
}

/// An NTP timestamp as nanoseconds since 1970 - in the era that puts it
/// nearest 2036's turn of the seconds (RFC 4330's rule): a seconds field
/// with its top bit clear is after 2036.
pub fn from_timestamp(timestamp: u64) -> u64 {
    let seconds = timestamp >> 32;
    let seconds = if seconds & 0x8000_0000 == 0 { seconds + (1 << 32) } else { seconds };
    let fraction = ((timestamp & 0xFFFF_FFFF) * NANOS) >> 32;
    (seconds - FROM_1900) * NANOS + fraction
}

/// The question: version 4, a client's, and `now` (nanoseconds since
/// 1970, the clock as it is) as its transmit timestamp.
pub fn question(now: u64) -> [u8; MESSAGE] {
    let mut out = [0u8; MESSAGE];
    out[0] = VERSION << 3 | CLIENT;
    out[40..48].copy_from_slice(&to_timestamp(now).to_be_bytes());
    out
}

/// What an answer says, in nanoseconds since 1970.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Answer {
    /// When the server received the question, and when it answered.
    pub received: u64,
    pub answered: u64,
    /// How far the server is from a reference clock: 1 is one hop.
    pub stratum: u8,
}

impl Answer {
    /// How far this clock is behind the server's, in nanoseconds
    /// (negative: ahead), from when the question left (`sent`) and the
    /// answer came (`back`), by this clock: the average of the two legs
    /// (NTP's offset), so a symmetric path cancels out.
    pub fn offset(&self, sent: u64, back: u64) -> i64 {
        let there = self.received as i128 - sent as i128;
        let here = self.answered as i128 - back as i128;
        ((there + here) / 2) as i64
    }
}

/// The answer to the question sent at `sent` (its transmit timestamp,
/// as `question` wrote it). None if `reply` is not one: not a server's,
/// not to this question, a "kiss of death" (stratum 0), or from a
/// server whose own clock is not set.
pub fn answer(reply: &[u8], sent: u64) -> Option<Answer> {
    if reply.len() < MESSAGE {
        return None;
    }
    let (leap, version, mode) = (reply[0] >> 6, (reply[0] >> 3) & 7, reply[0] & 7);
    let stratum = reply[1];
    let stamp = |at: usize| u64::from_be_bytes([reply[at], reply[at + 1], reply[at + 2], reply[at + 3], reply[at + 4], reply[at + 5], reply[at + 6], reply[at + 7]]);
    if mode != SERVER || !(1..=4).contains(&version) || leap == UNSYNCHRONIZED || !(1..=15).contains(&stratum) {
        return None;
    }
    if stamp(24) != to_timestamp(sent) || stamp(40) == 0 {
        return None;
    }
    Some(Answer { received: from_timestamp(stamp(32)), answered: from_timestamp(stamp(40)), stratum })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2030-01-02 03:04:05 UTC.
    const WHEN: u64 = 1_893_553_445 * NANOS;

    /// A server's answer to `question`, saying it received it at
    /// `received` and answered at `answered`.
    fn reply(question: &[u8; MESSAGE], received: u64, answered: u64) -> [u8; MESSAGE] {
        let mut out = [0u8; MESSAGE];
        out[0] = VERSION << 3 | SERVER;
        out[1] = 1;
        out[24..32].copy_from_slice(&question[40..48]);
        out[32..40].copy_from_slice(&to_timestamp(received).to_be_bytes());
        out[40..48].copy_from_slice(&to_timestamp(answered).to_be_bytes());
        out
    }

    #[test]
    fn timestamps_there_and_back() {
        for nanoseconds in [0, WHEN, WHEN + 123_456_789, 2_085_978_496 * NANOS + 1] {
            let back = from_timestamp(to_timestamp(nanoseconds));
            assert!(back.abs_diff(nanoseconds) <= 1, "{nanoseconds} came back {back}");
        }
        // 1970 is 2208988800 seconds after 1900.
        assert_eq!(to_timestamp(0) >> 32, FROM_1900);
        // Past 2036's turn (2036-02-07 06:28:16): the seconds wrapped,
        // and are read in the next era.
        let after = ((1 << 32) - FROM_1900 + 10) * NANOS;
        assert!(to_timestamp(after) >> 32 < 100);
        assert_eq!(from_timestamp(to_timestamp(after)), after);
    }

    #[test]
    fn an_answer_and_the_offset() {
        // This clock says 1970 and a little; the server says 2030. The
        // way there takes 10 ms, the way back 10 ms.
        let sent = 5 * NANOS;
        let q = question(sent);
        assert_eq!(q[0], 0x23, "version 4, a client");
        let ms = 1_000_000;
        let r = reply(&q, WHEN + 10 * ms, WHEN + 11 * ms);
        let answer = answer(&r, sent).unwrap();
        assert_eq!(answer.stratum, 1);
        let back = sent + 21 * ms;
        // Set to the offset, this clock reads WHEN + 21 ms when the
        // answer came: the answer's time and the way back.
        let offset = answer.offset(sent, back);
        // (Within a nanosecond or two: a timestamp's fraction rounds.)
        assert!(((back as i64 + offset) as u64).abs_diff(WHEN + 21 * ms) <= 2);
    }

    #[test]
    fn what_is_not_an_answer() {
        let sent = 7 * NANOS;
        let q = question(sent);
        let good = reply(&q, WHEN, WHEN);
        assert!(answer(&good, sent).is_some());
        assert_eq!(answer(&good, sent + 1), None, "another question's");
        assert_eq!(answer(&good[..47], sent), None, "too short");
        let mut kiss = good;
        kiss[1] = 0;
        assert_eq!(answer(&kiss, sent), None, "a kiss of death");
        let mut unset = good;
        unset[0] |= UNSYNCHRONIZED << 6;
        assert_eq!(answer(&unset, sent), None, "a server whose clock is not set");
        let mut client = good;
        client[0] = VERSION << 3 | CLIENT;
        assert_eq!(answer(&client, sent), None, "a question, not an answer");
    }
}
