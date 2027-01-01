//! Text in and out of a vCard: bytes made text (UTF-8, else
//! Windows-1252), QUOTED-PRINTABLE, the escapes of values (RFC 6350 3.4)
//! and parameters (RFC 6868), and the cleaning of what is shown.

use alloc::string::String;
use alloc::vec::Vec;

/// Windows-1252's 0x80-0x9F; U+FFFD for its five undefined bytes.
const CP1252: [char; 32] = [
    '\u{20AC}', '\u{FFFD}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}', '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{FFFD}', '\u{017D}', '\u{FFFD}', //
    '\u{FFFD}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}', '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', '\u{FFFD}', '\u{017E}', '\u{0178}',
];

/// One byte as Windows-1252 has it.
fn cp1252(byte: u8) -> char {
    match byte {
        0x80..=0x9F => CP1252[usize::from(byte - 0x80)],
        _ => char::from(byte),
    }
}

/// Bytes as text: UTF-8 where they are, each other byte as
/// Windows-1252 - or all of them so, when `legacy` (a CHARSET of
/// ISO-8859-1, Latin-1 or Windows-1252). Never fails.
pub fn decode(bytes: &[u8], legacy: bool) -> String {
    if legacy {
        return bytes.iter().map(|&b| cp1252(b)).collect();
    }
    let mut out = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        out.push_str(chunk.valid());
        out.extend(chunk.invalid().iter().map(|&b| cp1252(b)));
    }
    out
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

/// QUOTED-PRINTABLE decoded (RFC 2045 6.7): `=XX` a byte; a `=` not
/// followed by two hexadecimal digits kept as it is. (Soft line breaks
/// were taken out when the line was gathered.)
pub fn quoted_printable(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'=' && at + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex_value(bytes[at + 1]), hex_value(bytes[at + 2])) {
                out.push(high << 4 | low);
                at += 3;
                continue;
            }
        }
        out.push(bytes[at]);
        at += 1;
    }
    out
}

/// A value's escapes undone (RFC 6350 3.4; RFC 2426 4 for 3.0): `\\`,
/// `\,`, `\;`, `\n` and `\N`; any other `\x` is `x`, a `\` at the end is
/// dropped. In 2.1 only `\;` is an escape - the rest stay as written
/// (`C:\new`).
pub fn unescape(value: &str, v21: bool) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        if v21 {
            match chars.clone().next() {
                Some(';') => {
                    chars.next();
                    out.push(';');
                }
                _ => out.push('\\'),
            }
            continue;
        }
        match chars.next() {
            Some('n' | 'N') => out.push('\n'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

/// `value` cut at each `separator` not escaped by a backslash (the
/// pieces still escaped; a `\\` is an escaped backslash, not an escape
/// of what follows). At most `most` pieces: the last takes the rest.
pub fn split_unescaped(value: &str, separator: char, most: usize) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut start = 0;
    let mut escaped = false;
    for (at, c) in value.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == separator && pieces.len() + 1 < most {
            pieces.push(&value[start..at]);
            start = at + c.len_utf8();
        }
    }
    pieces.push(&value[start..]);
    pieces
}

/// A text value written (RFC 6350 3.4): `\`, `,`, `;` and the line
/// break escaped, always; a tab kept (a value may hold one); every other
/// control character removed.
pub fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 8);
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ',' => out.push_str("\\,"),
            ';' => out.push_str("\\;"),
            '\n' => out.push_str("\\n"),
            c if c.is_control() && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

/// A parameter's value as 4.0 reads it (RFC 6868): `^n` a line break,
/// `^^` a caret, `^'` a double quote; a caret before anything else is
/// itself.
pub fn caret_decode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '^' {
            match chars.peek() {
                Some('n') => {
                    chars.next();
                    out.push('\n');
                    continue;
                }
                Some('^') => {
                    chars.next();
                    out.push('^');
                    continue;
                }
                Some('\'') => {
                    chars.next();
                    out.push('"');
                    continue;
                }
                _ => {}
            }
        }
        out.push(c);
    }
    out
}

/// A parameter's value written: RFC 6868's carets always (`^`, a line
/// break, `"`), every other control character removed, and quoted when
/// it holds `,`, `;` or `:`.
pub fn param_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    let quote = value.contains([',', ';', ':']);
    if quote {
        out.push('"');
    }
    for c in value.chars() {
        match c {
            '^' => out.push_str("^^"),
            '\n' => out.push_str("^n"),
            '"' => out.push_str("^'"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    if quote {
        out.push('"');
    }
    out
}

/// Characters never shown: the bidirectional marks, overrides and
/// isolates (text that shows reversed, a name that spoofs another), the
/// invisible ones (zero width space, word joiner and the invisible
/// operators, the Mongolian vowel separator, the byte-order mark, the
/// tag characters), and the line and paragraph separators. Not the
/// zero-width joiner and non-joiner (U+200C-200D): Persian and Indic
/// names and emoji need them.
fn invisible(c: char) -> bool {
    matches!(c, '\u{061C}' | '\u{180E}' | '\u{200B}' | '\u{200E}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}' | '\u{E0000}'..='\u{E007F}')
}

/// `text` cut to at most `most` bytes, at a character's boundary:
/// whether it was.
pub fn cut(text: &mut String, most: usize) -> bool {
    let over = text.len() > most;
    if over {
        let mut end = most;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    over
}

/// A one-line value as shown: line breaks and tabs as spaces, other
/// control and invisible characters removed, trimmed, at most `most`
/// bytes.
pub fn clean_line(text: &str, most: usize) -> String {
    clean_line_cut(text, most).0
}

/// `clean_line`, and whether it was cut to `most`.
pub fn clean_line_cut(text: &str, most: usize) -> (String, bool) {
    let mut out = String::with_capacity(text.len().min(most + 4));
    for c in text.chars() {
        match c {
            '\n' | '\r' | '\t' => out.push(' '),
            c if c.is_control() || invisible(c) => {}
            c => out.push(c),
        }
        if out.len() > most + 4 {
            break;
        }
    }
    let mut out = String::from(out.trim());
    let over = cut(&mut out, most);
    (String::from(out.trim_end()), over)
}

/// A text of lines as shown (the note, the street): CRLF and CR as a
/// line break, tabs kept, other control and invisible characters
/// removed, at most `most` bytes.
pub fn clean_text(text: &str, most: usize) -> String {
    clean_text_cut(text, most).0
}

/// `clean_text`, and whether it was cut to `most`.
pub fn clean_text_cut(text: &str, most: usize) -> (String, bool) {
    let mut out = String::with_capacity(text.len().min(most + 4));
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            }
            '\n' | '\t' => out.push(c),
            c if c.is_control() || invisible(c) => {}
            c => out.push(c),
        }
        if out.len() > most + 4 {
            break;
        }
    }
    let over = cut(&mut out, most);
    (out, over)
}

/// A 2.1 value made 4.0's wire form: 2.1 escapes only `;` - its other
/// backslashes and its commas are text, which 4.0 escapes.
pub fn from_21(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&';') => {
                chars.next();
                out.push_str("\\;");
            }
            '\\' => out.push_str("\\\\"),
            ',' => out.push_str("\\,"),
            c => out.push(c),
        }
    }
    out
}

/// A kept property's value in its wire form: line breaks as `\n`, tabs
/// kept, every other control character removed - so nothing decoded (a
/// QUOTED-PRINTABLE `=0D=0A`) can become a line of its own.
pub fn wire(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push_str("\\n");
            }
            '\n' => out.push_str("\\n"),
            c if c.is_control() && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}
