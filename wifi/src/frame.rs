//! The 802.11 MAC header (802.11-2020 9.2), and the bodies of the
//! management frames a station reads and sends to join a network.

use crate::element::Elements;
use crate::{mac, take, u16_le, Error, Mac};
use alloc::vec::Vec;

/// The frame's type (Frame Control bits 2-3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Management,
    Control,
    Data,
    Extension,
}

/// Management subtypes.
pub mod subtype {
    pub const ASSOC_REQUEST: u8 = 0;
    pub const ASSOC_RESPONSE: u8 = 1;
    pub const REASSOC_REQUEST: u8 = 2;
    pub const REASSOC_RESPONSE: u8 = 3;
    pub const PROBE_REQUEST: u8 = 4;
    pub const PROBE_RESPONSE: u8 = 5;
    pub const BEACON: u8 = 8;
    pub const DISASSOC: u8 = 10;
    pub const AUTH: u8 = 11;
    pub const DEAUTH: u8 = 12;
    /// Data subtypes: plain data, and QoS data (bit 3 set).
    pub const DATA: u8 = 0;
    pub const QOS_DATA: u8 = 8;
    /// Data subtype 4: Null - no body, sent for its Power Management bit
    /// (k218-wifi-3: a station leaving its channel to scan).
    pub const NULL: u8 = 4;
}

/// Frame Control's flag bits (its second byte).
pub mod flag {
    pub const TO_DS: u8 = 0x01;
    pub const FROM_DS: u8 = 0x02;
    pub const MORE_FRAGMENTS: u8 = 0x04;
    pub const RETRY: u8 = 0x08;
    pub const POWER_MANAGEMENT: u8 = 0x10;
    pub const MORE_DATA: u8 = 0x20;
    pub const PROTECTED: u8 = 0x40;
    /// +HTC: an HT Control field follows (in a QoS or management frame).
    pub const ORDER: u8 = 0x80;
}

/// Frame Control: two bytes, the first type and subtype, the second
/// the flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameControl(pub [u8; 2]);

impl FrameControl {
    pub fn new(kind: Kind, subtype: u8, flags: u8) -> FrameControl {
        let kind = match kind {
            Kind::Management => 0,
            Kind::Control => 1,
            Kind::Data => 2,
            Kind::Extension => 3,
        };
        FrameControl([(kind << 2) | ((subtype & 0x0f) << 4), flags])
    }

    /// The protocol version: 0 is the only one.
    pub fn version(self) -> u8 {
        self.0[0] & 0x03
    }

    pub fn kind(self) -> Kind {
        match (self.0[0] >> 2) & 0x03 {
            0 => Kind::Management,
            1 => Kind::Control,
            2 => Kind::Data,
            _ => Kind::Extension,
        }
    }

    pub fn subtype(self) -> u8 {
        self.0[0] >> 4
    }

    pub fn flags(self) -> u8 {
        self.0[1]
    }

    pub fn has(self, flag: u8) -> bool {
        self.0[1] & flag != 0
    }

    /// A QoS data frame: a QoS Control field follows the addresses.
    pub fn is_qos_data(self) -> bool {
        self.kind() == Kind::Data && self.subtype() & 0x08 != 0
    }
}

/// A MAC header, read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub control: FrameControl,
    pub duration: u16,
    /// Address 1 (the receiver), 2 (the transmitter) and 3.
    pub addr1: Mac,
    pub addr2: Mac,
    pub addr3: Mac,
    /// Sequence Control: the fragment number (low 4 bits) and sequence
    /// number.
    pub sequence: u16,
    /// Address 4: only between two access points (To DS and From DS).
    pub addr4: Option<Mac>,
    /// QoS Control: QoS data frames only.
    pub qos: Option<u16>,
    /// HT Control (+HTC): the Order flag in a QoS or management frame.
    pub ht: Option<[u8; 4]>,
    /// The header's length: where the body starts.
    pub length: usize,
}

impl Header {
    /// Reads the header at the start of `frame` (management and data
    /// frames; control frames have shorter headers and are the card's).
    pub fn parse(frame: &[u8]) -> Result<Header, Error> {
        let control = FrameControl(take(frame, 0, 2)?.try_into().map_err(|_| Error::Truncated)?);
        if control.version() != 0 {
            return Err(Error::Unsupported);
        }
        if !matches!(control.kind(), Kind::Management | Kind::Data) {
            return Err(Error::Unsupported);
        }
        let mut at = 24;
        let addr4 = if control.kind() == Kind::Data && control.has(flag::TO_DS) && control.has(flag::FROM_DS) {
            at += 6;
            Some(mac(frame, 24)?)
        } else {
            None
        };
        let qos = if control.is_qos_data() {
            let qos = u16_le(frame, at)?;
            at += 2;
            Some(qos)
        } else {
            None
        };
        let ht = if control.has(flag::ORDER) && (control.is_qos_data() || control.kind() == Kind::Management) {
            let ht = take(frame, at, 4)?.try_into().map_err(|_| Error::Truncated)?;
            at += 4;
            Some(ht)
        } else {
            None
        };
        take(frame, 0, at)?;
        Ok(Header {
            control,
            duration: u16_le(frame, 2)?,
            addr1: mac(frame, 4)?,
            addr2: mac(frame, 10)?,
            addr3: mac(frame, 16)?,
            sequence: u16_le(frame, 22)?,
            addr4,
            qos,
            ht,
            length: at,
        })
    }

    /// The header's bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.length);
        out.extend_from_slice(&self.control.0);
        out.extend_from_slice(&self.duration.to_le_bytes());
        out.extend_from_slice(&self.addr1);
        out.extend_from_slice(&self.addr2);
        out.extend_from_slice(&self.addr3);
        out.extend_from_slice(&self.sequence.to_le_bytes());
        if let Some(addr4) = self.addr4 {
            out.extend_from_slice(&addr4);
        }
        if let Some(qos) = self.qos {
            out.extend_from_slice(&qos.to_le_bytes());
        }
        if let Some(ht) = self.ht {
            out.extend_from_slice(&ht);
        }
        out
    }

    /// The traffic identifier (QoS Control's low 4 bits), 0 without QoS.
    pub fn tid(&self) -> u8 {
        self.qos.map_or(0, |qos| (qos & 0x0f) as u8)
    }

    /// A header for a management frame from `from` to `to` in the
    /// network `bssid`.
    pub fn management(subtype: u8, to: Mac, from: Mac, bssid: Mac, sequence: u16) -> Header {
        Header {
            control: FrameControl::new(Kind::Management, subtype, 0),
            duration: 0,
            addr1: to,
            addr2: from,
            addr3: bssid,
            sequence: sequence << 4,
            addr4: None,
            qos: None,
            ht: None,
            length: 24,
        }
    }
}

/// A beacon's or probe response's fixed fields, and its elements.
#[derive(Clone, Copy, Debug)]
pub struct Beacon<'a> {
    pub timestamp: u64,
    /// In time units of 1024 microseconds.
    pub interval: u16,
    pub capability: u16,
    pub elements: Elements<'a>,
}

/// Capability Information's bit for a network that needs encryption.
pub const CAPABILITY_PRIVACY: u16 = 0x0010;
/// ... and for an access point's network (not an ad hoc one).
pub const CAPABILITY_ESS: u16 = 0x0001;

impl<'a> Beacon<'a> {
    pub fn parse(body: &'a [u8]) -> Result<Beacon<'a>, Error> {
        let timestamp = u64::from_le_bytes(take(body, 0, 8)?.try_into().map_err(|_| Error::Truncated)?);
        Ok(Beacon { timestamp, interval: u16_le(body, 8)?, capability: u16_le(body, 10)?, elements: Elements::new(&body[12..])? })
    }
}

/// An Authentication frame's fields.
#[derive(Clone, Copy, Debug)]
pub struct Auth<'a> {
    /// 0 open system, 3 SAE.
    pub algorithm: u16,
    pub sequence: u16,
    pub status: u16,
    /// The rest: elements, or SAE's commit and confirm.
    pub rest: &'a [u8],
}

pub const AUTH_OPEN: u16 = 0;
pub const AUTH_SAE: u16 = 3;

impl<'a> Auth<'a> {
    pub fn parse(body: &'a [u8]) -> Result<Auth<'a>, Error> {
        Ok(Auth { algorithm: u16_le(body, 0)?, sequence: u16_le(body, 2)?, status: u16_le(body, 4)?, rest: &body[6..] })
    }
}

/// An Association Response's fields.
#[derive(Clone, Copy, Debug)]
pub struct AssocResponse<'a> {
    pub capability: u16,
    /// 0 is success.
    pub status: u16,
    /// The association ID (its top two bits are set on the air).
    pub aid: u16,
    pub elements: Elements<'a>,
}

impl<'a> AssocResponse<'a> {
    pub fn parse(body: &'a [u8]) -> Result<AssocResponse<'a>, Error> {
        Ok(AssocResponse {
            capability: u16_le(body, 0)?,
            status: u16_le(body, 2)?,
            aid: u16_le(body, 4)? & 0x3fff,
            elements: Elements::new(take(body, 6, body.len().saturating_sub(6))?)?,
        })
    }
}

/// A Deauthentication's or Disassociation's reason code.
pub fn reason(body: &[u8]) -> Result<u16, Error> {
    u16_le(body, 0)
}

/// A probe request for `ssid` (empty: any network), with `rates`.
pub fn probe_request(from: Mac, ssid: &[u8], rates: &[u8], sequence: u16) -> Result<Vec<u8>, Error> {
    let broadcast = [0xff; 6];
    let mut frame = Header::management(subtype::PROBE_REQUEST, broadcast, from, broadcast, sequence).to_bytes();
    crate::element::push(&mut frame, crate::element::SSID, ssid)?;
    crate::element::push(&mut frame, crate::element::RATES, rates)?;
    Ok(frame)
}

/// The first Authentication frame of open-system authentication.
pub fn open_auth_request(from: Mac, bssid: Mac, sequence: u16) -> Vec<u8> {
    let mut frame = Header::management(subtype::AUTH, bssid, from, bssid, sequence).to_bytes();
    frame.extend_from_slice(&AUTH_OPEN.to_le_bytes());
    frame.extend_from_slice(&1u16.to_le_bytes());
    frame.extend_from_slice(&0u16.to_le_bytes());
    frame
}

/// An Association Request to `bssid` for `ssid`: its rates, and the
/// RSN element the station chose (which the 4-way handshake's second
/// message carries again) - none, and no Privacy bit, for an open
/// network (k218-wifi-2).
pub fn assoc_request(from: Mac, bssid: Mac, ssid: &[u8], rates: &[u8], rsn: &[u8], sequence: u16) -> Result<Vec<u8>, Error> {
    let mut frame = Header::management(subtype::ASSOC_REQUEST, bssid, from, bssid, sequence).to_bytes();
    let capability = if rsn.is_empty() { CAPABILITY_ESS } else { CAPABILITY_ESS | CAPABILITY_PRIVACY };
    frame.extend_from_slice(&capability.to_le_bytes());
    // Listen interval: every 10 beacons.
    frame.extend_from_slice(&10u16.to_le_bytes());
    crate::element::push(&mut frame, crate::element::SSID, ssid)?;
    crate::element::push(&mut frame, crate::element::RATES, rates)?;
    frame.extend_from_slice(rsn);
    Ok(frame)
}

/// A Reassociation Request to `bssid` (k218-wifi-3: roaming within one
/// network): an Association Request's fields with the address of the
/// access point the station is leaving after the listen interval.
pub fn reassoc_request(from: Mac, bssid: Mac, current: Mac, ssid: &[u8], rates: &[u8], rsn: &[u8], sequence: u16) -> Result<Vec<u8>, Error> {
    let mut frame = Header::management(subtype::REASSOC_REQUEST, bssid, from, bssid, sequence).to_bytes();
    let capability = if rsn.is_empty() { CAPABILITY_ESS } else { CAPABILITY_ESS | CAPABILITY_PRIVACY };
    frame.extend_from_slice(&capability.to_le_bytes());
    frame.extend_from_slice(&10u16.to_le_bytes());
    frame.extend_from_slice(&current);
    crate::element::push(&mut frame, crate::element::SSID, ssid)?;
    crate::element::push(&mut frame, crate::element::RATES, rates)?;
    frame.extend_from_slice(rsn);
    Ok(frame)
}

/// The elements of an Association Request's body (`reassociation`: a
/// Reassociation Request's, with the current access point's address).
pub fn request_elements(body: &[u8], reassociation: bool) -> Result<Elements<'_>, Error> {
    let at = if reassociation { 10 } else { 4 };
    Elements::new(take(body, at, body.len().saturating_sub(at))?)
}

/// A Null data frame from a station to its access point (k218-wifi-3),
/// its Power Management bit `dozing`: set, the access point keeps the
/// station's frames until one comes with it clear - what a station
/// sends before it leaves its channel to scan, and when it is back.
pub fn null_data(from: Mac, bssid: Mac, dozing: bool, sequence: u16) -> Vec<u8> {
    let flags = flag::TO_DS | if dozing { flag::POWER_MANAGEMENT } else { 0 };
    Header { control: FrameControl::new(Kind::Data, subtype::NULL, flags), sequence: sequence << 4, addr1: bssid, addr3: bssid, ..Header::management(0, bssid, from, bssid, 0) }.to_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hex;

    #[test]
    fn reassociation_and_null_frames() {
        let me = [2, 0, 0, 0, 0, 1];
        let (old, new) = ([2, 0, 0, 0, 0, 0xa0], [2, 0, 0, 0, 0, 0xa4]);
        let frame = reassoc_request(me, new, old, b"net", &[0x82], &[48, 2, 1, 0], 7).unwrap();
        let header = Header::parse(&frame).unwrap();
        assert_eq!((header.control.subtype(), header.addr1, header.addr2, header.sequence >> 4), (subtype::REASSOC_REQUEST, new, me, 7));
        let body = &frame[header.length..];
        assert_eq!(&body[4..10], &old);
        let elements = request_elements(body, true).unwrap();
        assert_eq!((elements.ssid(), elements.rsn_bytes()), (Some(&b"net"[..]), Some(&[48u8, 2, 1, 0][..])));
        // An Association Request's elements start 6 bytes earlier.
        let assoc = assoc_request(me, new, b"net", &[0x82], &[], 1).unwrap();
        assert_eq!(request_elements(&assoc[24..], false).unwrap().ssid(), Some(&b"net"[..]));
        assert_eq!(request_elements(&[0; 5], true).err(), Some(Error::Truncated));
        // Null: to the access point, no body, Power Management as asked.
        let null = null_data(me, new, true, 9);
        let header = Header::parse(&null).unwrap();
        assert_eq!((header.control.kind(), header.control.subtype(), header.length, null.len()), (Kind::Data, subtype::NULL, 24, 24));
        assert!(header.control.has(flag::TO_DS) && header.control.has(flag::POWER_MANAGEMENT) && !header.control.has(flag::FROM_DS));
        assert_eq!((header.addr1, header.addr2, header.addr3), (new, me, new));
        assert!(!Header::parse(&null_data(me, new, false, 10)).unwrap().control.has(flag::POWER_MANAGEMENT));
    }

    #[test]
    fn headers_of_every_shape_are_read_and_written_back() {
        // A QoS data frame from a station to its access point, protected.
        let frame = hex("8841 2c00 020000000001 0a0b0c0d0e0f 020000000002 b000 0500 aa");
        let header = Header::parse(&frame).unwrap();
        assert_eq!(header.control.kind(), Kind::Data);
        assert!(header.control.is_qos_data() && header.control.has(flag::TO_DS) && header.control.has(flag::PROTECTED));
        assert_eq!((header.duration, header.sequence, header.qos, header.tid()), (44, 0xb0, Some(5), 5));
        assert_eq!(header.addr2, [0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f]);
        assert_eq!(header.length, 26);
        assert_eq!(header.to_bytes(), &frame[..26]);
        // Four addresses (between access points), and +HTC.
        let frame = hex("88c3 0000 010101010101 020202020202 030303030303 0000 040404040404 0700 11223344");
        let header = Header::parse(&frame).unwrap();
        assert_eq!((header.addr4, header.qos, header.ht, header.length), (Some([4; 6]), Some(7), Some([0x11, 0x22, 0x33, 0x44]), 36));
        assert_eq!(header.to_bytes(), frame);
        // A beacon.
        let header = Header::management(subtype::BEACON, [0xff; 6], [1; 6], [1; 6], 9);
        let parsed = Header::parse(&header.to_bytes()).unwrap();
        assert_eq!(parsed, header);
        assert_eq!((parsed.control.kind(), parsed.control.subtype(), parsed.sequence >> 4, parsed.tid()), (Kind::Management, subtype::BEACON, 9, 0));
    }

    #[test]
    fn short_or_strange_headers_are_errors() {
        let good = hex("8841 2c00 020000000001 0a0b0c0d0e0f 020000000002 b000 0500");
        for length in 0..good.len() {
            assert_eq!(Header::parse(&good[..length]), Err(Error::Truncated), "{length} bytes");
        }
        let mut version = good.clone();
        version[0] |= 1;
        assert_eq!(Header::parse(&version), Err(Error::Unsupported));
        // A control frame (an ACK) is the card's.
        assert_eq!(Header::parse(&hex("d400 0000 010203040506")), Err(Error::Unsupported));
    }

    #[test]
    fn management_bodies() {
        let mut body = 0x1122_3344_5566_7788u64.to_le_bytes().to_vec();
        body.extend_from_slice(&[0x64, 0, 0x11, 0x04]);
        body.extend_from_slice(&hex("0004 68657265"));
        let beacon = Beacon::parse(&body).unwrap();
        assert_eq!((beacon.timestamp, beacon.interval, beacon.capability), (0x1122_3344_5566_7788, 100, 0x0411));
        assert_eq!(beacon.elements.ssid(), Some(&b"here"[..]));
        assert_eq!(Beacon::parse(&body[..11]).unwrap_err(), Error::Truncated);
        let auth_body = hex("0000 0200 0000");
        let auth = Auth::parse(&auth_body).unwrap();
        assert_eq!((auth.algorithm, auth.sequence, auth.status, auth.rest.len()), (AUTH_OPEN, 2, 0, 0));
        let response_body = hex("1104 0000 01c0 010482848b96");
        let response = AssocResponse::parse(&response_body).unwrap();
        assert_eq!((response.status, response.aid), (0, 1));
        assert_eq!(response.elements.get(crate::element::RATES), Some(&[0x82, 0x84, 0x8b, 0x96][..]));
        assert_eq!(reason(&hex("0f00")), Ok(15));
        assert!(AssocResponse::parse(&hex("1104 00")).is_err());
    }

    #[test]
    fn frames_a_station_sends() {
        let me = [2, 0, 0, 0, 0, 9];
        let ap = [2, 0, 0, 0, 0, 1];
        let probe = probe_request(me, b"net", &[0x82, 0x84], 3).unwrap();
        let header = Header::parse(&probe).unwrap();
        assert_eq!((header.control.subtype(), header.addr1, header.addr2), (subtype::PROBE_REQUEST, [0xff; 6], me));
        assert_eq!(&probe[24..], hex("00036e6574 01028284"));
        let auth = open_auth_request(me, ap, 4);
        assert_eq!(&auth[24..], hex("0000 0100 0000"));
        let rsn = crate::element::Rsn::wpa2_psk().to_element();
        let assoc = assoc_request(me, ap, b"net", &[0x82], &rsn, 5).unwrap();
        let elements = Elements::new(&assoc[28..]).unwrap();
        assert_eq!(elements.ssid(), Some(&b"net"[..]));
        assert_eq!(elements.get(crate::element::RSN).map(|r| r.len()), Some(rsn.len() - 2));
        assert_eq!(probe_request(me, &[b'x'; 256], &[], 0), Err(Error::Length));
    }
}
