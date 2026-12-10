//! USB network adapters: CDC-ECM, the Ethernet Control Model (usbnet-1),
//! and CDC-NCM, the Network Control Model (usbnet-2) - what phones
//! tethered over USB and newer adapters speak.
//!
//! An ECM adapter has two interfaces, both found in its configuration:
//!
//!   - the control interface: CDC's class (0x02), ECM's subclass (0x06).
//!     Its class-specific descriptors name the data interface (the Union
//!     descriptor) and the adapter's Ethernet address (the Ethernet
//!     Networking descriptor, by a string's index). It may have an
//!     interrupt IN endpoint for notifications: the cable in or out, and
//!     the link's speed;
//!   - the data interface: CDC Data (0x0A). Its alternate setting 0 has no
//!     endpoints, and the adapter moves nothing; setting 1 has a bulk IN
//!     and a bulk OUT endpoint, and the frames go over them, one Ethernet
//!     frame per transfer - without its checksum, and ended by a short
//!     packet (a zero-length one when the frame is an exact number of
//!     packets long).
//!
//! The specification is USB CDC 1.2's ECM subclass, 1.2 (ECM120): section
//! 3 for the transfers, 5.4 for the Ethernet Networking descriptor, 6.2.4
//! for the packet filter, 6.3 for the notifications.
//!
//! Everything an adapter says is taken as untrusted: its descriptors, its
//! address, its notifications and every frame. Each check is here, with
//! no hardware, so that the host tests - fuzzing included - check what
//! the drivers do: `usb`, the bus driver, finds and configures the
//! adapter with `ecm`; `usbnet`, the class driver, reads its address with
//! `address`, its notifications with `notification`, and puts its frames
//! back together with `Assembler`.
//!
//! **NCM** (USB CDC NCM 1.0, NCM10) has ECM's two interfaces and ECM's
//! descriptors, with its own subclass (0x0D) and one more functional
//! descriptor (the NCM one, 5.2.1). Its frames do not go one to a
//! transfer: they are packed into NTBs, "transfer blocks" - a header
//! (NTH16, 3.2.1) pointing to one or more datagram pointer tables (NDP16,
//! 3.3.1), each a list of (offset, length) of the frames in the block,
//! ended by (0, 0). Every one of those offsets and lengths comes from the
//! device, and is checked before a byte of a frame is read (`ntb16`): a
//! block with anything wrong in it is dropped whole, no frame of it
//! taken - a block that is half believed is how a bad pointer reads
//! another frame's bytes, or the buffer's past the block. Only 16-bit
//! NTBs are asked for, and no CRCs; the block's size, and how frames
//! sent are laid out, are agreed at the start (`ntb_parameters`, 6.2.1).

use crate::descriptor::{CONFIGURATION, ENDPOINT, INTERFACE};

/// The communications class, and ECM's subclass of it.
pub const CLASS_CDC: u8 = 0x02;
pub const SUBCLASS_ECM: u8 = 0x06;
/// NCM's subclass (NCM10 4.2).
pub const SUBCLASS_NCM: u8 = 0x0D;
/// The data class: the interface the frames go over.
pub const CLASS_CDC_DATA: u8 = 0x0A;
/// A class-specific interface descriptor, and the two kinds read here.
const CS_INTERFACE: u8 = 0x24;
const UNION: u8 = 0x06;
const ETHERNET_NETWORKING: u8 = 0x0F;
/// NCM's functional descriptor (NCM10 5.2.1): its version, and what it
/// can do (bmNetworkCapabilities).
const NCM_FUNCTIONAL: u8 = 0x1A;

/// ECM's SET_ETHERNET_PACKET_FILTER (ECM120 6.2.4), and what is asked
/// for: frames to this adapter, broadcasts, and every multicast - IPv6's
/// neighbour discovery needs multicast, and net filters what it does not
/// listen for.
pub const SET_ETHERNET_PACKET_FILTER: u8 = 0x43;
pub const FILTER: u16 = 0x02 | 0x04 | 0x08;

/// The notifications read (ECM120 6.3).
const NETWORK_CONNECTION: u8 = 0x00;
const CONNECTION_SPEED_CHANGE: u8 = 0x2A;
/// A notification's header: request type, notification, value, index,
/// length.
const NOTIFICATION_HEADER: usize = 8;
const NOTIFICATION_TYPE: u8 = 0xA1;

/// An Ethernet frame, as a card hands it over (abi::nic's limits: no
/// checksum, no VLAN tag beyond the standard frame).
pub const FRAME_MIN: usize = 14;
pub const FRAME_MAX: usize = 1514;
/// What one bulk IN asks for. It must be a whole number of packets at
/// every speed (64 at full speed, 512 at high, 1024 at SuperSpeed), so
/// that a transfer that moves less than this has ended with a short
/// packet, and so a frame has ended. A frame of up to FRAME_MAX takes
/// one or two of them.
pub const PIECE: usize = 1024;

/// Which of the two an adapter speaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    /// A frame a transfer.
    Ecm,
    /// Frames packed into NTBs; its NCM descriptor's bmNetworkCapabilities.
    Ncm { capabilities: u8 },
    /// Microsoft's RNDIS (usbnet-3): the last choice, after ECM and NCM.
    /// Its address comes from a query, not a string; `crate::rndis`.
    Rndis,
}

/// How an adapter's frames go over its bulk endpoints, as agreed when it
/// was set up: what the class driver needs to read and send them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Framing {
    /// A frame a transfer (ECM).
    Ecm,
    /// NCM's blocks, laid out as agreed (usbnet-2).
    Ncm(NtbLayout),
    /// RNDIS's packet messages (usbnet-3).
    Rndis,
}

/// An ECM, NCM or RNDIS adapter found in a configuration (all three have
/// a control interface and a data interface; ECM's and NCM's the same
/// Ethernet descriptor; RNDIS's address is asked for, so its
/// `address_string` is 0 and its data endpoints are in setting 0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ecm {
    pub protocol: Protocol,
    /// The configuration it is in (its bConfigurationValue).
    pub configuration: u8,
    /// The control interface's number, and its notification endpoint:
    /// (address, packet size, bInterval), if it has one.
    pub control: u8,
    pub notify: Option<(u8, u16, u8)>,
    /// The data interface's number, the alternate setting with the bulk
    /// endpoints, and those endpoints: (address, packet size).
    pub data: u8,
    pub alternate: u8,
    pub bulk_in: (u8, u16),
    pub bulk_out: (u8, u16),
    /// The index of the string that is the adapter's Ethernet address.
    pub address_string: u8,
    /// The largest frame it says it moves (wMaxSegmentSize).
    pub max_segment: u16,
}

/// Why an adapter is not driven: for the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// No Union descriptor naming a data interface, or it names the
    /// control interface itself.
    NoUnion,
    /// No Ethernet Networking descriptor, or no address string in it.
    NoEthernetDescriptor,
    /// The data interface has no setting with both bulk endpoints.
    NoBulkEndpoints,
    /// It says its frames are shorter than Ethernet's.
    SegmentTooSmall(u16),
    /// An NCM adapter without its NCM descriptor.
    NoNcmDescriptor,
    /// An NCM adapter's NTB parameters, not ones this driver takes: why.
    Ntb(&'static str),
    /// An RNDIS adapter's answers, not ones this driver takes: why.
    Rndis(&'static str),
}

impl Refusal {
    pub fn describe(self) -> &'static str {
        match self {
            Refusal::NoUnion => "no union descriptor naming its data interface",
            Refusal::NoEthernetDescriptor => "no Ethernet networking descriptor with an address",
            Refusal::NoBulkEndpoints => "its data interface has no setting with bulk IN and OUT",
            Refusal::SegmentTooSmall(_) => "it says its frames are shorter than Ethernet's",
            Refusal::NoNcmDescriptor => "it says it is NCM but has no NCM descriptor",
            Refusal::Ntb(why) | Refusal::Rndis(why) => why,
        }
    }
}

/// A data interface setting seen while walking: its number, its setting,
/// whether it is CDC Data, and its bulk endpoints.
#[derive(Clone, Copy)]
struct Setting {
    number: u8,
    alternate: u8,
    data_class: bool,
    bulk_in: Option<(u8, u16)>,
    bulk_out: Option<(u8, u16)>,
}

/// The most interface settings looked at in one configuration.
const SETTINGS: usize = 16;

/// The ECM or NCM adapter in a configuration (the first control interface
/// of either), read from its bytes; None if none is there at all, Err if
/// one is there but not usable. Every length is
/// checked as `descriptor::configuration` checks it: a descriptor of
/// length 0, or one that runs past the end, ends the walk.
pub fn ecm(bytes: &[u8]) -> Option<Result<Ecm, Refusal>> {
    if bytes.len() < 9 || bytes[1] != CONFIGURATION {
        return None;
    }
    let total = usize::from(u16::from_le_bytes([bytes[2], bytes[3]]));
    if total < 9 {
        return None;
    }
    let bytes = &bytes[..total.min(bytes.len())];
    let configuration = bytes[5];

    let mut control: Option<u8> = None; // the first ECM or NCM control interface
    let mut ncm = false;
    let mut rndis = false;
    let mut ncm_descriptor: Option<u8> = None;
    let mut in_control = false;
    let mut notify = None;
    let mut union: Option<(u8, u8)> = None;
    let mut ethernet: Option<(u8, u16)> = None;
    let mut settings = [None::<Setting>; SETTINGS];
    let mut current: Option<usize> = None;
    let mut count = 0;

    let mut at = 0;
    while at + 2 <= bytes.len() {
        let length = usize::from(bytes[at]);
        if length < 2 || at + length > bytes.len() {
            break;
        }
        let d = &bytes[at..at + length];
        match d[1] {
            INTERFACE if length >= 9 => {
                let (number, alternate, class, subclass, protocol) = (d[2], d[3], d[5], d[6], d[7]);
                in_control = false;
                current = None;
                let is_rndis = crate::rndis::CONTROL.contains(&(class, subclass, protocol));
                if (class == CLASS_CDC && matches!(subclass, SUBCLASS_ECM | SUBCLASS_NCM) || is_rndis) && alternate == 0 && control.is_none() {
                    control = Some(number);
                    ncm = class == CLASS_CDC && subclass == SUBCLASS_NCM;
                    rndis = is_rndis;
                    in_control = true;
                } else if count < SETTINGS {
                    settings[count] = Some(Setting { number, alternate, data_class: class == CLASS_CDC_DATA, bulk_in: None, bulk_out: None });
                    current = Some(count);
                    count += 1;
                }
            }
            // The control interface's functional descriptors (only its).
            CS_INTERFACE if in_control && length >= 3 => match d[2] {
                UNION if length >= 5 && union.is_none() => union = Some((d[3], d[4])),
                ETHERNET_NETWORKING if length >= 13 && ethernet.is_none() => ethernet = Some((d[3], u16::from_le_bytes([d[8], d[9]]))),
                NCM_FUNCTIONAL if length >= 6 && ncm_descriptor.is_none() => ncm_descriptor = Some(d[5]),
                _ => {}
            },
            ENDPOINT if length >= 7 => {
                let kind = d[3] & 0x3;
                let inward = d[2] & 0x80 != 0;
                let packet = u16::from_le_bytes([d[4], d[5]]);
                if in_control {
                    if kind == 3 && inward && notify.is_none() {
                        notify = Some((d[2], packet, d[6]));
                    }
                } else if let Some(Some(setting)) = current.map(|n| &mut settings[n]) {
                    // A packet size of 0 moves nothing: not an endpoint.
                    if kind == 2 && packet & 0x7FF != 0 {
                        if inward && setting.bulk_in.is_none() {
                            setting.bulk_in = Some((d[2], packet));
                        } else if !inward && setting.bulk_out.is_none() {
                            setting.bulk_out = Some((d[2], packet));
                        }
                    }
                }
            }
            _ => {}
        }
        at += length;
    }

    let control = control?;
    let Some((master, data)) = union.filter(|&(master, data)| master == control && data != control) else {
        return Some(Err(Refusal::NoUnion));
    };
    // RNDIS has no Ethernet descriptor: its address is asked for.
    let ethernet = if rndis { Some((0, FRAME_MAX as u16)) } else { ethernet.filter(|&(string, _)| string != 0) };
    let Some((address_string, max_segment)) = ethernet else {
        return Some(Err(Refusal::NoEthernetDescriptor));
    };
    let _ = master;
    // ECM's and NCM's endpoints are in a setting of their own (0 has
    // none); RNDIS's in setting 0, the only one.
    let found = settings
        .iter()
        .flatten()
        .find(|s| s.number == data && s.data_class && (s.alternate != 0) != rndis && s.bulk_in.is_some() && s.bulk_out.is_some());
    let Some(setting) = found else {
        return Some(Err(Refusal::NoBulkEndpoints));
    };
    if usize::from(max_segment) < FRAME_MAX {
        return Some(Err(Refusal::SegmentTooSmall(max_segment)));
    }
    let protocol = match (ncm, ncm_descriptor) {
        _ if rndis => Protocol::Rndis,
        (false, _) => Protocol::Ecm,
        (true, Some(capabilities)) => Protocol::Ncm { capabilities },
        (true, None) => return Some(Err(Refusal::NoNcmDescriptor)),
    };
    Some(Ok(Ecm {
        protocol,
        configuration,
        control,
        notify,
        data,
        alternate: setting.alternate,
        bulk_in: setting.bulk_in.expect("checked above"),
        bulk_out: setting.bulk_out.expect("checked above"),
        address_string,
        max_segment,
    }))
}

/// Why an address string is refused. An adapter whose address is
/// refused is not driven: an address is never made up for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadAddress {
    /// Not a string descriptor, or its length is not 12 characters.
    NotTwelve,
    /// A character that is not a hexadecimal digit.
    NotHex,
    /// The group bit set: an address frames are sent to, never from.
    Multicast,
    /// All zeros.
    Zero,
}

impl BadAddress {
    pub fn describe(self) -> &'static str {
        match self {
            BadAddress::NotTwelve => "its address string is not 12 characters",
            BadAddress::NotHex => "its address string is not hexadecimal",
            BadAddress::Multicast => "its address is a multicast one",
            BadAddress::Zero => "its address is all zeros",
        }
    }
}

/// The Ethernet address in the string descriptor `bytes` (ECM120 5.4,
/// iMACAddress): exactly 12 hexadecimal digits, UTF-16LE, the first two
/// the first byte sent - and not multicast, and not all zeros.
pub fn address(bytes: &[u8]) -> Result<[u8; 6], BadAddress> {
    const LENGTH: usize = 2 + 12 * 2;
    if bytes.len() < LENGTH || usize::from(bytes[0]) != LENGTH || bytes[1] != crate::descriptor::STRING {
        return Err(BadAddress::NotTwelve);
    }
    let mut address = [0u8; 6];
    for (n, unit) in bytes[2..LENGTH].chunks_exact(2).enumerate() {
        let digit = match (unit[0], unit[1]) {
            (c @ b'0'..=b'9', 0) => c - b'0',
            (c @ b'a'..=b'f', 0) => c - b'a' + 10,
            (c @ b'A'..=b'F', 0) => c - b'A' + 10,
            _ => return Err(BadAddress::NotHex),
        };
        address[n / 2] |= digit << if n % 2 == 0 { 4 } else { 0 };
    }
    address_check(address)
}

/// An adapter's address, however it came (ECM's string, RNDIS's query):
/// not multicast, not all zeros.
pub fn address_check(address: [u8; 6]) -> Result<[u8; 6], BadAddress> {
    if address[0] & 1 != 0 {
        return Err(BadAddress::Multicast);
    }
    if address == [0; 6] {
        return Err(BadAddress::Zero);
    }
    Ok(address)
}

/// What a notification said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    /// The cable: in (true) or out.
    Link(bool),
    /// The link's speeds, down and up, in bits per second.
    Speed { down: u32, up: u32 },
}

/// The notification in `bytes`, from the control interface `control`'s
/// interrupt endpoint - if it is a well-formed one of the two read here.
/// Anything else (another notification, one for another interface, one
/// cut short) is None: ignored.
pub fn notification(bytes: &[u8], control: u8) -> Option<Notice> {
    let header = bytes.get(..NOTIFICATION_HEADER)?;
    let value = u16::from_le_bytes([header[2], header[3]]);
    let index = u16::from_le_bytes([header[4], header[5]]);
    let length = usize::from(u16::from_le_bytes([header[6], header[7]]));
    if header[0] != NOTIFICATION_TYPE || index != u16::from(control) {
        return None;
    }
    match header[1] {
        NETWORK_CONNECTION if length == 0 && value <= 1 => Some(Notice::Link(value == 1)),
        CONNECTION_SPEED_CHANGE if length == 8 => {
            let data = bytes.get(NOTIFICATION_HEADER..NOTIFICATION_HEADER + 8)?;
            let down = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
            let up = u32::from_le_bytes([data[4], data[5], data[6], data[7]]);
            Some(Notice::Speed { down, up })
        }
        _ => None,
    }
}

/// ECM's NETWORK_CONNECTION notification, for the control interface
/// `control`: how usb tells usbnet an RNDIS adapter's link changed
/// (usbnet-3) - one form of link news for the class driver, the one
/// `notification` reads.
pub fn connection_notice(control: u8, up: bool) -> [u8; NOTIFICATION_HEADER] {
    [NOTIFICATION_TYPE, NETWORK_CONNECTION, u8::from(up), 0, control, 0, 0, 0]
}

/// Whether a frame of `length` bytes, sent in bulk packets of `packet`
/// bytes, must be followed by a zero-length packet to end it: when it
/// fills its last packet (ECM120 3.3.1). A packet size of 0 is not one.
pub fn zero_length_after(length: usize, packet: u16) -> bool {
    let packet = usize::from(packet & 0x7FF);
    packet != 0 && length != 0 && length % packet == 0
}

/// What one piece of a frame made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Assembled<'a> {
    /// The frame is not finished yet.
    More,
    /// A whole frame, FRAME_MIN to FRAME_MAX bytes.
    Frame(&'a [u8]),
    /// A frame thrown away: longer than FRAME_MAX, or shorter than
    /// FRAME_MIN, or broken by a failed transfer.
    Dropped(Thrown),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thrown {
    TooLong,
    TooShort,
    Broken,
}

/// Puts frames back together from the pieces their bulk IN transfers
/// brought - each asked for PIECE bytes. A piece of fewer than PIECE
/// bytes ends a frame (a short packet, or a zero-length one); a frame
/// that would grow past FRAME_MAX is dropped, whole, at its end - never
/// written past its buffer; a piece more than PIECE bytes long is not
/// one this assembler asked for, and ends and drops the frame.
pub struct Assembler {
    frame: [u8; FRAME_MAX],
    length: usize,
    too_long: bool,
    broken: bool,
}

impl Default for Assembler {
    fn default() -> Self {
        Assembler::new()
    }
}

impl Assembler {
    pub const fn new() -> Assembler {
        Assembler { frame: [0; FRAME_MAX], length: 0, too_long: false, broken: false }
    }

    /// A transfer failed (its bytes are lost): the frame it was part of
    /// is dropped when it ends - at once, as a failed transfer is the end
    /// of what the endpoint was asked for.
    pub fn lost(&mut self) -> Assembled<'_> {
        let had = self.length != 0 || self.too_long || self.broken;
        self.reset();
        if had {
            Assembled::Dropped(Thrown::Broken)
        } else {
            Assembled::More
        }
    }

    /// The next piece.
    pub fn piece(&mut self, data: &[u8]) -> Assembled<'_> {
        if data.len() > PIECE {
            self.broken = true;
        } else if !self.too_long && !self.broken {
            if self.length + data.len() > FRAME_MAX {
                self.too_long = true;
            } else {
                self.frame[self.length..self.length + data.len()].copy_from_slice(data);
                self.length += data.len();
            }
        }
        if data.len() == PIECE {
            return Assembled::More;
        }
        // The frame has ended.
        let (length, too_long, broken) = (self.length, self.too_long, self.broken);
        self.reset();
        if broken {
            Assembled::Dropped(Thrown::Broken)
        } else if too_long {
            Assembled::Dropped(Thrown::TooLong)
        } else if length == 0 {
            // A zero-length packet after a frame that ended on a piece's
            // edge is not one on its own: nothing.
            Assembled::More
        } else if length < FRAME_MIN {
            Assembled::Dropped(Thrown::TooShort)
        } else {
            Assembled::Frame(&self.frame[..length])
        }
    }

    fn reset(&mut self) {
        self.length = 0;
        self.too_long = false;
        self.broken = false;
    }
}

// NCM (usbnet-2).

/// NCM's requests (NCM10 6.2): the NTB parameters asked for, the block
/// format (16-bit) and the largest block the host takes set.
pub const GET_NTB_PARAMETERS: u8 = 0x80;
pub const SET_NTB_FORMAT: u8 = 0x84;
pub const SET_NTB_INPUT_SIZE: u8 = 0x86;
/// GET_NTB_PARAMETERS' answer: 28 bytes (NCM10 table 6-3).
pub const NTB_PARAMETERS_LENGTH: u16 = 0x1C;
/// bmNetworkCapabilities' bit 5: SET_NTB_INPUT_SIZE takes 8 bytes (the
/// size, the most datagrams, two reserved), not 4.
const CAPABLE_LONG_INPUT_SIZE: u8 = 1 << 5;

/// The largest block taken in: this driver's buffer. NCM says a device
/// must take at least 2048 for it (NCM10 6.2.1); a device whose own
/// largest IN block is less is refused.
pub const NTB_IN_MAX: usize = 8 << 10;
pub const NTB_IN_MIN: usize = 2048;
/// The largest block sent: one frame, laid out as the device asks
/// (`NtbLayout::of`), with the most padding the alignments taken here
/// can ask for - at most 256 each, so 12 + 244 + 16 + 255 + FRAME_MAX.
pub const NTB_OUT_MAX: usize = 2048;
/// The most an alignment or divisor of the device's is taken up to; past
/// it, or not a power of two, NCM's smallest (4) is used, as Linux does
/// (a device whose layout is odd still gets blocks it can read: the
/// smallest is what NCM says every device takes).
const ALIGNMENT_MAX: u16 = 256;
const ALIGNMENT_MIN: u16 = 4;

/// The NTB16 header and datagram pointer table (NCM10 3.2.1, 3.3.1).
const NTH16_SIGNATURE: u32 = u32::from_le_bytes(*b"NCMH");
const NDP16_SIGNATURE: u32 = u32::from_le_bytes(*b"NCM0");
const NTH16_LENGTH: usize = 12;
const NDP16_HEADER: usize = 8;
/// An NDP16 with one frame: its header, the frame's entry, the (0, 0).
const NDP16_ONE: usize = NDP16_HEADER + 2 * 4;
/// The most frames taken from one block, and the most tables walked:
/// past either, the block is not one this driver takes. (A block of
/// NTB_IN_MAX bytes holds at most 8192 / 14 frames of the shortest; 64
/// is many more than a device packs, and bounds the work a block makes.)
pub const DATAGRAMS_MAX: usize = 64;
const NDPS_MAX: usize = 8;

/// How the blocks go, agreed with an NCM adapter: the largest block
/// either way, and where a frame sent goes in its block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NtbLayout {
    /// The largest block it sends (as set), and takes.
    pub in_max: u16,
    pub out_max: u16,
    /// A frame sent starts at an offset that is `remainder` more than a
    /// multiple of `divisor`; a table, at a multiple of `alignment`.
    pub divisor: u16,
    pub remainder: u16,
    pub alignment: u16,
}

impl NtbLayout {
    /// The layout, if it is one this driver makes (or was given one it
    /// did not make: the class protocol's decoding asks this too).
    pub fn checked(self) -> Option<NtbLayout> {
        let power = |v: u16| (ALIGNMENT_MIN..=ALIGNMENT_MAX).contains(&v) && v.is_power_of_two();
        let ok = (NTB_IN_MIN..=NTB_IN_MAX).contains(&usize::from(self.in_max))
            && power(self.divisor)
            && self.remainder < self.divisor
            && power(self.alignment)
            && usize::from(self.out_max) <= NTB_OUT_MAX
            && self.places(FRAME_MAX).2 <= usize::from(self.out_max);
        ok.then_some(self)
    }

    /// Where a frame of `length` goes: the table's offset, the frame's,
    /// and the block's length.
    fn places(&self, length: usize) -> (usize, usize, usize) {
        let alignment = usize::from(self.alignment);
        let divisor = usize::from(self.divisor);
        let table = NTH16_LENGTH.next_multiple_of(alignment);
        let after = table + NDP16_ONE;
        // The first offset at or after the table that is `remainder`
        // past a multiple of `divisor`.
        let base = after - after % divisor + usize::from(self.remainder);
        let frame = if base >= after { base } else { base + divisor };
        (table, frame, frame + length)
    }
}

/// What an NCM adapter's NTB parameters set up: the layout, and the
/// requests to send before its data interface is turned on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NtbSetup {
    pub layout: NtbLayout,
    /// SET_NTB_FORMAT(16-bit), for a device that offers 32-bit blocks too
    /// (one that offers only 16-bit ones is in it already).
    pub set_format: bool,
    /// SET_NTB_INPUT_SIZE's data, and its length (4 or 8 bytes), if the
    /// device's largest block is more than this driver takes.
    pub input_size: Option<([u8; 8], u16)>,
}

/// GET_NTB_PARAMETERS' answer, `bytes`, from an adapter whose NCM
/// descriptor says `capabilities`: the layout this driver will use, or
/// why the adapter is refused. Every field is the device's, and checked:
///
///   - the answer is exactly 28 bytes and says so (wLength);
///   - 16-bit blocks are offered;
///   - its largest IN block is at least NCM's 2048 (taken: up to
///     NTB_IN_MAX, and the device told if less than its own);
///   - its largest OUT block holds a full frame as laid out;
///   - the alignments: powers of two from 4 to 256, else 4, and the
///     remainder less than the divisor, else 0 (both as Linux does: they
///     say only how the host lays out what it sends).
pub fn ntb_parameters(bytes: &[u8], capabilities: u8) -> Result<NtbSetup, Refusal> {
    let length = usize::from(NTB_PARAMETERS_LENGTH);
    let b = bytes.get(..length).ok_or(Refusal::Ntb("its NTB parameters are cut short"))?;
    let u16_at = |at: usize| u16::from_le_bytes([b[at], b[at + 1]]);
    let u32_at = |at: usize| u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
    if usize::from(u16_at(0)) != length {
        return Err(Refusal::Ntb("its NTB parameters are not 28 bytes long"));
    }
    let formats = u16_at(2);
    if formats & 1 == 0 {
        return Err(Refusal::Ntb("it does not offer 16-bit NTBs"));
    }
    let device_in = u32_at(4);
    if (device_in as usize) < NTB_IN_MIN {
        return Err(Refusal::Ntb("its largest NTB in is under NCM's 2048 bytes"));
    }
    let in_max = (device_in as usize).min(NTB_IN_MAX) as u16;
    let device_out = u32_at(16);
    let fit = |v: u16| if (ALIGNMENT_MIN..=ALIGNMENT_MAX).contains(&v) && v.is_power_of_two() { v } else { ALIGNMENT_MIN };
    let divisor = fit(u16_at(20));
    let remainder = if u16_at(22) < divisor { u16_at(22) } else { 0 };
    let alignment = fit(u16_at(24));
    let out_max = (device_out as usize).min(NTB_OUT_MAX) as u16;
    let layout = NtbLayout { in_max, out_max, divisor, remainder, alignment };
    let layout = layout.checked().ok_or(Refusal::Ntb("its largest NTB out cannot hold a full frame"))?;
    let input_size = ((in_max as u32) < device_in).then(|| {
        let mut data = [0u8; 8];
        data[..4].copy_from_slice(&u32::from(in_max).to_le_bytes());
        // The 8-byte form: the most datagrams, 0 (no limit of the
        // host's: DATAGRAMS_MAX is checked here, a block at a time).
        (data, if capabilities & CAPABLE_LONG_INPUT_SIZE != 0 { 8 } else { 4 })
    });
    Ok(NtbSetup { layout, set_format: formats & 2 != 0, input_size })
}

/// Why a block was dropped (counted, for the log).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Malformed {
    /// Shorter than its header, or than its wBlockLength says.
    Short,
    /// Not "NCMH" with a 12-byte header (a 32-bit block, never asked for,
    /// is one).
    Header,
    /// wBlockLength under the header's 12 bytes.
    BlockLength,
    /// No table, or a table's offset not 4-aligned, inside the header,
    /// or with its header past the block.
    TableIndex,
    /// Not "NCM0": "NCM1" has CRCs, never asked for.
    TableSignature,
    /// A table's wLength under 16, not a multiple of 4, or past the block.
    TableLength,
    /// The same table twice, or more than NDPS_MAX of them, or two that
    /// overlap.
    Tables,
    /// A table with no (0, 0) at its end.
    NoEnd,
    /// An entry with one of its offset and length 0.
    HalfEntry,
    /// A frame starting inside the header or any table, or running past
    /// the block.
    FrameOutside,
    /// A frame shorter than FRAME_MIN or longer than FRAME_MAX.
    FrameLength,
    /// More than DATAGRAMS_MAX frames.
    TooManyFrames,
}

/// A block checked: its sequence number, and where its frames are (each
/// inside the block, FRAME_MIN to FRAME_MAX bytes, in the tables' order).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ntb16 {
    pub sequence: u16,
    count: usize,
    frames: [(u16, u16); DATAGRAMS_MAX],
}

impl Ntb16 {
    pub fn len(&self) -> usize {
        self.count
    }
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
    /// Frame `n` of the block `block` it was checked from.
    pub fn frame<'a>(&self, block: &'a [u8], n: usize) -> Option<&'a [u8]> {
        let (at, length) = *self.frames[..self.count].get(n)?;
        block.get(usize::from(at)..usize::from(at) + usize::from(length))
    }
}

/// The 16-bit block `block` (NCM10 3.2.1, 3.3.1), every offset and length
/// in it checked before any is used; Err - the block dropped whole - if
/// anything is wrong. Bytes after wBlockLength are not looked at.
pub fn ntb16(block: &[u8]) -> Result<Ntb16, Malformed> {
    let u16_at = |at: usize| block.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32_at = |at: usize| block.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if block.len() < NTH16_LENGTH {
        return Err(Malformed::Short);
    }
    if u32_at(0) != Some(NTH16_SIGNATURE) || u16_at(4) != Some(NTH16_LENGTH as u16) {
        return Err(Malformed::Header);
    }
    let sequence = u16_at(6).ok_or(Malformed::Short)?;
    let length = usize::from(u16_at(8).ok_or(Malformed::Short)?);
    if length < NTH16_LENGTH {
        return Err(Malformed::BlockLength);
    }
    let block = block.get(..length).ok_or(Malformed::Short)?;
    let u16_at = |at: usize| block.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32_at = |at: usize| block.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));

    let mut ntb = Ntb16 { sequence, count: 0, frames: [(0, 0); DATAGRAMS_MAX] };
    // The tables' (offset, length), to check no frame starts in one.
    let mut tables = [(0usize, 0usize); NDPS_MAX];
    let mut table_count = 0;
    let mut index = usize::from(u16_at(10).ok_or(Malformed::Short)?);
    if index == 0 {
        return Err(Malformed::TableIndex);
    }
    while index != 0 {
        if index % 4 != 0 || index < NTH16_LENGTH || index + NDP16_HEADER > length {
            return Err(Malformed::TableIndex);
        }
        if table_count == NDPS_MAX || tables[..table_count].iter().any(|&(at, _)| at == index) {
            return Err(Malformed::Tables);
        }
        if u32_at(index) != Some(NDP16_SIGNATURE) {
            return Err(Malformed::TableSignature);
        }
        let table_length = usize::from(u16_at(index + 4).ok_or(Malformed::Short)?);
        if table_length < NDP16_ONE || table_length % 4 != 0 || index + table_length > length {
            return Err(Malformed::TableLength);
        }
        if tables[..table_count].iter().any(|&(at, n)| index < at + n && at < index + table_length) {
            return Err(Malformed::Tables);
        }
        tables[table_count] = (index, table_length);
        table_count += 1;
        let next = usize::from(u16_at(index + 6).ok_or(Malformed::Short)?);
        let mut ended = false;
        for entry in (index + NDP16_HEADER..index + table_length).step_by(4) {
            let at = usize::from(u16_at(entry).ok_or(Malformed::Short)?);
            let n = usize::from(u16_at(entry + 2).ok_or(Malformed::Short)?);
            match (at, n) {
                (0, 0) => {
                    ended = true;
                    break;
                }
                (0, _) | (_, 0) => return Err(Malformed::HalfEntry),
                _ => {}
            }
            if !(FRAME_MIN..=FRAME_MAX).contains(&n) {
                return Err(Malformed::FrameLength);
            }
            if at < NTH16_LENGTH || at + n > length {
                return Err(Malformed::FrameOutside);
            }
            if ntb.count == DATAGRAMS_MAX {
                return Err(Malformed::TooManyFrames);
            }
            ntb.frames[ntb.count] = (at as u16, n as u16);
            ntb.count += 1;
        }
        if !ended {
            return Err(Malformed::NoEnd);
        }
        index = next;
    }
    // No frame may start in a table (one that overlaps a table's end is
    // a device's mistake too; one starting in it would read the table).
    for &(at, n) in &ntb.frames[..ntb.count] {
        let (at, end) = (usize::from(at), usize::from(at) + usize::from(n));
        if tables[..table_count].iter().any(|&(t, tn)| at < t + tn && t < end) {
            return Err(Malformed::FrameOutside);
        }
    }
    Ok(ntb)
}

/// The block that sends `frame` (FRAME_MIN to FRAME_MAX bytes), laid out
/// as `layout` says: the header, the table at `alignment`, the frame at
/// `divisor` plus `remainder`; zeros between. Its length, or None if the
/// frame is not one, or the block would pass `out_max`.
pub fn ntb16_out(frame: &[u8], layout: &NtbLayout, sequence: u16, out: &mut [u8; NTB_OUT_MAX]) -> Option<usize> {
    if !(FRAME_MIN..=FRAME_MAX).contains(&frame.len()) {
        return None;
    }
    let (table, at, length) = layout.places(frame.len());
    if length > usize::from(layout.out_max) || length > NTB_OUT_MAX {
        return None;
    }
    out[..length].fill(0);
    out[0..4].copy_from_slice(&NTH16_SIGNATURE.to_le_bytes());
    out[4..6].copy_from_slice(&(NTH16_LENGTH as u16).to_le_bytes());
    out[6..8].copy_from_slice(&sequence.to_le_bytes());
    out[8..10].copy_from_slice(&(length as u16).to_le_bytes());
    out[10..12].copy_from_slice(&(table as u16).to_le_bytes());
    out[table..table + 4].copy_from_slice(&NDP16_SIGNATURE.to_le_bytes());
    out[table + 4..table + 6].copy_from_slice(&(NDP16_ONE as u16).to_le_bytes());
    // wNextNdpIndex 0; the frame's entry; the (0, 0) the fill left.
    out[table + 8..table + 10].copy_from_slice(&(at as u16).to_le_bytes());
    out[table + 10..table + 12].copy_from_slice(&(frame.len() as u16).to_le_bytes());
    out[at..length].copy_from_slice(frame);
    Some(length)
}

/// Whether a block of `length` bytes sent in packets of `packet` is
/// followed by a zero-length packet: when it fills its last packet and is
/// shorter than the largest block the device takes (NCM10 3.8.2: a block
/// of exactly that size ends by its size).
pub fn ntb_zero_length_after(length: usize, packet: u16, out_max: u16) -> bool {
    zero_length_after(length, packet) && length < usize::from(out_max)
}

/// What one piece of a block made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gathered<'a> {
    More,
    /// A whole block, as long as it came (not checked yet: `ntb16`).
    Block(&'a [u8]),
    /// A block thrown away: longer than the largest set, or broken by a
    /// failed transfer.
    Dropped(Thrown),
}

/// Puts blocks back together from the pieces their bulk IN transfers
/// brought, as `Assembler` does frames: a piece shorter than PIECE ends
/// a block - and so does reaching `in_max`, the largest set, which a
/// device sends with no short packet after it (NCM10 3.8.2). Never
/// written past its buffer.
pub struct Gatherer {
    block: [u8; NTB_IN_MAX],
    length: usize,
    limit: usize,
    too_long: bool,
    broken: bool,
}

impl Gatherer {
    /// For blocks of at most `in_max` bytes (at most NTB_IN_MAX).
    pub const fn new(in_max: u16) -> Gatherer {
        let limit = if (in_max as usize) < NTB_IN_MAX { in_max as usize } else { NTB_IN_MAX };
        Gatherer { block: [0; NTB_IN_MAX], length: 0, limit, too_long: false, broken: false }
    }

    /// A transfer failed: the block it was part of is dropped.
    pub fn lost(&mut self) -> Gathered<'_> {
        let had = self.length != 0 || self.too_long || self.broken;
        self.reset();
        if had {
            Gathered::Dropped(Thrown::Broken)
        } else {
            Gathered::More
        }
    }

    /// The next piece.
    pub fn piece(&mut self, data: &[u8]) -> Gathered<'_> {
        if data.len() > PIECE {
            self.broken = true;
        } else if !self.too_long && !self.broken {
            if self.length + data.len() > self.limit {
                self.too_long = true;
            } else {
                self.block[self.length..self.length + data.len()].copy_from_slice(data);
                self.length += data.len();
            }
        }
        let full = !self.too_long && !self.broken && self.length == self.limit;
        if data.len() == PIECE && !full {
            return Gathered::More;
        }
        let (length, too_long, broken) = (self.length, self.too_long, self.broken);
        self.reset();
        if broken {
            Gathered::Dropped(Thrown::Broken)
        } else if too_long {
            Gathered::Dropped(Thrown::TooLong)
        } else if length == 0 {
            Gathered::More
        } else {
            Gathered::Block(&self.block[..length])
        }
    }

    fn reset(&mut self) {
        self.length = 0;
        self.too_long = false;
        self.broken = false;
    }
}
