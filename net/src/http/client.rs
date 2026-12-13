//! HTTP/1.1, the client's half (browse-3): the request a browser sends,
//! and its answer read as the bytes come (RFC 9112).
//!
//! The answer's head is the server's: a status line and headers. Then
//! the body, framed one of three ways (RFC 9112, 6.3):
//!
//! - `Transfer-Encoding: chunked`: pieces, each its length in hex on a
//!   line of its own, then the bytes; a piece of length 0 ends it;
//! - `Content-Length: N`: N bytes;
//! - neither: everything until the server closes the connection.
//!
//! A 1xx answer (`100 Continue`) is a step before the real one and is
//! passed over; 204 and 304 never have a body. Everything is bounded: a
//! head longer than `HEAD_MAX`, or a body longer than the caller's
//! limit, is refused as it arrives, not after it has filled the memory.
//! Nothing here touches a connection: `user/src/bin/browse.rs` moves
//! the bytes, and the tests (`net/tests/http_client.rs`) give it
//! recorded answers.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

/// The longest answer head read: servers' cookies make theirs larger
/// than a request's, so twice the server's own `super::HEAD_MAX`.
pub const HEAD_MAX: usize = 2 * super::HEAD_MAX;

/// Redirects followed before giving up (Firefox's and curl's limits are
/// 20 and 50; a page that needs more than five is not one to read).
pub const REDIRECTS_MAX: usize = 5;

/// The request for `target` on `host` (as its Host header says it):
/// HTTP/1.1, one exchange, the body as it is (no compression to undo).
pub fn request(host: &str, target: &str) -> String {
    let mut out = String::new();
    let _ = write!(out, "GET {target} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: TheTaaJ-browse/3\r\nAccept: text/html, text/css, image/png, image/jpeg, */*;q=0.5\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n");
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The body is longer than the limit.
    TooBig,
    /// The head is longer than `HEAD_MAX`.
    HeadTooBig,
    /// Not an HTTP answer, or a framing that cannot be read.
    Malformed,
    /// The connection ended before the answer did.
    Cut,
}

impl Error {
    pub fn describe(self) -> &'static str {
        match self {
            Error::TooBig => "larger than this reader takes",
            Error::HeadTooBig => "an answer head too long",
            Error::Malformed => "not an HTTP answer it can read",
            Error::Cut => "the connection ended before the answer did",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    /// Names in lower case, values trimmed, in the order sent.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    /// Where a redirect sends the reader (301, 302, 303, 307, 308).
    pub fn location(&self) -> Option<&str> {
        matches!(self.status, 301 | 302 | 303 | 307 | 308).then(|| self.header("location")).flatten()
    }

    /// The media type, lower case, without its parameters.
    pub fn media_type(&self) -> Option<String> {
        self.header("content-type").map(|v| v.split(';').next().unwrap_or("").trim().to_ascii_lowercase())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Framing {
    Chunked,
    Length(usize),
    UntilClosed,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Chunk {
    /// Waiting for a piece's size line.
    Size,
    /// This many bytes of the piece still to come.
    Data(usize),
    /// The CRLF after a piece.
    End,
    /// The trailer lines after the last piece, until an empty one.
    Trailer,
    Done,
}

/// An answer read as its bytes arrive.
pub struct Reader {
    limit: usize,
    /// Bytes not yet read: the head while it is coming, then the body's
    /// raw bytes while chunks are being taken out of them.
    pending: Vec<u8>,
    /// While the head is coming: how much of `pending` has been searched
    /// for its end and has none. The next search starts 3 bytes before
    /// it - an end split between pushes is still found - so a head that
    /// comes a byte at a time is searched once, not once per byte
    /// (night-b19-fix-17: 16 KiB that way took hours under Miri).
    searched: usize,
    head: Option<(u16, Vec<(String, String)>, Framing)>,
    body: Vec<u8>,
    chunk: Chunk,
}

impl Reader {
    /// A reader that refuses a body longer than `limit` bytes.
    pub fn new(limit: usize) -> Reader {
        Reader { limit, pending: Vec::new(), searched: 0, head: None, body: Vec::new(), chunk: Chunk::Size }
    }

    /// The status, once the head has come.
    pub fn status(&self) -> Option<u16> {
        self.head.as_ref().map(|h| h.0)
    }

    /// More bytes from the connection. Ok(true) once the answer is whole
    /// (the connection may be closed then); Ok(false) for more to come.
    pub fn push(&mut self, bytes: &[u8]) -> Result<bool, Error> {
        self.pending.extend_from_slice(bytes);
        while self.head.is_none() {
            // The head's end: an empty line, CRLF or a bare LF (RFC 9112,
            // 2.2 lets a reader take either) - whichever comes first.
            // Searched from where the last search left off, less the
            // 3 bytes an end split between pushes can have before it.
            let from = self.searched.saturating_sub(3);
            let crlf = find(&self.pending[from..], b"\r\n\r\n").map(|e| from + e + 4);
            let lf = find(&self.pending[from..], b"\n\n").map(|e| from + e + 2);
            let Some(end) = [crlf, lf].into_iter().flatten().min() else {
                if self.pending.len() > HEAD_MAX {
                    return Err(Error::HeadTooBig);
                }
                self.searched = self.pending.len();
                return Ok(false);
            };
            if end > HEAD_MAX {
                return Err(Error::HeadTooBig);
            }
            let head = read_head(&self.pending[..end])?;
            self.pending.drain(..end);
            // What follows - the body, or the real answer after an
            // interim one - has not been searched.
            self.searched = 0;
            // An interim answer: the real one follows.
            if (100..200).contains(&head.0) {
                continue;
            }
            self.head = Some(head);
        }
        let framing = self.head.as_ref().map_or(Framing::None, |h| h.2);
        match framing {
            Framing::None => Ok(true),
            Framing::UntilClosed => {
                self.take_raw()?;
                Ok(false)
            }
            Framing::Length(length) => {
                if length > self.limit {
                    return Err(Error::TooBig);
                }
                let want = length - self.body.len();
                let n = want.min(self.pending.len());
                self.body.extend_from_slice(&self.pending[..n]);
                self.pending.clear();
                Ok(self.body.len() == length)
            }
            Framing::Chunked => self.chunks(),
        }
    }

    /// The connection has ended: the answer, if it was whole.
    pub fn finish(mut self) -> Result<Response, Error> {
        let Some((status, headers, framing)) = self.head.take() else {
            return Err(if self.pending.is_empty() { Error::Cut } else { Error::Malformed });
        };
        let whole = match framing {
            Framing::None | Framing::UntilClosed => true,
            Framing::Length(length) => self.body.len() == length,
            Framing::Chunked => self.chunk == Chunk::Done,
        };
        if !whole {
            return Err(Error::Cut);
        }
        Ok(Response { status, headers, body: self.body })
    }

    fn take_raw(&mut self) -> Result<(), Error> {
        if self.body.len() + self.pending.len() > self.limit {
            return Err(Error::TooBig);
        }
        self.body.append(&mut self.pending);
        Ok(())
    }

    fn chunks(&mut self) -> Result<bool, Error> {
        let mut at = 0;
        let result = loop {
            match self.chunk {
                Chunk::Done => break Ok(true),
                Chunk::Size => {
                    let Some(line) = line_at(&self.pending, at) else { break Ok(false) };
                    let text = core::str::from_utf8(&self.pending[at..at + line.0]).map_err(|_| Error::Malformed)?;
                    let hex = text.split(';').next().unwrap_or("").trim();
                    if hex.is_empty() || hex.len() > 8 {
                        break Err(Error::Malformed);
                    }
                    let size = usize::from_str_radix(hex, 16).map_err(|_| Error::Malformed)?;
                    at += line.1;
                    if size > self.limit.saturating_sub(self.body.len()) {
                        break Err(Error::TooBig);
                    }
                    self.chunk = if size == 0 { Chunk::Trailer } else { Chunk::Data(size) };
                }
                Chunk::Data(left) => {
                    let n = left.min(self.pending.len() - at);
                    self.body.extend_from_slice(&self.pending[at..at + n]);
                    at += n;
                    if n == left {
                        self.chunk = Chunk::End;
                    } else {
                        self.chunk = Chunk::Data(left - n);
                        break Ok(false);
                    }
                }
                Chunk::End => {
                    let Some(line) = line_at(&self.pending, at) else { break Ok(false) };
                    if line.0 != 0 {
                        break Err(Error::Malformed);
                    }
                    at += line.1;
                    self.chunk = Chunk::Size;
                }
                Chunk::Trailer => {
                    let Some(line) = line_at(&self.pending, at) else { break Ok(false) };
                    at += line.1;
                    if line.0 == 0 {
                        self.chunk = Chunk::Done;
                    }
                }
            }
        };
        self.pending.drain(..at);
        if self.pending.len() > HEAD_MAX && matches!(self.chunk, Chunk::Size | Chunk::End | Chunk::Trailer) {
            return Err(Error::Malformed);
        }
        result
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// The line starting at `at`: its length without the line end, and with.
fn line_at(bytes: &[u8], at: usize) -> Option<(usize, usize)> {
    let n = bytes[at..].iter().position(|&b| b == b'\n')?;
    let text = if n > 0 && bytes[at + n - 1] == b'\r' { n - 1 } else { n };
    Some((text, n + 1))
}

fn read_head(head: &[u8]) -> Result<(u16, Vec<(String, String)>, Framing), Error> {
    let text = core::str::from_utf8(head).map_err(|_| Error::Malformed)?;
    let mut lines = text.lines();
    let status_line = lines.next().ok_or(Error::Malformed)?;
    let mut words = status_line.splitn(3, ' ');
    let version = words.next().unwrap_or("");
    if !version.starts_with("HTTP/1.") {
        return Err(Error::Malformed);
    }
    let status = words.next().and_then(|s| s.parse::<u16>().ok()).filter(|s| (100..600).contains(s)).ok_or(Error::Malformed)?;
    let mut headers = Vec::new();
    for line in lines {
        if line.is_empty() {
            break;
        }
        let (name, value) = line.split_once(':').ok_or(Error::Malformed)?;
        if name.is_empty() || name.contains([' ', '\t']) {
            return Err(Error::Malformed);
        }
        headers.push((name.to_ascii_lowercase(), String::from(value.trim())));
    }
    let get = |name: &'static str| headers.iter().filter(move |(n, _)| n == name).map(|(_, v)| v.as_str());
    let framing = if (100..200).contains(&status) || status == 204 || status == 304 {
        Framing::None
    } else if get("transfer-encoding").any(|v| v.rsplit(',').next().is_some_and(|last| last.trim().eq_ignore_ascii_case("chunked"))) {
        Framing::Chunked
    } else if let Some(first) = get("content-length").next() {
        // Two lengths that differ: a way to smuggle a second answer
        // (RFC 9112, 6.3): refused.
        if get("content-length").any(|v| v != first) {
            return Err(Error::Malformed);
        }
        Framing::Length(first.parse::<usize>().map_err(|_| Error::Malformed)?)
    } else {
        Framing::UntilClosed
    };
    Ok((status, headers, framing))
}
