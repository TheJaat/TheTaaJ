//! Data frames to Ethernet frames and back (802.11-2020 5.1.5, RFC
//! 1042 and 802.1H): the network service is handed Ethernet frames
//! from a Wi-Fi card as from any other card, and hands Ethernet frames
//! back.
//!
//! A data frame's body starts with an LLC/SNAP header: AA AA 03, an OUI
//! and the EtherType. 00-00-00 is RFC 1042's, the usual one;
//! 00-00-F8 is 802.1H's bridge tunnel, used for the two EtherTypes
//! (AppleTalk's AARP and IPX) that RFC 1042 would turn into 802.3
//! frames on the way back.

use crate::frame::{flag, FrameControl, Header, Kind};
use crate::{take, u16_be, Error, Mac};
use alloc::vec::Vec;

const RFC1042: [u8; 6] = [0xaa, 0xaa, 0x03, 0x00, 0x00, 0x00];
const BRIDGE_TUNNEL: [u8; 6] = [0xaa, 0xaa, 0x03, 0x00, 0x00, 0xf8];
/// The EtherTypes sent in a bridge tunnel.
const TUNNELED: [u16; 2] = [0x80f3, 0x8137];
/// An Ethernet header: two addresses and a type.
pub const ETHERNET_HEADER: usize = 14;

/// The destination and source of a data frame, by its To DS and From
/// DS bits (Table 9-30).
pub fn addresses(header: &Header) -> Result<(Mac, Mac), Error> {
    let control = header.control;
    match (control.has(flag::TO_DS), control.has(flag::FROM_DS)) {
        (false, false) => Ok((header.addr1, header.addr2)),
        (false, true) => Ok((header.addr1, header.addr3)),
        (true, false) => Ok((header.addr3, header.addr2)),
        (true, true) => Ok((header.addr3, header.addr4.ok_or(Error::Malformed)?)),
    }
}

/// The Ethernet frame a data frame carries. `body` is the frame's body,
/// already decrypted if it was protected. A body with no SNAP header
/// becomes an 802.3 frame (its length for a type). A null frame (no
/// data) or an A-MSDU is `Unsupported`.
pub fn to_ethernet(header: &Header, body: &[u8]) -> Result<Vec<u8>, Error> {
    if header.control.kind() != Kind::Data || header.control.subtype() & 0x04 != 0 {
        return Err(Error::Unsupported);
    }
    if header.qos.is_some_and(|qos| qos & 0x0080 != 0) {
        return Err(Error::Unsupported);
    }
    let (destination, source) = addresses(header)?;
    let mut out = Vec::with_capacity(ETHERNET_HEADER + body.len());
    out.extend_from_slice(&destination);
    out.extend_from_slice(&source);
    let snap = take(body, 0, 6).ok();
    let kind = u16_be(body, 6).ok();
    match (snap, kind) {
        (Some(snap), Some(kind)) if (snap == RFC1042 && !TUNNELED.contains(&kind)) || snap == BRIDGE_TUNNEL => {
            out.extend_from_slice(&kind.to_be_bytes());
            out.extend_from_slice(&body[8..]);
        }
        _ => {
            let length = u16::try_from(body.len()).ok().filter(|&n| n <= 1500).ok_or(Error::Malformed)?;
            out.extend_from_slice(&length.to_be_bytes());
            out.extend_from_slice(body);
        }
    }
    Ok(out)
}

/// The data frame a station sends its access point `bssid` for the
/// Ethernet frame `ethernet` (To DS; QoS data with `tid`, or plain data
/// without). Its source must be the station: `Malformed` if not, since
/// a station does not bridge. The sequence number is the caller's.
pub fn from_ethernet(ethernet: &[u8], station: Mac, bssid: Mac, tid: Option<u8>, sequence: u16) -> Result<Vec<u8>, Error> {
    let destination: Mac = take(ethernet, 0, 6)?.try_into().map_err(|_| Error::Truncated)?;
    let source: Mac = take(ethernet, 6, 6)?.try_into().map_err(|_| Error::Truncated)?;
    let kind = u16_be(ethernet, 12)?;
    if source != station {
        return Err(Error::Malformed);
    }
    let subtype = if tid.is_some() { crate::frame::subtype::QOS_DATA } else { crate::frame::subtype::DATA };
    let header = Header {
        control: FrameControl::new(Kind::Data, subtype, flag::TO_DS),
        duration: 0,
        addr1: bssid,
        addr2: station,
        addr3: destination,
        sequence: sequence << 4,
        addr4: None,
        qos: tid.map(|tid| u16::from(tid & 0x0f)),
        ht: None,
        length: if tid.is_some() { 26 } else { 24 },
    };
    let payload = &ethernet[ETHERNET_HEADER..];
    let mut out = header.to_bytes();
    if kind < 0x0600 {
        // 802.3: a length, and the LLC already in the payload.
        let length = (kind as usize).min(payload.len());
        out.extend_from_slice(&payload[..length]);
    } else {
        out.extend_from_slice(if TUNNELED.contains(&kind) { &BRIDGE_TUNNEL } else { &RFC1042 });
        out.extend_from_slice(&kind.to_be_bytes());
        out.extend_from_slice(payload);
    }
    Ok(out)
}

/// The data frame an access point `bssid` sends a station for the
/// Ethernet frame `ethernet` (From DS: address 1 its destination, a
/// station or a group; address 3 its source, on the network behind the
/// access point). As `from_ethernet`, the other way (k218-sim-1: the
/// simulated access point's half).
pub fn to_station(ethernet: &[u8], bssid: Mac, tid: Option<u8>, sequence: u16) -> Result<Vec<u8>, Error> {
    let source: Mac = take(ethernet, 6, 6)?.try_into().map_err(|_| Error::Truncated)?;
    // Built as a station's frame from `source`, then turned round: the
    // body (LLC/SNAP and all) is the same both ways.
    let mut out = from_ethernet(ethernet, source, bssid, tid, sequence)?;
    let destination: Mac = take(ethernet, 0, 6)?.try_into().map_err(|_| Error::Truncated)?;
    out[1] = flag::FROM_DS;
    out[4..10].copy_from_slice(&destination);
    out[10..16].copy_from_slice(&bssid);
    out[16..22].copy_from_slice(&source);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hex;

    const STATION: Mac = [2, 0, 0, 0, 0, 9];
    const AP: Mac = [2, 0, 0, 0, 0, 1];
    const ROUTER: Mac = [2, 0, 0, 0, 0, 0x7f];

    #[test]
    fn an_ip_packet_goes_out_and_comes_back_as_ethernet() {
        let ethernet = [&ROUTER[..], &STATION, &[0x08, 0x00], b"an IPv4 packet"].concat();
        let frame = from_ethernet(&ethernet, STATION, AP, Some(6), 12).unwrap();
        let header = Header::parse(&frame).unwrap();
        assert_eq!((header.addr1, header.addr2, header.addr3, header.tid(), header.sequence >> 4), (AP, STATION, ROUTER, 6, 12));
        assert_eq!(&frame[26..34], hex("aaaa03000000 0800"));
        assert_eq!(addresses(&header).unwrap(), (ROUTER, STATION));
        assert_eq!(to_ethernet(&header, &frame[header.length..]).unwrap(), ethernet);
        // The reply, from the access point (From DS), without QoS.
        let reply = [&STATION[..], &ROUTER, &[0x86, 0xdd], b"an IPv6 one"].concat();
        let mut frame = from_ethernet(&[&ROUTER[..], &STATION, &[0x86, 0xdd], b"an IPv6 one"].concat(), STATION, AP, None, 0).unwrap();
        frame[1] = flag::FROM_DS;
        frame[4..10].copy_from_slice(&STATION);
        frame[10..16].copy_from_slice(&AP);
        frame[16..22].copy_from_slice(&ROUTER);
        let header = Header::parse(&frame).unwrap();
        assert_eq!(to_ethernet(&header, &frame[24..]).unwrap(), reply);
    }

    #[test]
    fn tunnels_802_3_frames_and_what_is_refused() {
        // IPX goes in 802.1H's tunnel, and comes back with its type.
        let ipx = [&ROUTER[..], &STATION, &[0x81, 0x37], b"ipx"].concat();
        let frame = from_ethernet(&ipx, STATION, AP, None, 0).unwrap();
        assert_eq!(&frame[24..32], hex("aaaa030000f8 8137"));
        let header = Header::parse(&frame).unwrap();
        assert_eq!(to_ethernet(&header, &frame[24..]).unwrap(), ipx);
        // An 802.3 frame (a length, then its own LLC): carried as it is.
        let llc = [&ROUTER[..], &STATION, &[0x00, 0x05], &[0x42, 0x42, 0x03, 1, 2], &[0; 41]].concat();
        let frame = from_ethernet(&llc, STATION, AP, None, 0).unwrap();
        assert_eq!(&frame[24..], [0x42, 0x42, 0x03, 1, 2]);
        let header = Header::parse(&frame).unwrap();
        assert_eq!(to_ethernet(&header, &frame[24..]).unwrap(), &llc[..19]);
        // Not from this station; too short; a null frame; an A-MSDU; a
        // management frame; four addresses with none.
        assert_eq!(from_ethernet(&ipx, AP, AP, None, 0), Err(Error::Malformed));
        assert_eq!(from_ethernet(&ipx[..13], STATION, AP, None, 0), Err(Error::Truncated));
        let mut null = Header::parse(&frame).unwrap();
        null.control = FrameControl::new(Kind::Data, 4, flag::TO_DS);
        assert_eq!(to_ethernet(&null, &[]), Err(Error::Unsupported));
        let amsdu = Header { qos: Some(0x0080), control: FrameControl::new(Kind::Data, 8, flag::TO_DS), ..header };
        assert_eq!(to_ethernet(&amsdu, &frame[24..]), Err(Error::Unsupported));
        let beacon = Header::management(8, AP, AP, AP, 0);
        assert_eq!(to_ethernet(&beacon, &[]), Err(Error::Unsupported));
        let four = Header { control: FrameControl::new(Kind::Data, 0, flag::TO_DS | flag::FROM_DS), ..header };
        assert_eq!(to_ethernet(&four, &frame[24..]), Err(Error::Malformed));
        assert_eq!(to_ethernet(&header, &[0; 1501]), Err(Error::Malformed));
    }
}
