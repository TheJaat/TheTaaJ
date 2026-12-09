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

/// The nonce: the priority (the TID), address 2, the PN high byte first.
fn nonce(header: &Header, pn: u64) -> [u8; 13] {
    let mut nonce = [0u8; 13];
    nonce[0] = header.tid();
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
        if header.control.kind() != Kind::Data {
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
/// without QoS - the standard's per-TID replay counters).
pub struct Receiver {
    aes: Aes,
    last: [Option<u64>; 17],
}

impl Receiver {
    pub fn new(key: &[u8; 16]) -> Receiver {
        Receiver { aes: Aes::new(key).expect("a 16-byte key"), last: [None; 17] }
    }

    /// The packet numbers already seen start at `pn` (a group key's RSC
    /// from the handshake): frames numbered at or below it are replays.
    pub fn with_start(key: &[u8; 16], pn: u64) -> Receiver {
        Receiver { aes: Aes::new(key).expect("a 16-byte key"), last: [Some(pn); 17] }
    }

    /// Checks and decrypts a protected frame: the plain frame (header
    /// with Protected cleared, then the body) and the transmitter.
    /// Nothing changes on an error, so a forged frame cannot move the
    /// replay counter.
    pub fn open(&mut self, frame: &[u8]) -> Result<(Vec<u8>, Mac), Error> {
        let mut header = Header::parse(frame)?;
        if header.control.kind() != Kind::Data || !header.control.has(flag::PROTECTED) {
            return Err(Error::Unsupported);
        }
        let (pn, _key_id) = parse_header(&frame[header.length..])?;
        let body_at = header.length + HEADER;
        let mic_at = frame.len().checked_sub(MIC).filter(|&at| at >= body_at).ok_or(Error::Truncated)?;
        let slot = if header.qos.is_some() { header.tid() as usize } else { 16 };
        if self.last[slot].is_some_and(|last| pn <= last) {
            return Err(Error::Replay);
        }
        let mut body = frame[body_at..mic_at].to_vec();
        crypto::ccm::open(&self.aes, &nonce(&header, pn), &aad(&header), &mut body, &frame[mic_at..]).map_err(|_| Error::Mic)?;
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
