//! An HTTP/1.1 answer read as its bytes come (RFC 9112): moved here from
//! `net::http::client` (browse-3), which now hands this out, with what
//! keep-alive needs (K235): whether the connection may carry another
//! request after this answer (`Reader::reusable`), and HEAD's answers,
//! which never have a body whatever their head says.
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
//! Nothing here touches a connection: `crate::client` moves the bytes,
//! and the tests (`net/tests/http_client.rs`, and below) give it
//! recorded answers.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

/// The longest answer head read: servers' cookies make theirs larger
/// than a request's, so twice the server's own `super::HEAD_MAX`.
pub const HEAD_MAX: usize = 2 * 8192;

/// Redirects followed before giving up (Firefox's and curl's limits are
/// 20 and 50; a page that needs more than five is not one to read).
pub const REDIRECTS_MAX: usize = 5;

/// The request for `target` on `host` (as its Host header says it):
/// HTTP/1.1, one exchange, the body as it is (no compression to undo).
/// (browse-3's; `crate::request` makes any request.)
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

    /// Every `Set-Cookie` header, in the order sent: they are never
    /// joined into one, a cookie's date having a comma of its own
    /// (RFC 6265, 3).
    pub fn set_cookies(&self) -> impl Iterator<Item = &str> {
        self.headers.iter().filter(|(n, _)| n == "set-cookie").map(|(_, v)| v.as_str())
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
    head: Option<Head>,
    body: Vec<u8>,
    /// Body bytes already handed out by `take_body` (a streaming
    /// caller's, K260): counted, so the framing still knows where the
    /// answer ends.
    taken: usize,
    chunk: Chunk,
    /// A HEAD's answer: no body, whatever the head says.
    head_only: bool,
    /// Bytes came after the answer's end: the connection's framing is
    /// not what this side thinks, so it carries nothing more.
    past_end: bool,
}

/// An answer's head, read: status, headers, framing, and whether the
/// connection may be kept after it.
struct Head {
    status: u16,
    headers: Vec<(String, String)>,
    framing: Framing,
    keep: bool,
}

impl Reader {
    /// A reader that refuses a body longer than `limit` bytes.
    pub fn new(limit: usize) -> Reader {
        Reader { limit, pending: Vec::new(), searched: 0, head: None, body: Vec::new(), taken: 0, chunk: Chunk::Size, head_only: false, past_end: false }
    }

    /// The body that has come so far, taken out: a caller that streams
    /// it (git's packs, K260) hands it on, and the reader holds no more
    /// than one push's worth. `finish` then gives what came after.
    pub fn take_body(&mut self) -> Vec<u8> {
        self.taken += self.body.len();
        core::mem::take(&mut self.body)
    }

    /// Body bytes read so far, taken or not.
    fn got(&self) -> usize {
        self.taken + self.body.len()
    }

    /// A reader of the answer to a HEAD: its head alone (RFC 9110, 9.3.2).
    pub fn for_head() -> Reader {
        Reader { head_only: true, ..Reader::new(0) }
    }

    /// The status, once the head has come.
    pub fn status(&self) -> Option<u16> {
        self.head.as_ref().map(|h| h.status)
    }

    /// The headers, once the head has come: each name in lower case,
    /// as `Response::headers` has them (k235-web-1: NetSurf's fetcher
    /// hands them on before the body is whole).
    pub fn headers(&self) -> Option<&[(String, String)]> {
        self.head.as_ref().map(|h| &h.headers[..])
    }

    /// Whether the connection may carry another request once this
    /// answer is whole (K235's keep-alive): HTTP/1.1 and no
    /// `Connection: close` (or 1.0 with `keep-alive`), a framing that
    /// says where the answer ends - not "until closed" - with not one
    /// byte after that end, and not both a length and chunks (a way to
    /// smuggle a second answer, RFC 9112 6.3: read, then the connection
    /// closed). False while the answer is not whole.
    pub fn reusable(&self) -> bool {
        let Some(head) = &self.head else { return false };
        let whole = match head.framing {
            Framing::None => true,
            Framing::UntilClosed => false,
            Framing::Length(length) => self.got() == length,
            Framing::Chunked => self.chunk == Chunk::Done,
        };
        whole && head.keep && !self.past_end && self.pending.is_empty()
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
            let mut head = read_head(&self.pending[..end])?;
            self.pending.drain(..end);
            // What follows - the body, or the real answer after an
            // interim one - has not been searched.
            self.searched = 0;
            // An interim answer: the real one follows.
            if (100..200).contains(&head.status) {
                continue;
            }
            if self.head_only {
                head.framing = Framing::None;
            }
            self.head = Some(head);
        }
        let framing = self.head.as_ref().map_or(Framing::None, |h| h.framing);
        match framing {
            Framing::None => {
                // Nothing belongs after a head with no body.
                if !self.pending.is_empty() {
                    self.past_end = true;
                    self.pending.clear();
                }
                Ok(true)
            }
            Framing::UntilClosed => {
                self.take_raw()?;
                Ok(false)
            }
            Framing::Length(length) => {
                if length > self.limit {
                    return Err(Error::TooBig);
                }
                let want = length - self.got();
                let n = want.min(self.pending.len());
                self.body.extend_from_slice(&self.pending[..n]);
                self.past_end |= self.pending.len() > n;
                self.pending.clear();
                Ok(self.got() == length)
            }
            Framing::Chunked => self.chunks(),
        }
    }

    /// The connection has ended: the answer, if it was whole.
    pub fn finish(mut self) -> Result<Response, Error> {
        let Some(Head { status, headers, framing, .. }) = self.head.take() else {
            return Err(if self.pending.is_empty() { Error::Cut } else { Error::Malformed });
        };
        let whole = match framing {
            Framing::None | Framing::UntilClosed => true,
            Framing::Length(length) => self.got() == length,
            Framing::Chunked => self.chunk == Chunk::Done,
        };
        if !whole {
            return Err(Error::Cut);
        }
        Ok(Response { status, headers, body: self.body })
    }

    fn take_raw(&mut self) -> Result<(), Error> {
        if self.got() + self.pending.len() > self.limit {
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
                    if size > self.limit.saturating_sub(self.got()) {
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
        if self.chunk == Chunk::Done && !self.pending.is_empty() {
            self.past_end = true;
            self.pending.clear();
        }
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

fn read_head(head: &[u8]) -> Result<Head, Error> {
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
    // The connection kept (RFC 9112, 9.3): 1.1's default unless it says
    // close; 1.0's only if it says keep-alive.
    let says = |word: &str| get("connection").any(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case(word)));
    let mut keep = if version == "HTTP/1.0" { says("keep-alive") } else { !says("close") };
    let chunked = get("transfer-encoding").any(|v| v.rsplit(',').next().is_some_and(|last| last.trim().eq_ignore_ascii_case("chunked")));
    if chunked && get("content-length").next().is_some() {
        keep = false;
    }
    let framing = if (100..200).contains(&status) || status == 204 || status == 304 {
        Framing::None
    } else if chunked {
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
    Ok(Head { status, headers, framing, keep })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The answer fed whole: whether it ended, and whether the
    /// connection may be kept after it.
    fn fed(answer: &[u8]) -> (bool, bool) {
        let mut reader = Reader::new(1 << 16);
        let whole = reader.push(answer).unwrap();
        (whole, reader.reusable())
    }

    #[test]
    fn a_connection_is_kept_only_after_an_answer_whose_end_it_knows() {
        assert_eq!(fed(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nab"), (true, true));
        assert_eq!(fed(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nab\r\n0\r\n\r\n"), (true, true));
        assert_eq!(fed(b"HTTP/1.1 204 No Content\r\n\r\n"), (true, true));
        assert_eq!(fed(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\na"), (false, false), "not whole yet");
        assert_eq!(fed(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: Keep-Alive, close\r\n\r\nab"), (true, false));
        assert_eq!(fed(b"HTTP/1.0 200 OK\r\nContent-Length: 2\r\n\r\nab"), (true, false), "1.0 closes unless it says");
        assert_eq!(fed(b"HTTP/1.0 200 OK\r\nContent-Length: 2\r\nConnection: keep-alive\r\n\r\nab"), (true, true));
        assert_eq!(fed(b"HTTP/1.1 200 OK\r\n\r\nuntil closed"), (false, false));
        assert_eq!(fed(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nabEXTRA"), (true, false), "bytes past its end");
        assert_eq!(fed(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\nHTTP/1.1 200"), (true, false));
        assert_eq!(fed(b"HTTP/1.1 304 Not Modified\r\n\r\nX"), (true, false));
        // A length and chunks: read by the chunks, the connection closed.
        assert_eq!(fed(b"HTTP/1.1 200 OK\r\nContent-Length: 99\r\nTransfer-Encoding: chunked\r\n\r\n1\r\na\r\n0\r\n\r\n"), (true, false));
    }

    #[test]
    fn a_head_s_answer_ends_with_its_head() {
        let mut reader = Reader::for_head();
        assert!(reader.push(b"HTTP/1.1 200 OK\r\nContent-Length: 5000\r\n\r\n").unwrap());
        assert!(reader.reusable());
        assert_eq!(reader.finish().unwrap().body, b"");
        let mut chunked = Reader::for_head();
        assert!(chunked.push(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n").unwrap());
        assert!(chunked.reusable());
    }

    #[test]
    fn every_set_cookie_is_kept_apart() {
        let mut reader = Reader::new(10);
        reader.push(b"HTTP/1.1 200 OK\r\nSet-Cookie: a=1; Expires=Wed, 09 Jun 2021 10:18:14 GMT\r\nSet-Cookie: b=2\r\nContent-Length: 0\r\n\r\n").unwrap();
        let answer = reader.finish().unwrap();
        assert_eq!(answer.set_cookies().collect::<Vec<_>>(), ["a=1; Expires=Wed, 09 Jun 2021 10:18:14 GMT", "b=2"]);
    }
}
