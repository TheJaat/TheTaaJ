//! Messages: written (RFC 5322, a MIME text/plain body in UTF-8,
//! quoted-printable, so that every line is 7-bit and short) and read
//! (headers unfolded and their encoded words decoded, RFC 2047; the
//! text of a body found through multipart and its encodings, RFC 2045,
//! 2046).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::{base64, breaks_lines, valid_address, Error};

/// A message to send.
pub struct Outgoing<'a> {
    pub from: &'a str,
    pub to: &'a [String],
    pub cc: &'a [String],
    pub subject: &'a str,
    pub body: &'a str,
    /// When, in seconds since 1970 (UTC).
    pub date: i64,
    /// Random bytes for its Message-ID.
    pub id: [u8; 16],
}

/// The most a subject may be.
pub const SUBJECT_MAX: usize = 900;

/// The message's bytes, CRLF line ends, ready for SMTP's DATA (before
/// dot-stuffing, which `smtp` does).
pub fn compose(m: &Outgoing) -> Result<Vec<u8>, Error> {
    for address in core::iter::once(m.from).chain(m.to.iter().map(String::as_str)).chain(m.cc.iter().map(String::as_str)) {
        if !valid_address(address) {
            return Err(Error::Argument(format!("{address:?} is not an address")));
        }
    }
    if m.to.is_empty() && m.cc.is_empty() {
        return Err(Error::Argument(String::from("no one to send it to")));
    }
    if breaks_lines(m.subject) || m.subject.len() > SUBJECT_MAX {
        return Err(Error::Argument(String::from("a subject with a line break, or longer than 900 bytes")));
    }
    let domain = m.from.rsplit_once('@').map(|(_, d)| d).unwrap_or("localhost");
    let mut out = String::new();
    out.push_str(&format!("Date: {}\r\n", date(m.date)));
    out.push_str(&format!("From: {}\r\n", m.from));
    if !m.to.is_empty() {
        out.push_str(&format!("To: {}\r\n", m.to.join(",\r\n ")));
    }
    if !m.cc.is_empty() {
        out.push_str(&format!("Cc: {}\r\n", m.cc.join(",\r\n ")));
    }
    out.push_str(&format!("Subject: {}\r\n", encode_words(m.subject)));
    let id: String = m.id.iter().map(|b| format!("{b:02x}")).collect();
    out.push_str(&format!("Message-ID: <{id}@{domain}>\r\n"));
    out.push_str("MIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n");
    out.push_str(&quoted_printable(m.body));
    Ok(out.into_bytes())
}

/// RFC 5322's date: "Tue, 15 Dec 2026 22:10:00 +0000".
pub fn date(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let time = seconds.rem_euclid(86_400);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!(
        "{}, {day} {} {year} {:02}:{:02}:{:02} +0000",
        DAYS[days.rem_euclid(7) as usize],
        MONTHS[(month - 1) as usize],
        time / 3600,
        time / 60 % 60,
        time % 60
    )
}

/// A header's words: as they are if printable ASCII; else UTF-8 in
/// base64 encoded words (RFC 2047) of at most 75 characters each, folded.
pub fn encode_words(text: &str) -> String {
    if text.bytes().all(|b| (0x20..0x7f).contains(&b)) && !text.contains("=?") {
        return String::from(text);
    }
    let mut words = Vec::new();
    let mut start = 0;
    while start < text.len() {
        // 39 bytes encode to 52 characters: with "=?utf-8?B?" and "?=",
        // 64 - and a header's name before the first, under 78.
        let mut end = (start + 39).min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        words.push(format!("=?utf-8?B?{}?=", base64::encode(&text.as_bytes()[start..end])));
        start = end;
    }
    words.join("\r\n ")
}

/// `text` as a quoted-printable body (RFC 2045 6.7): CRLF line ends,
/// lines of at most 76 characters, every byte 7-bit.
pub fn quoted_printable(text: &str) -> String {
    let mut out = String::new();
    let normal = text.replace("\r\n", "\n");
    let lines: Vec<&str> = normal.split('\n').collect();
    for (n, line) in lines.iter().enumerate() {
        let bytes = line.as_bytes();
        let mut width = 0;
        for (i, &b) in bytes.iter().enumerate() {
            let last = i + 1 == bytes.len();
            let plain = (b'!'..=b'~').contains(&b) && b != b'=' || (b == b' ' || b == b'\t') && !last;
            let piece = if plain { String::from(b as char) } else { format!("={b:02X}") };
            // Room for the piece and a soft break's '='.
            if width + piece.len() > 75 {
                out.push_str("=\r\n");
                width = 0;
            }
            width += piece.len();
            out.push_str(&piece);
        }
        if n + 1 < lines.len() {
            out.push_str("\r\n");
        }
    }
    if !out.ends_with("\r\n") {
        out.push_str("\r\n");
    }
    out
}

/// A message read.
#[derive(Debug)]
pub struct Incoming {
    /// Headers unfolded, names as written, values decoded.
    pub headers: Vec<(String, String)>,
    /// The text to show.
    pub text: String,
    /// Said about the text: "an HTML message", a charset not known...
    pub notes: Vec<String>,
}

impl Incoming {
    pub fn parse(bytes: &[u8]) -> Incoming {
        let (head, body) = split(bytes);
        let headers = headers(head);
        let mut notes = Vec::new();
        let text = text_of(&headers, body, 0, &mut notes).unwrap_or_else(|| {
            notes.push(String::from("no text in it"));
            String::new()
        });
        Incoming { headers, text, notes }
    }

    /// The first header named `name` (any case).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// The header and the body: at the first empty line.
fn split(bytes: &[u8]) -> (&[u8], &[u8]) {
    for i in 0..bytes.len() {
        if bytes[i..].starts_with(b"\r\n\r\n") {
            return (&bytes[..i], &bytes[i + 4..]);
        }
        if bytes[i..].starts_with(b"\n\n") {
            return (&bytes[..i], &bytes[i + 2..]);
        }
    }
    (bytes, &[])
}

/// Headers unfolded and decoded (RFC 5322 2.2.3; RFC 2047).
pub fn headers(head: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(head);
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.split('\n') {
        let line = line.trim_end_matches('\r');
        if line.starts_with([' ', '\t']) {
            if let Some((_, value)) = out.last_mut() {
                value.push(' ');
                value.push_str(line.trim());
            }
            continue;
        }
        if let Some((name, value)) = line.split_once(':') {
            if !name.is_empty() && !name.contains(' ') {
                out.push((String::from(name), String::from(value.trim())));
            }
        }
    }
    for (_, value) in out.iter_mut() {
        *value = decode_words(value);
    }
    out
}

/// A header value with its encoded words (=?charset?B|Q?text?=)
/// decoded; blanks between two encoded words dropped, as RFC 2047 says.
pub fn decode_words(value: &str) -> String {
    let mut out = String::new();
    let mut rest = value;
    let mut after_word = false;
    while let Some(start) = rest.find("=?") {
        let (before, from) = rest.split_at(start);
        let decoded = word(from);
        match decoded {
            Some((text, length)) => {
                if !(after_word && before.trim().is_empty()) {
                    out.push_str(before);
                }
                out.push_str(&text);
                rest = &from[length..];
                after_word = true;
            }
            None => {
                out.push_str(before);
                out.push_str("=?");
                rest = &from[2..];
                after_word = false;
            }
        }
    }
    out.push_str(rest);
    out
}

/// One encoded word at the start of `text`: its text and its length.
fn word(text: &str) -> Option<(String, usize)> {
    let inner = text.strip_prefix("=?")?;
    let (charset, inner) = inner.split_once('?')?;
    let (encoding, inner) = inner.split_once('?')?;
    let end = inner.find("?=")?;
    let coded = &inner[..end];
    if coded.contains(' ') {
        return None;
    }
    let bytes = match encoding {
        "B" | "b" => base64::decode(coded.as_bytes())?,
        "Q" | "q" => unquote(coded.as_bytes(), true),
        _ => return None,
    };
    // RFC 2231's language after a '*': not ours to show.
    let charset_name = charset.split('*').next().unwrap_or("");
    // "=?", the charset, "?", the encoding, "?", the text, "?=".
    let length = 2 + charset.len() + 1 + encoding.len() + 1 + end + 2;
    Some((in_charset(&bytes, charset_name).0, length))
}

/// Quoted-printable decoded; `underscores`: '_' is a blank (Q words).
fn unquote(text: &[u8], underscores: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        match text[i] {
            b'=' if text[i + 1..].starts_with(b"\r\n") => i += 3,
            b'=' if text[i + 1..].starts_with(b"\n") => i += 2,
            b'=' if i + 2 < text.len() && hex(text[i + 1]).is_some() && hex(text[i + 2]).is_some() => {
                out.push(hex(text[i + 1]).unwrap_or(0) << 4 | hex(text[i + 2]).unwrap_or(0));
                i += 3;
            }
            b'_' if underscores => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    out
}

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'A'..=b'F' => Some(b - b'A' + 10),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    }
}

/// Bytes in `charset` as text, and whether the charset was known.
fn in_charset(bytes: &[u8], charset: &str) -> (String, bool) {
    let charset = charset.trim().to_ascii_lowercase();
    match charset.as_str() {
        "" | "utf-8" | "utf8" | "us-ascii" | "ascii" => (String::from_utf8_lossy(bytes).into_owned(), true),
        // Latin-1's bytes are the first 256 code points.
        "iso-8859-1" | "latin1" | "iso-8859-15" | "windows-1252" => (bytes.iter().map(|&b| b as char).collect(), true),
        _ => (String::from_utf8_lossy(bytes).into_owned(), false),
    }
}

/// A Content-Type's type ("text/plain", lower case) and parameters.
fn content_type(value: Option<&str>) -> (String, Vec<(String, String)>) {
    let value = value.unwrap_or("text/plain");
    let mut parts = value.split(';');
    let kind = parts.next().unwrap_or("").trim().to_ascii_lowercase();
    let mut parameters = Vec::new();
    for part in parts {
        if let Some((key, value)) = part.split_once('=') {
            let value = value.trim();
            let value = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(value);
            parameters.push((key.trim().to_ascii_lowercase(), String::from(value)));
        }
    }
    (if kind.is_empty() { String::from("text/plain") } else { kind }, parameters)
}

fn parameter<'p>(parameters: &'p [(String, String)], name: &str) -> Option<&'p str> {
    parameters.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

/// The text of a body with these headers: decoded; in a multipart, the
/// first text/plain part (or else the first text part), at most four
/// levels down.
fn text_of(headers: &[(String, String)], body: &[u8], depth: usize, notes: &mut Vec<String>) -> Option<String> {
    let find = |name: &str| headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str());
    let (kind, parameters) = content_type(find("Content-Type"));
    if kind.starts_with("multipart/") {
        if depth >= 4 {
            notes.push(String::from("parts nested too deep"));
            return None;
        }
        let boundary = parameter(&parameters, "boundary")?;
        let parts = parts(body, boundary.as_bytes());
        let parsed: Vec<(Vec<(String, String)>, &[u8])> = parts.iter().map(|part| {
            let (head, body) = split(part);
            (self::headers(head), body)
        }).collect();
        let kind_of = |h: &[(String, String)]| content_type(h.iter().find(|(n, _)| n.eq_ignore_ascii_case("Content-Type")).map(|(_, v)| v.as_str())).0;
        let order = parsed.iter().filter(|(h, _)| kind_of(h) == "text/plain").chain(parsed.iter().filter(|(h, _)| kind_of(h) != "text/plain"));
        for (h, b) in order {
            if let Some(text) = text_of(h, b, depth + 1, notes) {
                return Some(text);
            }
        }
        return None;
    }
    if !kind.starts_with("text/") {
        return None;
    }
    let encoding = find("Content-Transfer-Encoding").unwrap_or("7bit").trim().to_ascii_lowercase();
    let bytes = match encoding.as_str() {
        "base64" => base64::decode(body).unwrap_or_else(|| {
            notes.push(String::from("its base64 is broken: shown as it came"));
            body.to_vec()
        }),
        "quoted-printable" => unquote(body, false),
        _ => body.to_vec(),
    };
    let charset = parameter(&parameters, "charset").unwrap_or("us-ascii");
    let (text, known) = in_charset(&bytes, charset);
    if !known {
        notes.push(format!("its charset {charset} is not known here: shown as UTF-8"));
    }
    if kind != "text/plain" {
        notes.push(format!("a {kind} message: shown as it is written"));
    }
    Some(text.replace("\r\n", "\n"))
}

/// A multipart body's parts (RFC 2046 5.1.1): between the "--boundary"
/// lines, up to "--boundary--".
fn parts<'b>(body: &'b [u8], boundary: &[u8]) -> Vec<&'b [u8]> {
    let mut marker = Vec::from(&b"--"[..]);
    marker.extend_from_slice(boundary);
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    let mut at = 0;
    while at <= body.len() {
        let end = body[at..].iter().position(|&b| b == b'\n').map(|p| at + p).unwrap_or(body.len());
        let line = &body[at..end];
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.starts_with(&marker) {
            let after = &line[marker.len()..];
            if let Some(s) = start {
                // The part ends before the line break before the marker.
                let mut part_end = at;
                if part_end > s && body[part_end - 1] == b'\n' {
                    part_end -= 1;
                    if part_end > s && body[part_end - 1] == b'\r' {
                        part_end -= 1;
                    }
                }
                out.push(&body[s..part_end.max(s)]);
            }
            if after.starts_with(b"--") {
                return out;
            }
            start = Some((end + 1).min(body.len()));
        }
        at = end + 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn dates_are_as_rfc_5322_writes_them() {
        assert_eq!(date(0), "Thu, 1 Jan 1970 00:00:00 +0000");
        assert_eq!(date(1_797_372_600), "Tue, 15 Dec 2026 22:10:00 +0000");
        assert_eq!(date(951_782_400), "Tue, 29 Feb 2000 00:00:00 +0000");
    }

    #[test]
    fn a_message_is_written_and_read_back() {
        let to = vec![String::from("bob@example.org"), String::from("zed@example.net")];
        let body = "Hello Bob,\nthe price is 10 € = ten euros.   \nA very long line: ".to_string() + &"x".repeat(200) + "\n.\nend";
        let m = Outgoing { from: "eve@example.org", to: &to, cc: &[], subject: "Grüße aus Köln — 日本語 the subject is long enough to need two encoded words", body: &body, date: 1_797_372_600, id: [0xab; 16] };
        let bytes = compose(&m).unwrap();
        let text = core::str::from_utf8(&bytes).unwrap();
        assert!(bytes.iter().all(|&b| b < 0x80), "7-bit");
        for line in text.split("\r\n") {
            assert!(line.len() <= 78, "a line of {}: {line}", line.len());
        }
        assert!(text.contains("Message-ID: <abababababababababababababababab@example.org>\r\n"));
        assert!(text.contains("Date: Tue, 15 Dec 2026 22:10:00 +0000\r\n"));
        let read = Incoming::parse(&bytes);
        assert_eq!(read.header("subject"), Some(m.subject));
        assert_eq!(read.header("To"), Some("bob@example.org, zed@example.net"));
        assert_eq!(read.text.trim_end(), body);
        assert!(read.notes.is_empty());
    }

    #[test]
    fn what_cannot_be_sent_is_refused() {
        let to = vec![String::from("bob@example.org")];
        let base = |subject: &'static str, from: &'static str| Outgoing { from, to: &to, cc: &[], subject, body: "", date: 0, id: [0; 16] };
        assert!(compose(&base("a\r\nBcc: x@y", "eve@example.org")).is_err());
        assert!(compose(&base("ok", "eve@example.org\r\nBcc: x@y")).is_err());
        assert!(compose(&Outgoing { to: &[], ..base("ok", "eve@example.org") }).is_err());
        let long = "s".repeat(901);
        assert!(compose(&Outgoing { subject: &long, ..base("ok", "eve@example.org") }).is_err());
    }

    #[test]
    fn encoded_words_are_decoded() {
        assert_eq!(decode_words("=?ISO-8859-1?Q?Keld_J=F8rn_Simonsen?= <keld@x>"), "Keld Jørn Simonsen <keld@x>");
        assert_eq!(decode_words("=?utf-8?B?5pel5pys?= =?utf-8?B?6Kqe?="), "日本語");
        assert_eq!(decode_words("a =?utf-8?q?b?= c"), "a b c");
        assert_eq!(decode_words("broken =?utf-8?X?abc?= stays"), "broken =?utf-8?X?abc?= stays");
        assert_eq!(decode_words("=?utf-8?B?!!!?="), "=?utf-8?B?!!!?=");
        assert_eq!(decode_words("plain"), "plain");
    }

    #[test]
    fn multipart_finds_the_plain_text() {
        let message = b"From: a@b\r\nSubject: =?utf-8?B?SGk=?=\r\nContent-Type: multipart/alternative;\r\n boundary=\"XX\"\r\n\r\npreamble\r\n--XX\r\nContent-Type: text/html\r\n\r\n<p>html</p>\r\n--XX\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\nUGxhaW4gdGV4dCDinJM=\r\n--XX--\r\nepilogue\r\n";
        let m = Incoming::parse(message);
        assert_eq!(m.header("Subject"), Some("Hi"));
        assert_eq!(m.text, "Plain text ✓");
        // Only HTML: shown, with a note.
        let html = b"Content-Type: text/html; charset=iso-8859-1\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n<b>caf=E9</b>=\r\n!\r\n";
        let m = Incoming::parse(html);
        assert_eq!(m.text, "<b>café</b>!\n");
        assert_eq!(m.notes.len(), 1);
        // Nested: mixed holding alternative.
        let nested = b"Content-Type: multipart/mixed; boundary=A\n\n--A\nContent-Type: multipart/alternative; boundary=B\n\n--B\nContent-Type: text/plain\n\ninner\n--B--\n--A\nContent-Type: application/pdf\n\n%PDF\n--A--\n";
        assert_eq!(Incoming::parse(nested).text, "inner");
        // Too deep, broken, no text: no panic.
        let mut deep = String::new();
        for n in 0..10 {
            deep.push_str(&format!("Content-Type: multipart/mixed; boundary=b{n}\n\n--b{n}\n"));
        }
        let m = Incoming::parse(deep.as_bytes());
        assert!(m.text.is_empty() && !m.notes.is_empty());
        assert!(Incoming::parse(b"Content-Type: image/png\n\n\x89PNG").text.is_empty());
        for cut in 0..message.len() {
            let _ = Incoming::parse(&message[..cut]);
        }
    }

    #[test]
    fn quoted_printable_round_trips() {
        for text in ["", "a", "trailing space \nnext", "=equals=", "tab\there\t", &"é".repeat(100), "line\r\nwindows"] {
            let coded = quoted_printable(text);
            assert!(coded.split("\r\n").all(|l| l.len() <= 76));
            let back = String::from_utf8(unquote(coded.as_bytes(), false)).unwrap().replace("\r\n", "\n");
            assert_eq!(back.trim_end_matches('\n'), text.replace("\r\n", "\n"));
        }
    }
}
