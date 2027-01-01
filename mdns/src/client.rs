//! What mdnsd and its programs share besides the protocol's messages
//! (idl/mdns.idl): its statuses, the lists its answers carry, and how
//! text from the link is shown.
//!
//! A list is each item's length in a byte, then its bytes: an instance
//! label may hold any byte - dots, commas, newlines - so no separator
//! could be trusted not to appear in one (a printer named "A\nB" must not
//! become two).

use alloc::string::String;
use alloc::vec::Vec;

pub const OK: u8 = 0;
pub const BAD_REQUEST: u8 = 1;
pub const NO_SUCH: u8 = 2;
pub const NO_ROOM: u8 = 3;
pub const NOT_ALLOWED: u8 = 4;
/// Announcing is off: the service is held until it is turned on.
pub const HELD: u8 = 5;

/// The longest any request waits for the link, in milliseconds.
pub const WAIT_MAX_MS: u16 = 5000;
/// How many requests may wait at once.
pub const WAITING_MAX: usize = 32;

/// Families for Resolve.
pub const FAMILY_BOTH: u8 = 0;
pub const FAMILY_V4: u8 = 4;
pub const FAMILY_V6: u8 = 6;

pub fn describe(status: u8) -> &'static str {
    match status {
        OK => "done",
        BAD_REQUEST => "not a request mdnsd takes (a .local name, a service type like _ipp._tcp.local)",
        NO_SUCH => "nothing on the link answered",
        NO_ROOM => "mdnsd is busy (too many waiting, or too many published)",
        NOT_ALLOWED => "not allowed (publishing needs mdns.publish: an administrator's)",
        HELD => "held: announcing is off (settings: mdns.announce=yes)",
        _ => "an unknown status",
    }
}

/// `items` as a list: None if one is longer than 255 bytes.
pub fn list_encode<T: AsRef<[u8]>>(items: &[T]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for item in items {
        let item = item.as_ref();
        out.push(u8::try_from(item.len()).ok()?);
        out.extend_from_slice(item);
    }
    Some(out)
}

/// A list's items: None if one runs past the end.
pub fn list_decode(mut bytes: &[u8]) -> Option<Vec<&[u8]>> {
    let mut items = Vec::new();
    while let Some((&length, rest)) = bytes.split_first() {
        let (item, rest) = rest.split_at_checked(usize::from(length))?;
        items.push(item);
        bytes = rest;
    }
    Some(items)
}

/// Addresses, sixteen bytes each: None if the length is not a multiple.
pub fn addresses_decode(bytes: &[u8]) -> Option<Vec<[u8; 16]>> {
    if bytes.len() % 16 != 0 {
        return None;
    }
    Some(bytes.chunks_exact(16).map(|chunk| chunk.try_into().unwrap_or([0; 16])).collect())
}

/// Text from the link, fit for a terminal: printable ASCII and UTF-8
/// letters as they are, a backslash doubled, and everything else -
/// control characters (an escape sequence would move the cursor or
/// retitle the window), DEL, bytes that are not UTF-8 - as `\DDD`.
pub fn escape(bytes: &[u8]) -> String {
    let mut out = String::new();
    let Ok(text) = core::str::from_utf8(bytes) else {
        for &byte in bytes {
            push_byte(&mut out, byte);
        }
        return out;
    };
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 || c as u32 == 0x7F || (0x80..0xA0).contains(&(c as u32)) || formatting(c) => {
                let mut buffer = [0u8; 4];
                for &byte in c.encode_utf8(&mut buffer).as_bytes() {
                    push_byte(&mut out, byte);
                }
            }
            c => out.push(c),
        }
    }
    out
}

/// Unicode's invisible formatting characters: bidirectional overrides
/// and isolates, zero-width ones, the byte-order mark - with them one
/// printer's name could be made to read as another's (review 1,
/// finding 21).
pub(crate) fn formatting(c: char) -> bool {
    matches!(c as u32, 0x061C | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2069 | 0xFEFF)
}

fn push_byte(out: &mut String, byte: u8) {
    if (0x20..0x7F).contains(&byte) && byte != b'\\' {
        out.push(byte as char);
    } else if byte == b'\\' {
        out.push_str("\\\\");
    } else {
        out.push('\\');
        out.push((b'0' + byte / 100) as char);
        out.push((b'0' + byte / 10 % 10) as char);
        out.push((b'0' + byte % 10) as char);
    }
}

/// The value of `key` among TXT strings `key=value` (RFC 6763 §6.4:
/// keys compared without case; the first wins; a key without `=` is
/// there with no value).
pub fn txt_value<'a>(txt: &'a [Vec<u8>], key: &str) -> Option<&'a [u8]> {
    txt.iter().find_map(|entry| {
        let (name, value) = match entry.iter().position(|&b| b == b'=') {
            Some(at) => (&entry[..at], &entry[at + 1..]),
            None => (&entry[..], &[][..]),
        };
        name.eq_ignore_ascii_case(key.as_bytes()).then_some(value)
    })
}
