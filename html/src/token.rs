//! The tokenizer: HTML's text into tags, text and comments - the states
//! of the HTML standard's tokenizer that real pages use (data, tags and
//! their attributes quoted or not, comments, the doctype, character
//! references, raw text for `script` and `style`, escapable raw text for
//! `title` and `textarea`). Never fails: anything it cannot read is
//! text, as a browser shows it.

use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Token {
    Doctype,
    /// A start tag: its name (lower case), its attributes (names lower
    /// case, values with their character references read), whether it
    /// closed itself (`<br/>`).
    Start { name: String, attributes: Vec<(String, String)>, closed: bool },
    End(String),
    Text(String),
    Comment(String),
}

/// The elements whose content is not HTML: up to their end tag, text.
fn raw(name: &str) -> Option<bool> {
    match name {
        "script" | "style" | "xmp" | "iframe" | "noembed" | "noframes" => Some(false),
        // Character references are read in these.
        "title" | "textarea" => Some(true),
        _ => None,
    }
}

/// The named character references pages use most; the rest stay as
/// written (a browser's table has 2,231).
const NAMED: &[(&str, char)] = &[
    ("amp", '&'), ("lt", '<'), ("gt", '>'), ("quot", '"'), ("apos", '\''), ("nbsp", '\u{a0}'), ("copy", '©'), ("reg", '®'),
    ("trade", '™'), ("mdash", '—'), ("ndash", '–'), ("hellip", '…'), ("laquo", '«'), ("raquo", '»'), ("ldquo", '“'), ("rdquo", '”'),
    ("lsquo", '‘'), ("rsquo", '’'), ("bull", '•'), ("middot", '·'), ("deg", '°'), ("times", '×'), ("divide", '÷'), ("euro", '€'),
    ("pound", '£'), ("yen", '¥'), ("sect", '§'), ("para", '¶'), ("larr", '←'), ("rarr", '→'), ("uarr", '↑'), ("darr", '↓'),
];

/// Reads the character reference at the start of `s` (after its '&'):
/// the character, and the bytes it took. None: not one - the '&' is text.
fn reference(s: &str) -> Option<(char, usize)> {
    if let Some(rest) = s.strip_prefix('#') {
        let (digits, radix, skip) = match rest.strip_prefix(['x', 'X']) {
            Some(hex) => (hex, 16, 2),
            None => (rest, 10, 1),
        };
        let n = digits.bytes().take_while(|b| (*b as char).is_digit(radix)).count();
        if n == 0 {
            return None;
        }
        let value = u32::from_str_radix(&digits[..n.min(8)], radix).ok()?;
        // As the standard says: no NUL, no surrogates, nothing past
        // Unicode - the replacement character instead.
        let c = char::from_u32(value).filter(|&c| c != '\0').unwrap_or('\u{FFFD}');
        let semicolon = usize::from(digits[n..].starts_with(';'));
        return Some((c, skip + n + semicolon));
    }
    let n = s.bytes().take_while(u8::is_ascii_alphanumeric).count();
    let name = &s[..n];
    let &(_, c) = NAMED.iter().find(|(known, _)| *known == name)?;
    Some((c, n + usize::from(s[n..].starts_with(';'))))
}

/// Text with its character references read.
pub fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        match reference(rest) {
            Some((c, n)) => {
                out.push(c);
                rest = &rest[n..];
            }
            None => out.push('&'),
        }
    }
    out.push_str(rest);
    out
}

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b'\x0c')
}

/// The whole of `input`, as tokens.
pub fn tokenize(input: &str) -> Vec<Token> {
    let bytes = input.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    let mut text_start = 0;
    let flush = |tokens: &mut Vec<Token>, from: usize, to: usize| {
        if to > from {
            let text = unescape(&input[from..to]);
            // Text after text (a '<' that was not a tag): one token.
            if let Some(Token::Text(last)) = tokens.last_mut() {
                last.push_str(&text);
            } else {
                tokens.push(Token::Text(text));
            }
        }
    };
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        let rest = &input[i..];
        // A comment, the doctype, or a bogus comment (<!x>, <?x>).
        if let Some(comment) = rest.strip_prefix("<!--") {
            flush(&mut tokens, text_start, i);
            let end = comment.find("-->").unwrap_or(comment.len());
            tokens.push(Token::Comment(String::from(&comment[..end])));
            i += 4 + (end + 3).min(comment.len());
            text_start = i;
            continue;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            flush(&mut tokens, text_start, i);
            let end = rest.find('>').map_or(rest.len(), |e| e + 1);
            if rest.len() >= 9 && rest[2..9].eq_ignore_ascii_case("doctype") {
                tokens.push(Token::Doctype);
            } else {
                tokens.push(Token::Comment(String::from(&rest[2..end.saturating_sub(1).max(2)])));
            }
            i += end;
            text_start = i;
            continue;
        }
        let end_tag = rest.starts_with("</");
        let name_at = i + if end_tag { 2 } else { 1 };
        if !bytes.get(name_at).is_some_and(u8::is_ascii_alphabetic) {
            // "a < b", "</ x>": text.
            i += 1;
            continue;
        }
        flush(&mut tokens, text_start, i);
        let mut j = name_at;
        while j < bytes.len() && !is_space(bytes[j]) && bytes[j] != b'/' && bytes[j] != b'>' {
            j += 1;
        }
        let name = input[name_at..j].to_ascii_lowercase();
        // The attributes, up to '>'.
        let mut attributes: Vec<(String, String)> = Vec::new();
        let mut closed = false;
        loop {
            while j < bytes.len() && is_space(bytes[j]) {
                j += 1;
            }
            if j >= bytes.len() {
                break;
            }
            match bytes[j] {
                b'>' => {
                    j += 1;
                    break;
                }
                b'/' => {
                    closed = bytes.get(j + 1) == Some(&b'>');
                    j += 1;
                    continue;
                }
                _ => {}
            }
            let start = j;
            while j < bytes.len() && !is_space(bytes[j]) && !matches!(bytes[j], b'/' | b'>' | b'=') {
                j += 1;
            }
            if j == start {
                // '=' with no name: skipped, as the standard has it.
                j += 1;
                continue;
            }
            let key = input[start..j].to_ascii_lowercase();
            while j < bytes.len() && is_space(bytes[j]) {
                j += 1;
            }
            let mut value = String::new();
            if bytes.get(j) == Some(&b'=') {
                j += 1;
                while j < bytes.len() && is_space(bytes[j]) {
                    j += 1;
                }
                match bytes.get(j) {
                    Some(&quote @ (b'"' | b'\'')) => {
                        let from = j + 1;
                        let to = input[from..].find(quote as char).map_or(bytes.len(), |e| from + e);
                        value = unescape(&input[from..to]);
                        j = (to + 1).min(bytes.len());
                    }
                    _ => {
                        let from = j;
                        while j < bytes.len() && !is_space(bytes[j]) && bytes[j] != b'>' {
                            j += 1;
                        }
                        value = unescape(&input[from..j]);
                    }
                }
            }
            // The first of two with one name wins.
            if !attributes.iter().any(|(k, _)| *k == key) {
                attributes.push((key, value));
            }
        }
        i = j;
        text_start = i;
        if end_tag {
            tokens.push(Token::End(name));
            continue;
        }
        let kind = raw(&name);
        tokens.push(Token::Start { name: name.clone(), attributes, closed });
        // Raw text: up to "</name", whatever is in it.
        if let Some(escapable) = kind.filter(|_| !closed) {
            let close = alloc::format!("</{name}");
            let lower = input[i..].to_ascii_lowercase();
            let end = lower.find(&close).map_or(input.len(), |e| i + e);
            if end > i {
                let text = &input[i..end];
                tokens.push(Token::Text(if escapable { unescape(text) } else { String::from(text) }));
            }
            i = end;
            text_start = i;
        }
    }
    flush(&mut tokens, text_start, bytes.len());
    tokens
}
