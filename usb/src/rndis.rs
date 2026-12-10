//! RNDIS, Microsoft's Remote NDIS (usbnet-3): what older Android phones
//! tether over, and some adapters. The last choice: an adapter that also
//! offers ECM or NCM is driven with those (`device::network_rank`).
//!
//! **Why an allow-list.** RNDIS is a remote procedure call protocol for
//! Windows' network driver interface, not a framing: the host and device
//! exchange NDIS messages with offsets and lengths in them, and the full
//! protocol has dozens of object identifiers, out-of-band data and
//! per-packet information, each one more parser of what a device says.
//! Linux has had to fix memory-safety bugs in its RNDIS host and gadget
//! drivers repeatedly (integer overflows in a query's answer, in the
//! wireless variant's, in packet headers), and its developers have
//! proposed disabling host RNDIS altogether as unsafe by design. So this
//! driver speaks the least of it a network card needs, and refuses the
//! rest - every message, every field read, is listed here:
//!
//! Sent by the host (and nothing else):
//!   - INITIALIZE (once), QUERY of OID_802_3_PERMANENT_ADDRESS (once), SET
//!     of OID_GEN_CURRENT_PACKET_FILTER (once) - each over the control
//!     endpoint, its answer fetched with GET_ENCAPSULATED_RESPONSE;
//!   - KEEPALIVE's answer, when the device sends a KEEPALIVE;
//!   - PACKET messages, one frame each, with no out-of-band data and no
//!     per-packet information.
//!
//! Taken from the device:
//!   - INITIALIZE's completion: exactly its 52 bytes read, success,
//!     version 1, medium 802.3; its limits checked and clamped (below);
//!   - QUERY's completion: success, exactly 6 bytes of information, at an
//!     offset past its header and inside the message - an address checked
//!     as ECM's is (not multicast, not all zeros);
//!   - SET's completion: success;
//!   - after that, on the control endpoint: INDICATE_STATUS of media
//!     connected or disconnected (the link), and KEEPALIVE (answered).
//!     HALT, RESET or RESET's completion from the device - none of which
//!     it has any business sending - drop the adapter, cleanly (`Said::
//!     Drop`). Anything else is ignored, never read past its type;
//!   - PACKET messages on the bulk IN endpoint (`packets`): each header's
//!     every offset and length checked, out-of-band data and per-packet
//!     information refused, a frame of Ethernet's lengths only; a
//!     transfer with anything wrong in it dropped whole.
//!
//! The device's limits (INITIALIZE's completion) are untrusted: no buffer
//! is sized from them. Its largest transfer must take a full frame's
//! message and not be absurd; the packets a transfer must be at least 1
//! and not absurd; the alignment at most 2^7 (RNDIS's own most). Each is
//! then clamped to what this driver does: it sends one packet a
//! transfer, at most `OUT_MAX` bytes, so none of them changes anything
//! it does. Its own largest transfer it tells the device (`IN_MAX`).

use crate::net::{address_check, BadAddress, Refusal, FRAME_MAX, FRAME_MIN};

/// RNDIS control interfaces: (class, subclass, protocol). CDC's
/// "abstract control model, vendor protocol" (QEMU's usb-net, Android),
/// the wireless controller class's RNDIS, and the miscellaneous class's.
/// (Linux's cdc-acm leaves 2/2/0xFF alone for the same reason: it is
/// RNDIS, not a modem.)
pub const CONTROL: [(u8, u8, u8); 3] = [(0x02, 0x02, 0xFF), (0xE0, 0x01, 0x03), (0xEF, 0x04, 0x01)];

/// CDC's encapsulated command requests: an RNDIS message to the device,
/// and its answer fetched.
pub const SEND_ENCAPSULATED_COMMAND: u8 = 0x00;
pub const GET_ENCAPSULATED_RESPONSE: u8 = 0x01;
/// The most of an answer asked for: INITIALIZE's completion is 52 bytes,
/// QUERY's of an address 30; what is longer is not one this reads.
pub const RESPONSE_MAX: u16 = 256;
/// How many times an answer is asked for, RESPONSE_PAUSE ticks apart,
/// before giving up: a second (a device says it has none yet with one
/// zero byte, as QEMU's does).
pub const RESPONSE_TRIES: usize = 50;
pub const RESPONSE_PAUSE: u64 = 2;

/// The largest transfer taken from the device (INITIALIZE's
/// MaxTransferSize, the host's): the bulk IN buffer, as NCM's.
pub const IN_MAX: usize = crate::net::NTB_IN_MAX;
/// A PACKET message's header (44 bytes), and the largest message sent:
/// a full frame, and the one byte that keeps a message off a packet's
/// edge (`packet_out`).
const PACKET_HEADER: usize = 44;
pub const OUT_MAX: usize = PACKET_HEADER + FRAME_MAX + 1;
/// The most frames taken from one transfer.
pub const PACKETS_MAX: usize = crate::net::DATAGRAMS_MAX;

/// The messages (MS-RNDIS 2.2), and completions: the type with bit 31.
const PACKET: u32 = 0x1;
const INITIALIZE: u32 = 0x2;
const HALT: u32 = 0x3;
const QUERY: u32 = 0x4;
const SET: u32 = 0x5;
const RESET: u32 = 0x6;
const INDICATE_STATUS: u32 = 0x7;
const KEEPALIVE: u32 = 0x8;
const COMPLETION: u32 = 0x8000_0000;

const OID_802_3_PERMANENT_ADDRESS: u32 = 0x0101_0101;
const OID_GEN_CURRENT_PACKET_FILTER: u32 = 0x0001_010E;
/// Frames to this adapter, every multicast (IPv6's neighbour discovery),
/// broadcasts: NDIS_PACKET_TYPE_DIRECTED, _ALL_MULTICAST, _BROADCAST.
const FILTER: u32 = 0x1 | 0x4 | 0x8;
const STATUS_SUCCESS: u32 = 0;
const STATUS_MEDIA_CONNECT: u32 = 0x4001_000B;
const STATUS_MEDIA_DISCONNECT: u32 = 0x4001_000C;
const MEDIUM_802_3: u32 = 0;

/// INITIALIZE's completion's limits past which a device is refused as
/// absurd: no USB network device needs a transfer of more than 1 MiB,
/// or more than 1024 packets in one; RNDIS's own alignment most is 2^7.
const TRANSFER_ABSURD: u32 = 1 << 20;
const PACKETS_ABSURD: u32 = 1024;
const ALIGNMENT_MOST: u32 = 7;

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn put(out: &mut [u8], at: usize, v: u32) {
    out[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

/// INITIALIZE: version 1.0, and the largest transfer this driver takes.
pub fn initialize(request: u32) -> [u8; 24] {
    let mut m = [0u8; 24];
    for (n, v) in [INITIALIZE, 24, request, 1, 0, IN_MAX as u32].into_iter().enumerate() {
        put(&mut m, 4 * n, v);
    }
    m
}

/// QUERY of the adapter's permanent address, with no information of the
/// host's (its offset is 0, as Linux sends it).
pub fn query_address(request: u32) -> [u8; 28] {
    let mut m = [0u8; 28];
    for (n, v) in [QUERY, 28, request, OID_802_3_PERMANENT_ADDRESS, 0, 0, 0].into_iter().enumerate() {
        put(&mut m, 4 * n, v);
    }
    m
}

/// SET of the packet filter: 4 bytes of information, just after the
/// header (offset 20, counted from the request ID).
pub fn set_filter(request: u32) -> [u8; 32] {
    let mut m = [0u8; 32];
    for (n, v) in [SET, 32, request, OID_GEN_CURRENT_PACKET_FILTER, 4, 20, 0, FILTER].into_iter().enumerate() {
        put(&mut m, 4 * n, v);
    }
    m
}

/// KEEPALIVE's completion: success.
pub fn keepalive_answer(request: u32) -> [u8; 16] {
    let mut m = [0u8; 16];
    for (n, v) in [KEEPALIVE | COMPLETION, 16, request, STATUS_SUCCESS].into_iter().enumerate() {
        put(&mut m, 4 * n, v);
    }
    m
}

/// What one answer fetched during set-up is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer<'a> {
    /// No answer yet (one zero byte), or one this is not waiting for (an
    /// indication, another request's): ask again.
    Again,
    /// The completion of `request` of the kind waited for: its bytes.
    Completion(&'a [u8]),
    /// The device halted or reset itself.
    Halted,
}

/// Sorts an answer fetched while waiting for the completion of `kind`
/// (INITIALIZE, QUERY or SET) to `request`.
fn answer(bytes: &[u8], kind: u32, request: u32) -> Answer<'_> {
    let (Some(t), Some(length), Some(id)) = (u32_at(bytes, 0), u32_at(bytes, 4), u32_at(bytes, 8)) else { return Answer::Again };
    if matches!(t, HALT | RESET) || t == RESET | COMPLETION {
        return Answer::Halted;
    }
    // A message longer than what came is cut short: not one.
    if t != kind | COMPLETION || id != request || (length as usize) > bytes.len() {
        return Answer::Again;
    }
    Answer::Completion(&bytes[..length as usize])
}

pub fn initialize_answer(bytes: &[u8], request: u32) -> Answer<'_> {
    answer(bytes, INITIALIZE, request)
}
pub fn query_answer(bytes: &[u8], request: u32) -> Answer<'_> {
    answer(bytes, QUERY, request)
}
pub fn set_answer(bytes: &[u8], request: u32) -> Answer<'_> {
    answer(bytes, SET, request)
}

/// The device's limits, from INITIALIZE's completion, clamped to what
/// this driver does (one packet a transfer, at most OUT_MAX bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_transfer: u32,
    pub packets_per_transfer: u32,
    pub alignment: u32,
}

/// INITIALIZE's completion (the message `answer` found): exactly its
/// 52 bytes read - its address family list, if it says it has one, is
/// never read.
pub fn initialized(m: &[u8]) -> Result<Limits, Refusal> {
    let field = |at| u32_at(m, at).ok_or(Refusal::Rndis("its initialize answer is cut short"));
    if field(4)? < 52 {
        return Err(Refusal::Rndis("its initialize answer is cut short"));
    }
    if field(12)? != STATUS_SUCCESS {
        return Err(Refusal::Rndis("it would not initialize"));
    }
    if field(16)? != 1 {
        return Err(Refusal::Rndis("it is not RNDIS version 1"));
    }
    if field(28)? != MEDIUM_802_3 {
        return Err(Refusal::Rndis("its medium is not Ethernet"));
    }
    let (packets, transfer, alignment) = (field(32)?, field(36)?, field(40)?);
    if packets == 0 || packets > PACKETS_ABSURD {
        return Err(Refusal::Rndis("the packets it takes a transfer are none, or absurd"));
    }
    if (transfer as usize) < OUT_MAX - 1 || transfer > TRANSFER_ABSURD {
        return Err(Refusal::Rndis("its largest transfer cannot take a full frame, or is absurd"));
    }
    if alignment > ALIGNMENT_MOST {
        return Err(Refusal::Rndis("its packet alignment is past RNDIS's most"));
    }
    Ok(Limits { max_transfer: transfer.min(OUT_MAX as u32), packets_per_transfer: 1, alignment })
}

/// QUERY's completion of the permanent address: success, exactly 6
/// bytes, past the 24-byte header and inside the message.
pub fn queried_address(m: &[u8]) -> Result<[u8; 6], &'static str> {
    let field = |at| u32_at(m, at).ok_or("its address answer is cut short");
    if field(12)? != STATUS_SUCCESS {
        return Err("it would not give its address");
    }
    if field(16)? != 6 {
        return Err("its address answer is not 6 bytes");
    }
    // The offset counts from the request ID (byte 8).
    let at = (field(20)? as usize).checked_add(8).ok_or("its address is outside its answer")?;
    if at < 24 || at.checked_add(6).is_none_or(|end| end > m.len()) {
        return Err("its address is outside its answer");
    }
    let mut address = [0u8; 6];
    address.copy_from_slice(&m[at..at + 6]);
    address_check(address).map_err(BadAddress::describe)
}

/// SET's completion: success.
pub fn set_done(m: &[u8]) -> Result<(), &'static str> {
    match u32_at(m, 12) {
        Some(STATUS_SUCCESS) => Ok(()),
        Some(_) => Err("it would not take the packet filter"),
        None => Err("its filter answer is cut short"),
    }
}

/// CDC's RESPONSE_AVAILABLE notification (8 bytes, the first 1): an
/// answer is waiting to be fetched.
pub fn response_available(bytes: &[u8]) -> bool {
    bytes.len() >= 8 && u32_at(bytes, 0) == Some(1)
}

/// What a message from the device said, after set-up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Said {
    /// Nothing (no message), or one ignored.
    Nothing,
    /// The link: media connected (true) or disconnected.
    Link(bool),
    /// A KEEPALIVE of this request ID: answered.
    KeepAlive(u32),
    /// It halted or reset itself: the adapter is dropped. Why.
    Drop(&'static str),
}

/// A message fetched after set-up (`response_available` said there was
/// one): only its type, and for those listed in the module's comment a
/// field or two, are read - each checked to be inside what came.
pub fn said(bytes: &[u8]) -> Said {
    let (Some(t), Some(length)) = (u32_at(bytes, 0), u32_at(bytes, 4)) else { return Said::Nothing };
    if (length as usize) > bytes.len() || length < 8 {
        return Said::Nothing;
    }
    let m = &bytes[..length as usize];
    match t {
        HALT => Said::Drop("it halted itself"),
        RESET => Said::Drop("it asked for a reset"),
        t if t == RESET | COMPLETION => Said::Drop("it reset itself"),
        INDICATE_STATUS => match u32_at(m, 8) {
            Some(STATUS_MEDIA_CONNECT) => Said::Link(true),
            Some(STATUS_MEDIA_DISCONNECT) => Said::Link(false),
            _ => Said::Nothing,
        },
        KEEPALIVE if length == 12 => u32_at(m, 8).map_or(Said::Nothing, Said::KeepAlive),
        _ => Said::Nothing,
    }
}

/// Why a transfer of packets was dropped whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Malformed {
    /// A header cut short, or a MessageLength past what came or under a
    /// header's.
    Length,
    /// Not a PACKET message.
    NotPacket,
    /// The frame's offset inside the header, or the frame past its
    /// message.
    Outside,
    /// A frame shorter than FRAME_MIN or longer than FRAME_MAX.
    FrameLength,
    /// Out-of-band data or per-packet information: refused.
    Extra,
    /// Bytes after the last message that are not a few zeros.
    Trailing,
    /// More than PACKETS_MAX packets.
    TooMany,
}

/// A transfer's packets, checked: where each frame is in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packets {
    count: usize,
    frames: [(u16, u16); PACKETS_MAX],
}

impl Packets {
    pub fn len(&self) -> usize {
        self.count
    }
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
    pub fn frame<'a>(&self, transfer: &'a [u8], n: usize) -> Option<&'a [u8]> {
        let (at, length) = *self.frames[..self.count].get(n)?;
        transfer.get(usize::from(at)..usize::from(at) + usize::from(length))
    }
}

/// The PACKET messages of one transfer (at most IN_MAX bytes), each
/// checked before any frame is used; Err - the transfer dropped whole -
/// if anything is wrong. A device may end a transfer with a few zero
/// bytes instead of a zero-length packet (fewer than a header): allowed.
pub fn packets(transfer: &[u8]) -> Result<Packets, Malformed> {
    let mut p = Packets { count: 0, frames: [(0, 0); PACKETS_MAX] };
    if transfer.len() > IN_MAX {
        return Err(Malformed::Length);
    }
    let mut at = 0;
    while at < transfer.len() {
        let rest = &transfer[at..];
        if rest.len() < PACKET_HEADER {
            if rest.iter().all(|&b| b == 0) && rest.len() < 8 {
                break;
            }
            return Err(if rest.len() < 8 { Malformed::Trailing } else { Malformed::Length });
        }
        let field = |n: usize| u32_at(rest, 4 * n).unwrap_or(u32::MAX);
        if field(0) != PACKET {
            return Err(Malformed::NotPacket);
        }
        let length = field(1) as usize;
        if length < PACKET_HEADER || length > rest.len() {
            return Err(Malformed::Length);
        }
        // Out-of-band data (offset, length, count) and per-packet
        // information (offset, length): none taken.
        if field(4) != 0 || field(5) != 0 || field(6) != 0 || field(7) != 0 || field(8) != 0 {
            return Err(Malformed::Extra);
        }
        // DataOffset counts from byte 8.
        let (offset, n) = (field(2) as usize, field(3) as usize);
        if !(FRAME_MIN..=FRAME_MAX).contains(&n) {
            return Err(Malformed::FrameLength);
        }
        let start = offset.checked_add(8).ok_or(Malformed::Outside)?;
        if start < PACKET_HEADER || start.checked_add(n).is_none_or(|end| end > length) {
            return Err(Malformed::Outside);
        }
        if p.count == PACKETS_MAX {
            return Err(Malformed::TooMany);
        }
        p.frames[p.count] = ((at + start) as u16, n as u16);
        p.count += 1;
        at += length;
    }
    Ok(p)
}

/// The PACKET message that sends `frame`, into `out`: its header, the
/// frame just after it, and - when the message would fill its last bulk
/// packet of `packet` bytes - one byte more inside it, so it always ends
/// with a short packet and no zero-length one is needed (some RNDIS
/// devices take a zero-length packet badly; Linux pads the same way).
/// Its length, or None if the frame is not one.
pub fn packet_out(frame: &[u8], packet: u16, out: &mut [u8; crate::net::NTB_OUT_MAX]) -> Option<usize> {
    if !(FRAME_MIN..=FRAME_MAX).contains(&frame.len()) {
        return None;
    }
    let mut length = PACKET_HEADER + frame.len();
    if crate::net::zero_length_after(length, packet) {
        length += 1;
    }
    out[..length].fill(0);
    for (n, v) in [PACKET, length as u32, (PACKET_HEADER - 8) as u32, frame.len() as u32].into_iter().enumerate() {
        put(out, 4 * n, v);
    }
    out[PACKET_HEADER..PACKET_HEADER + frame.len()].copy_from_slice(frame);
    Some(length)
}

const _: () = assert!(OUT_MAX <= crate::net::NTB_OUT_MAX);
