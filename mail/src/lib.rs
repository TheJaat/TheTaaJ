//! mail (K236): email - messages written and read (RFC 5322, MIME),
//! sent by SMTP (RFC 5321) and read by IMAP (RFC 9051), over any
//! `Transport`: TheTaaJ's TCP with TLS in the `mail` program, a script
//! in the tests.
//!
//! The connections are meant to be TLS from the first byte - SMTP on
//! port 465, IMAP on 993 (RFC 8314, "Cleartext Considered Obsolete":
//! implicit TLS over STARTTLS) - so this crate has no STARTTLS: a
//! password is never sent before the server's certificate is checked.
//!
//! What it takes from a server is checked as from anyone: a reply line
//! longer than the most, a literal larger than the most, a reply code
//! that changes in the middle of a reply, a response that does not
//! parse - each an error, never a guess.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

pub mod base64;
pub mod imap;
pub mod message;
pub mod smtp;

/// The connection to a server: as the `http` crate's `Connection`.
pub trait Transport {
    fn send(&mut self, bytes: &[u8]) -> Result<(), String>;
    /// Bytes into `buffer`: Ok(Some(n)), Ok(Some(0)) if the other side
    /// has closed, Ok(None) if nothing came by `deadline`.
    fn receive(&mut self, buffer: &mut [u8], deadline: u64) -> Result<Option<usize>, String>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The transport failed.
    Transport(String),
    /// Nothing came in time.
    TimedOut,
    /// The server closed the connection.
    Closed,
    /// What the server sent is not what the protocol says.
    Protocol(String),
    /// The server said no: its code or status, and its words.
    Refused(String),
    /// What we were asked to send cannot be sent (a line break in a
    /// header, an address that is not one).
    Argument(String),
}

impl Error {
    pub fn describe(&self) -> String {
        match self {
            Error::Transport(why) => why.clone(),
            Error::TimedOut => String::from("the server did not answer in time"),
            Error::Closed => String::from("the server closed the connection"),
            Error::Protocol(what) => alloc::format!("the server's answer is not what the protocol says: {what}"),
            Error::Refused(what) => alloc::format!("the server refused: {what}"),
            Error::Argument(what) => what.clone(),
        }
    }
}

/// The most one line from a server may be (SMTP's are at most 512
/// bytes, RFC 5321 4.5.3.1.5; IMAP's lines, literals aside, are short).
pub const LINE_MAX: usize = 16 * 1024;
/// The most one IMAP literal may be: a message of 32 MiB.
pub const LITERAL_MAX: usize = 32 << 20;

/// Bytes from a transport, as lines and counted pieces.
pub struct Reader<'t> {
    transport: &'t mut dyn Transport,
    held: Vec<u8>,
    /// How long the server may take for each piece, and the clock.
    wait: u64,
    now: &'t dyn Fn() -> u64,
}

impl<'t> Reader<'t> {
    pub fn new(transport: &'t mut dyn Transport, wait: u64, now: &'t dyn Fn() -> u64) -> Reader<'t> {
        Reader { transport, held: Vec::new(), wait, now }
    }

    pub fn send(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.transport.send(bytes).map_err(Error::Transport)
    }

    fn more(&mut self) -> Result<(), Error> {
        let mut buffer = [0u8; 4096];
        match self.transport.receive(&mut buffer, (self.now)() + self.wait).map_err(Error::Transport)? {
            Some(0) => Err(Error::Closed),
            Some(n) => {
                self.held.extend_from_slice(&buffer[..n]);
                Ok(())
            }
            None => Err(Error::TimedOut),
        }
    }

    /// The next line, without its CRLF (a bare LF taken too).
    pub fn line(&mut self) -> Result<Vec<u8>, Error> {
        loop {
            if let Some(at) = self.held.iter().position(|&b| b == b'\n') {
                let mut line: Vec<u8> = self.held.drain(..=at).collect();
                line.pop();
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                return Ok(line);
            }
            if self.held.len() > LINE_MAX {
                return Err(Error::Protocol(String::from("a line longer than the most")));
            }
            self.more()?;
        }
    }

    /// The next `n` bytes, as they are.
    pub fn exactly(&mut self, n: usize) -> Result<Vec<u8>, Error> {
        while self.held.len() < n {
            self.more()?;
        }
        Ok(self.held.drain(..n).collect())
    }
}

/// Whether `text` has a byte that would end or break a line.
fn breaks_lines(text: &str) -> bool {
    text.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0)
}

/// An address as SMTP and the headers take it: local@domain, no blank,
/// no angle bracket, no line break, at most 254 bytes.
pub fn valid_address(address: &str) -> bool {
    let Some((local, domain)) = address.rsplit_once('@') else { return false };
    !local.is_empty()
        && !domain.is_empty()
        && address.len() <= 254
        && !address.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | '(' | ')' | ',' | ';' | '"' | '\\'))
}

#[cfg(test)]
pub(crate) mod script {
    //! A server's side, scripted: what it says, and what it was sent.
    use super::*;

    pub struct Script {
        pub replies: Vec<u8>,
        pub at: usize,
        pub sent: Vec<u8>,
        /// Bytes given each receive at most: replies arriving in pieces.
        pub piece: usize,
    }

    impl Script {
        pub fn new(replies: &str) -> Script {
            Script { replies: replies.as_bytes().to_vec(), at: 0, sent: Vec::new(), piece: 7 }
        }
        pub fn sent(&self) -> String {
            String::from_utf8_lossy(&self.sent).into_owned()
        }
    }

    impl Transport for Script {
        fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
            self.sent.extend_from_slice(bytes);
            Ok(())
        }
        fn receive(&mut self, buffer: &mut [u8], _deadline: u64) -> Result<Option<usize>, String> {
            let n = (self.replies.len() - self.at).min(buffer.len()).min(self.piece);
            if n == 0 {
                return Ok(None);
            }
            buffer[..n].copy_from_slice(&self.replies[self.at..self.at + n]);
            self.at += n;
            Ok(Some(n))
        }
    }

    pub fn now() -> u64 {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_and_pieces_are_read_across_receives() {
        let mut s = script::Script::new("one\r\ntwo\nthree\r\n12345rest\r\n");
        let mut r = Reader::new(&mut s, 10, &script::now);
        assert_eq!(r.line().unwrap(), b"one");
        assert_eq!(r.line().unwrap(), b"two");
        assert_eq!(r.line().unwrap(), b"three");
        assert_eq!(r.exactly(5).unwrap(), b"12345");
        assert_eq!(r.line().unwrap(), b"rest");
        assert_eq!(r.line(), Err(Error::TimedOut));
    }

    #[test]
    fn a_line_without_end_is_refused() {
        let long = "x".repeat(LINE_MAX + 10);
        let mut s = script::Script::new(&long);
        s.piece = 4096;
        let mut r = Reader::new(&mut s, 10, &script::now);
        assert!(matches!(r.line(), Err(Error::Protocol(_))));
    }

    #[test]
    fn addresses_are_checked() {
        assert!(valid_address("eve@example.org"));
        assert!(valid_address("a.b+c@sub.example.org"));
        assert!(!valid_address("eve"));
        assert!(!valid_address("@example.org"));
        assert!(!valid_address("eve@"));
        assert!(!valid_address("eve@example.org>\r\nRCPT TO:<x@y"));
        assert!(!valid_address("eve smith@example.org"));
        assert!(!valid_address("<eve@example.org>"));
    }
}
