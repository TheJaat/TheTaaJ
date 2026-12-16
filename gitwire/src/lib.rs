//! Git's smart HTTP protocol (gitprotocol-http, gitprotocol-pack,
//! gitprotocol-v2), the parts a remote helper needs to carry git's own
//! conversation over HTTP requests (K260: `git-remote-http` on
//! TheTaaJ, whose git is built without curl). No machine in it, so it
//! is tested on the host; the helper (user/src/bin/common/git_remote.rs)
//! does the I/O.
//!
//! The helper offers git one capability, `connect` (gitremote-helpers):
//! git then speaks to the helper's standard input and output as it
//! would to `git upload-pack` or `git receive-pack` on the other end
//! of an SSH connection. HTTP has no such connection, so the helper
//! turns the conversation into requests:
//!
//! - **Fetching** (`git-upload-pack`) is asked for in protocol version
//!   2, which is stateless by design: each of git's requests - a
//!   command, its arguments, a flush-pkt - is one POST, and the
//!   answer, which ends itself, goes back as it comes. A server that
//!   answers in version 0 is refused: its negotiation keeps state
//!   between rounds, which only `--stateless-rpc` framing can carry.
//! - **Pushing** (`git-receive-pack`, version 0: version 2 has no
//!   push) is one round: the commands up to a flush-pkt (and push
//!   options up to another, if the commands' capabilities say so),
//!   then a pack if any command creates or updates a ref - the pack
//!   ends where git's input ends, since git hands its end of the
//!   connection to pack-objects, which closes it. That is one POST.
//!
//! The answer to `GET .../info/refs?service=NAME` starts, from a smart
//! server, with a line `# service=NAME` and a flush-pkt, which a
//! connection's first message does not have: `advertisement` takes
//! them off.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

use alloc::vec::Vec;

/// The longest pkt-line, its 4 length bytes included (gitprotocol-common).
pub const PKT_MAX: usize = 65520;

/// What a pkt-line is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pkt<'a> {
    /// "0000": the end of a message (a section, a request).
    Flush,
    /// "0001": between a v2 command's capabilities and its arguments.
    Delim,
    /// "0002": the end of an answer (v2, stateless connections).
    End,
    /// A line's bytes, after its length.
    Data(&'a [u8]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// A length that is not four hexadecimal digits, or is 3 or less
    /// (but for the special packets), or more than PKT_MAX.
    Length,
    /// The server's first answer is not a smart server's for that service.
    NotSmart,
    /// The server answered in protocol version 0 to a fetch.
    NotV2,
    /// A receive-pack command that is not "OLD NEW REF".
    Command,
    /// More bytes than a request of git's should have before its end.
    TooLong,
}

impl Error {
    pub fn describe(self) -> &'static str {
        match self {
            Error::Length => "a pkt-line's length is wrong",
            Error::NotSmart => "not a smart Git server (the dumb protocol is not spoken)",
            Error::NotV2 => "the server fetches only in Git's protocol version 0, which this helper cannot carry over HTTP (version 2 is needed)",
            Error::Command => "a push command git sent is malformed",
            Error::TooLong => "git's request is longer than any should be",
        }
    }
}

/// The pkt-line at the start of `bytes`, and how long it is; None if
/// it has not all come yet.
pub fn next(bytes: &[u8]) -> Result<Option<(Pkt<'_>, usize)>, Error> {
    if bytes.len() < 4 {
        return Ok(None);
    }
    let mut length = 0usize;
    for &b in &bytes[..4] {
        let digit = match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            b'A'..=b'F' => b - b'A' + 10,
            _ => return Err(Error::Length),
        };
        length = length * 16 + digit as usize;
    }
    match length {
        0 => Ok(Some((Pkt::Flush, 4))),
        1 => Ok(Some((Pkt::Delim, 4))),
        2 => Ok(Some((Pkt::End, 4))),
        3 => Err(Error::Length),
        n if n > PKT_MAX => Err(Error::Length),
        n if bytes.len() < n => Ok(None),
        n => Ok(Some((Pkt::Data(&bytes[4..n]), n))),
    }
}

/// A line made a pkt-line.
pub fn pkt(line: &[u8]) -> Vec<u8> {
    let n = line.len() + 4;
    let mut out = Vec::with_capacity(n);
    for shift in [12, 8, 4, 0] {
        out.push(b"0123456789abcdef"[(n >> shift) & 15]);
    }
    out.extend_from_slice(line);
    out
}

/// A line's text without its newline.
fn chomp(line: &[u8]) -> &[u8] {
    line.strip_suffix(b"\n").unwrap_or(line)
}

/// The answer to `GET info/refs?service=SERVICE` as the server's first
/// message on a connection: its `# service=SERVICE` line and the
/// flush-pkt after it taken off (gitprotocol-http, "Smart Clients").
/// A smart server sends them, and says so in its Content-Type; a body
/// without them that starts as a v2 capability list is taken as it is
/// (some servers leave the line out for v2).
pub fn advertisement<'a>(body: &'a [u8], service: &str) -> Result<&'a [u8], Error> {
    let Some((first, used)) = next(body)? else { return Err(Error::NotSmart) };
    let Pkt::Data(line) = first else { return Err(Error::NotSmart) };
    let line = chomp(line);
    if let Some(name) = line.strip_prefix(b"# service=") {
        if name != service.as_bytes() {
            return Err(Error::NotSmart);
        }
        let rest = &body[used..];
        return match next(rest)? {
            Some((Pkt::Flush, n)) => Ok(&rest[n..]),
            _ => Err(Error::NotSmart),
        };
    }
    if line == b"version 2" {
        return Ok(body);
    }
    Err(Error::NotSmart)
}

/// Whether a server's first message is protocol version 2's.
pub fn is_v2(advertisement: &[u8]) -> bool {
    matches!(next(advertisement), Ok(Some((Pkt::Data(line), _))) if chomp(line) == b"version 2")
}

/// The most a v2 fetch request may be: its `want` and `have` lines,
/// each under 100 bytes, for many thousands of refs. Not a limit of
/// git's; one of memory.
pub const REQUEST_MAX: usize = 64 << 20;

/// Where a v2 request ends: the length of its bytes up to and with
/// its flush-pkt, once that has come. None: more is needed. A request
/// that is a flush-pkt alone (git ending the conversation) has length
/// 4 - the caller sends nothing for it.
pub fn v2_request_end(bytes: &[u8]) -> Result<Option<usize>, Error> {
    let mut at = 0;
    loop {
        match next(&bytes[at..])? {
            None => {
                return if bytes.len() > REQUEST_MAX { Err(Error::TooLong) } else { Ok(None) };
            }
            Some((Pkt::Flush, n)) => return Ok(Some(at + n)),
            Some((_, n)) => at += n,
        }
    }
}

/// What a push request is, once its commands have all come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Push {
    /// Its commands (and push options), up to this length; nothing
    /// follows them - every command deletes a ref, or there are none.
    Whole(usize),
    /// Its commands up to this length, and a pack after them to the
    /// end of git's input.
    PackFollows(usize),
}

/// Where a push request's commands end, and whether a pack follows
/// (gitprotocol-pack, "Reference Update Request and Packfile
/// Transfer"): shallow lines, then commands "OLD NEW REF", the first
/// with its capabilities after a NUL, then a flush-pkt; if the
/// capabilities ask for `push-options`, the options and another
/// flush-pkt. A signed push's certificate ("push-cert" ...
/// "push-cert-end") comes before the flush too, with the commands in
/// it. None: more is needed.
pub fn push_request(bytes: &[u8]) -> Result<Option<Push>, Error> {
    let mut at = 0;
    let mut first = true;
    let mut options = false;
    let mut pack = false;
    let mut in_cert = false;
    // The commands' section.
    loop {
        let Some((packet, n)) = next(&bytes[at..])? else {
            return if bytes.len() > REQUEST_MAX { Err(Error::TooLong) } else { Ok(None) };
        };
        at += n;
        let line = match packet {
            Pkt::Flush => break,
            Pkt::Data(line) => chomp(line),
            Pkt::Delim | Pkt::End => return Err(Error::Command),
        };
        let (text, capabilities) = match line.iter().position(|&b| b == 0) {
            Some(nul) => (&line[..nul], Some(&line[nul + 1..])),
            None => (line, None),
        };
        if let Some(capabilities) = capabilities {
            if first {
                options = capabilities.split(|&b| b == b' ').any(|c| c == b"push-options");
            }
        }
        if text == b"push-cert" {
            in_cert = true;
            first = false;
            continue;
        }
        if in_cert {
            // The certificate's header lines and its signature carry
            // no command; its commands are "OLD NEW REF" lines as
            // outside it.
            if text == b"push-cert-end" {
                in_cert = false;
                continue;
            }
            if let Some(new) = command_new(text) {
                pack |= !zero(new);
            }
            continue;
        }
        if text.starts_with(b"shallow ") && first {
            continue;
        }
        let new = command_new(text).ok_or(Error::Command)?;
        pack |= !zero(new);
        first = false;
    }
    if options {
        loop {
            let Some((packet, n)) = next(&bytes[at..])? else {
                return if bytes.len() > REQUEST_MAX { Err(Error::TooLong) } else { Ok(None) };
            };
            at += n;
            match packet {
                Pkt::Flush => break,
                Pkt::Data(_) => {}
                Pkt::Delim | Pkt::End => return Err(Error::Command),
            }
        }
    }
    Ok(Some(if pack { Push::PackFollows(at) } else { Push::Whole(at) }))
}

/// A command's new object name: "OLD NEW REF", the names 40 (SHA-1)
/// or 64 (SHA-256) hexadecimal digits.
fn command_new(text: &[u8]) -> Option<&[u8]> {
    let mut words = text.splitn(3, |&b| b == b' ');
    let old = words.next()?;
    let new = words.next()?;
    let name = words.next()?;
    let hex = |w: &[u8]| (w.len() == 40 || w.len() == 64) && w.iter().all(u8::is_ascii_hexdigit);
    if !hex(old) || !hex(new) || old.len() != new.len() || name.is_empty() {
        return None;
    }
    Some(new)
}

fn zero(name: &[u8]) -> bool {
    name.iter().all(|&b| b == b'0')
}

#[cfg(test)]
mod tests;
