//! vCards written: always 4.0 (RFC 6350), lines ending in CRLF and
//! folded at 75 octets, never inside a character. What is written reads
//! back (`read::parse`) to the same contact - the round trip, host-tested
//! and fuzzed. Nothing written holds a control character but the CRLFs
//! that end its lines and a value's tabs (RFC 6350's VALUE-CHAR has
//! them): every value and parameter is escaped or cleaned.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::text::{escape, param_value};
use crate::{Contact, Extra, Kind, Param, Typed};

/// The program that wrote the card (RFC 6350 6.7.3).
pub const PRODID: &str = "-//TheTaaJ//Contacts 1//EN";

/// The longest line written, in octets, before the CRLF.
const FOLD: usize = 75;

/// One contact as one card.
pub fn write(contact: &Contact) -> String {
    let mut out = String::new();
    card(&mut out, contact);
    out
}

/// Several contacts as one file of cards (an export).
pub fn write_all(contacts: &[Contact]) -> String {
    let mut out = String::new();
    for contact in contacts {
        card(&mut out, contact);
    }
    out
}

/// A content line's parameters: (NAME, values).
type Params<'a> = Vec<(&'a str, Vec<&'a str>)>;

fn card(out: &mut String, c: &Contact) {
    line(out, None, "BEGIN", &[], "VCARD");
    line(out, None, "VERSION", &[], "4.0");
    line(out, None, "PRODID", &[], PRODID);
    if !c.uid.is_empty() {
        // A URI or text as read, cleaned: written as it is, not escaped
        // again (a `,` in a URI is not a list's).
        line(out, None, "UID", &[], &c.uid);
    }
    line(out, None, "FN", &[], &escape(&c.name));
    // N (optional in 4.0): as read while the name is the one it came
    // with; made from a changed name - the last word the family's, the
    // rest given - so that no reader shows the old one.
    match &c.n {
        Some(n) if c.n_name == c.name => {
            let value = n.iter().map(|part| part.iter().map(|v| escape(v)).collect::<Vec<_>>().join(",")).collect::<Vec<_>>().join(";");
            line(out, None, "N", &[], &value);
        }
        Some(_) => {
            let words: Vec<&str> = c.name.split_whitespace().collect();
            if let Some((family, given)) = words.split_last() {
                line(out, None, "N", &[], &format!("{};{};;;", escape(family), escape(&given.join(" "))));
            }
        }
        None => {}
    }
    if !c.org.is_empty() {
        line(out, None, "ORG", &[], &c.org.iter().map(|part| escape(part)).collect::<Vec<_>>().join(";"));
    }
    typed(out, "TEL", &c.phones, false);
    typed(out, "EMAIL", &c.emails, true);
    if let Some(address) = &c.address {
        let value = address.parts().iter().map(|part| escape(part)).collect::<Vec<_>>().join(";");
        let params = extra_params(&c.address_extra, None, false);
        line(out, c.address_extra.group.as_deref(), "ADR", &params, &value);
    }
    if let Some(day) = c.birthday {
        let value = match day.year {
            Some(year) => format!("{year:04}{:02}{:02}", day.month, day.day),
            None => format!("--{:02}{:02}", day.month, day.day),
        };
        line(out, None, "BDAY", &[], &value);
    }
    if !c.note.is_empty() {
        line(out, None, "NOTE", &[], &escape(&c.note));
    }
    for kept in &c.kept {
        // REV is stale once anything changes; a birthday set replaces
        // one that could not be read (4.0 allows one).
        if kept.name == "REV" || (kept.name == "BDAY" && c.birthday.is_some()) {
            continue;
        }
        let params: Params = kept.params.iter().map(|p| (p.name.as_str(), p.values.iter().map(String::as_str).collect())).collect();
        line(out, kept.group.as_deref(), &kept.name, &params, &kept.value);
    }
    line(out, None, "END", &[], "VCARD");
}

/// A phone's or email's TYPE word.
fn word(kind: Kind, email: bool) -> Option<&'static str> {
    match kind {
        Kind::Mobile if !email => Some("cell"),
        Kind::Fax if !email => Some("fax"),
        Kind::Work => Some("work"),
        Kind::Home => Some("home"),
        _ => None,
    }
}

/// TYPE (the kind's word, then the kept words), PREF, the kept
/// parameters.
fn extra_params<'a>(extra: &'a Extra, kind: Option<&'a str>, preferred: bool) -> Params<'a> {
    let mut params: Params = Vec::new();
    let types: Vec<&str> = kind.into_iter().chain(extra.types.iter().map(String::as_str)).collect();
    if !types.is_empty() {
        params.push(("TYPE", types));
    }
    if preferred {
        params.push(("PREF", Vec::from(["1"])));
    }
    params.extend(extra.params.iter().map(|p: &Param| (p.name.as_str(), p.values.iter().map(String::as_str).collect())));
    params
}

fn typed(out: &mut String, name: &str, list: &[Typed], email: bool) {
    for (n, t) in list.iter().enumerate() {
        let params = extra_params(&t.extra, word(t.kind, email), n == 0 && list.len() > 1);
        line(out, t.extra.group.as_deref(), name, &params, &escape(&t.value));
    }
}

/// A content line: `[group.]NAME;PARAM=v,v:value`, folded, CRLF. The
/// value is already in its wire form; any control character left in it
/// but a tab is removed here, so a line can never be split into two.
fn line(out: &mut String, group: Option<&str>, name: &str, params: &[(&str, Vec<&str>)], value: &str) {
    let mut text = String::with_capacity(name.len() + value.len() + 16);
    if let Some(group) = group {
        text.push_str(group);
        text.push('.');
    }
    text.push_str(name);
    for (param, values) in params {
        text.push(';');
        text.push_str(param);
        text.push('=');
        for (n, v) in values.iter().enumerate() {
            if n > 0 {
                text.push(',');
            }
            text.push_str(&param_value(v));
        }
    }
    text.push(':');
    text.extend(value.chars().filter(|&c| !c.is_control() || c == '\t'));
    fold(out, &text);
}

/// RFC 6350 3.2: at most 75 octets a line, each continuation starting
/// with a space; cut only between characters.
fn fold(out: &mut String, text: &str) {
    let mut rest = text;
    let mut first = true;
    loop {
        let room = if first { FOLD } else { FOLD - 1 };
        if !first {
            out.push(' ');
        }
        if rest.len() <= room {
            out.push_str(rest);
            out.push_str("\r\n");
            return;
        }
        let mut end = room;
        while !rest.is_char_boundary(end) {
            end -= 1;
        }
        out.push_str(&rest[..end]);
        out.push_str("\r\n");
        rest = &rest[end..];
        first = false;
    }
}
