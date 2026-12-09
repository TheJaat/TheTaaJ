//! L2CAP, the Logical Link Control and Adaptation Protocol (Core,
//! volume 3, part A): the layer above HCI's ACL data. Every protocol a
//! keyboard, mouse or headset speaks - HID's control and interrupt
//! channels, SDP, RFCOMM, AVDTP for audio, and on LE the attribute
//! protocol - is an L2CAP channel.
//!
//! The basics, host-tested:
//!   - a frame (B-frame): its length, its channel ID (CID), the payload;
//!   - frames cut into ACL packets no longer than the controller's
//!     buffers, and put together again from them (the first packet's
//!     boundary flag 2, the rest 1);
//!   - the signalling channel (CID 1 on classic links): connection,
//!     configuration (the MTU), disconnection, echo, information
//!     requests, and command reject;
//!   - `Signaller`: the answers a host owes the other side - echo,
//!     information (no extended features), and "no" to a connection to
//!     a protocol nobody here serves.
//!
//! Not yet: the channels' own state machines (configured both ways, then
//! open), LE's credit-based channels, the enhanced modes.

use crate::{acl_header, acl_parse};

/// Channel IDs: classic signalling, LE's attribute protocol and
/// signalling; dynamic channels from 0x40.
pub const CID_SIGNALLING: u16 = 0x0001;
pub const CID_ATT: u16 = 0x0004;
pub const CID_LE_SIGNALLING: u16 = 0x0005;
pub const CID_DYNAMIC: u16 = 0x0040;

/// Protocol/service multiplexers: what a connection asks for.
pub const PSM_SDP: u16 = 0x0001;
pub const PSM_RFCOMM: u16 = 0x0003;
pub const PSM_HID_CONTROL: u16 = 0x0011;
pub const PSM_HID_INTERRUPT: u16 = 0x0013;
pub const PSM_AVDTP: u16 = 0x0019;

/// The default MTU on classic channels: 672 bytes.
pub const MTU_DEFAULT: u16 = 672;

/// Signalling command codes.
pub mod code {
    pub const COMMAND_REJECT: u8 = 0x01;
    pub const CONNECTION_REQUEST: u8 = 0x02;
    pub const CONNECTION_RESPONSE: u8 = 0x03;
    pub const CONFIGURATION_REQUEST: u8 = 0x04;
    pub const CONFIGURATION_RESPONSE: u8 = 0x05;
    pub const DISCONNECTION_REQUEST: u8 = 0x06;
    pub const DISCONNECTION_RESPONSE: u8 = 0x07;
    pub const ECHO_REQUEST: u8 = 0x08;
    pub const ECHO_RESPONSE: u8 = 0x09;
    pub const INFORMATION_REQUEST: u8 = 0x0A;
    pub const INFORMATION_RESPONSE: u8 = 0x0B;
}

/// A connection response's results.
pub const RESULT_SUCCESS: u16 = 0x0000;
pub const RESULT_PSM_NOT_SUPPORTED: u16 = 0x0002;

/// A frame's header: the payload's length, the channel.
pub fn header(length: u16, cid: u16) -> [u8; 4] {
    let [a, b] = length.to_le_bytes();
    let [c, d] = cid.to_le_bytes();
    [a, b, c, d]
}

/// A frame read: its channel and payload (None if it is not whole).
pub fn parse(frame: &[u8]) -> Option<(u16, &[u8])> {
    let length = u16::from_le_bytes([*frame.first()?, *frame.get(1)?]) as usize;
    let cid = u16::from_le_bytes([*frame.get(2)?, *frame.get(3)?]);
    Some((cid, frame.get(4..4 + length)?))
}

/// The ACL packets a frame goes in, for connection `handle`, each at most
/// `acl_length` bytes of data (Read Buffer Size's answer): calls `send`
/// with each packet, header and all.
pub fn fragment(handle: u16, frame: &[u8], acl_length: usize, mut send: impl FnMut(&[u8])) {
    assert!(acl_length > 0);
    let mut packet = [0u8; 4 + 1024];
    let acl_length = acl_length.min(1024);
    for (n, piece) in frame.chunks(acl_length).enumerate() {
        // The first packet of a frame "may be flushed" (2), the rest
        // continue it (1).
        let boundary = if n == 0 { 2 } else { 1 };
        packet[..4].copy_from_slice(&acl_header(handle, boundary, piece.len() as u16));
        packet[4..4 + piece.len()].copy_from_slice(piece);
        send(&packet[..4 + piece.len()]);
    }
}

/// A frame put together from ACL packets, per connection (one at a
/// time here: a host has a handful of links).
pub struct Reassembler {
    handle: u16,
    bytes: [u8; 4 + 1024],
    have: usize,
    /// The frame's whole length, once its header has come.
    whole: usize,
    /// Frames dropped: too long, or a continuation with no start.
    pub dropped: u32,
}

impl Default for Reassembler {
    fn default() -> Self {
        Self::new()
    }
}

/// The longest frame put together: 1024 bytes of payload - more than the
/// default MTU, as much as HID and the signalling need.
pub const FRAME_MAX: usize = 1024;

impl Reassembler {
    pub const fn new() -> Reassembler {
        Reassembler { handle: 0, bytes: [0; 4 + FRAME_MAX], have: 0, whole: 0, dropped: 0 }
    }

    /// Takes one ACL packet; returns the connection and the whole frame
    /// when this packet completes one.
    pub fn push(&mut self, packet: &[u8]) -> Option<(u16, &[u8])> {
        let (handle, boundary, data) = acl_parse(packet)?;
        match boundary {
            // A start: whatever was being put together is lost.
            0 | 2 => {
                if self.have > 0 {
                    self.dropped += 1;
                }
                self.handle = handle;
                self.have = 0;
                self.whole = 0;
            }
            // A continuation of nothing, or of another link's frame.
            _ if self.have == 0 || handle != self.handle => {
                self.dropped += 1;
                return None;
            }
            _ => {}
        }
        if self.have + data.len() > self.bytes.len() {
            self.dropped += 1;
            self.have = 0;
            return None;
        }
        self.bytes[self.have..self.have + data.len()].copy_from_slice(data);
        self.have += data.len();
        if self.whole == 0 && self.have >= 2 {
            self.whole = 4 + u16::from_le_bytes([self.bytes[0], self.bytes[1]]) as usize;
            if self.whole > self.bytes.len() {
                self.dropped += 1;
                self.have = 0;
                return None;
            }
        }
        if self.whole > 0 && self.have >= self.whole {
            let length = self.whole;
            self.have = 0;
            self.whole = 0;
            return Some((self.handle, &self.bytes[..length]));
        }
        None
    }
}

/// A signalling command: code, identifier (matches an answer to its
/// request), its data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Signal<'a> {
    pub code: u8,
    pub identifier: u8,
    pub data: &'a [u8],
}

impl<'a> Signal<'a> {
    /// The commands in a signalling frame's payload (there may be
    /// several): calls `each` with each, stops at one cut short.
    pub fn each(payload: &'a [u8], mut each: impl FnMut(Signal<'a>)) {
        let mut rest = payload;
        while rest.len() >= 4 {
            let length = u16::from_le_bytes([rest[2], rest[3]]) as usize;
            let Some(data) = rest.get(4..4 + length) else { return };
            each(Signal { code: rest[0], identifier: rest[1], data });
            rest = &rest[4 + length..];
        }
    }

    /// The command's bytes (code, identifier, length, data) into `out`:
    /// how many.
    pub fn write(code: u8, identifier: u8, data: &[u8], out: &mut [u8]) -> usize {
        out[0] = code;
        out[1] = identifier;
        out[2..4].copy_from_slice(&(data.len() as u16).to_le_bytes());
        out[4..4 + data.len()].copy_from_slice(data);
        4 + data.len()
    }
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*data.get(at)?, *data.get(at + 1)?]))
}

/// A connection request's data: the PSM asked for, the asker's CID.
pub fn connection_request(psm: u16, source: u16) -> [u8; 4] {
    let [a, b] = psm.to_le_bytes();
    let [c, d] = source.to_le_bytes();
    [a, b, c, d]
}

/// A configuration request's data asking for an MTU: the other side's
/// CID, no flags, the MTU option (type 1, length 2).
pub fn configure_mtu(destination: u16, mtu: u16) -> [u8; 8] {
    let [a, b] = destination.to_le_bytes();
    let [m, n] = mtu.to_le_bytes();
    [a, b, 0, 0, 1, 2, m, n]
}

/// The MTU option in a configuration request's data, if it has one.
pub fn mtu_of(configuration: &[u8]) -> Option<u16> {
    let mut at = 4;
    while at + 2 <= configuration.len() {
        let (kind, length) = (configuration[at] & 0x7F, configuration[at + 1] as usize);
        if kind == 1 && length == 2 {
            return u16_at(configuration, at + 2);
        }
        at += 2 + length;
    }
    None
}

/// The answers a host owes on the signalling channel, before it serves
/// any protocol: echo, information, and "not supported" to every
/// connection asked for - and a reject for what it does not know.
#[derive(Default)]
pub struct Signaller {
    /// Connections refused, for the log.
    pub refused: u32,
}

impl Signaller {
    /// The answer to a signalling frame's payload, into `out`: its
    /// length (0: nothing to answer). Answers go on the same channel.
    pub fn answer(&mut self, payload: &[u8], out: &mut [u8; 256]) -> usize {
        let mut at = 0;
        Signal::each(payload, |signal| {
            if at + 4 + 64 > out.len() {
                return;
            }
            let space = &mut out[at..];
            at += match signal.code {
                code::ECHO_REQUEST => {
                    let data = &signal.data[..signal.data.len().min(60)];
                    Signal::write(code::ECHO_RESPONSE, signal.identifier, data, space)
                }
                code::INFORMATION_REQUEST => {
                    let kind = u16_at(signal.data, 0).unwrap_or(0);
                    let [a, b] = kind.to_le_bytes();
                    match kind {
                        // Connectionless MTU: the default.
                        1 => Signal::write(code::INFORMATION_RESPONSE, signal.identifier, &[a, b, 0, 0, 0xA0, 0x02], space),
                        // Extended features, fixed channels: none past
                        // signalling.
                        2 => Signal::write(code::INFORMATION_RESPONSE, signal.identifier, &[a, b, 0, 0, 0, 0, 0, 0], space),
                        3 => Signal::write(code::INFORMATION_RESPONSE, signal.identifier, &[a, b, 0, 0, 0x02, 0, 0, 0, 0, 0, 0, 0], space),
                        // Not supported (result 1).
                        _ => Signal::write(code::INFORMATION_RESPONSE, signal.identifier, &[a, b, 1, 0], space),
                    }
                }
                code::CONNECTION_REQUEST => {
                    self.refused += 1;
                    let source = u16_at(signal.data, 2).unwrap_or(0).to_le_bytes();
                    let result = RESULT_PSM_NOT_SUPPORTED.to_le_bytes();
                    Signal::write(code::CONNECTION_RESPONSE, signal.identifier, &[0, 0, source[0], source[1], result[0], result[1], 0, 0], space)
                }
                // A channel never made here: "invalid CID" (reason 2),
                // with the two CIDs the request named.
                code::CONFIGURATION_REQUEST | code::DISCONNECTION_REQUEST => {
                    let local = u16_at(signal.data, 0).unwrap_or(0).to_le_bytes();
                    let remote = if signal.code == code::DISCONNECTION_REQUEST { u16_at(signal.data, 2).unwrap_or(0) } else { 0 }.to_le_bytes();
                    Signal::write(code::COMMAND_REJECT, signal.identifier, &[2, 0, local[0], local[1], remote[0], remote[1]], space)
                }
                // Answers to requests of ours: nothing to say.
                code::COMMAND_REJECT
                | code::CONNECTION_RESPONSE
                | code::CONFIGURATION_RESPONSE
                | code::DISCONNECTION_RESPONSE
                | code::ECHO_RESPONSE
                | code::INFORMATION_RESPONSE => 0,
                // Not understood: reason 0.
                _ => Signal::write(code::COMMAND_REJECT, signal.identifier, &[0, 0], space),
            };
        });
        at
    }
}
