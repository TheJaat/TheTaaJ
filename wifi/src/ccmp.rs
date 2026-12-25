//! CCMP-128 (802.11-2020 12.5.3): AES-CCM over a data frame's body,
//! with the header's unchanging fields as associated data, an 8-byte
//! MIC, and a 48-bit packet number (PN) that must only go up.
//!
//! A protected frame is the MAC header, the 8-byte CCMP header (the PN
//! and the key ID), the encrypted body, and the MIC.

use crate::frame::{flag, Header, Kind};
use crate::{Error, Mac};
use alloc::vec::Vec;
use crypto::aes::Aes;

/// The CCMP header's length, and the MIC's.
pub const HEADER: usize = 8;
pub const MIC: usize = 8;
/// The largest packet number: 48 bits.
pub const PN_MAX: u64 = (1 << 48) - 1;

/// The CCMP header for `pn` and `key_id`: PN0 PN1, a reserved byte, the
/// key ID with Ext IV set, PN2 to PN5.
pub fn header(pn: u64, key_id: u8) -> [u8; HEADER] {
    let p = pn.to_le_bytes();
    [p[0], p[1], 0, 0x20 | ((key_id & 3) << 6), p[2], p[3], p[4], p[5]]
}

/// The PN and key ID of a CCMP header.
pub fn parse_header(bytes: &[u8]) -> Result<(u64, u8), Error> {
    let h = crate::take(bytes, 0, HEADER)?;
    if h[3] & 0x20 == 0 {
        return Err(Error::Malformed);
    }
    let pn = u64::from_le_bytes([h[0], h[1], h[4], h[5], h[6], h[7], 0, 0]);
    Ok((pn, h[3] >> 6))
}

/// The nonce: its flags - the priority (the TID), and bit 4 for a
/// management frame (802.11w, k218-wifi-2) - address 2, the PN high
/// byte first.
fn nonce(header: &Header, pn: u64) -> [u8; 13] {
    let mut nonce = [0u8; 13];
    nonce[0] = header.tid() | if header.control.kind() == Kind::Management { 0x10 } else { 0 };
    nonce[1..7].copy_from_slice(&header.addr2);
    nonce[7..].copy_from_slice(&pn.to_be_bytes()[2..]);
    nonce
}

/// The associated data (12.5.3.3.3): the header with what may change in
/// a retransmission masked - the subtype's bits 4-6 in a data frame,
/// Retry, Power Management and More Data cleared, Protected set; the
/// Order bit cleared in a QoS data frame; the sequence number zeroed
/// (the fragment number kept); the QoS Control's TID only. HT Control
/// is not included.
fn aad(header: &Header) -> Vec<u8> {
    let mut out = Vec::with_capacity(30);
    let mut fc = header.control.0;
    if header.control.kind() == Kind::Data {
        fc[0] &= 0x8f;
    }
    fc[1] &= !(flag::RETRY | flag::POWER_MANAGEMENT | flag::MORE_DATA);
    fc[1] |= flag::PROTECTED;
    if header.control.is_qos_data() {
        fc[1] &= !flag::ORDER;
    }
    out.extend_from_slice(&fc);
    out.extend_from_slice(&header.addr1);
    out.extend_from_slice(&header.addr2);
    out.extend_from_slice(&header.addr3);
    out.extend_from_slice(&(header.sequence & 0x000f).to_le_bytes());
    if let Some(addr4) = header.addr4 {
        out.extend_from_slice(&addr4);
    }
    if let Some(qos) = header.qos {
        out.extend_from_slice(&(qos & 0x000f).to_le_bytes());
    }
    out
}

/// Whether CCMP takes this frame: a data frame, or a unicast robust
/// management frame - a Deauthentication, Disassociation or robust
/// Action frame to one station, once management frame protection was
/// agreed (802.11w, k218-wifi-2). Group-addressed ones are BIP's.
fn sealable(header: &Header, body: &[u8]) -> bool {
    match header.control.kind() {
        Kind::Data => true,
        Kind::Management => header.addr1[0] & 1 == 0 && crate::bip::robust(header.control.subtype(), body),
        _ => false,
    }
}

/// A CCMP key (the TK, or a GTK) for sending: it numbers each frame.
pub struct Sender {
    aes: Aes,
    key_id: u8,
    /// The next PN: from 1.
    next: u64,
}

impl Sender {
    pub fn new(key: &[u8; 16], key_id: u8) -> Sender {
        Sender { aes: Aes::new(key).expect("a 16-byte key"), key_id, next: 1 }
    }

    /// Encrypts the plain frame `frame` (header and body): the frame with
    /// Protected set, the CCMP header, the body encrypted and the MIC.
    /// `Replay` once the PN would wrap: the key must be replaced first.
    pub fn seal(&mut self, frame: &[u8]) -> Result<Vec<u8>, Error> {
        let mut header = Header::parse(frame)?;
        if !sealable(&header, &frame[header.length..]) {
            return Err(Error::Unsupported);
        }
        if self.next > PN_MAX {
            return Err(Error::Replay);
        }
        let pn = self.next;
        header.control.0[1] |= flag::PROTECTED;
        let mut out = header.to_bytes();
        out.extend_from_slice(&self::header(pn, self.key_id));
        let body_at = out.len();
        out.extend_from_slice(&frame[header.length..]);
        let mut mic = [0u8; MIC];
        crypto::ccm::seal(&self.aes, &nonce(&header, pn), &aad(&header), &mut out[body_at..], &mut mic).map_err(|_| Error::Length)?;
        out.extend_from_slice(&mic);
        self.next = pn + 1;
        Ok(out)
    }
}

/// A CCMP key for receiving: it checks each frame's PN is past the last
/// one of its traffic identifier (16 TIDs, and one more for frames
/// without QoS - the standard's per-TID replay counters), and robust
/// management frames against one of their own (12.5.3.4.4, k218-wifi-2).
pub struct Receiver {
    aes: Aes,
    last: [Option<u64>; SLOTS],
}

/// The replay counters: 16 TIDs, data without QoS, management frames.
const SLOTS: usize = 18;
const SLOT_PLAIN: usize = 16;
const SLOT_MANAGEMENT: usize = 17;

impl Receiver {
    pub fn new(key: &[u8; 16]) -> Receiver {
        Receiver { aes: Aes::new(key).expect("a 16-byte key"), last: [None; SLOTS] }
    }

    /// The packet numbers already seen start at `pn` (a group key's RSC
    /// from the handshake): frames numbered at or below it are replays.
    pub fn with_start(key: &[u8; 16], pn: u64) -> Receiver {
        Receiver { aes: Aes::new(key).expect("a 16-byte key"), last: [Some(pn); SLOTS] }
    }

    /// Checks and decrypts a protected frame: the plain frame (header
    /// with Protected cleared, then the body) and the transmitter.
    /// Nothing changes on an error, so a forged frame cannot move the
    /// replay counter.
    pub fn open(&mut self, frame: &[u8]) -> Result<(Vec<u8>, Mac), Error> {
        let mut header = Header::parse(frame)?;
        let management = header.control.kind() == Kind::Management;
        if !(header.control.kind() == Kind::Data || management && header.addr1[0] & 1 == 0) || !header.control.has(flag::PROTECTED) {
            return Err(Error::Unsupported);
        }
        let (pn, _key_id) = parse_header(&frame[header.length..])?;
        let body_at = header.length + HEADER;
        let mic_at = frame.len().checked_sub(MIC).filter(|&at| at >= body_at).ok_or(Error::Truncated)?;
        let slot = match (management, header.qos) {
            (true, _) => SLOT_MANAGEMENT,
            (false, Some(_)) => header.tid() as usize,
            (false, None) => SLOT_PLAIN,
        };
        if self.last[slot].is_some_and(|last| pn <= last) {
            return Err(Error::Replay);
        }
        let mut body = frame[body_at..mic_at].to_vec();
        crypto::ccm::open(&self.aes, &nonce(&header, pn), &aad(&header), &mut body, &frame[mic_at..]).map_err(|_| Error::Mic)?;
        // A management frame CCMP does not cover (a beacon, an
        // authentication) is not taken, even sealed.
        if management && !crate::bip::robust(header.control.subtype(), &body) {
            return Err(Error::Unsupported);
        }
        self.last[slot] = Some(pn);
        header.control.0[1] &= !flag::PROTECTED;
        let mut out = header.to_bytes();
        out.extend_from_slice(&body);
        Ok((out, header.addr2))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hex;

    #[test]
    fn the_standards_ccmp_example() {
        // 802.11's Annex J CCMP example: TK, PN, a data frame (Retry set).
        // Its output also computed with Python's `cryptography` (AESCCM).
        let tk: [u8; 16] = hex("c97c1f67ce371185514a8a19f2bdd52f").try_into().unwrap();
        let plain_header = hex("0808 c32c 0fd2e128a57c 5030f1844408 abaea5b8fcba 8033");
        let body = hex("f8ba1a55d02f85ae967bb62fb6cda8eb7e78a050");
        let header = Header::parse(&[&plain_header[..], &body].concat()).unwrap();
        let mut protected = header;
        protected.control.0[1] |= flag::PROTECTED;
        assert_eq!(aad(&protected), hex("08400fd2e128a57c5030f1844408abaea5b8fcba0000"));
        assert_eq!(nonce(&header, 0xb503_9776_e70c).to_vec(), hex("005030f1844408b5039776e70c"));
        assert_eq!(super::header(0xb503_9776_e70c, 0).to_vec(), hex("0ce7002076970 3b5"));
        let mut sender = Sender::new(&tk, 0);
        sender.next = 0xb503_9776_e70c;
        let sealed = sender.seal(&[&plain_header[..], &body].concat()).unwrap();
        let expected = hex("0848 c32c 0fd2e128a57c 5030f1844408 abaea5b8fcba 8033 0ce7002076970 3b5 f3d0a2fe9a3dbf2342a643e43246e80c3c04d019 7845ce0b16f97623");
        assert_eq!(sealed, expected);
        let (plain, from) = Receiver::new(&tk).open(&expected).unwrap();
        assert_eq!(plain, [&plain_header[..], &body].concat());
        assert_eq!(from, header.addr2);
        assert_eq!(parse_header(&expected[24..]), Ok((0xb503_9776_e70c, 0)));
    }

    #[test]
    fn unicast_robust_management_frames_under_the_pairwise_key() {
        // A deauthentication to one station, sealed as 802.11w asks: the
        // nonce's management bit set, the header unmasked but for Retry,
        // Power Management and More Data, its own replay counter. The
        // frame as Python's `cryptography` (AESCCM) seals it (k218-wifi-2).
        let tk: [u8; 16] = core::array::from_fn(|i| i as u8);
        let deauth = [&crate::frame::Header::management(crate::frame::subtype::DEAUTH, [2, 0, 0, 0, 0, 9], [2, 0, 0, 0, 0, 1], [2, 0, 0, 0, 0, 1], 5).to_bytes()[..], &7u16.to_le_bytes()].concat();
        let sealed = Sender::new(&tk, 0).seal(&deauth).unwrap();
        assert_eq!(sealed, hex("c040 0000 020000000009 020000000001 020000000001 5000 0100002000000000 a9b2 e7146448ea456b8a"));
        let mut receiver = Receiver::new(&tk);
        assert_eq!(receiver.open(&sealed).unwrap(), (deauth.clone(), [2, 0, 0, 0, 0, 1]));
        assert_eq!(receiver.open(&sealed).err(), Some(Error::Replay));
        // Its counter is its own: data numbered lower still comes in.
        let mut sender = Sender::new(&tk, 0);
        let data = sender.seal(&frame(None)).unwrap();
        assert!(receiver.open(&data).is_ok());
        // The nonce differs from a data frame's of the same PN: the same
        // keystream is never used for both.
        let mut as_data = sealed.clone();
        as_data[0] = 0x08;
        assert!(Receiver::new(&tk).open(&as_data).is_err());
        // Not robust (a beacon, authentication, a Public action), or
        // group-addressed (BIP's): not CCMP's.
        let mut sender = Sender::new(&tk, 0);
        let auth = crate::frame::open_auth_request([2, 0, 0, 0, 0, 9], [2, 0, 0, 0, 0, 1], 1);
        assert_eq!(sender.seal(&auth).err(), Some(Error::Unsupported));
        let public = [&crate::frame::Header::management(crate::bip::ACTION, [2, 0, 0, 0, 0, 9], [2, 0, 0, 0, 0, 1], [2, 0, 0, 0, 0, 1], 5).to_bytes()[..], &[4, 0]].concat();
        assert_eq!(sender.seal(&public).err(), Some(Error::Unsupported));
        let broadcast = [&crate::frame::Header::management(crate::frame::subtype::DEAUTH, [0xff; 6], [2, 0, 0, 0, 0, 1], [2, 0, 0, 0, 0, 1], 5).to_bytes()[..], &[7, 0]].concat();
        assert_eq!(sender.seal(&broadcast).err(), Some(Error::Unsupported));
        // An authentication frame sealed by someone with the key (its
        // header made to look protected) is opened but not taken.
        let mut forged = sealed.clone();
        forged[0] = 0xb0;
        assert!(Receiver::new(&tk).open(&forged).is_err());
    }

    fn frame(tid: Option<u8>) -> Vec<u8> {
        let ethernet = [&[2, 0, 0, 0, 0, 0x7f][..], &[2, 0, 0, 0, 0, 9], &[0x08, 0x00], b"a packet to send"].concat();
        crate::llc::from_ethernet(&ethernet, [2, 0, 0, 0, 0, 9], [2, 0, 0, 0, 0, 1], tid, 1).unwrap()
    }

    #[test]
    fn replays_forgeries_and_tids() {
        let key = [5u8; 16];
        let mut sender = Sender::new(&key, 1);
        let mut receiver = Receiver::new(&key);
        let first = sender.seal(&frame(Some(3))).unwrap();
        assert_eq!(parse_header(&first[26..]), Ok((1, 1)));
        let second = sender.seal(&frame(Some(3))).unwrap();
        let other_tid = sender.seal(&frame(Some(5))).unwrap();
        // In order: fine; the first again, or after the second: replays.
        assert_eq!(receiver.open(&second).unwrap().0, frame(Some(3)));
        assert_eq!(receiver.open(&first).err(), Some(Error::Replay));
        assert_eq!(receiver.open(&second).err(), Some(Error::Replay));
        // Another TID has its own counter: an older PN there is fine.
        let mut receiver = Receiver::new(&key);
        assert!(receiver.open(&other_tid).is_ok());
        assert!(receiver.open(&first).is_ok());
        // Changing any byte - the header's protected fields, the PN, the
        // body, the MIC - is caught; a retry bit or a sequence number is
        // not covered and changes nothing.
        let third = sender.seal(&frame(None)).unwrap();
        for at in 0..third.len() {
            let mut changed = third.clone();
            changed[at] ^= 0x01;
            let result = Receiver::new(&key).open(&changed);
            // Duration, the sequence number (not the fragment number),
            // the CCMP header's reserved byte and its key ID byte's
            // reserved bits.
            let uncovered = matches!(at, 2 | 3 | 23 | 26 | 27);
            assert_eq!(result.is_ok(), uncovered, "byte {at}: {result:?}");
        }
        let mut retried = third.clone();
        retried[1] |= flag::RETRY;
        assert!(Receiver::new(&key).open(&retried).is_ok());
        // A forged frame does not move the counter.
        let mut forged = third.clone();
        forged[30] ^= 0xff;
        let mut receiver = Receiver::new(&key);
        assert_eq!(receiver.open(&forged).err(), Some(Error::Mic));
        assert!(receiver.open(&third).is_ok());
        // Short frames, no Ext IV, not protected, wrong key.
        for length in 0..third.len() - MIC {
            assert!(Receiver::new(&key).open(&third[..length]).is_err(), "{length} bytes");
        }
        let mut no_ext = third.clone();
        no_ext[27] &= !0x20;
        assert_eq!(Receiver::new(&key).open(&no_ext).err(), Some(Error::Malformed));
        assert_eq!(Receiver::new(&key).open(&frame(None)).err(), Some(Error::Unsupported));
        assert_eq!(Receiver::new(&[6; 16]).open(&third).err(), Some(Error::Mic));
        assert_eq!(Receiver::with_start(&key, 100).open(&third).err(), Some(Error::Replay));
        // The PN does not wrap.
        sender.next = PN_MAX;
        assert!(sender.seal(&frame(None)).is_ok());
        assert_eq!(sender.seal(&frame(None)).err(), Some(Error::Replay));
        let beacon = crate::frame::Header::management(8, [1; 6], [1; 6], [1; 6], 0).to_bytes();
        assert_eq!(sender.seal(&beacon).err(), Some(Error::Unsupported));
    }
}
