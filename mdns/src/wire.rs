//! Messages as bytes (RFC 1035 §4, RFC 6762 §18): read strictly, whole or
//! not at all, and written with compression.
//!
//! Everything read comes from the link, where anyone may send anything,
//! so every length is checked against the message and every count
//! against what its bytes can hold before anything is kept:
//!
//! - a name is at most 255 bytes on the wire and 127 labels, a label at
//!   most 63 bytes; label types 01 and 10 are refused;
//! - a pointer (compression) must point strictly before the label it
//!   stands in, so each jump goes lower and a loop cannot last; 64 jumps
//!   at most besides;
//! - each record's data is read by its type and must fill its RDLENGTH
//!   exactly: A 4 bytes, AAAA 16, PTR a name, SRV six bytes and a name,
//!   TXT strings summing to it (at least one), NSEC a name and type
//!   bitmaps in window order; another type is kept as its bytes, at most
//!   OPAQUE_MAX;
//! - at most QUESTIONS_MAX questions and RECORDS_MAX records a message.

use alloc::vec::Vec;

use crate::name::{Name, LABEL_MAX, WIRE_MAX};

pub const TYPE_A: u16 = 1;
pub const TYPE_PTR: u16 = 12;
pub const TYPE_TXT: u16 = 16;
pub const TYPE_AAAA: u16 = 28;
pub const TYPE_SRV: u16 = 33;
pub const TYPE_NSEC: u16 = 47;
pub const TYPE_ANY: u16 = 255;
pub const CLASS_IN: u16 = 1;
/// In a question's class: a unicast answer is wanted (QU, §5.4); in a
/// record's: flush what is cached of this name and type (§10.2).
pub const TOP_BIT: u16 = 0x8000;

/// The header's flags: a response; authoritative (set in every mDNS
/// response, §18.4); truncated (more known answers follow, §7.2).
pub const QR: u16 = 0x8000;
pub const AA: u16 = 0x0400;
pub const TC: u16 = 0x0200;
const OPCODE: u16 = 0x7800;
const RCODE: u16 = 0x000F;

pub const HEADER: usize = 12;
/// The most questions, and records in all sections, a message read may
/// have: more is refused (a packet's cost is bounded).
pub const QUESTIONS_MAX: usize = 64;
pub const RECORDS_MAX: usize = 128;
/// The most data an unknown type's record keeps.
pub const OPAQUE_MAX: usize = 1024;
/// How many pointers one name may follow.
const JUMPS_MAX: usize = 64;
/// The most labels in a name: 255 bytes of one-byte labels.
const LABELS_MAX: usize = 127;
/// The largest message written: 1500 less IPv6's and UDP's headers, and
/// room to spare (§17).
pub const PACKET_MAX: usize = 1440;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Shorter than its header, or than its counts and lengths say.
    Short,
    /// More questions or records than a message read may have.
    TooMany,
    /// A name that points forward or at itself, has a reserved label
    /// type, or is too long.
    BadName,
    /// A record whose data is not what its type says, or does not fill
    /// its length.
    BadData,
    /// Bytes after the last record.
    Trailing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub name: Name,
    pub kind: u16,
    /// QU: the asker would take a unicast answer (§5.4).
    pub unicast: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Data {
    A([u8; 4]),
    Aaaa([u8; 16]),
    Ptr(Name),
    Srv { priority: u16, weight: u16, port: u16, target: Name },
    /// Its strings; at least one (an empty TXT is one empty string).
    Txt(Vec<Vec<u8>>),
    /// The name's next (in mDNS, the name itself) and the types it has
    /// (§6.1).
    Nsec { next: Name, types: Vec<u16> },
    /// Another type's data, as it came.
    Other(Vec<u8>),
}

impl Data {
    /// The data as on the wire, uncompressed: what the tie-break
    /// compares (§8.2) and what the cache tells records apart by.
    pub fn canonical(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match self {
            Data::A(address) => out.extend_from_slice(address),
            Data::Aaaa(address) => out.extend_from_slice(address),
            Data::Ptr(name) => name.write_plain(&mut out),
            Data::Srv { priority, weight, port, target } => {
                out.extend_from_slice(&priority.to_be_bytes());
                out.extend_from_slice(&weight.to_be_bytes());
                out.extend_from_slice(&port.to_be_bytes());
                target.write_plain(&mut out);
            }
            Data::Txt(strings) => {
                for string in strings {
                    out.push(string.len() as u8);
                    out.extend_from_slice(string);
                }
            }
            Data::Nsec { next, types } => {
                next.write_plain(&mut out);
                write_bitmaps(types, &mut out);
            }
            Data::Other(bytes) => out.extend_from_slice(bytes),
        }
        out
    }

    /// The same data, names compared without case.
    pub fn same(&self, other: &Data) -> bool {
        match (self, other) {
            (Data::Ptr(a), Data::Ptr(b)) => a == b,
            (Data::Srv { priority, weight, port, target }, Data::Srv { priority: p, weight: w, port: o, target: t }) => {
                (priority, weight, port) == (p, w, o) && target == t
            }
            (Data::Nsec { next, types }, Data::Nsec { next: n, types: t }) => next == n && types == t,
            (a, b) => a == b,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub name: Name,
    pub kind: u16,
    /// Cache flush (§10.2): set by a responder on its unique records.
    pub flush: bool,
    pub ttl: u32,
    pub data: Data,
}

impl Record {
    /// Whether this is `other`'s record: the same name, type and data
    /// (TTL and flush aside).
    pub fn same(&self, other: &Record) -> bool {
        self.kind == other.kind && self.name == other.name && self.data.same(&other.data)
    }

    /// Whether it answers `question` (its name, and its type or ANY).
    pub fn answers(&self, question: &Question) -> bool {
        (question.kind == TYPE_ANY || question.kind == self.kind) && self.name == question.name
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Message {
    pub id: u16,
    pub flags: u16,
    pub questions: Vec<Question>,
    pub answers: Vec<Record>,
    pub authorities: Vec<Record>,
    pub additionals: Vec<Record>,
}

impl Message {
    pub fn is_response(&self) -> bool {
        self.flags & QR != 0
    }

    /// Opcode and response code 0, as every mDNS message has (§18.3,
    /// §18.11): another is ignored.
    pub fn is_standard(&self) -> bool {
        self.flags & (OPCODE | RCODE) == 0
    }
}

/// A reader over one message.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], Error> {
        let end = self.at.checked_add(count).ok_or(Error::Short)?;
        let slice = self.bytes.get(self.at..end).ok_or(Error::Short)?;
        self.at = end;
        Ok(slice)
    }

    fn u16(&mut self) -> Result<u16, Error> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, Error> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// The name at the reader's place, which moves past it (past its
    /// first pointer, not where that points).
    fn name(&mut self) -> Result<Name, Error> {
        let (name, end) = name_at(self.bytes, self.at)?;
        self.at = end;
        Ok(name)
    }
}

/// The name at `at` in `message`, and where it ends there.
pub fn name_at(message: &[u8], start: usize) -> Result<(Name, usize), Error> {
    let mut name = Name::root();
    let mut wire = 1;
    let mut at = start;
    let mut end = None;
    let mut jumps = 0;
    loop {
        let length = *message.get(at).ok_or(Error::Short)?;
        match length & 0xC0 {
            0x00 if length == 0 => return Ok((name, end.unwrap_or(at + 1))),
            0x00 => {
                let label = message.get(at + 1..at + 1 + usize::from(length)).ok_or(Error::Short)?;
                wire += 1 + label.len();
                if wire > WIRE_MAX || name.labels().len() >= LABELS_MAX {
                    return Err(Error::BadName);
                }
                name.push(label.to_vec());
                at += 1 + usize::from(length);
            }
            0xC0 => {
                let low = *message.get(at + 1).ok_or(Error::Short)?;
                let target = usize::from(u16::from_be_bytes([length & 0x3F, low]));
                // Strictly back: before this pointer itself, so every jump
                // goes lower and the walk ends.
                jumps += 1;
                if target >= at || jumps > JUMPS_MAX {
                    return Err(Error::BadName);
                }
                end.get_or_insert(at + 2);
                at = target;
            }
            _ => return Err(Error::BadName),
        }
    }
}

fn question(reader: &mut Reader<'_>) -> Result<Option<Question>, Error> {
    let name = reader.name()?;
    let kind = reader.u16()?;
    let class = reader.u16()?;
    // Another class (ANY, 255, is never what mDNS asks) is no question of
    // ours; it is read past and left out.
    if class & !TOP_BIT != CLASS_IN || has_control(&name) {
        return Ok(None);
    }
    Ok(Some(Question { name, kind, unicast: class & TOP_BIT != 0 }))
}

/// The record at the reader's place: Ok(None) if it is well formed but
/// of no use here - another class, an unknown type's data over
/// OPAQUE_MAX, a name with a control character (RFC 6763 §4.1.1) - and
/// skipped whole, its lengths checked all the same.
fn record(reader: &mut Reader<'_>) -> Result<Option<Record>, Error> {
    let name = reader.name()?;
    let kind = reader.u16()?;
    let class = reader.u16()?;
    let ttl = reader.u32()?;
    let length = usize::from(reader.u16()?);
    let start = reader.at;
    let end = start + length;
    if end > reader.bytes.len() {
        return Err(Error::Short);
    }
    let skip = class & !TOP_BIT != CLASS_IN || (length > OPAQUE_MAX && !matches!(kind, TYPE_A | TYPE_AAAA | TYPE_PTR | TYPE_SRV | TYPE_TXT | TYPE_NSEC)) || has_control(&name);
    if skip {
        reader.at = end;
        return Ok(None);
    }
    // The data read within its own length: a name in it may point
    // anywhere earlier in the message, but must end inside it.
    let data = match kind {
        TYPE_A => Data::A(reader.take(4)?.try_into().map_err(|_| Error::BadData)?),
        TYPE_AAAA => Data::Aaaa(reader.take(16)?.try_into().map_err(|_| Error::BadData)?),
        TYPE_PTR => Data::Ptr(reader.name()?),
        TYPE_SRV => {
            if length < 7 {
                return Err(Error::BadData);
            }
            let priority = reader.u16()?;
            let weight = reader.u16()?;
            let port = reader.u16()?;
            Data::Srv { priority, weight, port, target: reader.name()? }
        }
        TYPE_TXT => {
            // An empty TXT is one empty string (RFC 6763 §6.1).
            let mut strings = Vec::new();
            if length == 0 {
                strings.push(Vec::new());
            }
            while reader.at < end {
                let size = usize::from(reader.take(1)?[0]);
                if reader.at + size > end {
                    return Err(Error::BadData);
                }
                strings.push(reader.take(size)?.to_vec());
            }
            Data::Txt(strings)
        }
        TYPE_NSEC => {
            let next = reader.name()?;
            if reader.at > end {
                return Err(Error::BadData);
            }
            let types = read_bitmaps(&reader.bytes[reader.at..end])?;
            reader.at = end;
            Data::Nsec { next, types }
        }
        _ => Data::Other(reader.take(length)?.to_vec()),
    };
    if reader.at != end {
        return Err(Error::BadData);
    }
    let data_has_control = match &data {
        Data::Ptr(target) | Data::Srv { target, .. } => has_control(target),
        _ => false,
    };
    if data_has_control {
        return Ok(None);
    }
    Ok(Some(Record { name, kind, flush: class & TOP_BIT != 0, ttl, data }))
}

/// Whether a label holds a byte RFC 6763 §4.1.1 forbids in names (0x00
/// to 0x1F, 0x7F): never kept, never shown.
pub fn has_control(name: &Name) -> bool {
    name.labels().iter().any(|label| label.iter().any(|&b| b < 0x20 || b == 0x7F))
}

/// NSEC's type bitmaps (RFC 4034 §4.1.2): windows in increasing order,
/// each 1-32 bytes, its last byte not zero.
fn read_bitmaps(mut bytes: &[u8]) -> Result<Vec<u16>, Error> {
    let mut types = Vec::new();
    let mut last_window = None;
    while !bytes.is_empty() {
        let [window, length, ref rest @ ..] = *bytes else { return Err(Error::BadData) };
        let length = usize::from(length);
        if !(1..=32).contains(&length) || rest.len() < length || last_window.is_some_and(|last| window <= last) || rest[length - 1] == 0 {
            return Err(Error::BadData);
        }
        for (n, &byte) in rest[..length].iter().enumerate() {
            for bit in 0..8 {
                if byte & (0x80 >> bit) != 0 {
                    types.push(u16::from(window) << 8 | (n * 8 + bit) as u16);
                }
            }
        }
        last_window = Some(window);
        bytes = &rest[length..];
    }
    Ok(types)
}

fn write_bitmaps(types: &[u16], out: &mut Vec<u8>) {
    let mut sorted: Vec<u16> = types.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut at = 0;
    while at < sorted.len() {
        let window = (sorted[at] >> 8) as u8;
        let mut map = [0u8; 32];
        let mut used = 0;
        while at < sorted.len() && (sorted[at] >> 8) as u8 == window {
            let low = usize::from(sorted[at] & 0xFF);
            map[low / 8] |= 0x80 >> (low % 8);
            used = used.max(low / 8 + 1);
            at += 1;
        }
        out.push(window);
        out.push(used as u8);
        out.extend_from_slice(&map[..used]);
    }
}

/// `bytes` as a message, or why not.
pub fn parse(bytes: &[u8]) -> Result<Message, Error> {
    let mut reader = Reader { bytes, at: 0 };
    let id = reader.u16()?;
    let flags = reader.u16()?;
    let questions = usize::from(reader.u16()?);
    let answers = usize::from(reader.u16()?);
    let authorities = usize::from(reader.u16()?);
    let additionals = usize::from(reader.u16()?);
    let records = answers + authorities + additionals;
    if questions > QUESTIONS_MAX || records > RECORDS_MAX {
        return Err(Error::TooMany);
    }
    // A question is at least 5 bytes, a record 11: counts the bytes
    // cannot hold are refused before anything is read.
    if HEADER + questions * 5 + records * 11 > bytes.len() {
        return Err(Error::Short);
    }
    let mut message = Message { id, flags, ..Message::default() };
    for _ in 0..questions {
        if let Some(question) = question(&mut reader)? {
            message.questions.push(question);
        }
    }
    for (count, section) in [(answers, &mut message.answers), (authorities, &mut message.authorities), (additionals, &mut message.additionals)] {
        for _ in 0..count {
            if let Some(record) = record(&mut reader)? {
                section.push(record);
            }
        }
    }
    if reader.at != bytes.len() {
        return Err(Error::Trailing);
    }
    Ok(message)
}

/// A message being written, at most `limit` bytes: each question or
/// record goes in whole or not at all (`false`), with the names
/// compressed against those already written.
pub struct Writer {
    bytes: Vec<u8>,
    limit: usize,
    /// Each name (or name's end) written, lower-cased, and where.
    written: Vec<(Vec<u8>, u16)>,
    counts: [u16; 4],
}

impl Writer {
    pub fn new(id: u16, flags: u16, limit: usize) -> Writer {
        let mut bytes = Vec::with_capacity(limit.min(PACKET_MAX));
        bytes.extend_from_slice(&id.to_be_bytes());
        bytes.extend_from_slice(&flags.to_be_bytes());
        bytes.extend_from_slice(&[0; 8]);
        Writer { bytes, limit, written: Vec::new(), counts: [0; 4] }
    }

    pub fn is_empty(&self) -> bool {
        self.counts == [0; 4]
    }

    /// Records in the answer section so far.
    pub fn answers(&self) -> u16 {
        self.counts[1]
    }

    fn name(&mut self, name: &Name) {
        let labels = name.labels();
        for n in 0..labels.len() {
            let suffix = Name::from_labels(labels[n..].to_vec()).map(|name| name.key()).unwrap_or_default();
            if let Some(&(_, at)) = self.written.iter().find(|(key, _)| *key == suffix) {
                self.bytes.extend_from_slice(&(0xC000 | at).to_be_bytes());
                return;
            }
            let here = self.bytes.len();
            if here < 0x3FFF {
                self.written.push((suffix, here as u16));
            }
            self.bytes.push(labels[n].len() as u8);
            self.bytes.extend_from_slice(&labels[n]);
        }
        self.bytes.push(0);
    }

    /// Runs `write`; undoes it and says false if the message grew past
    /// its limit.
    fn whole(&mut self, section: usize, write: impl FnOnce(&mut Writer)) -> bool {
        let (length, names) = (self.bytes.len(), self.written.len());
        write(self);
        if self.bytes.len() > self.limit || self.counts[section] == u16::MAX {
            self.bytes.truncate(length);
            self.written.truncate(names);
            return false;
        }
        self.counts[section] += 1;
        true
    }

    pub fn question(&mut self, question: &Question) -> bool {
        self.whole(0, |w| {
            w.name(&question.name);
            w.bytes.extend_from_slice(&question.kind.to_be_bytes());
            let class = CLASS_IN | if question.unicast { TOP_BIT } else { 0 };
            w.bytes.extend_from_slice(&class.to_be_bytes());
        })
    }

    /// `record` in section 1 (answers), 2 (authority) or 3 (additional).
    pub fn record(&mut self, section: usize, record: &Record) -> bool {
        debug_assert!((1..=3).contains(&section));
        self.whole(section, |w| {
            w.name(&record.name);
            w.bytes.extend_from_slice(&record.kind.to_be_bytes());
            let class = CLASS_IN | if record.flush { TOP_BIT } else { 0 };
            w.bytes.extend_from_slice(&class.to_be_bytes());
            w.bytes.extend_from_slice(&record.ttl.to_be_bytes());
            let length_at = w.bytes.len();
            w.bytes.extend_from_slice(&[0, 0]);
            match &record.data {
                Data::Ptr(name) => w.name(name),
                Data::Srv { priority, weight, port, target } => {
                    w.bytes.extend_from_slice(&priority.to_be_bytes());
                    w.bytes.extend_from_slice(&weight.to_be_bytes());
                    w.bytes.extend_from_slice(&port.to_be_bytes());
                    // RFC 6762 §18.14: SRV's target may be compressed in
                    // mDNS (unlike unicast DNS, RFC 2782).
                    w.name(target);
                }
                // NSEC's next name is never compressed (RFC 4034 §4.1.1).
                other => {
                    let bytes = other.canonical();
                    w.bytes.extend_from_slice(&bytes);
                }
            }
            let length = (w.bytes.len() - length_at - 2) as u16;
            w.bytes[length_at..length_at + 2].copy_from_slice(&length.to_be_bytes());
        })
    }

    pub fn finish(mut self) -> Vec<u8> {
        for (n, count) in self.counts.iter().enumerate() {
            self.bytes[4 + 2 * n..6 + 2 * n].copy_from_slice(&count.to_be_bytes());
        }
        self.bytes
    }
}

/// Whether `label` is a valid host name label (RFC 952/1123: letters,
/// digits, hyphens inside, 1-63).
pub fn is_host_label(label: &str) -> bool {
    let bytes = label.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= LABEL_MAX
        && bytes.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-')
        && bytes[0] != b'-'
        && bytes[bytes.len() - 1] != b'-'
}
