//! vCards read: 4.0 (RFC 6350), 3.0 (RFC 2426) and 2.1, several to a
//! file, as untrusted input (docs/design/contacts.md, "Reading").
//!
//! The file is kept as bytes until a value is read: lines are split and
//! gathered (unfolded, QUOTED-PRINTABLE's soft breaks joined) as bytes,
//! a card's lines parsed once its END is seen, and each value made text
//! once, after its QUOTED-PRINTABLE is decoded (`text::decode`). A line
//! that does not parse refuses its card, never the file.

use alloc::string::String;
use alloc::vec::Vec;

use crate::text::{caret_decode, clean_line, clean_line_cut, clean_text_cut, decode, from_21, quoted_printable, split_unescaped, unescape, wire};
use crate::{Address, Birthday, Contact, Extra, Kind, Param, Property, Typed, CARDS_MAX, FIELD_MAX, KEPT_MAX, LINE_MAX, LIST_MAX, NOTE_MAX, PARAMS_MAX, PROPERTIES_MAX};

/// Why a card was not read, and the line (from 1) it was found on. The
/// reason is a fixed phrase: never the line's bytes (the log is the
/// system's, and the file may be anyone's).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Refusal {
    pub line: usize,
    pub why: &'static str,
}

/// What a file held.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Parsed {
    pub contacts: Vec<Contact>,
    /// Cards not read.
    pub refused: usize,
    /// The first of them.
    pub first_refusal: Option<Refusal>,
    /// Properties dropped: inline binary, too long, 3.0-only, a nested
    /// card, phones or emails past `LIST_MAX`.
    pub dropped: usize,
    /// More than `CARDS_MAX` cards: the rest were not read.
    pub cut_short: bool,
}

impl Parsed {
    fn refuse(&mut self, refusal: Refusal) {
        self.refused += 1;
        if self.first_refusal.is_none() {
            self.first_refusal = Some(refusal);
        }
    }
}

/// The deepest cards nest (2.1's AGENT) before the outer one is refused.
const DEPTH_MAX: usize = 8;

/// Reads every card of `bytes`, at most `most` bytes long (`FILE_MAX`
/// for the folder's files, `IMPORT_MAX` for an import). Err only for the
/// whole file: too long, or UTF-16.
pub fn parse(bytes: &[u8], most: usize) -> Result<Parsed, &'static str> {
    if bytes.len() > most {
        return Err("the file is larger than the most read");
    }
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        return Err("the file is UTF-16, which is not read");
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let mut parsed = Parsed::default();
    let mut card: Option<Card> = None;
    gather(bytes, |line| {
        if parsed.cut_short {
            return;
        }
        let edge = edge(&line.bytes);
        let Some(open) = card.as_mut() else {
            if edge == Some(true) {
                if parsed.contacts.len() + parsed.refused >= CARDS_MAX {
                    parsed.cut_short = true;
                    return;
                }
                card = Some(Card { start: line.number, lines: Vec::new(), depth: 0, bad: None, nested: 0 });
            }
            // Outside a card: passed over.
            return;
        };
        match edge {
            Some(true) => {
                open.depth += 1;
                open.nested += 1;
                if open.depth > DEPTH_MAX {
                    open.fail(line.number, "cards nested too deep");
                }
                return;
            }
            Some(false) if open.depth > 0 => {
                open.depth -= 1;
                return;
            }
            Some(false) => {
                let done = card.take().unwrap_or_default();
                match done.finish() {
                    Ok((contact, dropped)) => {
                        parsed.contacts.push(contact);
                        parsed.dropped += dropped;
                    }
                    Err(refusal) => parsed.refuse(refusal),
                }
                return;
            }
            None => {}
        }
        if open.depth > 0 {
            return;
        }
        if line.too_long {
            open.fail(line.number, "a line longer than the most");
        } else if open.lines.len() >= PROPERTIES_MAX {
            open.fail(line.number, "more properties than the most");
        } else if open.bad.is_none() {
            open.lines.push(line);
        }
    });
    if let Some(open) = card {
        parsed.refuse(Refusal { line: open.start, why: "a card never ended" });
    }
    Ok(parsed)
}

/// A logical line: unfolded, its soft breaks joined.
#[derive(Default)]
struct Line {
    /// Its first physical line's number, from 1.
    number: usize,
    bytes: Vec<u8>,
    /// Longer than LINE_MAX: not gathered further.
    too_long: bool,
    /// Its head says QUOTED-PRINTABLE: a soft break `=` joins the next.
    quoted: bool,
}

impl Line {
    fn append(&mut self, piece: &[u8]) {
        if self.too_long || self.bytes.len() + piece.len() > LINE_MAX {
            self.too_long = true;
            return;
        }
        self.bytes.extend_from_slice(piece);
    }
}

/// Whether a physical or logical line is `BEGIN:VCARD` (true) or
/// `END:VCARD` (false), in any case, with blanks after it.
fn edge(line: &[u8]) -> Option<bool> {
    let line = line.trim_ascii_end();
    if line.eq_ignore_ascii_case(b"BEGIN:VCARD") {
        Some(true)
    } else if line.eq_ignore_ascii_case(b"END:VCARD") {
        Some(false)
    } else {
        None
    }
}

/// Whether a line's head - up to its first `:` outside quotes - says
/// QUOTED-PRINTABLE as the reader decodes it: `ENCODING=` with it among
/// its values, or 2.1's bare parameter. (The same test as `params`'s,
/// so a value is joined at soft breaks only if it is decoded too: a
/// kept `X=QUOTED-PRINTABLE`, written back, must not start joining.)
fn says_quoted(line: &[u8]) -> bool {
    let mut quoted = false;
    let mut start = 0;
    let mut first = true;
    let mut found = false;
    let mut segment = |piece: &[u8], first: bool| {
        if first {
            return;
        }
        let qp = |v: &[u8]| v.eq_ignore_ascii_case(b"QUOTED-PRINTABLE");
        if qp(piece) {
            found = true;
        } else if piece.len() > 9 && piece[..9].eq_ignore_ascii_case(b"ENCODING=") {
            found |= piece[9..].split(|&b| b == b',').any(|v| qp(v.strip_prefix(b"\"").and_then(|v| v.strip_suffix(b"\"")).unwrap_or(v)));
        }
    };
    for (at, &byte) in line.iter().enumerate() {
        match byte {
            b'"' => quoted = !quoted,
            b';' | b':' if !quoted => {
                segment(&line[start..at], first);
                first = false;
                start = at + 1;
                if byte == b':' {
                    return found;
                }
            }
            _ => {}
        }
    }
    false
}

/// The file's logical lines, each given to `each` (RFC 6350 3.2, and
/// RFC 2045's soft breaks for QUOTED-PRINTABLE): physical lines end at
/// CRLF, LF or CR.
fn gather(bytes: &[u8], mut each: impl FnMut(Line)) {
    let mut current: Option<Line> = None;
    let mut number = 0;
    let mut at = 0;
    while at < bytes.len() {
        let end = bytes[at..].iter().position(|&b| b == b'\r' || b == b'\n').map_or(bytes.len(), |n| at + n);
        let physical = &bytes[at..end];
        at = end;
        if at < bytes.len() {
            at += if bytes[at] == b'\r' && bytes.get(at + 1) == Some(&b'\n') { 2 } else { 1 };
        }
        number += 1;
        if let Some(line) = current.as_mut() {
            // A soft break: the next line, whole - but never a card's
            // edge, which ends a value that runs on into it.
            if line.quoted && !line.too_long && line.bytes.last() == Some(&b'=') && edge(physical).is_none() {
                line.bytes.pop();
                line.append(physical);
                continue;
            }
            if let Some((&(b' ' | b'\t'), rest)) = physical.split_first() {
                line.append(rest);
                continue;
            }
        }
        if let Some(line) = current.take() {
            each(line);
        }
        if physical.is_empty() {
            continue;
        }
        let mut line = Line { number, bytes: Vec::new(), too_long: false, quoted: says_quoted(physical) };
        line.append(physical);
        current = Some(line);
    }
    if let Some(line) = current {
        each(line);
    }
}

/// The lines of a card being read.
#[derive(Default)]
struct Card {
    start: usize,
    lines: Vec<Line>,
    /// How deep in nested cards (2.1's AGENT) the reading is.
    depth: usize,
    /// Nested cards passed over, each a property dropped.
    nested: usize,
    bad: Option<Refusal>,
}

impl Card {
    fn fail(&mut self, line: usize, why: &'static str) {
        if self.bad.is_none() {
            self.bad = Some(Refusal { line, why });
        }
        self.lines.clear();
    }

    fn finish(self) -> Result<(Contact, usize), Refusal> {
        if let Some(bad) = self.bad {
            return Err(bad);
        }
        let mut raw = Vec::with_capacity(self.lines.len());
        for line in &self.lines {
            raw.push(content_line(&line.bytes).map_err(|why| Refusal { line: line.number, why })?);
        }
        let version = raw.iter().find(|l| l.name.eq_ignore_ascii_case("VERSION")).map(|l| l.value.trim_ascii());
        let version = match version {
            Some(b"4.0") => Version::Four,
            Some(b"3.0") => Version::Three,
            Some(b"2.1") => Version::TwoOne,
            Some(_) => return Err(Refusal { line: self.start, why: "a version other than 2.1, 3.0 or 4.0" }),
            None => return Err(Refusal { line: self.start, why: "no version" }),
        };
        let mut reader = Reader { version, contact: Contact::default(), dropped: self.nested, seen: Seen::default(), prefs: (Vec::new(), Vec::new()), refused: None };
        for line in &raw {
            reader.property(line);
        }
        reader.finish().map_err(|why| Refusal { line: self.start, why })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Version {
    TwoOne,
    Three,
    Four,
}

/// A content line split (RFC 6350 3.3), its parts still bytes.
struct RawLine<'a> {
    group: Option<&'a str>,
    name: &'a str,
    /// (NAME in upper case, values).
    params: Vec<(String, Vec<&'a [u8]>)>,
    value: &'a [u8],
}

/// A name or group: letters, digits and `-`, 1 to 64.
fn token(line: &[u8], at: &mut usize) -> Option<usize> {
    let start = *at;
    while *at < line.len() && (line[*at].is_ascii_alphanumeric() || line[*at] == b'-') {
        *at += 1;
    }
    let length = *at - start;
    (1..=64).contains(&length).then_some(start)
}

fn ascii(bytes: &[u8]) -> &str {
    // Only ever given a token's bytes: ASCII.
    core::str::from_utf8(bytes).unwrap_or("")
}

fn content_line(line: &[u8]) -> Result<RawLine<'_>, &'static str> {
    const BAD_NAME: &str = "a property's name that does not parse";
    const BAD_PARAM: &str = "a parameter that does not parse";
    let mut at = 0;
    let start = token(line, &mut at).ok_or(BAD_NAME)?;
    let mut group = None;
    let mut name = ascii(&line[start..at]);
    if line.get(at) == Some(&b'.') {
        at += 1;
        group = Some(name);
        let start = token(line, &mut at).ok_or(BAD_NAME)?;
        name = ascii(&line[start..at]);
    }
    let mut params: Vec<(String, Vec<&[u8]>)> = Vec::new();
    loop {
        match line.get(at) {
            Some(b':') => break,
            Some(b';') => at += 1,
            _ => return Err("a line with no colon after its name"),
        }
        if params.len() >= PARAMS_MAX {
            return Err("more parameters than the most");
        }
        let start = token(line, &mut at).ok_or(BAD_PARAM)?;
        let param = ascii(&line[start..at]);
        if line.get(at) != Some(&b'=') {
            // 2.1's bare parameter: the value of ENCODING, VALUE or TYPE.
            let upper = param.to_ascii_uppercase();
            let of = match upper.as_str() {
                "QUOTED-PRINTABLE" | "BASE64" | "B" | "8BIT" | "7BIT" => "ENCODING",
                "INLINE" | "URL" | "URI" | "CONTENT-ID" | "CID" => "VALUE",
                _ => "TYPE",
            };
            params.push((String::from(of), Vec::from([&line[start..at]])));
            continue;
        }
        at += 1;
        let mut values = Vec::new();
        loop {
            if values.len() >= PARAMS_MAX {
                return Err("more parameter values than the most");
            }
            if line.get(at) == Some(&b'"') {
                let inside = at + 1;
                let close = line[inside..].iter().position(|&b| b == b'"').ok_or(BAD_PARAM)? + inside;
                if line[inside..close].iter().any(|&b| b < 0x20 || b == 0x7F) {
                    return Err(BAD_PARAM);
                }
                values.push(&line[inside..close]);
                at = close + 1;
            } else {
                let start = at;
                while at < line.len() && !matches!(line[at], b',' | b';' | b':') {
                    if line[at] == b'"' || line[at] < 0x20 || line[at] == 0x7F {
                        return Err(BAD_PARAM);
                    }
                    at += 1;
                }
                values.push(&line[start..at]);
            }
            if line.get(at) == Some(&b',') {
                at += 1;
            } else {
                break;
            }
        }
        params.push((param.to_ascii_uppercase(), values));
    }
    Ok(RawLine { group, name, params, value: &line[at + 1..] })
}

/// Which known properties have been read once (the second goes to
/// `kept`).
#[derive(Default)]
struct Seen {
    name: bool,
    n: bool,
    org: bool,
    address: bool,
    note: bool,
    uid: bool,
    birthday: bool,
    /// ONCE's, as met.
    once: Vec<&'static str>,
}

/// TYPE words of 3.0 and 2.1 that 4.0 does not have: dropped.
const OLD_TYPES: [&str; 7] = ["internet", "x400", "pref", "dom", "intl", "postal", "parcel"];
/// Properties of 3.0 and 2.1 that 4.0 does not have, or has with
/// other values (GEO, TZ): dropped.
const OLD_PROPERTIES: [&str; 9] = ["LABEL", "MAILER", "NAME", "CLASS", "SORT-STRING", "PROFILE", "AGENT", "GEO", "TZ"];
/// Properties 4.0 allows once (RFC 6350's `*1`) and this does not
/// model: the first kept, the rest dropped. (N, BDAY and UID are
/// modelled, and their second dropped too.)
const ONCE: [&str; 3] = ["KIND", "GENDER", "ANNIVERSARY"];

struct Reader {
    version: Version,
    contact: Contact,
    dropped: usize,
    seen: Seen,
    /// Each phone's and email's preference (1 most, 101 none), in order.
    prefs: (Vec<u8>, Vec<u8>),
    /// Why the card is refused, found in a property (a UID too long).
    refused: Option<&'static str>,
}

/// A property's parameters made text, and what they say.
struct Params {
    /// TYPE's words, lower case (each value split at commas).
    types: Vec<String>,
    /// PREF, or 3.0's TYPE=pref as 1.
    pref: Option<u8>,
    /// VALUE, lower case.
    value: Option<String>,
    quoted: bool,
    binary: bool,
    legacy: bool,
    /// The rest: not TYPE, PREF, VALUE, CHARSET, ENCODING.
    rest: Vec<Param>,
}

impl Reader {
    fn params(&self, raw: &RawLine) -> Params {
        let mut out = Params { types: Vec::new(), pref: None, value: None, quoted: false, binary: false, legacy: false, rest: Vec::new() };
        for (name, values) in &raw.params {
            let values: Vec<String> = values
                .iter()
                .map(|v| {
                    let text = decode(v, false);
                    let text = if self.version == Version::Four { caret_decode(&text) } else { text };
                    // No control character (a C1 one decodes from UTF-8)
                    // but 4.0's ^n, which is written back as it came.
                    text.chars().filter(|&c| !c.is_control() || c == '\n').collect::<String>()
                })
                .collect();
            match name.as_str() {
                "TYPE" => {
                    for value in &values {
                        for word in value.split(',') {
                            let word = word.trim().to_ascii_lowercase();
                            if word == "pref" && self.version != Version::Four {
                                out.pref = Some(1);
                            } else if !word.is_empty() && !out.types.contains(&word) {
                                out.types.push(word);
                            }
                        }
                    }
                }
                "PREF" => out.pref = values.first().and_then(|v| v.trim().parse::<u8>().ok()).filter(|p| (1..=100).contains(p)),
                "VALUE" => out.value = values.first().map(|v| v.to_ascii_lowercase()),
                "ENCODING" => {
                    for value in &values {
                        if value.eq_ignore_ascii_case("QUOTED-PRINTABLE") {
                            out.quoted = true;
                        } else if value.eq_ignore_ascii_case("B") || value.eq_ignore_ascii_case("BASE64") {
                            out.binary = true;
                        }
                    }
                }
                "CHARSET" => out.legacy = values.iter().any(|v| ["ISO-8859-1", "LATIN1", "WINDOWS-1252", "CP1252"].iter().any(|c| v.eq_ignore_ascii_case(c))),
                _ => out.rest.push(Param { name: name.clone(), values }),
            }
        }
        out
    }

    /// The value as text: QUOTED-PRINTABLE decoded, then UTF-8 (else
    /// Windows-1252).
    fn text(raw: &RawLine, params: &Params) -> String {
        if params.quoted {
            decode(&quoted_printable(raw.value), params.legacy)
        } else {
            decode(raw.value, params.legacy)
        }
    }

    fn unescape(&self, text: &str) -> String {
        unescape(text, self.version == Version::TwoOne)
    }

    fn property(&mut self, raw: &RawLine) {
        let name = raw.name.to_ascii_uppercase();
        let params = self.params(raw);
        if params.binary {
            self.dropped += 1;
            return;
        }
        if self.version != Version::Four && OLD_PROPERTIES.contains(&name.as_str()) {
            self.dropped += 1;
            return;
        }
        let text = Reader::text(raw, &params);
        match name.as_str() {
            "VERSION" | "PRODID" => {}
            // Stale as soon as anything changes: never kept.
            "REV" => {}
            // Only a card's own edges may say these.
            "BEGIN" | "END" => self.dropped += 1,
            // A modelled property that cleans to nothing counts as not
            // there: the next of its name is the one modelled (else it
            // would be kept, and the empty one not written - the round
            // trip would read the kept one as the first).
            "FN" if !self.seen.name => {
                self.contact.name = self.line(&self.unescape(&text));
                self.seen.name = !self.contact.name.is_empty();
            }
            "N" | "UID" | "BDAY" if (name == "N" && self.seen.n) || (name == "UID" && self.seen.uid) || (name == "BDAY" && self.seen.birthday) => self.dropped += 1,
            "N" => {
                self.seen.n = true;
                let mut parts: Vec<Vec<String>> = split_unescaped(&text, ';', 5).iter().map(|part| self.list(part)).collect();
                parts.resize(5, Vec::new());
                self.contact.n = Some(parts);
            }
            "ORG" if !self.seen.org => {
                self.contact.org = split_unescaped(&text, ';', 16).iter().map(|part| self.line(&self.unescape(part))).collect();
                while self.contact.org.last().is_some_and(String::is_empty) {
                    self.contact.org.pop();
                }
                self.seen.org = !self.contact.org.is_empty();
            }
            "TEL" | "EMAIL" => self.typed(raw, params, &text, name == "EMAIL"),
            "ADR" if !self.seen.address => {
                self.seen.address = true;
                let parts: Vec<String> = split_unescaped(&text, ';', 7)
                    .iter()
                    .enumerate()
                    .map(|(n, part)| {
                        // A component's list as one line of text, cut as a
                        // whole: it is written as one value (its commas
                        // escaped), which reads back so.
                        let joined = self.list(part).join(", ");
                        if n == 2 {
                            // Trimmed after the cut, which can end at a
                            // ", " - the items are trimmed when read back.
                            String::from(self.text_of(&joined, FIELD_MAX).trim_end())
                        } else {
                            self.line(&joined)
                        }
                    })
                    .collect();
                let part = |n: usize| parts.get(n).cloned().unwrap_or_default();
                self.contact.address = Some(Address { po_box: part(0), extended: part(1), street: part(2), locality: part(3), region: part(4), code: part(5), country: part(6) });
                let mut extra = self.extra(raw, params.types.iter().filter(|t| !OLD_TYPES.contains(&t.as_str())).cloned().collect(), params.rest);
                if let Some(pref) = params.pref {
                    extra.params.push(Param { name: String::from("PREF"), values: Vec::from([alloc::format!("{pref}")]) });
                }
                self.contact.address_extra = extra;
                // Empty, with nothing beside it: not there (as FN above).
                if self.contact.address.as_ref().is_some_and(Address::is_empty) && self.contact.address_extra == Extra::default() {
                    self.contact.address = None;
                    self.seen.address = false;
                }
            }
            "BDAY" => {
                self.seen.birthday = true;
                // Read as it would be kept: cleaned (a control character
                // inside is gone from the kept copy, so it is gone here).
                match birthday(&crate::text::clean_line(&text, FIELD_MAX)).filter(|_| params.value.as_deref() != Some("text")) {
                    Some(day) => self.contact.birthday = Some(day),
                    // "circa 1800": kept, not shown.
                    None => self.keep(raw, name, params, &text),
                }
            }
            "NOTE" if !self.seen.note => {
                self.contact.note = self.text_of(&self.unescape(&text), NOTE_MAX);
                self.seen.note = !self.contact.note.is_empty();
            }
            "UID" => {
                // Never cut: two long UIDs alike in their first FIELD_MAX
                // bytes would be taken for one contact ("already here").
                let (uid, cut) = clean_line_cut(&text, FIELD_MAX);
                if cut {
                    self.refused = Some("a UID longer than the most");
                }
                self.contact.uid = uid;
                self.seen.uid = !self.contact.uid.is_empty();
            }
            _ if ONCE.contains(&name.as_str()) => match ONCE.iter().find(|&&once| once == name) {
                Some(&once) if self.seen.once.contains(&once) => self.dropped += 1,
                Some(&once) => {
                    self.seen.once.push(once);
                    self.keep(raw, name, params, &text);
                }
                None => {}
            },
            _ => self.keep(raw, name, params, &text),
        }
    }

    /// A one-line value cleaned (`clean_line`); a cut counts as
    /// dropped.
    fn line(&mut self, text: &str) -> String {
        let (line, cut) = clean_line_cut(text, FIELD_MAX);
        self.dropped += usize::from(cut);
        line
    }

    /// A text of lines cleaned (`clean_text`); a cut counts as dropped.
    fn text_of(&mut self, text: &str, most: usize) -> String {
        let (text, cut) = clean_text_cut(text, most);
        self.dropped += usize::from(cut);
        text
    }

    /// A component's list (split at unescaped commas - in 2.1 a comma is
    /// text, so one value), each value made one clean line; empty
    /// values are left out (an empty component is an empty list).
    fn list(&mut self, part: &str) -> Vec<String> {
        if part.is_empty() {
            return Vec::new();
        }
        let most = if self.version == Version::TwoOne { 1 } else { PARAMS_MAX };
        split_unescaped(part, ',', most).iter().map(|value| {
            let text = self.unescape(value);
            self.line(&text)
        }).filter(|value| !value.is_empty()).collect()
    }

    fn extra(&self, raw: &RawLine, types: Vec<String>, rest: Vec<Param>) -> Extra {
        Extra { group: raw.group.map(String::from), types, params: rest }
    }

    fn typed(&mut self, raw: &RawLine, params: Params, text: &str, email: bool) {
        let list_length = if email { self.contact.emails.len() } else { self.contact.phones.len() };
        if list_length >= LIST_MAX {
            self.dropped += 1;
            return;
        }
        let mut text = text;
        if !email && params.value.as_deref() == Some("uri") {
            if let Some(rest) = text.get(..4).filter(|head| head.eq_ignore_ascii_case("tel:")).map(|_| &text[4..]) {
                text = rest;
            }
        }
        let value = self.line(&self.unescape(text));
        if value.is_empty() {
            return;
        }
        let has = |word: &str| params.types.iter().any(|t| t == word);
        let (kind, word) = match () {
            _ if !email && has("cell") => (Kind::Mobile, "cell"),
            _ if !email && has("fax") => (Kind::Fax, "fax"),
            _ if has("work") => (Kind::Work, "work"),
            _ if has("home") => (Kind::Home, "home"),
            _ => (Kind::Other, ""),
        };
        let types = params.types.iter().filter(|t| t.as_str() != word && !OLD_TYPES.contains(&t.as_str())).cloned().collect();
        let extra = self.extra(raw, types, params.rest);
        let pref = params.pref.unwrap_or(101);
        let typed = Typed { kind, value, extra };
        if email {
            self.contact.emails.push(typed);
            self.prefs.1.push(pref);
        } else {
            self.contact.phones.push(typed);
            self.prefs.0.push(pref);
        }
    }

    fn keep(&mut self, raw: &RawLine, name: String, params: Params, text: &str) {
        let value = if self.version == Version::TwoOne { wire(&from_21(text)) } else { wire(text) };
        if value.len() > KEPT_MAX {
            self.dropped += 1;
            return;
        }
        let mut kept = params.rest;
        let types: Vec<String> = params.types.into_iter().filter(|t| !OLD_TYPES.contains(&t.as_str())).collect();
        if !types.is_empty() {
            kept.insert(0, Param { name: String::from("TYPE"), values: types });
        }
        if let Some(pref) = params.pref {
            kept.push(Param { name: String::from("PREF"), values: Vec::from([alloc::format!("{pref}")]) });
        }
        if let Some(value) = params.value {
            kept.push(Param { name: String::from("VALUE"), values: Vec::from([value]) });
        }
        self.contact.kept.push(Property { group: raw.group.map(String::from), name, params: kept, value });
    }

    fn finish(mut self) -> Result<(Contact, usize), &'static str> {
        if let Some(why) = self.refused {
            return Err(why);
        }
        // The most preferred first, else in the file's order.
        fn by_pref(list: &mut Vec<Typed>, prefs: &[u8]) {
            let mut paired: Vec<(u8, Typed)> = prefs.iter().copied().zip(list.drain(..)).collect();
            paired.sort_by_key(|(pref, _)| *pref);
            list.extend(paired.into_iter().map(|(_, typed)| typed));
        }
        by_pref(&mut self.contact.phones, &self.prefs.0);
        by_pref(&mut self.contact.emails, &self.prefs.1);
        let contact = &mut self.contact;
        if contact.name.is_empty() {
            let from_n = contact.n.as_ref().map(|n| {
                let words: Vec<&str> = [&n[1], &n[0]].iter().flat_map(|part| part.iter().map(String::as_str)).filter(|w| !w.is_empty()).collect();
                words.join(" ")
            });
            // Cleaned as FN is read, so that the name written as FN
            // reads back the same (cut, then trimmed).
            let from_n = from_n.map(|name| clean_line(&name, FIELD_MAX));
            contact.name = [from_n.unwrap_or_default(), String::from(contact.company()), contact.emails.first().map(|e| e.value.clone()).unwrap_or_default(), contact.phones.first().map(|p| p.value.clone()).unwrap_or_default()]
                .into_iter()
                .find(|name| !name.is_empty())
                .ok_or("nothing to show: no name, company, email or phone")?;
        }
        if contact.n.is_some() {
            contact.n_name = contact.name.clone();
        }
        Ok((self.contact, self.dropped))
    }
}

/// A birthday as 4.0 and 3.0 write one: `YYYYMMDD`, `YYYY-MM-DD`,
/// `--MMDD` or `--MM-DD`, a time after `T` passed over; a real day only.
pub fn birthday(text: &str) -> Option<Birthday> {
    let date = text.trim().split(['T', 't']).next()?;
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let number = |s: &str| s.parse::<u16>().ok();
    let (year, rest) = match date.strip_prefix("--") {
        Some(rest) => (None, rest),
        None if date.len() >= 4 && date.is_char_boundary(4) && digits(&date[..4]) => (Some(number(&date[..4])?), date[4..].strip_prefix('-').filter(|_| date.len() == 10).unwrap_or(&date[4..])),
        None => return None,
    };
    let (month, day) = match rest.len() {
        4 if digits(rest) => (&rest[..2], &rest[2..]),
        5 if rest.as_bytes()[2] == b'-' && digits(&rest[..2]) && digits(&rest[3..]) => (&rest[..2], &rest[3..]),
        _ => return None,
    };
    if year.is_some() && date.len() != 8 && date.len() != 10 {
        return None;
    }
    Birthday::new(year, number(month)? as u8, number(day)? as u8)
}
