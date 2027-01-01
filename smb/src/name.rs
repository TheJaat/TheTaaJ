//! Names: a share as a person writes it, and a path inside it as SMB
//! sends it.
//!
//! - `\\server\share[\path]`, `//server/share[/path]` and
//!   `smb://[user@]server[:port]/share[/path]` (the URL form of the
//!   SMB URI draft, without its `;domain` and query) name a share.
//! - A path's parts are checked one by one (`check_component`): what a
//!   server gives in a listing and what we send meet the same rules.

use crate::{Error, Result};
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// The longest name of one part (NTFS's and most servers' limit).
pub const COMPONENT_MAX: usize = 255;
/// The longest path sent, in UTF-16 units (SMB2's NameLength is 16 bits
/// of bytes; 32767 units is Windows' own limit).
pub const PATH_MAX_UNITS: usize = 32_000;
/// The longest server name (a DNS name) and share name.
pub const SERVER_MAX: usize = 253;
pub const SHARE_MAX: usize = 80;
/// The longest user or domain name taken.
pub const USER_MAX: usize = 256;

/// One part of a path: 1 to 255 bytes of UTF-8; no NUL or other control
/// character, no `/ \ :` (a `:` would name an alternate data stream),
/// no wildcard (`* ? " < > |`), not "." or "..".
pub fn check_component(part: &str) -> Result<()> {
    // In UTF-8 bytes, as the file protocol counts (COMPONENT_MAX): 255
    // UTF-16 units can be 765 bytes, past libc's NAME_MAX.
    if part.is_empty() || part.len() > COMPONENT_MAX || part == "." || part == ".." {
        return Err(Error::BadName);
    }
    // C1 controls too (U+009B is an 8-bit CSI to a terminal), and the
    // bidirectional overrides and isolates, which make a name shown in
    // `ls` read as another.
    if part.chars().any(|c| c < ' ' || ('\u{7f}'..='\u{9f}').contains(&c) || ('\u{202a}'..='\u{202e}').contains(&c) || ('\u{2066}'..='\u{2069}').contains(&c) || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')) {
        return Err(Error::BadName);
    }
    Ok(())
}

/// A path in the share ("" for its root; parts split by '/') as SMB
/// sends it: UTF-16LE, parts joined by '\', every part checked.
pub fn smb_path(path: &str) -> Result<Vec<u8>> {
    let mut text = String::new();
    for part in path.split('/').filter(|part| !part.is_empty()) {
        check_component(part)?;
        if !text.is_empty() {
            text.push('\\');
        }
        text.push_str(part);
    }
    if text.encode_utf16().count() > PATH_MAX_UNITS {
        return Err(Error::BadName);
    }
    Ok(crate::wire::utf16(&text))
}

/// A share, as named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Share {
    pub server: String,
    pub port: Option<u16>,
    pub share: String,
    /// The user the URL names, if it does (`smb://user@server/share`).
    pub user: Option<String>,
    /// A path inside the share, if one was named ('/'-separated).
    pub path: String,
}

fn check_server(server: &str) -> Result<()> {
    // A DNS name, an IPv4 address, or an IPv6 one in brackets (taken
    // without them): letters, digits, '-', '.', ':' (IPv6 only).
    if server.is_empty() || server.len() > SERVER_MAX {
        return Err(Error::BadName);
    }
    if !server.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.' || b == b':' || b == b'_') {
        return Err(Error::BadName);
    }
    Ok(())
}

fn check_share(share: &str) -> Result<()> {
    check_component(share)?;
    if share.chars().count() > SHARE_MAX {
        return Err(Error::BadName);
    }
    Ok(())
}

/// `\\server\share\path`, `//server/share/path` or
/// `smb://[user@]server[:port]/share/path`.
pub fn parse(text: &str) -> Result<Share> {
    let (user, rest, url) = if let Some(rest) = text.strip_prefix("smb://") {
        match rest.split_once('/') {
            Some((authority, after)) => {
                let (user, host) = match authority.rsplit_once('@') {
                    Some((user, host)) => (Some(user), host),
                    None => (None, authority),
                };
                if let Some(user) = user {
                    if user.is_empty() || user.len() > USER_MAX || user.contains(':') || user.chars().any(|c| c < ' ') {
                        // A password in the URL is never taken.
                        return Err(Error::BadName);
                    }
                }
                (user.map(|u| u.to_string()), (host, after), true)
            }
            None => return Err(Error::BadName),
        }
    } else if let Some(rest) = text.strip_prefix("\\\\").or_else(|| text.strip_prefix("//")) {
        let normalised = rest;
        match normalised.split_once(['\\', '/']) {
            Some((host, after)) => (None, (host, after), false),
            None => return Err(Error::BadName),
        }
    } else {
        return Err(Error::BadName);
    };
    let (host, after) = rest;
    let (server, port) = if url {
        split_port(host)?
    } else {
        (host.to_string(), None)
    };
    check_server(&server)?;
    let mut parts = after.split(['\\', '/']).filter(|part| !part.is_empty());
    let share = parts.next().ok_or(Error::BadName)?.to_string();
    check_share(&share)?;
    let mut path = String::new();
    for part in parts {
        check_component(part)?;
        if !path.is_empty() {
            path.push('/');
        }
        path.push_str(part);
    }
    Ok(Share { server, port, share, user, path })
}

/// `host[:port]` or `[v6]:port`.
fn split_port(host: &str) -> Result<(String, Option<u16>)> {
    if let Some(rest) = host.strip_prefix('[') {
        let (address, after) = rest.split_once(']').ok_or(Error::BadName)?;
        let port = match after.strip_prefix(':') {
            Some(port) => Some(parse_port(port)?),
            None if after.is_empty() => None,
            None => return Err(Error::BadName),
        };
        return Ok((address.to_string(), port));
    }
    match host.split_once(':') {
        Some((name, port)) => Ok((name.to_string(), Some(parse_port(port)?))),
        None => Ok((host.to_string(), None)),
    }
}

fn parse_port(text: &str) -> Result<u16> {
    match text.parse::<u16>() {
        Ok(port) if port > 0 && !text.starts_with('0') => Ok(port),
        _ => Err(Error::BadName),
    }
}
