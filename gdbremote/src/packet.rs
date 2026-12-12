//! The protocol's bytes (gdb's manual, "Overview" of the remote
//! protocol): a packet is `$`, its data, `#` and two hex digits - the
//! data's sum modulo 256. The receiver answers `+` (or `-`, to have it
//! sent again) until both agree to stop (QStartNoAckMode). A lone 0x03
//! is an interrupt: ^C while the program runs.

use alloc::vec::Vec;

/// The most a packet's data may hold here (PacketSize, as told in
/// qSupported's answer): larger ones are refused whole.
pub const PACKET_MAX: usize = 0x1000;

/// What came in.
#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    /// A whole packet, its checksum right: its data.
    Packet(Vec<u8>),
    /// `+`.
    Ack,
    /// `-`: the last packet sent is to be sent again.
    Nack,
    /// 0x03, outside a packet.
    Interrupt,
    /// A packet whose checksum was wrong, or that was too long: dropped
    /// (a `-` goes back, if acks are on).
    Bad,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Between,
    Data,
    Sum(Option<u8>),
}

/// Bytes in, events out.
#[derive(Debug)]
pub struct Framer {
    state: State,
    data: Vec<u8>,
    sum: u8,
    too_long: bool,
}

impl Default for Framer {
    fn default() -> Self {
        Framer::new()
    }
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

impl Framer {
    pub fn new() -> Framer {
        Framer { state: State::Between, data: Vec::new(), sum: 0, too_long: false }
    }

    /// Takes bytes; gives what they finished.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Event> {
        let mut events = Vec::new();
        for &byte in bytes {
            match self.state {
                State::Between => match byte {
                    b'$' => {
                        self.state = State::Data;
                        self.data.clear();
                        self.sum = 0;
                        self.too_long = false;
                    }
                    b'+' => events.push(Event::Ack),
                    b'-' => events.push(Event::Nack),
                    0x03 => events.push(Event::Interrupt),
                    // Anything else between packets is noise.
                    _ => {}
                },
                State::Data => match byte {
                    b'#' => self.state = State::Sum(None),
                    // A new start: what came before was cut off.
                    b'$' => {
                        events.push(Event::Bad);
                        self.data.clear();
                        self.sum = 0;
                        self.too_long = false;
                    }
                    _ => {
                        self.sum = self.sum.wrapping_add(byte);
                        if self.data.len() < PACKET_MAX {
                            self.data.push(byte);
                        } else {
                            self.too_long = true;
                        }
                    }
                },
                State::Sum(None) => self.state = State::Sum(Some(byte)),
                State::Sum(Some(high)) => {
                    self.state = State::Between;
                    let given = hex_digit(high).zip(hex_digit(byte)).map(|(h, l)| h << 4 | l);
                    if given == Some(self.sum) && !self.too_long {
                        events.push(Event::Packet(core::mem::take(&mut self.data)));
                    } else {
                        events.push(Event::Bad);
                    }
                }
            }
        }
        events
    }
}

/// `data` as a packet: `$`, the data with `$ # } *` escaped (`}` and the
/// byte XOR 0x20), `#`, the checksum.
pub fn frame(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 4);
    out.push(b'$');
    let mut sum = 0u8;
    for &byte in data {
        if matches!(byte, b'$' | b'#' | b'}' | b'*') {
            out.push(b'}');
            out.push(byte ^ 0x20);
            sum = sum.wrapping_add(b'}').wrapping_add(byte ^ 0x20);
        } else {
            out.push(byte);
            sum = sum.wrapping_add(byte);
        }
    }
    out.push(b'#');
    out.extend_from_slice(&hex(&[sum]));
    out
}

/// Binary data as an X packet carries it: `}` and the byte XOR 0x20 is
/// the byte. None if it ends after a `}`.
pub fn unescape(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len());
    let mut bytes = data.iter();
    while let Some(&byte) = bytes.next() {
        if byte == b'}' {
            out.push(bytes.next()? ^ 0x20);
        } else {
            out.push(byte);
        }
    }
    Some(out)
}

const DIGITS: &[u8; 16] = b"0123456789abcdef";

/// Bytes as lowercase hex.
pub fn hex(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(DIGITS[usize::from(byte >> 4)]);
        out.push(DIGITS[usize::from(byte & 15)]);
    }
    out
}

/// Hex as bytes; None for an odd length or a character that is not hex.
pub fn unhex(text: &[u8]) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 {
        return None;
    }
    text.chunks(2).map(|pair| Some(hex_digit(pair[0])? << 4 | hex_digit(pair[1])?)).collect()
}

/// A hex number (as addresses and lengths are written): at most 16
/// digits, at least one.
pub fn number(text: &[u8]) -> Option<u64> {
    if text.is_empty() || text.len() > 16 {
        return None;
    }
    text.iter().try_fold(0u64, |value, &digit| Some(value << 4 | u64::from(hex_digit(digit)?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_are_framed_and_checked() {
        let mut framer = Framer::new();
        // gdb's first words, an ack, an interrupt, noise.
        let events = framer.feed(b"+$qSupported:multiprocess+#c6\x03junk$g#67");
        assert_eq!(events, [Event::Ack, Event::Packet(b"qSupported:multiprocess+".to_vec()), Event::Interrupt, Event::Packet(b"g".to_vec())]);
        // A byte at a time is the same.
        let mut framer = Framer::new();
        let mut events = Vec::new();
        for &byte in b"$m4000,10#be-" {
            events.extend(framer.feed(&[byte]));
        }
        assert_eq!(events, [Event::Packet(b"m4000,10".to_vec()), Event::Nack]);
        // A wrong checksum, a checksum that is not hex, a packet cut off
        // by a new one.
        assert_eq!(Framer::new().feed(b"$g#68"), [Event::Bad]);
        assert_eq!(Framer::new().feed(b"$g#zz"), [Event::Bad]);
        assert_eq!(Framer::new().feed(b"$g$g#67"), [Event::Bad, Event::Packet(b"g".to_vec())]);
        // Too long: refused whole, and the next one still read.
        let mut long = alloc::vec![b'$'];
        long.extend(core::iter::repeat_n(b'a', PACKET_MAX + 1));
        let sum = (PACKET_MAX as u32 + 1).wrapping_mul(u32::from(b'a')) as u8;
        long.push(b'#');
        long.extend_from_slice(&hex(&[sum]));
        long.extend_from_slice(b"$g#67");
        assert_eq!(Framer::new().feed(&long), [Event::Bad, Event::Packet(b"g".to_vec())]);
    }

    #[test]
    fn framing_escapes_and_hex() {
        assert_eq!(frame(b"OK"), b"$OK#9a");
        assert_eq!(frame(b"a#b"), b"$a}\x03b#43", "# escaped as a brace and 0x03");
        assert_eq!(unescape(b"a}\x03b}]"), Some(b"a#b}".to_vec()));
        assert_eq!(unescape(b"ab}"), None);
        assert_eq!(hex(&[0x00, 0xab, 0xff]), b"00abff");
        assert_eq!(unhex(b"00AbfF"), Some(alloc::vec![0x00, 0xab, 0xff]));
        assert_eq!(unhex(b"abc"), None);
        assert_eq!(unhex(b"zz"), None);
        assert_eq!(number(b"7fffffffe000"), Some(0x7fff_ffff_e000));
        assert_eq!(number(b""), None);
        assert_eq!(number(b"12345678123456789"), None, "17 digits");
        assert_eq!(number(b"ffffffffffffffff"), Some(u64::MAX));
        assert_eq!(number(b"-1"), None);
    }
}
