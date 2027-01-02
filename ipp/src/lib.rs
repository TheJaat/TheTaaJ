//! IPP for driverless printing (mdns-1, docs/design/mdns.md): messages
//! as RFC 8010 §3 writes them, read strictly (`decode`) and written
//! (`encode`), the operations and status codes `print` uses (RFC 8011),
//! and PWG Raster pages (`raster`, PWG 5102.4).
//!
//! A message is a version, an operation (request) or status (response),
//! a request id, then groups of attributes, each opened by a delimiter
//! tag (operation 0x01, job 0x02, printer 0x04, unsupported 0x05,
//! document 0x09) and ended by the next, the last by end-of-attributes
//! (0x03); then the document's data. An attribute is a value tag, its
//! name and its value, each with a two-byte length; an attribute with
//! several values repeats the tag with an empty name for each after the
//! first. A collection (0x34) holds members - memberAttrName (0x4A)
//! then the member's values - until endCollection (0x37).
//!
//! What comes from a printer is not trusted: every length is checked
//! against the message, fixed-size values must have their size,
//! collections are nested at most DEPTH_MAX deep and a message holds at
//! most VALUES_MAX values; a message that breaks any of it is an Error,
//! never a panic (fuzz/src/bin/ipp.rs looks for one).

#![cfg_attr(not(test), no_std)]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

pub mod raster;

#[cfg(test)]
mod tests;

// Delimiter tags (RFC 8010 §3.5.1).
pub const OPERATION: u8 = 0x01;
pub const JOB: u8 = 0x02;
pub const END: u8 = 0x03;
pub const PRINTER: u8 = 0x04;
pub const UNSUPPORTED_GROUP: u8 = 0x05;
pub const DOCUMENT: u8 = 0x09;

// Value tags (§3.5.2).
pub const UNSUPPORTED: u8 = 0x10;
pub const UNKNOWN: u8 = 0x12;
pub const NO_VALUE: u8 = 0x13;
pub const INTEGER: u8 = 0x21;
pub const BOOLEAN: u8 = 0x22;
pub const ENUM: u8 = 0x23;
pub const OCTETS: u8 = 0x30;
pub const DATE_TIME: u8 = 0x31;
pub const RESOLUTION: u8 = 0x32;
pub const RANGE: u8 = 0x33;
pub const BEGIN_COLLECTION: u8 = 0x34;
pub const TEXT_LANG: u8 = 0x35;
pub const NAME_LANG: u8 = 0x36;
pub const END_COLLECTION: u8 = 0x37;
pub const TEXT: u8 = 0x41;
pub const NAME: u8 = 0x42;
pub const KEYWORD: u8 = 0x44;
pub const URI: u8 = 0x45;
pub const URI_SCHEME: u8 = 0x46;
pub const CHARSET: u8 = 0x47;
pub const LANGUAGE: u8 = 0x48;
pub const MIME: u8 = 0x49;
pub const MEMBER: u8 = 0x4A;
/// The extension tag (§3.5.2): a four-byte tag follows in the value.
const EXTENSION: u8 = 0x7F;

// Operations (RFC 8011 §5.2, §5.3; PWG 5100.x).
pub const PRINT_JOB: u16 = 0x0002;
pub const VALIDATE_JOB: u16 = 0x0004;
pub const CREATE_JOB: u16 = 0x0005;
pub const CANCEL_JOB: u16 = 0x0008;
pub const GET_JOB_ATTRIBUTES: u16 = 0x0009;
pub const GET_JOBS: u16 = 0x000A;
pub const GET_PRINTER_ATTRIBUTES: u16 = 0x000B;

// Job states (RFC 8011 §5.3.7).
pub const JOB_PENDING: i32 = 3;
pub const JOB_HELD: i32 = 4;
pub const JOB_PROCESSING: i32 = 5;
pub const JOB_STOPPED: i32 = 6;
pub const JOB_CANCELED: i32 = 7;
pub const JOB_ABORTED: i32 = 8;
pub const JOB_COMPLETED: i32 = 9;

/// The most values (members and additional values counted) a message
/// read may hold, and how deep collections may nest.
pub const VALUES_MAX: usize = 16384;
pub const DEPTH_MAX: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Integer(i32),
    Boolean(bool),
    Enum(i32),
    Octets(Vec<u8>),
    DateTime([u8; 11]),
    /// Cross-feed, feed, units (3 dots per inch, 4 per cm).
    Resolution(i32, i32, u8),
    Range(i32, i32),
    TextLang(String, String),
    NameLang(String, String),
    /// text, name, keyword, uri, uriScheme, charset, naturalLanguage,
    /// mimeMediaType: their tag and their text.
    String(u8, String),
    /// Members: each a name and its values.
    Collection(Vec<(String, Vec<Value>)>),
    /// unsupported, unknown, no-value, and the other out-of-band tags
    /// (0x10-0x1F): no value, the tag says it.
    OutOfBand(u8),
    /// A value tag this reader does not know (kept as it came, RFC 8010
    /// §3.5.2 says so), or the extension tag's.
    Opaque(u8, Vec<u8>),
}

impl Value {
    pub fn text(tag: u8, text: &str) -> Value {
        Value::String(tag, String::from(text))
    }

    /// The text of a string value, or of one with a language.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(_, text) | Value::TextLang(_, text) | Value::NameLang(_, text) => Some(text),
            _ => None,
        }
    }

    pub fn as_integer(&self) -> Option<i32> {
        match self {
            Value::Integer(n) | Value::Enum(n) => Some(*n),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attribute {
    pub name: String,
    pub values: Vec<Value>,
}

impl Attribute {
    pub fn new(name: &str, values: Vec<Value>) -> Attribute {
        Attribute { name: String::from(name), values }
    }

    /// Every value's text.
    pub fn strings(&self) -> impl Iterator<Item = &str> {
        self.values.iter().filter_map(Value::as_str)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub tag: u8,
    pub attributes: Vec<Attribute>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub version: (u8, u8),
    /// The operation (a request) or the status (a response).
    pub code: u16,
    pub request_id: u32,
    pub groups: Vec<Group>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Shorter than its lengths say.
    Short,
    /// A value whose length is not its type's, a boolean not 0 or 1,
    /// an attribute before any group, an additional value with nothing
    /// before it, a member out of a collection.
    Bad,
    /// Collections nested deeper than DEPTH_MAX, or more than VALUES_MAX
    /// values.
    TooMuch,
}

impl Message {
    /// A request: operation `code`, with the operation attributes every
    /// request starts with (RFC 8011 §4.1.4): charset utf-8, language
    /// en, and `printer-uri`.
    pub fn request(code: u16, request_id: u32, printer: &str) -> Message {
        let operation = Group {
            tag: OPERATION,
            attributes: alloc::vec![
                Attribute::new("attributes-charset", alloc::vec![Value::text(CHARSET, "utf-8")]),
                Attribute::new("attributes-natural-language", alloc::vec![Value::text(LANGUAGE, "en")]),
                Attribute::new("printer-uri", alloc::vec![Value::text(URI, printer)]),
            ],
        };
        Message { version: (2, 0), code, request_id, groups: alloc::vec![operation] }
    }

    /// `attribute` added to the last group of kind `tag`, or to a new one.
    pub fn add(&mut self, tag: u8, attribute: Attribute) {
        match self.groups.iter_mut().rev().find(|g| g.tag == tag) {
            Some(group) => group.attributes.push(attribute),
            None => self.groups.push(Group { tag, attributes: alloc::vec![attribute] }),
        }
    }

    /// The first attribute `name` in a group of kind `tag`.
    pub fn find(&self, tag: u8, name: &str) -> Option<&Attribute> {
        self.groups.iter().filter(|g| g.tag == tag).flat_map(|g| &g.attributes).find(|a| a.name == name)
    }

    /// Whether the status is a success (0x0000-0x00FF).
    pub fn ok(&self) -> bool {
        self.code < 0x0100
    }
}

// ----- writing -----------------------------------------------------------

fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    let length = u16::try_from(bytes.len()).unwrap_or(u16::MAX);
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(&bytes[..usize::from(length)]);
}

fn value_tag(value: &Value) -> u8 {
    match value {
        Value::Integer(_) => INTEGER,
        Value::Boolean(_) => BOOLEAN,
        Value::Enum(_) => ENUM,
        Value::Octets(_) => OCTETS,
        Value::DateTime(_) => DATE_TIME,
        Value::Resolution(..) => RESOLUTION,
        Value::Range(..) => RANGE,
        Value::TextLang(..) => TEXT_LANG,
        Value::NameLang(..) => NAME_LANG,
        Value::String(tag, _) => *tag,
        Value::Collection(_) => BEGIN_COLLECTION,
        Value::OutOfBand(tag) => *tag,
        Value::Opaque(tag, _) => *tag,
    }
}

/// A value's tag, name and bytes (a collection's members after it).
fn put_value(out: &mut Vec<u8>, name: &str, value: &Value) {
    out.push(value_tag(value));
    put_bytes(out, name.as_bytes());
    match value {
        Value::Integer(n) | Value::Enum(n) => put_bytes(out, &n.to_be_bytes()),
        Value::Boolean(b) => put_bytes(out, &[u8::from(*b)]),
        Value::Octets(bytes) | Value::Opaque(_, bytes) => put_bytes(out, bytes),
        Value::DateTime(bytes) => put_bytes(out, bytes),
        Value::Resolution(x, y, units) => {
            let mut bytes = Vec::with_capacity(9);
            bytes.extend_from_slice(&x.to_be_bytes());
            bytes.extend_from_slice(&y.to_be_bytes());
            bytes.push(*units);
            put_bytes(out, &bytes);
        }
        Value::Range(low, high) => {
            let mut bytes = Vec::with_capacity(8);
            bytes.extend_from_slice(&low.to_be_bytes());
            bytes.extend_from_slice(&high.to_be_bytes());
            put_bytes(out, &bytes);
        }
        Value::TextLang(language, text) | Value::NameLang(language, text) => {
            let mut bytes = Vec::new();
            put_bytes(&mut bytes, language.as_bytes());
            put_bytes(&mut bytes, text.as_bytes());
            put_bytes(out, &bytes);
        }
        Value::String(_, text) => put_bytes(out, text.as_bytes()),
        Value::OutOfBand(_) => put_bytes(out, &[]),
        Value::Collection(members) => {
            put_bytes(out, &[]);
            for (member, values) in members {
                out.push(MEMBER);
                put_bytes(out, &[]);
                put_bytes(out, member.as_bytes());
                for value in values {
                    put_value(out, "", value);
                }
            }
            out.push(END_COLLECTION);
            put_bytes(out, &[]);
            put_bytes(out, &[]);
        }
    }
}

/// `message` as bytes, ending with end-of-attributes; the document's
/// data goes after them.
pub fn encode(message: &Message) -> Vec<u8> {
    let mut out = Vec::new();
    out.push(message.version.0);
    out.push(message.version.1);
    out.extend_from_slice(&message.code.to_be_bytes());
    out.extend_from_slice(&message.request_id.to_be_bytes());
    for group in &message.groups {
        out.push(group.tag);
        for attribute in &group.attributes {
            for (n, value) in attribute.values.iter().enumerate() {
                put_value(&mut out, if n == 0 { &attribute.name } else { "" }, value);
            }
        }
    }
    out.push(END);
    out
}

// ----- reading -------------------------------------------------------------

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    values: usize,
}

impl<'a> Reader<'a> {
    fn byte(&mut self) -> Result<u8, Error> {
        let byte = *self.bytes.get(self.at).ok_or(Error::Short)?;
        self.at += 1;
        Ok(byte)
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], Error> {
        let slice = self.bytes.get(self.at..self.at + count).ok_or(Error::Short)?;
        self.at += count;
        Ok(slice)
    }

    /// A two-byte length, then that many bytes.
    fn sized(&mut self) -> Result<&'a [u8], Error> {
        let length = self.take(2)?;
        self.take(usize::from(u16::from_be_bytes([length[0], length[1]])))
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn count(&mut self) -> Result<(), Error> {
        self.values += 1;
        if self.values > VALUES_MAX {
            return Err(Error::TooMuch);
        }
        Ok(())
    }

    /// One value of tag `tag` (its name already read), a collection's
    /// members with it.
    fn value(&mut self, tag: u8, depth: usize) -> Result<Value, Error> {
        self.count()?;
        let bytes = self.sized()?;
        let int = |b: &[u8]| -> Result<i32, Error> { Ok(i32::from_be_bytes(b.try_into().map_err(|_| Error::Bad)?)) };
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        Ok(match tag {
            0x10..=0x1F => {
                if !bytes.is_empty() && matches!(tag, UNSUPPORTED | UNKNOWN | NO_VALUE) {
                    return Err(Error::Bad);
                }
                Value::OutOfBand(tag)
            }
            INTEGER => Value::Integer(int(bytes)?),
            ENUM => Value::Enum(int(bytes)?),
            BOOLEAN => match bytes {
                [0] => Value::Boolean(false),
                [1] => Value::Boolean(true),
                _ => return Err(Error::Bad),
            },
            OCTETS => Value::Octets(bytes.to_vec()),
            DATE_TIME => Value::DateTime(bytes.try_into().map_err(|_| Error::Bad)?),
            RESOLUTION => {
                if bytes.len() != 9 {
                    return Err(Error::Bad);
                }
                Value::Resolution(int(&bytes[..4])?, int(&bytes[4..8])?, bytes[8])
            }
            RANGE => {
                if bytes.len() != 8 {
                    return Err(Error::Bad);
                }
                Value::Range(int(&bytes[..4])?, int(&bytes[4..])?)
            }
            TEXT_LANG | NAME_LANG => {
                let mut inner = Reader { bytes, at: 0, values: 0 };
                let language = text(inner.sized()?);
                let value = text(inner.sized()?);
                if inner.at != bytes.len() {
                    return Err(Error::Bad);
                }
                if tag == TEXT_LANG {
                    Value::TextLang(language, value)
                } else {
                    Value::NameLang(language, value)
                }
            }
            TEXT | NAME | KEYWORD | URI | URI_SCHEME | CHARSET | LANGUAGE | MIME | 0x40 | 0x43 => Value::String(tag, text(bytes)),
            BEGIN_COLLECTION => {
                if depth >= DEPTH_MAX {
                    return Err(Error::TooMuch);
                }
                Value::Collection(self.members(depth + 1)?)
            }
            END_COLLECTION | MEMBER => return Err(Error::Bad),
            // The real tag is the value's first four bytes (§3.5.2).
            EXTENSION if bytes.len() < 4 => return Err(Error::Bad),
            _ => Value::Opaque(tag, bytes.to_vec()),
        })
    }

    /// A collection's members, to its endCollection.
    fn members(&mut self, depth: usize) -> Result<Vec<(String, Vec<Value>)>, Error> {
        let mut members: Vec<(String, Vec<Value>)> = Vec::new();
        loop {
            let tag = self.byte()?;
            let name = self.sized()?;
            if !name.is_empty() {
                return Err(Error::Bad);
            }
            match tag {
                END_COLLECTION => {
                    if !self.sized()?.is_empty() {
                        return Err(Error::Bad);
                    }
                    return Ok(members);
                }
                MEMBER => {
                    self.count()?;
                    let member = String::from_utf8_lossy(self.sized()?).into_owned();
                    members.push((member, Vec::new()));
                }
                0x00..=0x0F => return Err(Error::Bad),
                tag => {
                    let value = self.value(tag, depth)?;
                    members.last_mut().ok_or(Error::Bad)?.1.push(value);
                }
            }
        }
    }
}

/// `bytes` as a message, and where its data begins.
pub fn decode(bytes: &[u8]) -> Result<(Message, usize), Error> {
    let mut reader = Reader { bytes, at: 0, values: 0 };
    let head = reader.take(8)?;
    let mut message = Message {
        version: (head[0], head[1]),
        code: u16::from_be_bytes([head[2], head[3]]),
        request_id: u32::from_be_bytes([head[4], head[5], head[6], head[7]]),
        groups: Vec::new(),
    };
    loop {
        let tag = reader.byte()?;
        match tag {
            END => return Ok((message, reader.at)),
            // A delimiter: a new group (an empty one may be there: RFC 8010
            // A.9's second job).
            0x00..=0x0F => message.groups.push(Group { tag, attributes: Vec::new() }),
            _ => {
                let name = reader.sized()?;
                let value = reader.value(tag, 0)?;
                let group = message.groups.last_mut().ok_or(Error::Bad)?;
                if name.is_empty() {
                    // An additional value of the attribute before it.
                    group.attributes.last_mut().ok_or(Error::Bad)?.values.push(value);
                } else {
                    group.attributes.push(Attribute { name: String::from_utf8_lossy(name).into_owned(), values: alloc::vec![value] });
                }
            }
        }
        // (Nothing but a tag may follow; a message without its end is short.)
        if reader.peek().is_none() {
            return Err(Error::Short);
        }
    }
}

/// A status code's name (RFC 8011 §B), for what `print` says.
pub fn status_name(code: u16) -> &'static str {
    match code {
        0x0000 => "successful-ok",
        0x0001 => "successful-ok-ignored-or-substituted-attributes",
        0x0002 => "successful-ok-conflicting-attributes",
        0x0400 => "client-error-bad-request",
        0x0401 => "client-error-forbidden",
        0x0402 => "client-error-not-authenticated",
        0x0403 => "client-error-not-authorized",
        0x0404 => "client-error-not-possible",
        0x0405 => "client-error-timeout",
        0x0406 => "client-error-not-found",
        0x0407 => "client-error-gone",
        0x0408 => "client-error-request-entity-too-large",
        0x0409 => "client-error-request-value-too-long",
        0x040A => "client-error-document-format-not-supported",
        0x040B => "client-error-attributes-or-values-not-supported",
        0x040C => "client-error-uri-scheme-not-supported",
        0x040D => "client-error-charset-not-supported",
        0x040E => "client-error-conflicting-attributes",
        0x040F => "client-error-compression-not-supported",
        0x0410 => "client-error-compression-error",
        0x0411 => "client-error-document-format-error",
        0x0412 => "client-error-document-access-error",
        0x0500 => "server-error-internal-error",
        0x0501 => "server-error-operation-not-supported",
        0x0502 => "server-error-service-unavailable",
        0x0503 => "server-error-version-not-supported",
        0x0504 => "server-error-device-error",
        0x0505 => "server-error-temporary-error",
        0x0506 => "server-error-not-accepting-jobs",
        0x0507 => "server-error-busy",
        0x0508 => "server-error-job-canceled",
        0x0509 => "server-error-multiple-document-jobs-not-supported",
        _ => "an unknown status",
    }
}

/// A job state's name (RFC 8011 §5.3.7).
pub fn job_state_name(state: i32) -> &'static str {
    match state {
        JOB_PENDING => "pending",
        JOB_HELD => "held",
        JOB_PROCESSING => "processing",
        JOB_STOPPED => "stopped",
        JOB_CANCELED => "canceled",
        JOB_ABORTED => "aborted",
        JOB_COMPLETED => "completed",
        _ => "unknown",
    }
}

/// Whether a job in `state` has ended.
pub fn job_ended(state: i32) -> bool {
    matches!(state, JOB_CANCELED | JOB_ABORTED | JOB_COMPLETED)
}
