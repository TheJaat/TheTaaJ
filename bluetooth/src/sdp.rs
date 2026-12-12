//! SDP, the Service Discovery Protocol (Core, volume 3, part B):
//! how a classic device says what it offers - for a HID keyboard or
//! mouse, its L2CAP PSMs and its report descriptor (bt-sdp-1, for
//! bt-6's HID over L2CAP).
//!
//! Everything here is read from a remote device, so it is all bounded
//! and strict:
//!   - **data elements** (3): a header byte (type and size), the size's
//!     own bytes, the data. A type with a size it may not have, a length
//!     past the end, an element nested deeper than `DEPTH_MAX`, or more
//!     elements in one walk than `ELEMENTS_MAX` is an error, not a
//!     guess. Sequences are read as they are walked, never copied.
//!   - **PDUs** (4): a header (id, transaction, length) whose length
//!     must be exactly what follows; a response must be one the client
//!     asked for (its transaction) and of the kind asked.
//!   - **continuation** (4.3): a server may cut a long answer into
//!     pieces and hand back a state with each, which the client sends
//!     back for the next. The state is opaque: at most
//!     `CONTINUATION_MAX` bytes, only ever echoed. The pieces are joined
//!     into `Collector`'s fixed buffer of `COLLECTED_MAX` bytes, in at
//!     most `ROUNDS_MAX` rounds; past either, the search fails - a
//!     server cannot keep this host asking forever, or make it keep an
//!     unbounded answer.
//!   - **a HID device's record** (HID profile, 5.3): its report
//!     descriptor is the device's say too. It is at most
//!     `hid::report::DESCRIPTOR_MAX` bytes, and is only ever read by
//!     `hid::report::Descriptor::parse`, itself bounded - no buffer is
//!     sized from what it says.
//!
//! This host is SDP's client only: it asks a device what it is. (A
//! server, saying what this host offers, comes when a profile needs it.)
//!
//! SDP is big-endian, unlike the rest of Bluetooth.

/// Element types (3.2).
pub mod kind {
    pub const NIL: u8 = 0;
    pub const UINT: u8 = 1;
    pub const INT: u8 = 2;
    pub const UUID: u8 = 3;
    pub const TEXT: u8 = 4;
    pub const BOOL: u8 = 5;
    pub const SEQUENCE: u8 = 6;
    pub const ALTERNATIVE: u8 = 7;
    pub const URL: u8 = 8;
}

/// PDU ids (4.2).
pub mod pdu {
    pub const ERROR_RESPONSE: u8 = 0x01;
    pub const SERVICE_SEARCH_ATTRIBUTE_REQUEST: u8 = 0x06;
    pub const SERVICE_SEARCH_ATTRIBUTE_RESPONSE: u8 = 0x07;
}

/// Attribute ids this host reads (5.1; HID profile, 5.3).
pub mod attribute {
    pub const SERVICE_CLASS_ID_LIST: u16 = 0x0001;
    pub const PROTOCOL_DESCRIPTOR_LIST: u16 = 0x0004;
    pub const ADDITIONAL_PROTOCOL_DESCRIPTOR_LISTS: u16 = 0x000D;
    /// The primary language's name: base 0x0100, offset 0.
    pub const SERVICE_NAME: u16 = 0x0100;
    pub const HID_PARSER_VERSION: u16 = 0x0201;
    pub const HID_DEVICE_SUBCLASS: u16 = 0x0202;
    pub const HID_COUNTRY_CODE: u16 = 0x0203;
    pub const HID_VIRTUAL_CABLE: u16 = 0x0204;
    pub const HID_RECONNECT_INITIATE: u16 = 0x0205;
    pub const HID_DESCRIPTOR_LIST: u16 = 0x0206;
    pub const HID_NORMALLY_CONNECTABLE: u16 = 0x020D;
    pub const HID_BOOT_DEVICE: u16 = 0x020E;
}

/// 16-bit UUIDs (Assigned Numbers).
pub mod uuid {
    pub const L2CAP: u16 = 0x0100;
    pub const HIDP: u16 = 0x0011;
    pub const HUMAN_INTERFACE_DEVICE: u16 = 0x1124;
}

/// Elements nested at most this deep: a HID record's deepest is four
/// (the attribute lists, a record, the descriptor list, a descriptor).
pub const DEPTH_MAX: u8 = 8;
/// Elements read in one walk of an answer, at most.
pub const ELEMENTS_MAX: usize = 1024;
/// A continuation state's bytes, at most (4.3).
pub const CONTINUATION_MAX: usize = 16;
/// An answer's attribute lists, joined from every piece, at most: a
/// HID record with a full report descriptor and room besides.
pub const COLLECTED_MAX: usize = 8192;
/// Requests sent for one answer, at most (the first and its
/// continuations).
pub const ROUNDS_MAX: usize = 16;
/// The largest request this host writes: a header, a pattern of one
/// UUID, the byte count, an attribute range, a continuation state.
pub const REQUEST_MAX: usize = 5 + 5 + 2 + 7 + 1 + CONTINUATION_MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Shorter than its header or its length says.
    Short,
    /// A type with a size it may not have, or a type not known.
    Malformed,
    /// Nested deeper than `DEPTH_MAX`.
    TooDeep,
    /// More elements than `ELEMENTS_MAX` in one walk.
    TooMany,
    /// Longer than allowed: a continuation state, the joined answer.
    TooLong,
    /// A PDU this host did not ask for, or another transaction's.
    Unexpected,
    /// More rounds than `ROUNDS_MAX`.
    TooManyRounds,
    /// The server said an error (4.4.1's code).
    Server(u16),
}

/// A UUID, as its 128 bits (big-endian, as SDP writes it). 16- and
/// 32-bit ones are the Bluetooth base UUID with their value in front.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Uuid(pub [u8; 16]);

/// 0000xxxx-0000-1000-8000-00805F9B34FB.
const BASE: [u8; 16] = [0, 0, 0, 0, 0, 0, 0x10, 0x00, 0x80, 0x00, 0x00, 0x80, 0x5F, 0x9B, 0x34, 0xFB];

impl Uuid {
    pub fn short(value: u32) -> Uuid {
        let mut bytes = BASE;
        bytes[..4].copy_from_slice(&value.to_be_bytes());
        Uuid(bytes)
    }

    /// Its 16 or 32-bit value, if it is one of the base's.
    pub fn as_short(&self) -> Option<u32> {
        (self.0[4..] == BASE[4..]).then(|| u32::from_be_bytes([self.0[0], self.0[1], self.0[2], self.0[3]]))
    }

    pub fn is(&self, short: u16) -> bool {
        self.as_short() == Some(u32::from(short))
    }
}

/// One data element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Element<'a> {
    Nil,
    /// An unsigned integer of 1, 2, 4 or 8 bytes (16-byte ones are
    /// `Wide`).
    Uint(u64),
    Int(i64),
    /// A 16-byte integer, signed or not: kept as its bytes.
    Wide([u8; 16]),
    Uuid(Uuid),
    Text(&'a [u8]),
    Bool(bool),
    Sequence(Sequence<'a>),
    Alternative(Sequence<'a>),
    Url(&'a [u8]),
}

impl<'a> Element<'a> {
    pub fn uint(&self) -> Option<u64> {
        match *self {
            Element::Uint(v) => Some(v),
            _ => None,
        }
    }

    pub fn sequence(&self) -> Option<Sequence<'a>> {
        match *self {
            Element::Sequence(s) => Some(s),
            _ => None,
        }
    }
}

/// A sequence's elements, read as they are walked. `depth`: how deep
/// it is; every element read counts against `budget`, shared by the
/// whole walk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sequence<'a> {
    bytes: &'a [u8],
    depth: u8,
}

/// What one walk may still read: `ELEMENTS_MAX` to start with.
pub struct Budget(pub usize);

impl Default for Budget {
    fn default() -> Self {
        Budget(ELEMENTS_MAX)
    }
}

impl<'a> Sequence<'a> {
    /// A whole answer's bytes, as a sequence at depth 0 (its elements
    /// one after another).
    pub fn top(bytes: &'a [u8]) -> Sequence<'a> {
        Sequence { bytes, depth: 0 }
    }

    /// The next element, and the sequence after it; None at the end.
    pub fn next(&mut self, budget: &mut Budget) -> Option<Result<Element<'a>, Error>> {
        if self.bytes.is_empty() {
            return None;
        }
        if budget.0 == 0 {
            self.bytes = &[];
            return Some(Err(Error::TooMany));
        }
        budget.0 -= 1;
        match read(self.bytes, self.depth) {
            Ok((element, rest)) => {
                self.bytes = rest;
                Some(Ok(element))
            }
            Err(e) => {
                self.bytes = &[];
                Some(Err(e))
            }
        }
    }

    /// Every element, each checked (and every sequence in it walked):
    /// the count of elements read.
    pub fn check(mut self, budget: &mut Budget) -> Result<usize, Error> {
        let mut count = 0;
        while let Some(element) = self.next(budget) {
            count += 1;
            match element? {
                Element::Sequence(inner) | Element::Alternative(inner) => count += inner.check(budget)?,
                _ => {}
            }
        }
        Ok(count)
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
}

/// Reads one element from the front of `bytes`, at `depth` (a sequence
/// read is one deeper): it, and what follows it.
pub fn read(bytes: &[u8], depth: u8) -> Result<(Element<'_>, &[u8]), Error> {
    let (&header, rest) = bytes.split_first().ok_or(Error::Short)?;
    let (kind, index) = (header >> 3, header & 7);
    // The data's length: fixed for indexes 0-4, else in the next 1, 2
    // or 4 bytes.
    let (length, rest) = match index {
        0 if kind == kind::NIL => (0, rest),
        0..=4 => (1usize << index, rest),
        5 => {
            let (&n, rest) = rest.split_first().ok_or(Error::Short)?;
            (usize::from(n), rest)
        }
        6 => {
            let n = rest.get(..2).ok_or(Error::Short)?;
            (usize::from(u16::from_be_bytes([n[0], n[1]])), &rest[2..])
        }
        _ => {
            let n = rest.get(..4).ok_or(Error::Short)?;
            (u32::from_be_bytes([n[0], n[1], n[2], n[3]]) as usize, &rest[4..])
        }
    };
    let data = rest.get(..length).ok_or(Error::Short)?;
    let after = &rest[length..];
    let element = match (kind, index) {
        (kind::NIL, 0) => Element::Nil,
        (kind::UINT, 0..=3) => {
            let mut v = 0u64;
            for &b in data {
                v = v << 8 | u64::from(b);
            }
            Element::Uint(v)
        }
        (kind::INT, 0..=3) => {
            let mut v: i64 = if data[0] & 0x80 != 0 { -1 } else { 0 };
            for &b in data {
                v = v << 8 | i64::from(b);
            }
            Element::Int(v)
        }
        (kind::UINT | kind::INT, 4) => Element::Wide(data.try_into().unwrap()),
        (kind::UUID, 1 | 2) => {
            let mut v = 0u32;
            for &b in data {
                v = v << 8 | u32::from(b);
            }
            Element::Uuid(Uuid::short(v))
        }
        (kind::UUID, 4) => Element::Uuid(Uuid(data.try_into().unwrap())),
        (kind::TEXT, 5..=7) => Element::Text(data),
        (kind::URL, 5..=7) => Element::Url(data),
        (kind::BOOL, 0) => Element::Bool(data[0] != 0),
        (kind::SEQUENCE | kind::ALTERNATIVE, 5..=7) => {
            if depth >= DEPTH_MAX {
                return Err(Error::TooDeep);
            }
            let inner = Sequence { bytes: data, depth: depth + 1 };
            if kind == kind::SEQUENCE {
                Element::Sequence(inner)
            } else {
                Element::Alternative(inner)
            }
        }
        _ => return Err(Error::Malformed),
    };
    Ok((element, after))
}

/// Writes a Service Search Attribute request (4.7.1): the records with
/// the UUID `service`, their attributes `first..=last`, answers of at
/// most `max_bytes` a piece, and the continuation state of the last
/// piece (empty for the first request). Its length in `out`.
pub fn search_attributes(transaction: u16, service: u16, max_bytes: u16, first: u16, last: u16, continuation: &[u8], out: &mut [u8; REQUEST_MAX]) -> usize {
    assert!(continuation.len() <= CONTINUATION_MAX);
    let mut n = 5;
    let mut put = |bytes: &[u8]| {
        out[n..n + bytes.len()].copy_from_slice(bytes);
        n += bytes.len();
    };
    // The pattern: a sequence of one 16-bit UUID.
    put(&[kind::SEQUENCE << 3 | 5, 3, kind::UUID << 3 | 1]);
    put(&service.to_be_bytes());
    put(&max_bytes.to_be_bytes());
    // The attributes: a sequence of one 32-bit range.
    put(&[kind::SEQUENCE << 3 | 5, 5, kind::UINT << 3 | 2]);
    put(&first.to_be_bytes());
    put(&last.to_be_bytes());
    put(&[continuation.len() as u8]);
    put(continuation);
    out[0] = pdu::SERVICE_SEARCH_ATTRIBUTE_REQUEST;
    out[1..3].copy_from_slice(&transaction.to_be_bytes());
    out[3..5].copy_from_slice(&((n - 5) as u16).to_be_bytes());
    n
}

/// One piece of a Service Search Attribute answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Piece<'a> {
    pub lists: &'a [u8],
    /// Empty: the last piece.
    pub continuation: &'a [u8],
}

/// Reads a PDU answering `transaction`'s Service Search Attribute
/// request: a piece of the answer, or the server's error.
pub fn piece(bytes: &[u8], transaction: u16) -> Result<Piece<'_>, Error> {
    let header = bytes.get(..5).ok_or(Error::Short)?;
    let length = usize::from(u16::from_be_bytes([header[3], header[4]]));
    let parameters = &bytes[5..];
    if parameters.len() != length {
        return Err(Error::Short);
    }
    if u16::from_be_bytes([header[1], header[2]]) != transaction {
        return Err(Error::Unexpected);
    }
    match header[0] {
        pdu::ERROR_RESPONSE => {
            let code = parameters.get(..2).ok_or(Error::Short)?;
            Err(Error::Server(u16::from_be_bytes([code[0], code[1]])))
        }
        pdu::SERVICE_SEARCH_ATTRIBUTE_RESPONSE => {
            let count = parameters.get(..2).ok_or(Error::Short)?;
            let count = usize::from(u16::from_be_bytes([count[0], count[1]]));
            let lists = parameters.get(2..2 + count).ok_or(Error::Short)?;
            let (&state, continuation) = parameters[2 + count..].split_first().ok_or(Error::Short)?;
            if usize::from(state) > CONTINUATION_MAX {
                return Err(Error::TooLong);
            }
            // Exactly the state's bytes, and nothing after them.
            if continuation.len() != usize::from(state) {
                return Err(Error::Short);
            }
            Ok(Piece { lists, continuation })
        }
        _ => Err(Error::Unexpected),
    }
}

/// An answer put together from its pieces: the attribute lists joined,
/// the state to send back for the next, the rounds counted.
pub struct Collector {
    bytes: [u8; COLLECTED_MAX],
    length: usize,
    state: [u8; CONTINUATION_MAX],
    state_length: usize,
    rounds: usize,
    done: bool,
}

impl Default for Collector {
    fn default() -> Self {
        Collector { bytes: [0; COLLECTED_MAX], length: 0, state: [0; CONTINUATION_MAX], state_length: 0, rounds: 0, done: false }
    }
}

impl Collector {
    /// The next request to send, for `service`'s attributes: None when
    /// the answer is whole. Each counts as a round.
    pub fn request(&mut self, transaction: u16, service: u16, out: &mut [u8; REQUEST_MAX]) -> Result<Option<usize>, Error> {
        if self.done {
            return Ok(None);
        }
        if self.rounds == ROUNDS_MAX {
            return Err(Error::TooManyRounds);
        }
        self.rounds += 1;
        // A piece of at most what an L2CAP frame of the least MTU (48)
        // holds is not asked for: the server picks, up to 0xFFFF.
        Ok(Some(search_attributes(transaction, service, 0xFFFF, 0x0000, 0xFFFF, &self.state[..self.state_length], out)))
    }

    /// Takes the answer to the last request: true when the answer is
    /// whole.
    pub fn take(&mut self, bytes: &[u8], transaction: u16) -> Result<bool, Error> {
        if self.done || self.rounds == 0 {
            return Err(Error::Unexpected);
        }
        let piece = piece(bytes, transaction)?;
        let end = self.length + piece.lists.len();
        if end > COLLECTED_MAX {
            return Err(Error::TooLong);
        }
        self.bytes[self.length..end].copy_from_slice(piece.lists);
        self.length = end;
        self.state[..piece.continuation.len()].copy_from_slice(piece.continuation);
        self.state_length = piece.continuation.len();
        self.done = piece.continuation.is_empty();
        Ok(self.done)
    }

    /// The whole answer's attribute lists, once it is whole.
    pub fn lists(&self) -> Option<&[u8]> {
        self.done.then_some(&self.bytes[..self.length])
    }

    pub fn rounds(&self) -> usize {
        self.rounds
    }
}

/// What a HID device's record says (HID profile, 5.3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HidRecord<'a> {
    /// The control and interrupt channels' PSMs (0x11 and 0x13, as a
    /// rule).
    pub control: Option<u16>,
    pub interrupt: Option<u16>,
    /// Its report descriptor: the device's say, at most
    /// `hid::report::DESCRIPTOR_MAX` bytes.
    pub descriptor: Option<&'a [u8]>,
    pub boot_device: bool,
    pub reconnect_initiate: bool,
    pub normally_connectable: bool,
    pub virtual_cable: bool,
    pub subclass: Option<u8>,
    pub name: Option<&'a [u8]>,
}

impl<'a> HidRecord<'a> {
    /// The first record of `lists` (a Service Search Attribute answer,
    /// joined) whose service classes include HID. Every element is
    /// walked once, within `ELEMENTS_MAX`; an attribute of the wrong
    /// shape is an error, not skipped. None if no record is HID's.
    pub fn find(lists: &'a [u8]) -> Result<Option<HidRecord<'a>>, Error> {
        let budget = &mut Budget::default();
        let mut top = Sequence::top(lists);
        // The answer: one sequence of records.
        let Some(records) = top.next(budget).transpose()? else { return Ok(None) };
        let mut records = records.sequence().ok_or(Error::Malformed)?;
        if !top.is_empty() {
            return Err(Error::Malformed);
        }
        while let Some(record) = records.next(budget) {
            let record = record?.sequence().ok_or(Error::Malformed)?;
            if let Some(hid) = Self::read(record, budget)? {
                return Ok(Some(hid));
            }
        }
        Ok(None)
    }

    /// One record: pairs of an attribute id and its value.
    fn read(mut record: Sequence<'a>, budget: &mut Budget) -> Result<Option<HidRecord<'a>>, Error> {
        let mut hid = HidRecord::default();
        let mut is_hid = false;
        while let Some(id) = record.next(budget) {
            let id = id?.uint().filter(|&v| v <= 0xFFFF).ok_or(Error::Malformed)? as u16;
            let value = record.next(budget).ok_or(Error::Malformed)??;
            match id {
                attribute::SERVICE_CLASS_ID_LIST => {
                    let mut classes = value.sequence().ok_or(Error::Malformed)?;
                    while let Some(class) = classes.next(budget) {
                        if let Element::Uuid(u) = class? {
                            is_hid |= u.is(uuid::HUMAN_INTERFACE_DEVICE);
                        }
                    }
                }
                attribute::PROTOCOL_DESCRIPTOR_LIST => hid.control = l2cap_psm(value, budget)?,
                // A sequence of protocol descriptor lists: the first is
                // the interrupt channel's.
                attribute::ADDITIONAL_PROTOCOL_DESCRIPTOR_LISTS => {
                    let mut lists = value.sequence().ok_or(Error::Malformed)?;
                    if let Some(first) = lists.next(budget) {
                        hid.interrupt = l2cap_psm(first?, budget)?;
                    }
                }
                attribute::HID_DESCRIPTOR_LIST => hid.descriptor = report_descriptor(value, budget)?,
                attribute::HID_BOOT_DEVICE => hid.boot_device = boolean(value)?,
                attribute::HID_RECONNECT_INITIATE => hid.reconnect_initiate = boolean(value)?,
                attribute::HID_NORMALLY_CONNECTABLE => hid.normally_connectable = boolean(value)?,
                attribute::HID_VIRTUAL_CABLE => hid.virtual_cable = boolean(value)?,
                attribute::HID_DEVICE_SUBCLASS => hid.subclass = Some(value.uint().filter(|&v| v <= 0xFF).ok_or(Error::Malformed)? as u8),
                attribute::SERVICE_NAME => match value {
                    Element::Text(name) => hid.name = Some(name),
                    _ => return Err(Error::Malformed),
                },
                _ => {
                    // Not read; its insides checked all the same, so a
                    // malformed record is refused whole.
                    if let Element::Sequence(inner) | Element::Alternative(inner) = value {
                        inner.check(budget)?;
                    }
                }
            }
        }
        Ok(is_hid.then_some(hid))
    }

    /// Its report descriptor read by the HID parser (itself bounded):
    /// None if it gave none.
    pub fn report(&self) -> Option<Result<hid::report::Descriptor, hid::report::Error>> {
        self.descriptor.map(hid::report::Descriptor::parse)
    }

    /// Whether its reports include a keyboard's (Generic Desktop,
    /// Keyboard, as an application collection), or it says it is one
    /// (subclass bit 6) - for the pairing policy: a Just Works bond is
    /// never a keyboard's (bt-3's design). A descriptor that cannot be
    /// read counts as a keyboard's.
    pub fn offers_keyboard(&self) -> bool {
        let says = self.subclass.is_some_and(|s| s & 0x40 != 0);
        let reports = match self.report() {
            Some(Ok(d)) => d.applications().any(|u| u == hid::report::KEYBOARD),
            Some(Err(_)) => true,
            None => false,
        };
        says || reports
    }
}

fn boolean(value: Element) -> Result<bool, Error> {
    match value {
        Element::Bool(b) => Ok(b),
        _ => Err(Error::Malformed),
    }
}

/// A protocol descriptor list's L2CAP PSM: ((L2CAP, PSM), (HIDP)).
fn l2cap_psm(value: Element, budget: &mut Budget) -> Result<Option<u16>, Error> {
    let mut protocols = value.sequence().ok_or(Error::Malformed)?;
    let mut psm = None;
    while let Some(protocol) = protocols.next(budget) {
        let mut protocol = protocol?.sequence().ok_or(Error::Malformed)?;
        let Some(id) = protocol.next(budget).transpose()? else { return Err(Error::Malformed) };
        let is_l2cap = matches!(id, Element::Uuid(u) if u.is(uuid::L2CAP));
        if let Some(parameter) = protocol.next(budget).transpose()? {
            if is_l2cap {
                psm = Some(parameter.uint().filter(|&v| v <= 0xFFFF).ok_or(Error::Malformed)? as u16);
            }
        }
        protocol.check(budget)?;
    }
    Ok(psm)
}

/// The HID descriptor list's report descriptor: ((0x22, bytes), ...);
/// the first of type 0x22. Longer than the HID parser takes: an error.
fn report_descriptor<'a>(value: Element<'a>, budget: &mut Budget) -> Result<Option<&'a [u8]>, Error> {
    let mut list = value.sequence().ok_or(Error::Malformed)?;
    let mut found = None;
    while let Some(descriptor) = list.next(budget) {
        let mut descriptor = descriptor?.sequence().ok_or(Error::Malformed)?;
        let kind = descriptor.next(budget).ok_or(Error::Malformed)??.uint().ok_or(Error::Malformed)?;
        let Element::Text(bytes) = descriptor.next(budget).ok_or(Error::Malformed)?? else { return Err(Error::Malformed) };
        if !descriptor.is_empty() {
            return Err(Error::Malformed);
        }
        if kind == 0x22 && found.is_none() {
            if bytes.len() > hid::report::DESCRIPTOR_MAX {
                return Err(Error::TooLong);
            }
            found = Some(bytes);
        }
    }
    Ok(found)
}
