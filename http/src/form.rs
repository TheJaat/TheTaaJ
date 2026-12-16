//! A form's fields as a request's body (the HTML standard's form
//! submission, 4.10.21): `application/x-www-form-urlencoded`, a form's
//! usual way, and `multipart/form-data`, the way for files.
//!
//! Both normalize a value's line ends to CRLF first, as the standard's
//! entry list does: a text area typed on one system and on another sends
//! the same bytes.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// The urlencoded body's type.
pub const URLENCODED: &str = "application/x-www-form-urlencoded";

/// `text` with each CR, LF and CRLF made CRLF.
pub fn crlf(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push_str("\r\n");
            }
            '\n' => out.push_str("\r\n"),
            c => out.push(c),
        }
    }
    out
}

/// The fields as `application/x-www-form-urlencoded` (the URL
/// standard's serializer): each name and value's UTF-8 bytes, those of
/// `*-._`, digits and letters as they are, a space as "+", every other
/// byte as "%XX"; "name=value" pairs joined by "&".
pub fn urlencoded(fields: &[(&str, &str)]) -> String {
    let mut out = String::new();
    for (n, (name, value)) in fields.iter().enumerate() {
        if n > 0 {
            out.push('&');
        }
        escape(&crlf(name), &mut out);
        out.push('=');
        escape(&crlf(value), &mut out);
    }
    out
}

fn escape(text: &str, out: &mut String) {
    for &b in text.as_bytes() {
        match b {
            b'*' | b'-' | b'.' | b'_' | b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' => out.push(b as char),
            b' ' => out.push('+'),
            _ => {
                let _ = core::fmt::Write::write_fmt(out, format_args!("%{b:02X}"));
            }
        }
    }
}

/// One part of a multipart body: a field, or a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part<'a> {
    pub name: &'a str,
    /// A file's name: a part with one is a file.
    pub filename: Option<&'a str>,
    /// A file's type ("application/octet-stream" if not given).
    pub content_type: Option<&'a str>,
    pub data: &'a [u8],
}

/// Why a multipart body cannot be made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MultipartError {
    /// Not 1 to 70 of the characters RFC 2046 (5.1.1) allows.
    Boundary,
    /// A part holds the boundary: the body would end there. Another
    /// boundary - random ones of 32 characters never do - is the cure.
    Collides,
}

/// The parts as `multipart/form-data` (RFC 7578) between `boundary`
/// lines: the body, and the Content-Type naming the boundary. A field's
/// text is normalized to CRLF first; a file's bytes are sent as they
/// are. A name's or a file name's `"`, CR and LF are sent as %22, %0D
/// and %0A, as the HTML standard says.
pub fn multipart(parts: &[Part], boundary: &str) -> Result<(String, Vec<u8>), MultipartError> {
    let allowed = |c: char| c.is_ascii_alphanumeric() || "'()+_,-./:=? ".contains(c);
    if boundary.is_empty() || boundary.len() > 70 || !boundary.chars().all(allowed) || boundary.ends_with(' ') {
        return Err(MultipartError::Boundary);
    }
    let marker = format!("--{boundary}");
    let mut body = Vec::new();
    for part in parts {
        let text;
        let data: &[u8] = match part.filename {
            Some(_) => part.data,
            None => {
                text = crlf(&String::from_utf8_lossy(part.data));
                text.as_bytes()
            }
        };
        if data.windows(marker.len()).any(|w| w == marker.as_bytes()) {
            return Err(MultipartError::Collides);
        }
        body.extend_from_slice(marker.as_bytes());
        body.extend_from_slice(b"\r\nContent-Disposition: form-data; name=\"");
        body.extend_from_slice(quoted(part.name).as_bytes());
        body.push(b'"');
        if let Some(filename) = part.filename {
            body.extend_from_slice(b"; filename=\"");
            body.extend_from_slice(quoted(filename).as_bytes());
            body.push(b'"');
            body.extend_from_slice(b"\r\nContent-Type: ");
            body.extend_from_slice(part.content_type.unwrap_or("application/octet-stream").as_bytes());
        }
        body.extend_from_slice(b"\r\n\r\n");
        body.extend_from_slice(data);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(marker.as_bytes());
    body.extend_from_slice(b"--\r\n");
    Ok((format!("multipart/form-data; boundary={boundary}"), body))
}

fn quoted(text: &str) -> String {
    text.replace('"', "%22").replace('\r', "%0D").replace('\n', "%0A")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urlencoded_keeps_the_safe_bytes_and_escapes_the_rest() {
        assert_eq!(urlencoded(&[("q", "a b&c=d"), ("x", "*-._~!")]), "q=a+b%26c%3Dd&x=*-._%7E%21");
        assert_eq!(urlencoded(&[("caf\u{e9}", "\u{65e5}")]), "caf%C3%A9=%E6%97%A5");
        assert_eq!(urlencoded(&[("t", "one\ntwo\r\nthree\rfour")]), "t=one%0D%0Atwo%0D%0Athree%0D%0Afour");
        assert_eq!(urlencoded(&[]), "");
        assert_eq!(urlencoded(&[("", "")]), "=");
    }

    #[test]
    fn a_multipart_body_is_its_parts_between_boundaries() {
        let parts = [
            Part { name: "who", filename: None, content_type: None, data: b"me\nyou" },
            Part { name: "f\"x", filename: Some("a\r\nb.txt"), content_type: Some("text/plain"), data: b"raw\nbytes" },
        ];
        let (kind, body) = multipart(&parts, "XyZ").unwrap();
        assert_eq!(kind, "multipart/form-data; boundary=XyZ");
        assert_eq!(
            String::from_utf8(body).unwrap(),
            "--XyZ\r\nContent-Disposition: form-data; name=\"who\"\r\n\r\nme\r\nyou\r\n\
             --XyZ\r\nContent-Disposition: form-data; name=\"f%22x\"; filename=\"a%0D%0Ab.txt\"\r\nContent-Type: text/plain\r\n\r\nraw\nbytes\r\n\
             --XyZ--\r\n"
        );
    }

    #[test]
    fn a_boundary_must_be_one_and_must_not_be_in_a_part() {
        let part = [Part { name: "a", filename: Some("f"), content_type: None, data: b"x--XyZy" }];
        assert_eq!(multipart(&part, "XyZ"), Err(MultipartError::Collides));
        assert!(multipart(&part, "Other").is_ok());
        let long = "a".repeat(71);
        for bad in ["", "a\"b", "ends ", long.as_str(), "a\r\nb"] {
            assert_eq!(multipart(&[], bad), Err(MultipartError::Boundary), "{bad:?}");
        }
        assert_eq!(multipart(&[], "a b").unwrap().1, b"--a b--\r\n");
    }
}
