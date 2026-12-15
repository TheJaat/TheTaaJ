//! IMAP (RFC 9051, and RFC 3501's servers), the client's side: LOGIN,
//! SELECT, the messages' summaries and bodies by UID, a message marked
//! seen, LOGOUT.
//!
//! A response is read whole first - its line, and each literal
//! (`{n}` at a line's end: n bytes follow) with the line after it - and
//! then parsed into values: atoms, strings (quoted or literal), NIL and
//! lists. An atom may hold a section in brackets with blanks in it
//! (`BODY[HEADER.FIELDS (FROM SUBJECT)]`), as FETCH's answers have.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::message;
use crate::{Error, Reader, Transport, LITERAL_MAX};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Atom(String),
    String(Vec<u8>),
    Nil,
    List(Vec<Value>),
}

impl Value {
    fn atom(&self) -> Option<&str> {
        match self {
            Value::Atom(a) => Some(a),
            _ => None,
        }
    }
    fn bytes(&self) -> Option<&[u8]> {
        match self {
            Value::String(s) => Some(s),
            Value::Atom(a) => Some(a.as_bytes()),
            _ => None,
        }
    }
}

/// The most literals and bytes one response may have in all.
const RESPONSE_MAX: usize = LITERAL_MAX + 64 * 1024;

/// One response, whole: its lines joined with CRLF, its literals in
/// place.
pub fn response(r: &mut Reader) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    loop {
        let line = r.line()?;
        out.extend_from_slice(&line);
        let Some(size) = literal_size(&line) else { return Ok(out) };
        if size > LITERAL_MAX || out.len() + size > RESPONSE_MAX {
            return Err(Error::Protocol(format!("a literal of {size} bytes")));
        }
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(&r.exactly(size)?);
    }
}

/// `{n}` or `{n+}` at the end of a line: n.
fn literal_size(line: &[u8]) -> Option<usize> {
    let inner = line.strip_suffix(b"}")?;
    let open = inner.iter().rposition(|&b| b == b'{')?;
    let digits = &inner[open + 1..];
    let digits = digits.strip_suffix(b"+").unwrap_or(digits);
    if digits.is_empty() || digits.len() > 10 || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    core::str::from_utf8(digits).ok()?.parse().ok()
}

/// A response's values, from its start.
pub fn parse(bytes: &[u8]) -> Result<Vec<Value>, Error> {
    let mut p = Parser { bytes, at: 0, depth: 0 };
    let mut out = Vec::new();
    loop {
        p.blanks();
        if p.at >= bytes.len() {
            return Ok(out);
        }
        if bytes[p.at] == b')' {
            return Err(Error::Protocol(String::from("a ')' with no '('")));
        }
        out.push(p.value()?);
    }
}

struct Parser<'b> {
    bytes: &'b [u8],
    at: usize,
    depth: usize,
}

impl Parser<'_> {
    fn blanks(&mut self) {
        while self.at < self.bytes.len() && self.bytes[self.at] == b' ' {
            self.at += 1;
        }
    }

    fn bad(&self, what: &str) -> Error {
        Error::Protocol(format!("{what} at byte {}", self.at))
    }

    fn value(&mut self) -> Result<Value, Error> {
        match self.bytes[self.at] {
            b'(' => {
                if self.depth >= 16 {
                    return Err(self.bad("lists nested too deep"));
                }
                self.depth += 1;
                self.at += 1;
                let mut items = Vec::new();
                loop {
                    self.blanks();
                    match self.bytes.get(self.at) {
                        None => return Err(self.bad("a list not closed")),
                        Some(b')') => {
                            self.at += 1;
                            self.depth -= 1;
                            return Ok(Value::List(items));
                        }
                        Some(_) => items.push(self.value()?),
                    }
                }
            }
            b'"' => {
                self.at += 1;
                let mut s = Vec::new();
                loop {
                    match self.bytes.get(self.at) {
                        None => return Err(self.bad("a string not closed")),
                        Some(b'"') => {
                            self.at += 1;
                            return Ok(Value::String(s));
                        }
                        Some(b'\\') => {
                            let escaped = *self.bytes.get(self.at + 1).ok_or_else(|| self.bad("an escape at the end"))?;
                            s.push(escaped);
                            self.at += 2;
                        }
                        Some(&b) => {
                            s.push(b);
                            self.at += 1;
                        }
                    }
                }
            }
            b'{' => {
                let close = self.bytes[self.at..].iter().position(|&b| b == b'}').ok_or_else(|| self.bad("a literal's size not closed"))? + self.at;
                let size = literal_size(&self.bytes[self.at..=close]).ok_or_else(|| self.bad("a literal's size"))?;
                if !self.bytes[close + 1..].starts_with(b"\r\n") {
                    return Err(self.bad("a literal not after its line"));
                }
                let start = close + 3;
                let end = start.checked_add(size).filter(|&e| e <= self.bytes.len()).ok_or_else(|| self.bad("a literal longer than what came"))?;
                self.at = end;
                Ok(Value::String(self.bytes[start..end].to_vec()))
            }
            _ => {
                let start = self.at;
                let mut brackets = 0usize;
                while let Some(&b) = self.bytes.get(self.at) {
                    match b {
                        b'[' => brackets += 1,
                        b']' if brackets > 0 => brackets -= 1,
                        b' ' | b'(' | b')' if brackets == 0 => break,
                        b'\r' | b'\n' if brackets == 0 => break,
                        _ => {}
                    }
                    self.at += 1;
                }
                if self.at == start {
                    return Err(self.bad("an empty atom"));
                }
                let atom = String::from_utf8_lossy(&self.bytes[start..self.at]).into_owned();
                if atom.eq_ignore_ascii_case("NIL") {
                    return Ok(Value::Nil);
                }
                // A literal after its line's end is the next value.
                if self.bytes[self.at..].starts_with(b"\r\n") {
                    self.at += 2;
                }
                Ok(Value::Atom(atom))
            }
        }
    }
}

/// A string as a command sends it: quoted, or None if it cannot be (a
/// line break, a NUL, more than 1000 bytes).
fn quoted(text: &str) -> Option<String> {
    if text.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0) || text.len() > 1000 {
        return None;
    }
    let mut out = String::from("\"");
    for c in text.chars() {
        if c == '"' || c == '\\' {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    Some(out)
}

/// A message's summary, as a mailbox lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub uid: u32,
    pub seen: bool,
    pub size: u64,
    pub from: String,
    pub subject: String,
    pub date: String,
}

/// A session with an IMAP server.
pub struct Session<'t> {
    reader: Reader<'t>,
    tag: u32,
}

impl<'t> Session<'t> {
    /// The server's greeting read, and LOGIN.
    pub fn login(transport: &'t mut dyn Transport, wait: u64, now: &'t dyn Fn() -> u64, user: &str, password: &str) -> Result<Session<'t>, Error> {
        let (Some(user), Some(password)) = (quoted(user), quoted(password)) else {
            return Err(Error::Argument(String::from("a user or password with a line break or a NUL")));
        };
        let mut s = Session { reader: Reader::new(transport, wait, now), tag: 0 };
        let greeting = response(&mut s.reader)?;
        if greeting.starts_with(b"* BYE") {
            return Err(Error::Refused(String::from_utf8_lossy(&greeting).into_owned()));
        }
        if !greeting.starts_with(b"* OK") && !greeting.starts_with(b"* PREAUTH") {
            return Err(Error::Protocol(format!("a greeting: {:?}", String::from_utf8_lossy(&greeting))));
        }
        if greeting.starts_with(b"* OK") {
            s.command(&format!("LOGIN {user} {password}"))?;
        }
        Ok(s)
    }

    /// `command` sent with the next tag; the untagged responses before
    /// the tagged one, parsed. Err if the tagged one is not OK.
    pub fn command(&mut self, command: &str) -> Result<Vec<Vec<Value>>, Error> {
        self.tag += 1;
        let tag = format!("a{}", self.tag);
        self.reader.send(format!("{tag} {command}\r\n").as_bytes())?;
        let mut untagged = Vec::new();
        loop {
            let bytes = response(&mut self.reader)?;
            if let Some(rest) = bytes.strip_prefix(tag.as_bytes()).and_then(|r| r.strip_prefix(b" ")) {
                let text = String::from_utf8_lossy(rest).into_owned();
                let status = text.split(' ').next().unwrap_or("").to_ascii_uppercase();
                return match status.as_str() {
                    "OK" => Ok(untagged),
                    "NO" | "BAD" => Err(Error::Refused(text)),
                    _ => Err(Error::Protocol(format!("a tagged status: {text:?}"))),
                };
            }
            if bytes.starts_with(b"* BYE") {
                return Err(Error::Refused(String::from_utf8_lossy(&bytes).into_owned()));
            }
            if bytes.starts_with(b"* ") {
                untagged.push(parse(&bytes[2..])?);
            } else if !bytes.starts_with(b"+") {
                return Err(Error::Protocol(format!("neither tagged nor untagged: {:?}", String::from_utf8_lossy(&bytes[..bytes.len().min(60)]))));
            }
        }
    }

    /// The mailbox selected (read-write): how many messages it has.
    pub fn select(&mut self, mailbox: &str) -> Result<u32, Error> {
        let name = quoted(mailbox).ok_or_else(|| Error::Argument(String::from("a mailbox name")))?;
        let untagged = self.command(&format!("SELECT {name}"))?;
        untagged
            .iter()
            .find_map(|values| match &values[..] {
                [Value::Atom(n), Value::Atom(word), ..] if word.eq_ignore_ascii_case("EXISTS") => n.parse().ok(),
                _ => None,
            })
            .ok_or_else(|| Error::Protocol(String::from("SELECT said no EXISTS")))
    }

    /// The summaries of the selected mailbox's messages, by UID.
    pub fn summaries(&mut self, exists: u32) -> Result<Vec<Summary>, Error> {
        if exists == 0 {
            return Ok(Vec::new());
        }
        let untagged = self.command("UID FETCH 1:* (UID FLAGS RFC822.SIZE BODY.PEEK[HEADER.FIELDS (FROM SUBJECT DATE)])")?;
        let mut out: Vec<Summary> = untagged.iter().filter_map(|values| fetched(values)).map(|items| summary(&items)).collect::<Option<Vec<_>>>().ok_or_else(|| Error::Protocol(String::from("a FETCH answer without UID")))?;
        out.sort_by_key(|s| s.uid);
        out.dedup_by_key(|s| s.uid);
        Ok(out)
    }

    /// Message `uid`'s bytes; marked seen after.
    pub fn message(&mut self, uid: u32) -> Result<Vec<u8>, Error> {
        let untagged = self.command(&format!("UID FETCH {uid} (UID BODY.PEEK[])"))?;
        let body = untagged
            .iter()
            .filter_map(|values| fetched(values))
            .filter(|items| uid_of(items) == Some(uid))
            .find_map(|items| item(&items, "BODY[]").and_then(Value::bytes).map(<[u8]>::to_vec))
            .ok_or_else(|| Error::Refused(format!("no message with UID {uid}")))?;
        self.command(&format!("UID STORE {uid} +FLAGS.SILENT (\\Seen)"))?;
        Ok(body)
    }

    pub fn logout(mut self) {
        let _ = self.command("LOGOUT");
    }
}

/// A FETCH response's items: from "N FETCH (items)".
fn fetched(values: &[Value]) -> Option<Vec<Value>> {
    match values {
        [Value::Atom(_), Value::Atom(word), Value::List(items)] if word.eq_ignore_ascii_case("FETCH") => Some(items.clone()),
        _ => None,
    }
}

/// The value after the item named `name` (any case).
fn item<'v>(items: &'v [Value], name: &str) -> Option<&'v Value> {
    items.chunks(2).find(|pair| pair[0].atom().is_some_and(|a| a.eq_ignore_ascii_case(name))).and_then(|pair| pair.get(1))
}

fn uid_of(items: &[Value]) -> Option<u32> {
    item(items, "UID")?.atom()?.parse().ok()
}

fn summary(items: &[Value]) -> Option<Summary> {
    let uid = uid_of(items)?;
    let seen = matches!(item(items, "FLAGS"), Some(Value::List(flags)) if flags.iter().any(|f| f.atom().is_some_and(|a| a.eq_ignore_ascii_case("\\Seen"))));
    let size = item(items, "RFC822.SIZE").and_then(Value::atom).and_then(|s| s.parse().ok()).unwrap_or(0);
    // The header item's name is as the server writes it: whatever starts
    // with BODY[HEADER.FIELDS.
    let head = items.chunks(2).find(|pair| pair[0].atom().is_some_and(|a| a.to_ascii_uppercase().starts_with("BODY[HEADER"))).and_then(|pair| pair.get(1)).and_then(Value::bytes).unwrap_or(&[]);
    let headers = message::headers(head);
    let find = |name: &str| headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone()).unwrap_or_default();
    Some(Summary { uid, seen, size, from: find("From"), subject: find("Subject"), date: find("Date") })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::script::{now, Script};
    use alloc::vec;

    #[test]
    fn responses_with_literals_parse() {
        let mut s = Script::new("* 1 FETCH (UID 7 BODY[HEADER.FIELDS (FROM SUBJECT)] {26}\r\nFrom: a@b\r\nSubject: hi\r\n\r\n FLAGS (\\Seen))\r\nnext\r\n");
        let mut r = Reader::new(&mut s, 10, &now);
        let bytes = response(&mut r).unwrap();
        let values = parse(&bytes[2..]).unwrap();
        let items = fetched(&values).unwrap();
        assert_eq!(uid_of(&items), Some(7));
        let summary = summary(&items).unwrap();
        assert_eq!((summary.from.as_str(), summary.subject.as_str(), summary.seen), ("a@b", "hi", true));
        assert_eq!(r.line().unwrap(), b"next");
    }

    #[test]
    fn values_parse_and_wrong_ones_are_refused() {
        assert_eq!(parse(b"A \"q \\\" b\" NIL (x (y))").unwrap(), vec![
            Value::Atom("A".into()),
            Value::String(b"q \" b".to_vec()),
            Value::Nil,
            Value::List(vec![Value::Atom("x".into()), Value::List(vec![Value::Atom("y".into())])]),
        ]);
        for bad in [&b"(a"[..], b")", b"\"open", b"{5}\r\nab", b"{x}\r\n", b"{3}abc", &[b'('; 40]] {
            assert!(parse(bad).is_err(), "{:?}", String::from_utf8_lossy(bad));
        }
        assert_eq!(literal_size(b"x {12}"), Some(12));
        assert_eq!(literal_size(b"x {12+}"), Some(12));
        assert_eq!(literal_size(b"x {}"), None);
        assert_eq!(literal_size(b"x {99999999999}"), None);
    }

    #[test]
    fn a_huge_literal_is_refused() {
        let mut s = Script::new("* 1 FETCH (BODY[] {999999999}\r\n");
        let mut r = Reader::new(&mut s, 10, &now);
        assert!(matches!(response(&mut r), Err(Error::Protocol(_))));
    }

    const SERVER: &str = "* OK IMAP ready\r\n\
a1 OK LOGIN done\r\n\
* 2 EXISTS\r\n* 0 RECENT\r\n* FLAGS (\\Seen)\r\na2 OK [READ-WRITE] SELECT done\r\n\
* 1 FETCH (UID 4 FLAGS (\\Seen) RFC822.SIZE 120 BODY[HEADER.FIELDS (FROM SUBJECT DATE)] {52}\r\nFrom: bob@example.org\r\nSubject: =?utf-8?B?5pel?=\r\n\r\n)\r\n\
* 2 FETCH (UID 9 FLAGS () RFC822.SIZE 99 BODY[HEADER.FIELDS (FROM SUBJECT DATE)] \"Subject: two\")\r\n\
a3 OK FETCH done\r\n\
* 2 FETCH (UID 9 BODY[] {32}\r\nSubject: two\r\n\r\nthe second one\r\n)\r\na4 OK done\r\n\
a5 OK stored\r\n\
a6 NO [NONEXISTENT] no such message\r\n\
* BYE logging out\r\na7 OK bye\r\n";

    #[test]
    fn a_session_lists_and_reads() {
        let mut s = Script::new(SERVER);
        let mut session = Session::login(&mut s, 10, &now, "eve", "pass \"word\"").unwrap();
        let exists = session.select("INBOX").unwrap();
        assert_eq!(exists, 2);
        let list = session.summaries(exists).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!((list[0].uid, list[0].seen, list[0].size, list[0].subject.as_str(), list[0].from.as_str()), (4, true, 120, "日", "bob@example.org"));
        assert_eq!((list[1].uid, list[1].seen, list[1].subject.as_str()), (9, false, "two"));
        let body = session.message(9).unwrap();
        assert_eq!(message::Incoming::parse(&body).text, "the second one\n");
        assert!(matches!(session.message(3), Err(Error::Refused(_))));
        session.logout();
        let sent = s.sent();
        assert!(sent.starts_with("a1 LOGIN \"eve\" \"pass \\\"word\\\"\"\r\na2 SELECT \"INBOX\"\r\na3 UID FETCH 1:* "));
        assert!(sent.contains("a4 UID FETCH 9 (UID BODY.PEEK[])\r\na5 UID STORE 9 +FLAGS.SILENT (\\Seen)\r\n"));
    }

    #[test]
    fn refusals_and_wrong_greetings() {
        let mut s = Script::new("* OK hi\r\na1 NO [AUTHENTICATIONFAILED] wrong\r\n");
        assert!(matches!(Session::login(&mut s, 10, &now, "eve", "x"), Err(Error::Refused(_))));
        let mut s = Script::new("* BYE go away\r\n");
        assert!(matches!(Session::login(&mut s, 10, &now, "eve", "x"), Err(Error::Refused(_))));
        let mut s = Script::new("HTTP/1.1 200 OK\r\n");
        assert!(matches!(Session::login(&mut s, 10, &now, "eve", "x"), Err(Error::Protocol(_))));
        let mut s = Script::new("* OK hi\r\n");
        assert!(matches!(Session::login(&mut s, 10, &now, "eve", "a\r\nb"), Err(Error::Argument(_))));
        assert!(s.sent.is_empty());
        // Every cut of a good session ends in an error, not a panic.
        for cut in 0..SERVER.len() {
            let mut s = Script::new(&SERVER[..cut]);
            if let Ok(mut session) = Session::login(&mut s, 10, &now, "eve", "x") {
                if let Ok(n) = session.select("INBOX") {
                    let _ = session.summaries(n);
                    let _ = session.message(9);
                }
            }
        }
    }
}
