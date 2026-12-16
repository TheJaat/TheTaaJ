//! Base64 (RFC 4648): SMTP's AUTH PLAIN, MIME's base64 bodies and
//! encoded words.

use alloc::vec::Vec;

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn encode(data: &[u8]) -> alloc::string::String {
    let mut out = Vec::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            out.push(if i <= chunk.len() { ALPHABET[(n >> (18 - 6 * i)) as usize & 63] } else { b'=' });
        }
    }
    // Only alphabet bytes and '=' were pushed.
    alloc::string::String::from_utf8(out).unwrap_or_default()
}

/// The bytes `text` encodes; blanks and line breaks between groups
/// passed over (as MIME bodies have them). None if anything else is
/// not base64, or the padding is wrong.
pub fn decode(text: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let mut group = [0u8; 4];
    let mut filled = 0;
    let mut ended = false;
    for &c in text {
        if matches!(c, b' ' | b'\t' | b'\r' | b'\n') {
            continue;
        }
        if ended && c != b'=' {
            return None;
        }
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' if filled >= 2 => {
                ended = true;
                64
            }
            _ => return None,
        };
        group[filled] = value;
        filled += 1;
        if filled == 4 {
            let real = group.iter().take_while(|&&v| v < 64).count();
            if real < 2 || group[real..].iter().any(|&v| v < 64) {
                return None;
            }
            let n = group[..real].iter().fold(0u32, |n, &v| (n << 6) | u32::from(v)) << (6 * (4 - real));
            out.extend_from_slice(&n.to_be_bytes()[1..real]);
            filled = 0;
        }
    }
    (filled == 0).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc_4648_vectors() {
        for (plain, coded) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")] {
            assert_eq!(encode(plain.as_bytes()), coded);
            assert_eq!(decode(coded.as_bytes()).unwrap(), plain.as_bytes());
        }
        assert_eq!(decode(b"Zm9v\r\nYmFy").unwrap(), b"foobar");
        assert_eq!(decode(b"Zm9"), None);
        assert_eq!(decode(b"Zm9v!mFy"), None);
        assert_eq!(decode(b"Zg==Zg=="), None);
        assert_eq!(decode(b"Z==="), None);
        assert_eq!(decode(b"Zm=v"), None);
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(decode(encode(&all).as_bytes()).unwrap(), all);
    }
}
