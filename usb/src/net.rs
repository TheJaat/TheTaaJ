//! USB network adapters: CDC-ECM, the Ethernet Control Model (usbnet-1).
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

use crate::descriptor::{CONFIGURATION, ENDPOINT, INTERFACE};

/// The communications class, and ECM's subclass of it.
pub const CLASS_CDC: u8 = 0x02;
pub const SUBCLASS_ECM: u8 = 0x06;
/// The data class: the interface the frames go over.
pub const CLASS_CDC_DATA: u8 = 0x0A;
/// A class-specific interface descriptor, and the two kinds read here.
const CS_INTERFACE: u8 = 0x24;
const UNION: u8 = 0x06;
const ETHERNET_NETWORKING: u8 = 0x0F;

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

/// An ECM adapter found in a configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ecm {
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
}

impl Refusal {
    pub fn describe(self) -> &'static str {
        match self {
            Refusal::NoUnion => "no union descriptor naming its data interface",
            Refusal::NoEthernetDescriptor => "no Ethernet networking descriptor with an address",
            Refusal::NoBulkEndpoints => "its data interface has no setting with bulk IN and OUT",
            Refusal::SegmentTooSmall(_) => "it says its frames are shorter than Ethernet's",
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

/// The ECM adapter in a configuration, read from its bytes; None if none
/// is there at all, Err if one is there but not usable. Every length is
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

    let mut control: Option<u8> = None; // the first ECM control interface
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
                let (number, alternate, class, subclass) = (d[2], d[3], d[5], d[6]);
                in_control = false;
                current = None;
                if class == CLASS_CDC && subclass == SUBCLASS_ECM && alternate == 0 && control.is_none() {
                    control = Some(number);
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
    let Some((address_string, max_segment)) = ethernet.filter(|&(string, _)| string != 0) else {
        return Some(Err(Refusal::NoEthernetDescriptor));
    };
    let _ = master;
    let found = settings.iter().flatten().find(|s| s.number == data && s.data_class && s.alternate != 0 && s.bulk_in.is_some() && s.bulk_out.is_some());
    let Some(setting) = found else {
        return Some(Err(Refusal::NoBulkEndpoints));
    };
    if usize::from(max_segment) < FRAME_MAX {
        return Some(Err(Refusal::SegmentTooSmall(max_segment)));
    }
    Some(Ok(Ecm {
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
