//! Web addresses (browse-3): `http://host:port/path?query`, read, joined
//! with a link on a page, and a form's answers written as a query.
//!
//! Only what a page fetched over HTTP needs (RFC 3986, WHATWG URL's
//! common cases): the schemes `http` and `https`, a host by name or
//! IPv4 address, a port, the path and query. No user names in the
//! address (`user@host` is refused: a way to make a link look like
//! another site), no IPv6 literals yet, and the fragment (`#part`) is
//! dropped - it never goes to the server.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scheme {
    Http,
    Https,
}

impl Scheme {
    pub fn name(self) -> &'static str {
        match self {
            Scheme::Http => "http",
            Scheme::Https => "https",
        }
    }

    pub fn default_port(self) -> u16 {
        match self {
            Scheme::Http => 80,
            Scheme::Https => 443,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Url {
    pub scheme: Scheme,
    /// Lower case: names are not case-sensitive.
    pub host: String,
    pub port: u16,
    /// The path and query, as sent in the request line: always starts
    /// with "/".
    pub target: String,
}

/// The longest address read: longer is refused, as browsers cap theirs.
pub const URL_MAX: usize = 8192;

impl Url {
    /// An absolute address; None if it is not one this reader fetches.
    pub fn parse(text: &str) -> Option<Url> {
        let text = text.trim();
        if text.len() > URL_MAX || text.bytes().any(|b| b.is_ascii_control() || b == b' ') {
            return None;
        }
        let (scheme, rest) = text.split_once("://")?;
        let scheme = if scheme.eq_ignore_ascii_case("http") {
            Scheme::Http
        } else if scheme.eq_ignore_ascii_case("https") {
            Scheme::Https
        } else {
            return None;
        };
        let rest = rest.split('#').next().unwrap_or("");
        let end = rest.find(['/', '?']).unwrap_or(rest.len());
        let (authority, target) = rest.split_at(end);
        if authority.contains('@') || authority.starts_with('[') {
            return None;
        }
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, "")) => (host, scheme.default_port()),
            Some((host, port)) => (host, port.parse::<u16>().ok().filter(|&p| p > 0)?),
            None => (authority, scheme.default_port()),
        };
        if host.is_empty() || !host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.' || b == b'_') {
            return None;
        }
        let mut path = String::new();
        if !target.starts_with('/') {
            path.push('/');
        }
        path.push_str(target);
        Some(Url { scheme, host: host.to_ascii_lowercase(), port, target: normalise(&path) })
    }

    /// The path without the query.
    pub fn path(&self) -> &str {
        self.target.split('?').next().unwrap_or("/")
    }

    /// What the `Host` header says: the port only if not the scheme's.
    pub fn host_header(&self) -> String {
        let mut out = self.host.clone();
        if self.port != self.scheme.default_port() {
            let _ = fmt::Write::write_fmt(&mut out, format_args!(":{}", self.port));
        }
        out
    }

    /// Where `href` on this page goes (RFC 3986, 5.2): an address of its
    /// own, one from this scheme (`//host/...`), from this site's root
    /// (`/...`), a new query (`?...`), or from this page's directory.
    /// None for a scheme it does not fetch (`mailto:`, `javascript:`,
    /// `ftp:`) - a link it says it cannot follow.
    pub fn join(&self, href: &str) -> Option<Url> {
        let href = href.trim();
        let href = href.split('#').next().unwrap_or("");
        if href.is_empty() {
            return Some(self.clone());
        }
        if let Some(rest) = href.strip_prefix("//") {
            let mut text = String::from(self.scheme.name());
            text.push_str("://");
            text.push_str(rest);
            return Url::parse(&text);
        }
        // A scheme: letters, digits, + - . before a colon that comes
        // before any / ? (a colon later is part of a path).
        if let Some(colon) = href.find(':') {
            let scheme = &href[..colon];
            if !scheme.is_empty() && !scheme.contains(['/', '?']) && scheme.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'-' || b == b'.') {
                return Url::parse(href);
            }
        }
        let target = if href.starts_with('/') {
            normalise(href)
        } else if href.starts_with('?') {
            let mut target = String::from(self.path());
            target.push_str(href);
            target
        } else {
            let directory = self.path().rsplit_once('/').map_or("", |(d, _)| d);
            let mut joined = String::from(directory);
            joined.push('/');
            joined.push_str(href);
            normalise(&joined)
        };
        Some(Url { scheme: self.scheme, host: self.host.clone(), port: self.port, target })
    }

    /// The same address with its query replaced (a form sent by GET).
    pub fn with_query(&self, query: &str) -> Url {
        let mut target = String::from(self.path());
        target.push('?');
        target.push_str(query);
        Url { target, ..self.clone() }
    }
}

impl fmt::Display for Url {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}://{}{}", self.scheme.name(), self.host_header(), self.target)
    }
}

/// "." and ".." taken out of a path (RFC 3986, 5.2.4), never above the
/// root; the query left as it is. Spaces and other bytes a request line
/// cannot carry are written as %XX.
fn normalise(target: &str) -> String {
    let (path, query) = match target.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (target, None),
    };
    let mut parts: Vec<&str> = Vec::new();
    let pieces: Vec<&str> = path.split('/').skip(1).collect();
    let last = pieces.len().saturating_sub(1);
    let mut directory = false;
    for (n, piece) in pieces.iter().enumerate() {
        match *piece {
            "." => directory = n == last,
            ".." => {
                parts.pop();
                directory = n == last;
            }
            other => {
                parts.push(other);
                directory = false;
            }
        }
    }
    let mut out = String::new();
    for part in &parts {
        out.push('/');
        out.push_str(part);
    }
    if out.is_empty() || directory {
        out.push('/');
    }
    if let Some(query) = query {
        out.push('?');
        out.push_str(query);
    }
    let mut escaped = String::with_capacity(out.len());
    for c in out.chars() {
        if c.is_ascii_graphic() {
            escaped.push(c);
        } else {
            let mut bytes = [0u8; 4];
            for b in c.encode_utf8(&mut bytes).bytes() {
                let _ = fmt::Write::write_fmt(&mut escaped, format_args!("%{b:02X}"));
            }
        }
    }
    escaped
}

/// A form's answers as a query (`application/x-www-form-urlencoded`,
/// as the HTML standard writes it): `name=value` joined by `&`, a space
/// as `+`, letters, digits and `*-._` as they are, every other byte of
/// the UTF-8 as %XX.
pub fn form_query(pairs: &[(&str, &str)]) -> String {
    let mut out = String::new();
    for (n, (name, value)) in pairs.iter().enumerate() {
        if n > 0 {
            out.push('&');
        }
        encode(&mut out, name);
        out.push('=');
        encode(&mut out, value);
    }
    out
}

fn encode(out: &mut String, text: &str) {
    for b in text.bytes() {
        match b {
            b' ' => out.push('+'),
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => out.push(b as char),
            _ => {
                let _ = fmt::Write::write_fmt(out, format_args!("%{b:02X}"));
            }
        }
    }
}
