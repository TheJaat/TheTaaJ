//! BIP-CMAC-128 (802.11-2020 12.5.4): the integrity of group-addressed
//! robust management frames - a broadcast Deauthentication or
//! Disassociation, a group-addressed robust Action frame - under the
//! IGTK, which the 4-way and group handshakes hand out as a KDE
//! (k218-wifi-2, 802.11w's protected management frames).
//!
//! The frame stays in the clear (Protected is not set); its body ends
//! with the Management MIC element (MME, ID 76): the IGTK's key ID, a
//! 48-bit packet number (the IPN) that must only go up, and the first 8
//! bytes of AES-CMAC over the masked header and the body, the MIC's own
//! field zeros.
//!
//! Unicast robust management frames are not BIP's: they are CCMP's,
//! under the pairwise key (`ccmp`), as data frames are.

use crate::frame::{flag, subtype, Header, Kind};
use crate::{take, u16_le, Error};
use alloc::vec::Vec;
use crypto::aes::Aes;

/// The Management MIC element's ID, and its body's length for BIP-CMAC-128:
/// key ID (2), IPN (6), MIC (8).
pub const MME: u8 = 76;
pub const MME_LENGTH: usize = 16;
/// The largest IPN: 48 bits.
pub const IPN_MAX: u64 = (1 << 48) - 1;

/// Management subtype 13: Action. Its first body byte is its category.
pub const ACTION: u8 = 13;
/// Action categories that are not robust (Table 9-51): Public (4), HT
/// (7), Unprotected WNM (11), Self-protected (15), Unprotected DMG (20),
/// VHT (21), Vendor-specific (127). Every other category is.
const NOT_ROBUST: [u8; 7] = [4, 7, 11, 15, 20, 21, 127];

/// Whether a management frame of this subtype and body is robust: one
/// that management frame protection covers (12.6.19) - Deauthentication,
/// Disassociation, and robust Action frames.
pub fn robust(subtype: u8, body: &[u8]) -> bool {
    match subtype {
        subtype::DEAUTH | subtype::DISASSOC => true,
        ACTION => body.first().is_some_and(|category| !NOT_ROBUST.contains(category)),
        _ => false,
    }
}

/// BIP's associated data (12.5.4.3.3): Frame Control with Retry, Power
/// Management and More Data cleared, then addresses 1 to 3. The
/// sequence number is not in it.
fn aad(header: &Header) -> [u8; 20] {
    let mut out = [0u8; 20];
    out[0] = header.control.0[0];
    out[1] = header.control.0[1] & !(flag::RETRY | flag::POWER_MANAGEMENT | flag::MORE_DATA);
    out[2..8].copy_from_slice(&header.addr1);
    out[8..14].copy_from_slice(&header.addr2);
    out[14..20].copy_from_slice(&header.addr3);
    out
}

/// The 8-byte MIC of `body` (its MME's MIC zeros) under `header`.
fn mic(aes: &Aes, header: &Header, body: &[u8]) -> [u8; 8] {
    let message = [&aad(header)[..], body].concat();
    let tag = crypto::cmac::cmac(aes, &message);
    let mut out = [0u8; 8];
    out.copy_from_slice(&tag[..8]);
    out
}

/// An IGTK: BIP's key, its ID (4 or 5) and the last IPN its sender used
/// (from the IGTK KDE).
#[derive(Clone)]
pub struct Igtk {
    pub key: [u8; 16],
    pub id: u16,
    pub ipn: u64,
}

impl Drop for Igtk {
    fn drop(&mut self) {
        crypto::ct::wipe(&mut self.key);
    }
}

/// The IGTK KDE's 6-byte IPN, low byte first, as a number.
pub fn ipn(bytes: [u8; 6]) -> u64 {
    let mut out = [0u8; 8];
    out[..6].copy_from_slice(&bytes);
    u64::from_le_bytes(out)
}

/// An IGTK for sending (the access point's): it numbers each frame.
pub struct Sender {
    aes: Aes,
    id: u16,
    /// The last IPN sent.
    last: u64,
}

impl Sender {
    pub fn new(igtk: &Igtk) -> Sender {
        Sender { aes: Aes::new(&igtk.key).expect("a 16-byte key"), id: igtk.id, last: igtk.ipn }
    }

    /// The IPN of the last frame protected: what an IGTK KDE carries.
    pub fn ipn(&self) -> u64 {
        self.last
    }

    /// `frame` (a group-addressed robust management frame, header and
    /// body) with its MME. `Replay` once the IPN would wrap.
    pub fn protect(&mut self, frame: &[u8]) -> Result<Vec<u8>, Error> {
        let header = Header::parse(frame)?;
        if header.control.kind() != Kind::Management || header.addr1[0] & 1 == 0 || header.control.has(flag::PROTECTED) {
            return Err(Error::Unsupported);
        }
        if self.last >= IPN_MAX {
            return Err(Error::Replay);
        }
        let ipn = self.last + 1;
        let mut out = frame.to_vec();
        out.push(MME);
        out.push(MME_LENGTH as u8);
        out.extend_from_slice(&self.id.to_le_bytes());
        out.extend_from_slice(&ipn.to_le_bytes()[..6]);
        let mic_at = out.len();
        out.extend_from_slice(&[0; 8]);
        let tag = mic(&self.aes, &header, &out[header.length..]);
        out[mic_at..].copy_from_slice(&tag);
        self.last = ipn;
        Ok(out)
    }
}

/// An IGTK for receiving (the station's): it checks each frame's MME
/// and that its IPN is past the last one taken.
pub struct Receiver {
    aes: Aes,
    id: u16,
    last: u64,
}

impl Receiver {
    /// The IGTK as the handshake gave it: frames numbered at or below its
    /// IPN are replays.
    pub fn new(igtk: &Igtk) -> Receiver {
        Receiver { aes: Aes::new(&igtk.key).expect("a 16-byte key"), id: igtk.id, last: igtk.ipn }
    }

    pub fn id(&self) -> u16 {
        self.id
    }

    /// Checks a group-addressed management frame: its body without the
    /// MME if it is this key's, whole and new. Nothing changes on an
    /// error, so a forged frame cannot move the IPN. A frame with no MME
    /// at its end is `Malformed`: unprotected.
    pub fn check<'a>(&mut self, frame: &'a [u8]) -> Result<&'a [u8], Error> {
        let header = Header::parse(frame)?;
        if header.control.kind() != Kind::Management || header.addr1[0] & 1 == 0 {
            return Err(Error::Unsupported);
        }
        let body = &frame[header.length..];
        let at = body.len().checked_sub(2 + MME_LENGTH).ok_or(Error::Malformed)?;
        let element = take(body, at, 2 + MME_LENGTH)?;
        if element[0] != MME || usize::from(element[1]) != MME_LENGTH {
            return Err(Error::Malformed);
        }
        if u16_le(element, 2)? != self.id {
            return Err(Error::Unexpected);
        }
        let mut number = [0u8; 6];
        number.copy_from_slice(&element[4..10]);
        let ipn = ipn(number);
        if ipn <= self.last {
            return Err(Error::Replay);
        }
        let mut zeroed = body.to_vec();
        zeroed[at + 10..].fill(0);
        let mine = mic(&self.aes, &header, &zeroed);
        if !crypto::ct::equal(&mine, &element[10..]) {
            return Err(Error::Mic);
        }
        self.last = ipn;
        Ok(&body[..at])
    }
}

/// The SA Query action frame (9.6.9): category 8, the action - 0 a
/// request, 1 a response - and a transaction ID of two bytes.
pub const SA_QUERY: u8 = 8;
pub const SA_QUERY_REQUEST: u8 = 0;
pub const SA_QUERY_RESPONSE: u8 = 1;

pub fn sa_query(action: u8, id: u16) -> [u8; 4] {
    let [a, b] = id.to_le_bytes();
    [SA_QUERY, action, a, b]
}

/// An SA Query's action and transaction ID.
pub fn parse_sa_query(body: &[u8]) -> Option<(u8, u16)> {
    match body {
        [SA_QUERY, action @ (SA_QUERY_REQUEST | SA_QUERY_RESPONSE), a, b, ..] => Some((*action, u16::from_le_bytes([*a, *b]))),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hex;

    /// The IGTK and frame of 802.11's BIP example (Annex J, "BIP with
    /// broadcast Deauthentication frame"): a deauthentication from
    /// 02:00:00:00:00:00 to everyone, reason 2, key ID 4, IPN 4.
    const IGTK: &str = "4ea9543e09cf2b1eca66ffc58bdecbcf";

    #[test]
    fn the_broadcast_deauthentication_example() {
        let igtk = Igtk { key: hex(IGTK).try_into().unwrap(), id: 4, ipn: 3 };
        let header = hex("c000 0000 ffffffffffff 020000000000 020000000000 0000");
        let deauth = [&header[..], &hex("0200")].concat();
        let parsed = Header::parse(&deauth).unwrap();
        assert_eq!(aad(&parsed).to_vec(), hex("c000 ffffffffffff 020000000000 020000000000"));
        let protected = Sender::new(&igtk).protect(&deauth).unwrap();
        // The MIC as Python's `cryptography` (its own AES-CMAC) computes it
        // over the same associated data and body, the MIC field zeros
        // (tools: the session's script, quoted in the journal).
        assert_eq!(&protected[24..], &hex("0200 4c10 0400 040000000000 48dfbfa7b8278872")[..]);
        let mut receiver = Receiver::new(&igtk);
        assert_eq!(receiver.check(&protected), Ok(&hex("0200")[..]));
        // The same frame again: a replay. Retry set (a retransmission
        // with the same IPN): also a replay, the MIC not even looked at.
        assert_eq!(receiver.check(&protected), Err(Error::Replay));
    }

    #[test]
    fn forged_changed_replayed_and_unprotected_frames_are_refused() {
        let igtk = Igtk { key: [9; 16], id: 4, ipn: 0 };
        let mut sender = Sender::new(&igtk);
        let deauth = [&Header::management(subtype::DEAUTH, [0xff; 6], [2, 0, 0, 0, 0, 1], [2, 0, 0, 0, 0, 1], 5).to_bytes()[..], &7u16.to_le_bytes()].concat();
        let first = sender.protect(&deauth).unwrap();
        let second = sender.protect(&deauth).unwrap();
        assert_eq!(sender.ipn(), 2);
        // Every byte but Duration, the sequence number and the bits BIP
        // masks is covered.
        for at in 0..first.len() {
            let mut changed = first.clone();
            changed[at] ^= 0x01;
            let result = Receiver::new(&igtk).check(&changed);
            let uncovered = matches!(at, 2 | 3 | 22 | 23);
            assert_eq!(result.is_ok(), uncovered, "byte {at}: {result:?}");
        }
        let mut retried = first.clone();
        retried[1] |= flag::RETRY | flag::POWER_MANAGEMENT | flag::MORE_DATA;
        assert!(Receiver::new(&igtk).check(&retried).is_ok());
        // In order; an older IPN after a newer one is a replay; a forged
        // frame (with a high IPN) does not move the counter.
        let mut receiver = Receiver::new(&igtk);
        let mut forged = second.clone();
        forged[30] = 0x77;
        assert_eq!(receiver.check(&forged), Err(Error::Mic));
        assert!(receiver.check(&second).is_ok());
        assert_eq!(receiver.check(&first), Err(Error::Replay));
        // Under the KDE's IPN: replays from before the key was given.
        assert_eq!(Receiver::new(&Igtk { ipn: 2, ..igtk.clone() }).check(&second), Err(Error::Replay));
        // Another key ID, another key, no MME, cut short.
        assert_eq!(Receiver::new(&Igtk { id: 5, ..igtk.clone() }).check(&first), Err(Error::Unexpected));
        assert_eq!(Receiver::new(&Igtk { key: [8; 16], ..igtk.clone() }).check(&first), Err(Error::Mic));
        assert_eq!(Receiver::new(&igtk).check(&deauth), Err(Error::Malformed));
        for length in 0..first.len() {
            assert!(Receiver::new(&igtk).check(&first[..length]).is_err(), "{length} bytes");
        }
        // Only group-addressed management frames: a unicast one is CCMP's.
        let unicast = [&Header::management(subtype::DEAUTH, [2, 0, 0, 0, 0, 9], [2, 0, 0, 0, 0, 1], [2, 0, 0, 0, 0, 1], 5).to_bytes()[..], &[7, 0]].concat();
        assert_eq!(sender.protect(&unicast).err(), Some(Error::Unsupported));
        assert_eq!(Receiver::new(&igtk).check(&unicast).err(), Some(Error::Unsupported));
        // The IPN does not wrap.
        let mut last = Sender::new(&Igtk { ipn: IPN_MAX - 1, ..igtk.clone() });
        assert!(last.protect(&deauth).is_ok());
        assert_eq!(last.protect(&deauth).err(), Some(Error::Replay));
    }

    #[test]
    fn which_frames_are_robust() {
        assert!(robust(subtype::DEAUTH, &[]) && robust(subtype::DISASSOC, &[1, 0]));
        // SA Query (8) and Spectrum management (0) are; Public (4) and
        // Vendor-specific (127) are not; nor beacons or authentication.
        assert!(robust(ACTION, &[8, 0]) && robust(ACTION, &[0]));
        assert!(!robust(ACTION, &[4]) && !robust(ACTION, &[127]) && !robust(ACTION, &[]));
        assert!(!robust(subtype::BEACON, &[]) && !robust(subtype::AUTH, &[]));
    }
}
