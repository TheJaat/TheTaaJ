//! Getting a repository's files (J101): where they are - an HTTPS URL
//! or a directory, a USB stick's say - the head of an HTTP response, and
//! a package checked as it comes against what the index says of it.
//! The network itself is the caller's (`pkg` on TheTaaJ, over `tls`);
//! this is what can be tested without one.

use alloc::string::String;

use crypto::sha2::Sha256;

use crate::repo::Listed;

/// Where a repository is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// `https://HOST[:PORT][/PATH]`: HOST a name or an IPv4 address, as
    /// the server's certificate must say it; PATH the repository's
    /// directory, always ending with '/'.
    Https { host: String, port: u16, path: String },
    /// A directory of the machine's files: `/mnt/stick/repo`.
    Directory(String),
}

impl Source {
    /// From what was typed. Anything not https:// must be a path from the
    /// root; plain http:// is refused - the index is signed, but what
    /// the machine fetches should not be seen by everyone between.
    pub fn parse(text: &str) -> Result<Source, &'static str> {
        if let Some(rest) = text.strip_prefix("https://") {
            let (authority, path) = match rest.find('/') {
                Some(at) => (&rest[..at], &rest[at..]),
                None => (rest, "/"),
            };
            let (host, port) = match authority.rsplit_once(':') {
                Some((host, port)) => (host, port.parse::<u16>().ok().filter(|&p| p > 0).ok_or("a port that is not a number from 1 to 65535")?),
                None => (authority, 443),
            };
            let host_ok = !host.is_empty() && host.len() <= 253 && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
            if !host_ok {
                return Err("a host that is not a name or an IPv4 address");
            }
            if !path.bytes().all(|b| b.is_ascii_graphic() && b != b'?' && b != b'#') || path.split('/').any(|part| part == "..") {
                return Err("a path with spaces, controls, '?', '#' or \"..\"");
            }
            let mut path = String::from(path);
            if !path.ends_with('/') {
                path.push('/');
            }
            return Ok(Source::Https { host: host.to_ascii_lowercase(), port, path });
        }
        if text.contains("://") {
            return Err("only https:// and directories");
        }
        if !text.starts_with('/') {
            return Err("a directory must be a path from the root");
        }
        Ok(Source::Directory(String::from(text.trim_end_matches('/'))))
    }

    /// Where `file` of the repository is: the path to ask the server
    /// for, or the file's path on the machine.
    pub fn locate(&self, file: &str) -> String {
        match self {
            Source::Https { path, .. } => alloc::format!("{path}{file}"),
            Source::Directory(directory) => alloc::format!("{directory}/{file}"),
        }
    }
}

impl core::fmt::Display for Source {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Source::Https { host, port: 443, path } => write!(f, "https://{host}{path}"),
            Source::Https { host, port, path } => write!(f, "https://{host}:{port}{path}"),
            Source::Directory(directory) => write!(f, "{directory}"),
        }
    }
}

/// The longest head of a response read.
pub const HEAD_MAX: usize = 8192;

/// An HTTP response's head.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Head {
    pub status: u16,
    /// Content-Length, if it said.
    pub length: Option<u64>,
    /// Where the body starts in the bytes given.
    pub body: usize,
}

/// The head of a response from `bytes`, the response's first bytes:
/// None if its end has not come yet.
pub fn head(bytes: &[u8]) -> Result<Option<Head>, &'static str> {
    let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") else {
        return if bytes.len() > HEAD_MAX { Err("a response head too long") } else { Ok(None) };
    };
    if end > HEAD_MAX {
        return Err("a response head too long");
    }
    let text = core::str::from_utf8(&bytes[..end]).map_err(|_| "a response head that is not text")?;
    let mut lines = text.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let mut words = status_line.splitn(3, ' ');
    let (Some(version), Some(status)) = (words.next(), words.next()) else { return Err("not an HTTP response") };
    if !(version == "HTTP/1.0" || version == "HTTP/1.1") {
        return Err("not an HTTP/1 response");
    }
    let status = status.parse::<u16>().ok().filter(|s| (100..600).contains(s)).ok_or("not an HTTP status")?;
    let mut length = None;
    for line in lines {
        let (name, value) = line.split_once(':').ok_or("a header line without ':'")?;
        if name.eq_ignore_ascii_case("content-length") {
            let value = value.trim();
            let parsed = value.parse::<u64>().ok().filter(|_| value.bytes().all(|b| b.is_ascii_digit())).ok_or("a Content-Length that is not a number")?;
            if length.is_some_and(|l| l != parsed) {
                return Err("two Content-Lengths");
            }
            length = Some(parsed);
        }
        if name.eq_ignore_ascii_case("transfer-encoding") {
            return Err("a Transfer-Encoding (an HTTP/1.0 request asked for none)");
        }
    }
    Ok(Some(Head { status, length, body: end + 4 }))
}

/// Why a fetched package is not the index's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bad {
    /// More bytes than the index says: stopped there.
    TooLong,
    /// Fewer: cut off.
    Truncated { got: u64, size: u64 },
    /// The right size, other bytes.
    Hash,
}

impl core::fmt::Display for Bad {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Bad::TooLong => write!(f, "longer than the index says: stopped"),
            Bad::Truncated { got, size } => write!(f, "cut off: {got} bytes of {size}"),
            Bad::Hash => write!(f, "its SHA-256 is not the index's: changed"),
        }
    }
}

/// A package checked as it comes: never more than the index's size,
/// and at the end exactly its size and its SHA-256.
pub struct Download {
    size: u64,
    expected: [u8; 32],
    got: u64,
    hash: Sha256,
}

impl Download {
    pub fn new(listed: &Listed) -> Download {
        Download { size: listed.size, expected: listed.sha256, got: 0, hash: Sha256::new() }
    }

    /// The next bytes. TooLong once there are more than the index says,
    /// and then the caller stops.
    pub fn update(&mut self, bytes: &[u8]) -> Result<(), Bad> {
        let got = self.got.checked_add(bytes.len() as u64).ok_or(Bad::TooLong)?;
        if got > self.size {
            return Err(Bad::TooLong);
        }
        self.got = got;
        self.hash.update(bytes);
        Ok(())
    }

    pub fn finish(self) -> Result<(), Bad> {
        if self.got != self.size {
            return Err(Bad::Truncated { got: self.got, size: self.size });
        }
        if self.hash.finish() != self.expected {
            return Err(Bad::Hash);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Version;

    #[test]
    fn sources() {
        assert_eq!(Source::parse("https://10.0.2.2:8443/one"), Ok(Source::Https { host: "10.0.2.2".into(), port: 8443, path: "/one/".into() }));
        assert_eq!(Source::parse("https://Repo.Example"), Ok(Source::Https { host: "repo.example".into(), port: 443, path: "/".into() }));
        assert_eq!(Source::parse("/mnt/stick/repo/"), Ok(Source::Directory("/mnt/stick/repo".into())));
        for bad in ["http://x/", "ftp://x/", "repo", "https://", "https://x:0/", "https://x:99999/", "https://a b/", "https://x/a/../b", "https://x/?q", "https://user@x/"] {
            assert!(Source::parse(bad).is_err(), "{bad}");
        }
        let s = Source::parse("https://10.0.2.2:8443/one/").unwrap();
        assert_eq!(s.locate("index"), "/one/index");
        assert_eq!(s.to_string(), "https://10.0.2.2:8443/one/");
        assert_eq!(Source::parse("/stick").unwrap().locate("hello-1.0.0.pkg"), "/stick/hello-1.0.0.pkg");
    }

    #[test]
    fn heads() {
        let r = b"HTTP/1.0 200 ok\r\nContent-type: text/plain\r\nContent-Length: 5\r\n\r\nhello";
        assert_eq!(head(r), Ok(Some(Head { status: 200, length: Some(5), body: r.len() - 5 })));
        for cut in 0..r.len() - 5 {
            assert_eq!(head(&r[..cut]), Ok(None), "cut {cut}");
        }
        assert_eq!(head(b"HTTP/1.1 404 Not Found\r\n\r\n").unwrap().unwrap().status, 404);
        assert_eq!(head(b"HTTP/1.0 200 ok\r\n\r\n").unwrap().unwrap().length, None);
        for bad in [&b"SSH-2.0-x\r\n\r\n"[..], b"HTTP/1.0 2000 x\r\n\r\n", b"HTTP/1.0 200 ok\r\nContent-Length: -1\r\n\r\n", b"HTTP/1.0 200 ok\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\n", b"HTTP/1.0 200 ok\r\nnocolon\r\n\r\n", b"HTTP/1.1 200 ok\r\nTransfer-Encoding: chunked\r\n\r\n"] {
            assert!(head(bad).is_err(), "{}", String::from_utf8_lossy(bad));
        }
        assert!(head(&alloc::vec![b'x'; HEAD_MAX + 1]).is_err());
        // Its end there, but past the most taken; and HTTP/2's words.
        let mut long = alloc::vec![b'x'; HEAD_MAX + 1];
        long.extend_from_slice(b"\r\n\r\n");
        assert_eq!(head(&long), Err("a response head too long"));
        assert_eq!(head(b"HTTP/2 200\r\n\r\n"), Err("not an HTTP/1 response"));
    }

    #[test]
    fn messages() {
        use alloc::string::ToString;
        assert_eq!(Bad::TooLong.to_string(), "longer than the index says: stopped");
        assert_eq!(Bad::Truncated { got: 1, size: 2 }.to_string(), "cut off: 1 bytes of 2");
        assert_eq!(Bad::Hash.to_string(), "its SHA-256 is not the index's: changed");
        for text in ["https://example.org/repo/", "https://10.0.2.2:8443/one/", "/mnt/stick/repo"] {
            assert_eq!(Source::parse(text).unwrap().to_string(), text);
        }
    }

    #[test]
    fn downloads() {
        let bytes = b"a package's bytes";
        let listed = Listed { name: "p".into(), version: Version { major: 1, minor: 0, patch: 0 }, size: bytes.len() as u64, sha256: crypto::sha2::sha256(bytes), needs: alloc::vec::Vec::new() };
        let mut d = Download::new(&listed);
        for piece in bytes.chunks(3) {
            d.update(piece).unwrap();
        }
        assert_eq!(d.finish(), Ok(()));
        let mut d = Download::new(&listed);
        d.update(&bytes[..5]).unwrap();
        assert_eq!(d.finish(), Err(Bad::Truncated { got: 5, size: bytes.len() as u64 }));
        let mut d = Download::new(&listed);
        assert_eq!(d.update(&[0; 100]), Err(Bad::TooLong));
        // One byte more than the index says is already too long.
        let mut d = Download::new(&listed);
        d.update(bytes).unwrap();
        assert_eq!(d.update(b"x"), Err(Bad::TooLong));
        let mut changed = *bytes;
        changed[0] ^= 1;
        let mut d = Download::new(&listed);
        d.update(&changed).unwrap();
        assert_eq!(d.finish(), Err(Bad::Hash));
    }
}
