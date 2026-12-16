//! A request, as bytes (RFC 9112, 3): its line, its headers, its body.
//!
//! What goes on the wire is checked here, not trusted: a target, a host
//! or a header with a line end in it would let whoever chose it add
//! headers of their own, or a second request (request splitting), so it
//! is refused. The headers that say how the message is framed and where
//! it goes - Host, Content-Length, Transfer-Encoding, Connection - are
//! this module's to write, never a caller's.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// What a request asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Head,
    Post,
}

impl Method {
    pub fn name(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Head => "HEAD",
            Method::Post => "POST",
        }
    }

    /// Whether asking twice is the same as asking once (RFC 9110, 9.2.2):
    /// such a request may be sent again on a new connection when a kept
    /// one turns out to have been closed by the server.
    pub fn idempotent(self) -> bool {
        matches!(self, Method::Get | Method::Head)
    }
}

/// What the program sends as its name, unless a request says otherwise.
pub const AGENT: &str = "TheTaaJ-http/1";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub method: Method,
    /// The path and query, starting with "/" (origin-form, RFC 9112 3.2.1).
    pub target: String,
    /// The caller's own headers, as given.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// Why a request cannot be sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// A target not "/..." or with a space or a control character in it.
    Target,
    /// A host with a character a host cannot have.
    Host,
    /// A header name that is not a token, or a value with a line end or
    /// another control character in it.
    Header(String),
    /// A header that is this module's to write.
    Reserved(String),
    /// A body on a GET or a HEAD.
    Body,
}

impl Error {
    pub fn describe(&self) -> String {
        match self {
            Error::Target => String::from("a target it cannot send (not \"/...\", or with a space or a control character)"),
            Error::Host => String::from("a host it cannot send"),
            Error::Header(name) => format!("a header it cannot send: {name}"),
            Error::Reserved(name) => format!("{name} is the HTTP client's to say, not the request's"),
            Error::Body => String::from("a body on a request that has none"),
        }
    }
}

impl Request {
    pub fn get(target: &str) -> Request {
        Request { method: Method::Get, target: String::from(target), headers: Vec::new(), body: Vec::new() }
    }

    pub fn head(target: &str) -> Request {
        Request { method: Method::Head, ..Request::get(target) }
    }

    /// A POST of `body`, which is of `content_type`.
    pub fn post(target: &str, content_type: &str, body: Vec<u8>) -> Request {
        Request { method: Method::Post, target: String::from(target), headers: alloc::vec![(String::from("Content-Type"), String::from(content_type))], body }
    }

    /// The same request with one more header.
    pub fn with(mut self, name: &str, value: &str) -> Request {
        self.headers.push((String::from(name), String::from(value)));
        self
    }

    /// The caller's header `name`, if it gave one.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    /// The request as it goes on the wire to `host` (the Host header:
    /// the name, and ":port" if not the scheme's own), with `cookie` as
    /// its Cookie header if given, and the connection kept after it or
    /// not. A User-Agent, an Accept and `Accept-Encoding: identity` (no
    /// compression to undo) unless the caller gave its own.
    pub fn encode(&self, host: &str, cookie: Option<&str>, keep: bool) -> Result<Vec<u8>, Error> {
        if !self.target.starts_with('/') || !self.target.bytes().all(|b| b > b' ' && b != 0x7f) {
            return Err(Error::Target);
        }
        if host.is_empty() || !host.bytes().all(|b| b.is_ascii_alphanumeric() || b".-:[]_".contains(&b)) {
            return Err(Error::Host);
        }
        if !self.body.is_empty() && self.method != Method::Post {
            return Err(Error::Body);
        }
        for (name, value) in &self.headers {
            check_header(name, value)?;
            if ["host", "content-length", "transfer-encoding", "connection", "cookie"].iter().any(|r| name.eq_ignore_ascii_case(r)) {
                return Err(Error::Reserved(name.clone()));
            }
        }
        if let Some(cookie) = cookie {
            check_header("Cookie", cookie)?;
        }
        let mut out = String::new();
        out.push_str(self.method.name());
        out.push(' ');
        out.push_str(&self.target);
        out.push_str(" HTTP/1.1\r\nHost: ");
        out.push_str(host);
        out.push_str("\r\n");
        let mut line = |name: &str, value: &str| {
            out.push_str(name);
            out.push_str(": ");
            out.push_str(value);
            out.push_str("\r\n");
        };
        for (name, default) in [("User-Agent", AGENT), ("Accept", "*/*"), ("Accept-Encoding", "identity")] {
            if self.header(name).is_none() {
                line(name, default);
            }
        }
        for (name, value) in &self.headers {
            line(name, value);
        }
        if let Some(cookie) = cookie {
            line("Cookie", cookie);
        }
        // A POST says its length even when it is nothing: a server may
        // otherwise wait for a body (RFC 9110, 8.6).
        if self.method == Method::Post {
            line("Content-Length", &format!("{}", self.body.len()));
        }
        line("Connection", if keep { "keep-alive" } else { "close" });
        out.push_str("\r\n");
        let mut bytes = out.into_bytes();
        bytes.extend_from_slice(&self.body);
        Ok(bytes)
    }
}

/// A token (RFC 9110, 5.6.2): what a header's name is made of.
fn token(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

fn check_header(name: &str, value: &str) -> Result<(), Error> {
    // A value: visible characters, spaces and tabs - no CR, no LF, no
    // NUL, nothing else below a space (RFC 9110, 5.5).
    if !token(name) || !value.bytes().all(|b| b == b'\t' || (b >= b' ' && b != 0x7f)) {
        return Err(Error::Header(String::from(name)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(bytes: Vec<u8>) -> String {
        String::from_utf8(bytes).unwrap()
    }

    #[test]
    fn a_get_is_its_line_its_host_and_the_defaults() {
        let bytes = Request::get("/a?b=c").encode("example.org", None, true).unwrap();
        assert_eq!(
            text(bytes),
            "GET /a?b=c HTTP/1.1\r\nHost: example.org\r\nUser-Agent: TheTaaJ-http/1\r\nAccept: */*\r\nAccept-Encoding: identity\r\nConnection: keep-alive\r\n\r\n"
        );
    }

    #[test]
    fn a_post_says_its_type_and_length_then_its_body() {
        let request = Request::post("/form", "application/x-www-form-urlencoded", b"a=1&b=2".to_vec()).with("Accept", "text/html");
        let out = text(request.encode("example.org:8080", Some("id=7"), false).unwrap());
        assert_eq!(
            out,
            "POST /form HTTP/1.1\r\nHost: example.org:8080\r\nUser-Agent: TheTaaJ-http/1\r\nAccept-Encoding: identity\r\nContent-Type: application/x-www-form-urlencoded\r\nAccept: text/html\r\nCookie: id=7\r\nContent-Length: 7\r\nConnection: close\r\n\r\na=1&b=2"
        );
        let empty = text(Request::post("/x", "text/plain", Vec::new()).encode("h", None, true).unwrap());
        assert!(empty.contains("\r\nContent-Length: 0\r\n"), "{empty}");
    }

    #[test]
    fn line_ends_and_reserved_headers_are_refused() {
        assert_eq!(Request::get("/a\r\nX: y").encode("h", None, true), Err(Error::Target));
        assert_eq!(Request::get("/a b").encode("h", None, true), Err(Error::Target));
        assert_eq!(Request::get("a").encode("h", None, true), Err(Error::Target));
        assert_eq!(Request::get("/").encode("h\r\nX: y", None, true), Err(Error::Host));
        assert_eq!(Request::get("/").encode("h/x", None, true), Err(Error::Host));
        assert_eq!(Request::get("/").with("X", "a\r\nY: b").encode("h", None, true), Err(Error::Header(String::from("X"))));
        assert_eq!(Request::get("/").with("X\n", "a").encode("h", None, true), Err(Error::Header(String::from("X\n"))));
        assert_eq!(Request::get("/").with("X", "a\0").encode("h", None, true), Err(Error::Header(String::from("X"))));
        assert_eq!(Request::get("/").encode("h", Some("a=b\r\nX: y"), true), Err(Error::Header(String::from("Cookie"))));
        for name in ["Host", "content-length", "Transfer-Encoding", "Connection", "Cookie"] {
            assert_eq!(Request::get("/").with(name, "x").encode("h", None, true), Err(Error::Reserved(String::from(name))));
        }
        let mut get = Request::get("/");
        get.body = b"x".to_vec();
        assert_eq!(get.encode("h", None, true), Err(Error::Body));
        // A tab and any visible byte, UTF-8 too, are a value's.
        assert!(Request::get("/").with("X", "a\tb ~ \u{e9}").encode("h", None, true).is_ok());
        assert!(Request::get("/").encode("[::1]:80", None, true).is_ok());
    }

    #[test]
    fn a_caller_s_own_defaults_replace_these() {
        let out = text(Request::head("/").with("user-agent", "me").with("Accept-Encoding", "gzip").encode("h", None, true).unwrap());
        assert!(out.starts_with("HEAD / HTTP/1.1\r\n"));
        assert!(!out.contains("TheTaaJ-http") && !out.contains("identity"), "{out}");
        assert!(out.contains("user-agent: me\r\n") && out.contains("Accept-Encoding: gzip\r\n"));
    }
}
