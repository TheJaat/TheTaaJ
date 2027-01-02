//! The one-time secret a TCP client must give first (debug-auth-1).
//!
//! debugserver makes 16 random bytes for a session and writes them, as
//! 32 lowercase hexadecimal digits, where the person sent its output.
//! The client's first 33 bytes on a connection must be those digits and
//! a newline, before any packet of gdb's protocol: anyone else who can
//! reach the port - every program on the machine with the ordinary
//! network right - is refused without a byte answered.
//!
//! `Handshake` takes the connection's bytes as they come, in any pieces,
//! and says when it knows: `Accepted` with whatever came after the 33rd
//! byte (the protocol's first bytes, for the server), or `Refused`. The
//! comparison is in constant time: every one of the 33 bytes is compared,
//! the differences gathered into one accumulator, and the answer read
//! only at the end - how long it takes says nothing of where a guess
//! went wrong.

use alloc::vec::Vec;

/// How many random bytes a secret is.
pub const BYTES: usize = 16;
/// Its text: two hexadecimal digits a byte.
pub const DIGITS: usize = BYTES * 2;
/// What the client sends first: the digits and a newline.
pub const LINE: usize = DIGITS + 1;

/// A session's secret.
#[derive(Clone)]
pub struct Secret {
    line: [u8; LINE],
}

impl Secret {
    /// The secret of these random bytes.
    pub fn new(bytes: [u8; BYTES]) -> Secret {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut line = [b'\n'; LINE];
        for (i, byte) in bytes.iter().enumerate() {
            line[2 * i] = HEX[usize::from(byte >> 4)];
            line[2 * i + 1] = HEX[usize::from(byte & 0xf)];
        }
        Secret { line }
    }

    /// Its 32 digits, as they are written for the person.
    pub fn text(&self) -> &str {
        // Only ASCII digits and letters were put there.
        core::str::from_utf8(&self.line[..DIGITS]).unwrap_or("")
    }

    /// Whether `given` is the secret's line, all 33 bytes, compared in
    /// constant time. Anything not exactly 33 bytes long is not.
    pub fn matches(&self, given: &[u8]) -> bool {
        if given.len() != LINE {
            return false;
        }
        let mut difference = 0u8;
        for (a, b) in self.line.iter().zip(given) {
            difference |= a ^ b;
        }
        core::hint::black_box(difference) == 0
    }
}

/// Where a connection's handshake stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stand {
    /// Not all 33 bytes have come yet.
    Waiting,
    /// The secret was given; these bytes came after it.
    Accepted(Vec<u8>),
    /// The 33 bytes were not the secret.
    Refused,
}

/// One connection's first 33 bytes, gathered.
pub struct Handshake {
    secret: Secret,
    got: [u8; LINE],
    count: usize,
    decided: bool,
}

impl Handshake {
    pub fn new(secret: &Secret) -> Handshake {
        Handshake { secret: secret.clone(), got: [0; LINE], count: 0, decided: false }
    }

    /// Takes the bytes that came. Once it has said Accepted or Refused it
    /// says Refused to anything more: a connection is decided once.
    pub fn feed(&mut self, bytes: &[u8]) -> Stand {
        if self.decided {
            return Stand::Refused;
        }
        let take = bytes.len().min(LINE - self.count);
        self.got[self.count..self.count + take].copy_from_slice(&bytes[..take]);
        self.count += take;
        if self.count < LINE {
            return Stand::Waiting;
        }
        self.decided = true;
        if self.secret.matches(&self.got) {
            Stand::Accepted(bytes[take..].to_vec())
        } else {
            Stand::Refused
        }
    }

    /// How many of the 33 bytes have come.
    pub fn count(&self) -> usize {
        self.count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secret() -> Secret {
        Secret::new([0x00, 0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0xfe, 0xdc, 0xba, 0x98, 0x76, 0x54, 0x10])
    }

    fn line() -> Vec<u8> {
        let mut line = secret().text().as_bytes().to_vec();
        line.push(b'\n');
        line
    }

    #[test]
    fn the_text_is_32_lowercase_digits() {
        assert_eq!(secret().text(), "000123456789abcdeffedcba98765410");
        assert_eq!(secret().text().len(), DIGITS);
        assert_eq!(Secret::new([0xff; BYTES]).text(), "ff".repeat(BYTES));
    }

    #[test]
    fn the_line_is_accepted_whole_and_nothing_else() {
        let s = secret();
        assert!(s.matches(&line()));
        assert!(!s.matches(&line()[..DIGITS]), "no newline");
        let mut long = line();
        long.push(b'x');
        assert!(!s.matches(&long));
        assert!(!s.matches(b""));
    }

    #[test]
    fn a_wrong_byte_anywhere_is_refused() {
        let s = secret();
        for at in 0..LINE {
            let mut wrong = line();
            wrong[at] ^= 1;
            assert!(!s.matches(&wrong), "a change at {at}");
            let mut handshake = Handshake::new(&s);
            assert_eq!(handshake.feed(&wrong), Stand::Refused, "a change at {at}");
        }
    }

    #[test]
    fn upper_case_digits_are_wrong() {
        let mut upper = line();
        upper.make_ascii_uppercase();
        assert_ne!(upper, line());
        assert!(!secret().matches(&upper));
    }

    #[test]
    fn the_bytes_after_it_are_kept_however_they_are_cut() {
        let mut sent = line();
        sent.extend_from_slice(b"+$?#3f");
        for cut in 0..=sent.len() {
            for second in cut..=sent.len() {
                let mut handshake = Handshake::new(&secret());
                let mut stands = [&sent[..cut], &sent[cut..second], &sent[second..]].map(|piece| handshake.feed(piece)).to_vec();
                let decided = stands.iter().position(|stand| *stand != Stand::Waiting);
                let decided = decided.expect("decided");
                let stand = stands.remove(decided);
                let mut after = match stand {
                    Stand::Accepted(after) => after,
                    other => panic!("{other:?}"),
                };
                // What came in pieces after the deciding one is the
                // caller's to pass on itself: a decided handshake refuses.
                let rest: Vec<u8> = [&sent[..cut], &sent[cut..second], &sent[second..]][decided + 1..].concat();
                after.extend_from_slice(&rest);
                assert_eq!(after, b"+$?#3f", "cut at {cut} and {second}");
            }
        }
    }

    #[test]
    fn too_few_bytes_wait_and_a_decided_handshake_refuses_more() {
        let mut handshake = Handshake::new(&secret());
        assert_eq!(handshake.feed(&line()[..DIGITS]), Stand::Waiting);
        assert_eq!(handshake.count(), DIGITS);
        assert_eq!(handshake.feed(b"\n"), Stand::Accepted(Vec::new()));
        assert_eq!(handshake.feed(b"more"), Stand::Refused);
    }

    #[test]
    fn a_plain_gdb_is_refused() {
        let mut handshake = Handshake::new(&secret());
        let gdb = b"+$qSupported:multiprocess+;swbreak+;hwbreak+;qRelocInsn+;fork-events+#df";
        assert_eq!(handshake.feed(gdb), Stand::Refused);
    }
}
