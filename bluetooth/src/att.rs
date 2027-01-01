//! The attribute protocol (ATT, Core 5.x Vol 3 Part F), the client's
//! side: its PDUs read and made, and a bearer that keeps ATT's rules
//! (bt-att-1, K219's step toward an LE keyboard).
//!
//! An LE device's data - its name, its battery, a keyboard's report map
//! and reports - is a table of *attributes* on the device, the server:
//! each a 16-bit handle, a type (a UUID) and a value. The host, the
//! client, asks for them on L2CAP's channel 4 (`l2cap::CID_ATT`) with
//! requests, each answered by one response, and the server sends
//! notifications (and indications, which want a confirmation) when a
//! value changes: a key pressed is a notification of an input report.
//! GATT (Part G), the next layer, is how that table is laid out in
//! services and characteristics; `hogp` walks it.
//!
//! The rules kept here, by `Bearer`:
//!
//!   - **one request at a time** (Part F 3.3.2): a client sends no
//!     request before the last one's answer came;
//!   - **30 s** for the answer (Part F 3.3.3). After that the bearer is
//!     dead: nothing more is sent or taken on it, and the link must be
//!     disconnected for ATT to be used again;
//!   - **the MTU**, the longest PDU either side sends: 23 on LE until
//!     Exchange MTU agrees on more, the smaller of the two sides' (here
//!     at most `MTU_MAX`). A PDU longer than it is a peer's fault;
//!   - **an answer must be the one asked for**: a response that is not
//!     the request's, or comes when none is waiting, is the peer's
//!     fault, and so is a PDU of a wrong length. Either ends the bearer.
//!
//! The peer may be a client too and ask us: this host serves no
//! attributes. Its Exchange MTU is answered; a request that looks for
//! attributes (Find Information, Find By Type Value, Read By Type, Read
//! By Group Type) is told none were found; a read or a write of a handle
//! is told it is not one; anything else asked is not supported; its
//! commands are dropped. One answer per request, so a peer that floods
//! us gets no more out than it put in.
//!
//! Everything is read strictly and from the peer's bytes only: every
//! length checked before a byte is taken, no table grows, no loop runs
//! longer than the PDU it reads.

use crate::l2cap::Security;

/// LE's least and default MTU (Part F 3.2.8).
pub const MTU_DEFAULT: u16 = 23;
/// The most this host asks for or takes: a keyboard's PDUs are short,
/// and 247 bytes is what an LE link's data length extension carries in
/// one packet (251 less L2CAP's header).
pub const MTU_MAX: u16 = 247;
/// A request's answer must come in this long (Part F 3.3.3), in ms.
pub const TIMEOUT_MS: u64 = 30_000;

/// Opcodes (Part F 3.4.8).
pub mod op {
    pub const ERROR_RESPONSE: u8 = 0x01;
    pub const EXCHANGE_MTU_REQUEST: u8 = 0x02;
    pub const EXCHANGE_MTU_RESPONSE: u8 = 0x03;
    pub const FIND_INFORMATION_REQUEST: u8 = 0x04;
    pub const FIND_INFORMATION_RESPONSE: u8 = 0x05;
    pub const FIND_BY_TYPE_VALUE_REQUEST: u8 = 0x06;
    pub const FIND_BY_TYPE_VALUE_RESPONSE: u8 = 0x07;
    pub const READ_BY_TYPE_REQUEST: u8 = 0x08;
    pub const READ_BY_TYPE_RESPONSE: u8 = 0x09;
    pub const READ_REQUEST: u8 = 0x0A;
    pub const READ_RESPONSE: u8 = 0x0B;
    pub const READ_BLOB_REQUEST: u8 = 0x0C;
    pub const READ_BLOB_RESPONSE: u8 = 0x0D;
    pub const READ_MULTIPLE_REQUEST: u8 = 0x0E;
    pub const READ_BY_GROUP_TYPE_REQUEST: u8 = 0x10;
    pub const READ_BY_GROUP_TYPE_RESPONSE: u8 = 0x11;
    pub const WRITE_REQUEST: u8 = 0x12;
    pub const WRITE_RESPONSE: u8 = 0x13;
    pub const PREPARE_WRITE_REQUEST: u8 = 0x16;
    pub const EXECUTE_WRITE_REQUEST: u8 = 0x18;
    pub const HANDLE_VALUE_NOTIFICATION: u8 = 0x1B;
    pub const HANDLE_VALUE_INDICATION: u8 = 0x1D;
    pub const HANDLE_VALUE_CONFIRMATION: u8 = 0x1E;
    pub const WRITE_COMMAND: u8 = 0x52;
    /// Bit 6 of an opcode: a command, which is never answered.
    pub const COMMAND_FLAG: u8 = 0x40;
}

/// Error Response's codes (Part F 3.4.1.1).
pub mod error {
    pub const INVALID_HANDLE: u8 = 0x01;
    pub const READ_NOT_PERMITTED: u8 = 0x02;
    pub const WRITE_NOT_PERMITTED: u8 = 0x03;
    pub const INVALID_PDU: u8 = 0x04;
    pub const INSUFFICIENT_AUTHENTICATION: u8 = 0x05;
    pub const REQUEST_NOT_SUPPORTED: u8 = 0x06;
    pub const INVALID_OFFSET: u8 = 0x07;
    pub const INSUFFICIENT_AUTHORIZATION: u8 = 0x08;
    pub const ATTRIBUTE_NOT_FOUND: u8 = 0x0A;
    pub const ATTRIBUTE_NOT_LONG: u8 = 0x0B;
    pub const INSUFFICIENT_ENCRYPTION_KEY_SIZE: u8 = 0x0C;
    pub const INVALID_ATTRIBUTE_VALUE_LENGTH: u8 = 0x0D;
    pub const UNLIKELY: u8 = 0x0E;
    pub const INSUFFICIENT_ENCRYPTION: u8 = 0x0F;
}

/// The 16-bit UUIDs GATT and HOGP use (Assigned Numbers).
pub mod uuid {
    pub const PRIMARY_SERVICE: u16 = 0x2800;
    pub const CHARACTERISTIC: u16 = 0x2803;
    pub const CLIENT_CHARACTERISTIC_CONFIGURATION: u16 = 0x2902;
    pub const REPORT_REFERENCE: u16 = 0x2908;
    pub const DEVICE_INFORMATION: u16 = 0x180A;
    pub const BATTERY: u16 = 0x180F;
    pub const HUMAN_INTERFACE_DEVICE: u16 = 0x1812;
    pub const BOOT_KEYBOARD_INPUT: u16 = 0x2A22;
    pub const BOOT_KEYBOARD_OUTPUT: u16 = 0x2A32;
    pub const HID_INFORMATION: u16 = 0x2A4A;
    pub const REPORT_MAP: u16 = 0x2A4B;
    pub const HID_CONTROL_POINT: u16 = 0x2A4C;
    pub const REPORT: u16 = 0x2A4D;
    pub const PROTOCOL_MODE: u16 = 0x2A4E;
}

/// A characteristic's properties (Part G 3.3.1.1).
pub mod property {
    pub const READ: u8 = 0x02;
    pub const WRITE_WITHOUT_RESPONSE: u8 = 0x04;
    pub const WRITE: u8 = 0x08;
    pub const NOTIFY: u8 = 0x10;
    pub const INDICATE: u8 = 0x20;
}

/// A UUID, 16 bytes little-endian as on the air. A 16-bit one is the
/// Bluetooth base UUID with its two bytes in place (Core Vol 3 Part B
/// 2.5.1), so a 16-bit UUID and its 128-bit spelling compare equal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Uuid(pub [u8; 16]);

/// 00000000-0000-1000-8000-00805F9B34FB, little-endian.
const BASE: [u8; 16] = [0xFB, 0x34, 0x9B, 0x5F, 0x80, 0x00, 0x00, 0x80, 0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];

impl Uuid {
    pub const fn short(value: u16) -> Uuid {
        let mut bytes = BASE;
        bytes[12] = value as u8;
        bytes[13] = (value >> 8) as u8;
        Uuid(bytes)
    }

    /// Its 16-bit value, if it is one of the base's.
    pub fn as_short(&self) -> Option<u16> {
        let mut base = self.0;
        base[12] = 0;
        base[13] = 0;
        (base == BASE).then(|| u16::from_le_bytes([self.0[12], self.0[13]]))
    }

    /// From a PDU's 2 or 16 bytes; None for any other length.
    pub fn read(bytes: &[u8]) -> Option<Uuid> {
        match bytes.len() {
            2 => Some(Uuid::short(u16::from_le_bytes([bytes[0], bytes[1]]))),
            16 => {
                let mut b = [0u8; 16];
                b.copy_from_slice(bytes);
                Some(Uuid(b))
            }
            _ => None,
        }
    }
}

fn le16(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

/// The entries of a Find Information, Read By Type or Read By Group Type
/// response: `data` cut in pieces of `width` bytes, each at least the
/// handle's two. `parse` has checked that they are whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entries<'a> {
    pub width: usize,
    pub data: &'a [u8],
}

impl<'a> Entries<'a> {
    pub fn iter(&self) -> impl Iterator<Item = &'a [u8]> {
        self.data.chunks_exact(self.width)
    }

    /// The last entry's handle (its first two bytes).
    pub fn last_handle(&self) -> u16 {
        let n = self.data.len();
        le16(self.data, n - self.width)
    }
}

/// A PDU from the peer, read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pdu<'a> {
    Error { request: u8, handle: u16, code: u8 },
    MtuRequest(u16),
    MtuResponse(u16),
    /// Format 1: handle and 16-bit UUID (4 bytes each); format 2: handle
    /// and 128-bit UUID (18).
    FindInformation(Entries<'a>),
    ReadByType(Entries<'a>),
    ReadByGroupType(Entries<'a>),
    Read(&'a [u8]),
    ReadBlob(&'a [u8]),
    WriteResponse,
    Notification { handle: u16, value: &'a [u8] },
    Indication { handle: u16, value: &'a [u8] },
    /// A request to our server (any opcode not a response, a command or
    /// a server's PDU), with the handle it names, 0 if it names none.
    Request { opcode: u8, handle: u16 },
    /// A command to our server (the command flag set): never answered.
    Command,
    /// A PDU a client does not take: Find By Type Value Response, Handle
    /// Value Confirmation and other servers' answers we never asked for.
    Other(u8),
}

/// A PDU that is not one: empty, cut short, or a length its opcode does
/// not have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Malformed;

/// Reads a PDU strictly: each opcode with its one length, or its fixed
/// part and whole entries.
pub fn parse(pdu: &[u8]) -> Result<Pdu<'_>, Malformed> {
    let (&opcode, body) = pdu.split_first().ok_or(Malformed)?;
    let exact = |n: usize| if body.len() == n { Ok(()) } else { Err(Malformed) };
    Ok(match opcode {
        op::ERROR_RESPONSE => {
            exact(4)?;
            Pdu::Error { request: body[0], handle: le16(body, 1), code: body[3] }
        }
        op::EXCHANGE_MTU_REQUEST => {
            exact(2)?;
            Pdu::MtuRequest(le16(body, 0))
        }
        op::EXCHANGE_MTU_RESPONSE => {
            exact(2)?;
            Pdu::MtuResponse(le16(body, 0))
        }
        op::FIND_INFORMATION_RESPONSE => {
            let (&format, data) = body.split_first().ok_or(Malformed)?;
            let width = match format {
                1 => 4,
                2 => 18,
                _ => return Err(Malformed),
            };
            Pdu::FindInformation(entries(width, data)?)
        }
        op::READ_BY_TYPE_RESPONSE | op::READ_BY_GROUP_TYPE_RESPONSE => {
            let (&width, data) = body.split_first().ok_or(Malformed)?;
            // A handle at least, and for groups an end handle too.
            let least = if opcode == op::READ_BY_TYPE_RESPONSE { 2 } else { 4 };
            if usize::from(width) < least {
                return Err(Malformed);
            }
            let e = entries(usize::from(width), data)?;
            if opcode == op::READ_BY_TYPE_RESPONSE {
                Pdu::ReadByType(e)
            } else {
                Pdu::ReadByGroupType(e)
            }
        }
        op::READ_RESPONSE => Pdu::Read(body),
        op::READ_BLOB_RESPONSE => Pdu::ReadBlob(body),
        op::WRITE_RESPONSE => {
            exact(0)?;
            Pdu::WriteResponse
        }
        op::HANDLE_VALUE_NOTIFICATION | op::HANDLE_VALUE_INDICATION => {
            if body.len() < 2 {
                return Err(Malformed);
            }
            let (handle, value) = (le16(body, 0), &body[2..]);
            if opcode == op::HANDLE_VALUE_NOTIFICATION {
                Pdu::Notification { handle, value }
            } else {
                Pdu::Indication { handle, value }
            }
        }
        op::FIND_BY_TYPE_VALUE_RESPONSE | op::HANDLE_VALUE_CONFIRMATION => Pdu::Other(opcode),
        // The read and write responses past these (Read Multiple's,
        // Prepare and Execute Write's, ...) are odd opcodes below 0x30
        // that this client never asks for.
        0x0F | 0x15 | 0x17 | 0x19 | 0x21 | 0x23 => Pdu::Other(opcode),
        _ if opcode & op::COMMAND_FLAG != 0 => Pdu::Command,
        _ => Pdu::Request { opcode, handle: if body.len() >= 2 { le16(body, 0) } else { 0 } },
    })
}

fn entries(width: usize, data: &[u8]) -> Result<Entries<'_>, Malformed> {
    if data.is_empty() || data.len() % width != 0 {
        return Err(Malformed);
    }
    Ok(Entries { width, data })
}

/// The response opcode a request is answered with.
pub fn response_to(request: u8) -> Option<u8> {
    match request {
        op::EXCHANGE_MTU_REQUEST
        | op::FIND_INFORMATION_REQUEST
        | op::FIND_BY_TYPE_VALUE_REQUEST
        | op::READ_BY_TYPE_REQUEST
        | op::READ_REQUEST
        | op::READ_BLOB_REQUEST
        | op::READ_MULTIPLE_REQUEST
        | op::READ_BY_GROUP_TYPE_REQUEST
        | op::WRITE_REQUEST
        | op::PREPARE_WRITE_REQUEST
        | op::EXECUTE_WRITE_REQUEST => Some(request + 1),
        _ => None,
    }
}

// ---------------------------------------------------------------------
// The client's requests, made.

pub fn exchange_mtu_request(mtu: u16) -> [u8; 3] {
    let [a, b] = mtu.to_le_bytes();
    [op::EXCHANGE_MTU_REQUEST, a, b]
}

pub fn find_information_request(start: u16, end: u16) -> [u8; 5] {
    let ([a, b], [c, d]) = (start.to_le_bytes(), end.to_le_bytes());
    [op::FIND_INFORMATION_REQUEST, a, b, c, d]
}

/// Read By Type with a 16-bit type.
pub fn read_by_type_request(start: u16, end: u16, kind: u16) -> [u8; 7] {
    let ([a, b], [c, d], [e, f]) = (start.to_le_bytes(), end.to_le_bytes(), kind.to_le_bytes());
    [op::READ_BY_TYPE_REQUEST, a, b, c, d, e, f]
}

/// Read By Group Type with a 16-bit type.
pub fn read_by_group_type_request(start: u16, end: u16, kind: u16) -> [u8; 7] {
    let mut pdu = read_by_type_request(start, end, kind);
    pdu[0] = op::READ_BY_GROUP_TYPE_REQUEST;
    pdu
}

pub fn read_request(handle: u16) -> [u8; 3] {
    let [a, b] = handle.to_le_bytes();
    [op::READ_REQUEST, a, b]
}

pub fn read_blob_request(handle: u16, offset: u16) -> [u8; 5] {
    let ([a, b], [c, d]) = (handle.to_le_bytes(), offset.to_le_bytes());
    [op::READ_BLOB_REQUEST, a, b, c, d]
}

/// A Write Request or Write Command (`opcode`) of `value` to `handle`,
/// made in `into`; its length, or None if it does not fit.
pub fn write(opcode: u8, handle: u16, value: &[u8], into: &mut [u8]) -> Option<usize> {
    let n = 3 + value.len();
    let pdu = into.get_mut(..n)?;
    pdu[0] = opcode;
    pdu[1..3].copy_from_slice(&handle.to_le_bytes());
    pdu[3..].copy_from_slice(value);
    Some(n)
}

// ---------------------------------------------------------------------
// The bearer.

/// Why a bearer ended (and with it, what used it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// A request's answer did not come in 30 s.
    Timeout,
    /// A PDU of a wrong length, or longer than the MTU.
    Malformed,
    /// A response not to the request waiting, or with none waiting.
    Unexpected,
    /// An Error Response the user of the bearer could not go on after:
    /// the request's opcode and the error's code.
    Refused { request: u8, code: u8 },
    /// Handles that do not go up, or outside the range asked for.
    Handles,
    /// More steps or entries than this client takes from one device.
    TooMany,
    /// A value longer than its bound (the Report Map's 4096 bytes).
    TooLong,
    /// No HID service, or one with neither a Report Map nor a boot
    /// keyboard input.
    NotHid,
    /// A Report Map the HID parser refused.
    ReportMap,
    /// No input report notifications can be had from.
    NoInput,
    /// The peer still refused for want of security when the link had
    /// all this host can give (an authenticated, encrypted link).
    Insecure,
}

/// What the bearer made of a PDU from the peer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Received<'a> {
    /// The answer to our request (an Error Response included).
    Response(Pdu<'a>),
    /// A notification, or an indication (already confirmed).
    Value { handle: u16, value: &'a [u8] },
    /// Nothing for the client: the peer's request answered, a command
    /// dropped, or the bearer already dead.
    Nothing,
    /// The peer broke ATT's rules: the bearer is dead now.
    Dead(Failure),
}

/// One link's ATT bearer, the client's side.
#[derive(Clone, Copy, Debug)]
pub struct Bearer {
    ours: u16,
    mtu: u16,
    /// The request waiting for its answer, and when it times out.
    pending: Option<(u8, u64)>,
    dead: bool,
}

impl Bearer {
    /// A new bearer that will ask for `mtu` (kept to 23..=`MTU_MAX`).
    pub fn new(mtu: u16) -> Bearer {
        Bearer { ours: mtu.clamp(MTU_DEFAULT, MTU_MAX), mtu: MTU_DEFAULT, pending: None, dead: false }
    }

    /// The MTU in use.
    pub fn mtu(&self) -> u16 {
        self.mtu
    }

    /// The MTU this side asks for.
    pub fn ours(&self) -> u16 {
        self.ours
    }

    /// Whether a request waits for its answer.
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub fn is_dead(&self) -> bool {
        self.dead
    }

    /// The request waiting, if any.
    pub fn pending(&self) -> Option<u8> {
        self.pending.map(|(request, _)| request)
    }

    /// Sends request `pdu`; false (and nothing sent) if one waits, the
    /// bearer is dead, `pdu` is no request or is longer than the MTU.
    pub fn request(&mut self, pdu: &[u8], now: u64, out: &mut dyn FnMut(&[u8])) -> bool {
        let Some(&opcode) = pdu.first() else { return false };
        if self.dead || self.pending.is_some() || response_to(opcode).is_none() || pdu.len() > usize::from(self.mtu) {
            return false;
        }
        self.pending = Some((opcode, now.saturating_add(TIMEOUT_MS)));
        out(pdu);
        true
    }

    /// Sends a command (Write Command): never answered, so not waited
    /// for. False if the bearer is dead or `pdu` is longer than the MTU.
    pub fn command(&mut self, pdu: &[u8], out: &mut dyn FnMut(&[u8])) -> bool {
        let Some(&opcode) = pdu.first() else { return false };
        if self.dead || opcode & op::COMMAND_FLAG == 0 || pdu.len() > usize::from(self.mtu) {
            return false;
        }
        out(pdu);
        true
    }

    /// Time: true if the request waiting has just timed out (the bearer
    /// is dead from now on).
    pub fn tick(&mut self, now: u64) -> bool {
        match self.pending {
            Some((_, deadline)) if !self.dead && now >= deadline => {
                self.dead = true;
                self.pending = None;
                true
            }
            _ => false,
        }
    }

    fn die(&mut self, why: Failure) -> Received<'static> {
        self.dead = true;
        self.pending = None;
        Received::Dead(why)
    }

    /// A PDU from the peer on the ATT channel. Our answers to its
    /// requests, and confirmations, go out through `out`.
    pub fn receive<'a>(&mut self, pdu: &'a [u8], now: u64, out: &mut dyn FnMut(&[u8])) -> Received<'a> {
        if self.dead {
            return Received::Nothing;
        }
        // A late answer to a request already past its time is not taken.
        if self.tick(now) {
            return Received::Dead(Failure::Timeout);
        }
        if pdu.len() > usize::from(self.mtu) {
            return self.die(Failure::Malformed);
        }
        let Ok(read) = parse(pdu) else { return self.die(Failure::Malformed) };
        let answered = |request: u8| match read {
            Pdu::Error { request: r, .. } => r == request,
            _ => response_to(request) == Some(pdu[0]),
        };
        match read {
            Pdu::Error { .. }
            | Pdu::MtuResponse(_)
            | Pdu::FindInformation(_)
            | Pdu::ReadByType(_)
            | Pdu::ReadByGroupType(_)
            | Pdu::Read(_)
            | Pdu::ReadBlob(_)
            | Pdu::WriteResponse => {
                let Some((request, _)) = self.pending else { return self.die(Failure::Unexpected) };
                if !answered(request) {
                    return self.die(Failure::Unexpected);
                }
                self.pending = None;
                if let Pdu::MtuResponse(theirs) = read {
                    self.mtu = theirs.clamp(MTU_DEFAULT, self.ours);
                }
                Received::Response(read)
            }
            Pdu::Notification { handle, value } => Received::Value { handle, value },
            Pdu::Indication { handle, value } => {
                // Confirmed whatever it is: an indication unconfirmed
                // stops the server's next one (Part F 3.4.7.2).
                out(&[op::HANDLE_VALUE_CONFIRMATION]);
                Received::Value { handle, value }
            }
            Pdu::MtuRequest(theirs) => {
                // Answered here when btd routes the peer's requests to
                // the client; with bt-le-1's l2cap they are answered there
                // (with 23) and never reach this.
                let [a, b] = self.ours.to_le_bytes();
                out(&[op::EXCHANGE_MTU_RESPONSE, a, b]);
                self.mtu = theirs.clamp(MTU_DEFAULT, self.ours);
                Received::Nothing
            }
            Pdu::Request { opcode, handle } => {
                let code = match opcode {
                    op::FIND_INFORMATION_REQUEST | op::FIND_BY_TYPE_VALUE_REQUEST | op::READ_BY_TYPE_REQUEST | op::READ_BY_GROUP_TYPE_REQUEST => {
                        error::ATTRIBUTE_NOT_FOUND
                    }
                    op::READ_REQUEST | op::READ_BLOB_REQUEST | op::WRITE_REQUEST | op::PREPARE_WRITE_REQUEST => error::INVALID_HANDLE,
                    _ => error::REQUEST_NOT_SUPPORTED,
                };
                let [a, b] = handle.to_le_bytes();
                out(&[op::ERROR_RESPONSE, opcode, a, b, code]);
                Received::Nothing
            }
            Pdu::Command | Pdu::Other(_) => Received::Nothing,
        }
    }
}

/// The security an Error Response asks for, if it is one of want of
/// security: authentication, encryption or a longer key (Part F
/// 3.4.1.1). `have` is the link's now.
pub fn security_wanted(code: u8, have: Security) -> Option<Security> {
    match code {
        error::INSUFFICIENT_AUTHENTICATION => Some(Security::Authenticated),
        // Encryption wanted where there is none; where there is, the
        // peer wants a better key: this host's keys are all 16 bytes, so
        // only an authenticated one is better.
        error::INSUFFICIENT_ENCRYPTION | error::INSUFFICIENT_ENCRYPTION_KEY_SIZE => {
            Some(if have >= Security::Encrypted { Security::Authenticated } else { Security::Encrypted })
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "att_tests.rs"]
mod tests;
