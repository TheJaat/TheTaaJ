//! EAPOL-Key frames (802.11-2020 12.7.2): how the 4-way handshake's
//! messages travel, in the body of a data frame whose EtherType is
//! 0x888E. Read and built here; their meaning is `handshake`'s.

use crate::{take, u16_be, Error};
use alloc::vec::Vec;

/// EAPOL's EtherType.
pub const ETHERTYPE: u16 = 0x888e;
/// EAPOL packet type 3: a key.
const KEY: u8 = 3;
/// Descriptor type 2: the RSN key descriptor.
const RSN_DESCRIPTOR: u8 = 2;
/// The MIC's length for every AKM here (PSK, PSK-SHA256, SAE).
pub const MIC: usize = 16;
/// Where the MIC is in the whole frame (EAPOL header and all): zeroed
/// there to compute it.
pub const MIC_AT: usize = 4 + 77;
/// The fixed part: EAPOL's 4 bytes and the descriptor up to the key
/// data's length.
const FIXED: usize = 4 + 95;

/// Key Information's bits.
pub mod info {
    /// The descriptor version (bits 0-2): 1 HMAC-MD5 and RC4 (WPA, not
    /// read), 2 HMAC-SHA1 and AES key wrap, 3 AES-CMAC and key wrap, 0
    /// as the AKM says (SAE).
    pub const VERSION_MASK: u16 = 0x0007;
    pub const PAIRWISE: u16 = 0x0008;
    pub const INSTALL: u16 = 0x0040;
    pub const ACK: u16 = 0x0080;
    pub const MIC: u16 = 0x0100;
    pub const SECURE: u16 = 0x0200;
    pub const ERROR: u16 = 0x0400;
    pub const REQUEST: u16 = 0x0800;
    pub const ENCRYPTED: u16 = 0x1000;
}

/// An EAPOL-Key frame, read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    pub version: u8,
    pub info: u16,
    pub key_length: u16,
    pub replay: u64,
    pub nonce: [u8; 32],
    pub iv: [u8; 16],
    pub rsc: [u8; 8],
    pub mic: [u8; MIC],
    pub data: Vec<u8>,
}

impl Key {
    /// Reads an EAPOL frame (the data frame's body after the SNAP
    /// header). Only RSN key descriptors; bytes past the EAPOL length
    /// (padding) are ignored.
    pub fn parse(eapol: &[u8]) -> Result<Key, Error> {
        let version = *take(eapol, 0, 1)?.first().ok_or(Error::Truncated)?;
        if !(1..=3).contains(&version) {
            return Err(Error::Unsupported);
        }
        if take(eapol, 1, 1)?[0] != KEY {
            return Err(Error::Unsupported);
        }
        let length = u16_be(eapol, 2)? as usize;
        let frame = take(eapol, 0, 4 + length)?;
        if take(frame, 4, 1)?[0] != RSN_DESCRIPTOR {
            return Err(Error::Unsupported);
        }
        let array = |at: usize, n: usize| take(frame, at, n);
        let data_length = u16_be(frame, FIXED - 2)? as usize;
        let data = take(frame, FIXED, data_length)?.to_vec();
        Ok(Key {
            version,
            info: u16_be(frame, 5)?,
            key_length: u16_be(frame, 7)?,
            replay: u64::from_be_bytes(array(9, 8)?.try_into().map_err(|_| Error::Truncated)?),
            nonce: array(17, 32)?.try_into().map_err(|_| Error::Truncated)?,
            iv: array(49, 16)?.try_into().map_err(|_| Error::Truncated)?,
            rsc: array(65, 8)?.try_into().map_err(|_| Error::Truncated)?,
            mic: array(MIC_AT, MIC)?.try_into().map_err(|_| Error::Truncated)?,
            data,
        })
    }

    /// The whole EAPOL frame.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(FIXED + self.data.len());
        out.push(self.version);
        out.push(KEY);
        out.extend_from_slice(&((95 + self.data.len()) as u16).to_be_bytes());
        out.push(RSN_DESCRIPTOR);
        out.extend_from_slice(&self.info.to_be_bytes());
        out.extend_from_slice(&self.key_length.to_be_bytes());
        out.extend_from_slice(&self.replay.to_be_bytes());
        out.extend_from_slice(&self.nonce);
        out.extend_from_slice(&self.iv);
        out.extend_from_slice(&self.rsc);
        out.extend_from_slice(&[0; 8]);
        out.extend_from_slice(&self.mic);
        out.extend_from_slice(&(self.data.len() as u16).to_be_bytes());
        out.extend_from_slice(&self.data);
        out
    }

    /// The frame as its MIC is computed over: the MIC field zeros.
    pub fn for_mic(&self) -> Vec<u8> {
        Key { mic: [0; MIC], ..self.clone() }.to_bytes()
    }

    pub fn has(&self, bits: u16) -> bool {
        self.info & bits == bits
    }

    pub fn descriptor_version(&self) -> u16 {
        self.info & info::VERSION_MASK
    }
}

/// A key data element (KDE, 12.7.2 Table 12-9): 0xDD, a length, an OUI
/// and a type - or the RSN element itself, which key data also holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kde<'a> {
    /// The group key: its key ID (0-3), whether it is for sending, and
    /// the key.
    Gtk { id: u8, transmit: bool, key: &'a [u8] },
    /// BIP's group key (IGTK): ID, packet number and key.
    Igtk { id: u16, pn: [u8; 6], key: &'a [u8] },
    /// Beacon protection's key (BIGTK, k218-wifi-3): ID, packet number and
    /// key, laid out as the IGTK's.
    Bigtk { id: u16, pn: [u8; 6], key: &'a [u8] },
    /// An element in the key data (the RSN element in message 3).
    Element(u8, &'a [u8]),
    Other(u8, &'a [u8]),
}

const OUI: [u8; 3] = [0x00, 0x0f, 0xac];
/// The KDE data types of the IGTK and of the BIGTK (Table 12-10).
const IGTK: u8 = 9;
const BIGTK: u8 = 14;

/// The KDEs and elements in (decrypted) key data. Padding - 0xDD then
/// zeros - ends it.
pub fn kdes(data: &[u8]) -> Result<Vec<Kde<'_>>, Error> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let id = data[at];
        if id == 0xdd && data.get(at + 1).is_none_or(|&l| l == 0) && data[at + 1..].iter().all(|&b| b == 0) {
            break;
        }
        let length = *data.get(at + 1).ok_or(Error::Truncated)? as usize;
        let body = take(data, at + 2, length)?;
        at += 2 + length;
        if id != 0xdd {
            found.push(Kde::Element(id, body));
            continue;
        }
        if body.len() < 4 || body[..3] != OUI {
            found.push(Kde::Other(0, body));
            continue;
        }
        let kind = body[3];
        let rest = &body[4..];
        found.push(match kind {
            1 => {
                let flags = *rest.first().ok_or(Error::Truncated)?;
                let key = rest.get(2..).filter(|key| matches!(key.len(), 16 | 32)).ok_or(Error::Malformed)?;
                Kde::Gtk { id: flags & 0x03, transmit: flags & 0x04 != 0, key }
            }
            IGTK | BIGTK => {
                let id = crate::u16_le(rest, 0)?;
                let pn = take(rest, 2, 6)?.try_into().map_err(|_| Error::Truncated)?;
                let key = rest.get(8..).filter(|key| matches!(key.len(), 16 | 32)).ok_or(Error::Malformed)?;
                if kind == IGTK {
                    Kde::Igtk { id, pn, key }
                } else {
                    Kde::Bigtk { id, pn, key }
                }
            }
            other => Kde::Other(other, rest),
        });
    }
    Ok(found)
}

/// A GTK KDE, for an authenticator's message 3 (the tests' access point).
pub fn gtk_kde(id: u8, key: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(key.len() + 8);
    out.extend_from_slice(&[0xdd, (key.len() + 6) as u8, 0x00, 0x0f, 0xac, 1, (id & 3) | 0x04, 0]);
    out.extend_from_slice(key);
    out
}

/// An IGTK KDE (12.7.2, Figure 12-38): its key ID, the IPN its sender
/// last used, and the key (k218-wifi-2: the access point's messages 3
/// and group messages to a station with management frame protection).
pub fn igtk_kde(id: u16, ipn: u64, key: &[u8]) -> Vec<u8> {
    management_kde(IGTK, id, ipn, key)
}

/// A BIGTK KDE (12.7.2, k218-wifi-3): the IGTK KDE's fields, data type 14.
pub fn bigtk_kde(id: u16, ipn: u64, key: &[u8]) -> Vec<u8> {
    management_kde(BIGTK, id, ipn, key)
}

fn management_kde(kind: u8, id: u16, ipn: u64, key: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(key.len() + 14);
    out.extend_from_slice(&[0xdd, (key.len() + 12) as u8, 0x00, 0x0f, 0xac, kind]);
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(&ipn.to_le_bytes()[..6]);
    out.extend_from_slice(key);
    out
}

/// Key data padded for AES key wrap: to a multiple of 8, at least 16
/// bytes, with 0xDD and zeros.
pub fn pad(data: &mut Vec<u8>) {
    if data.len() % 8 != 0 || data.len() < 16 {
        data.push(0xdd);
        while data.len() % 8 != 0 || data.len() < 16 {
            data.push(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message() -> Key {
        Key {
            version: 2,
            info: 2 | info::PAIRWISE | info::ACK,
            key_length: 16,
            replay: 1,
            nonce: [0xa5; 32],
            iv: [0; 16],
            rsc: [0; 8],
            mic: [0; MIC],
            data: Vec::new(),
        }
    }

    #[test]
    fn a_key_frame_is_read_as_it_was_written() {
        let mut key = message();
        key.data = alloc::vec![1, 2, 3];
        key.mic = [9; MIC];
        let bytes = key.to_bytes();
        assert_eq!(bytes.len(), 4 + 95 + 3);
        assert_eq!(&bytes[..9], [2, 3, 0, 98, 2, 0x00, 0x8a, 0, 16]);
        assert_eq!(&bytes[MIC_AT..MIC_AT + MIC], [9; MIC]);
        assert_eq!(Key::parse(&bytes).unwrap(), key);
        assert!(key.for_mic()[MIC_AT..MIC_AT + MIC].iter().all(|&b| b == 0));
        assert!(key.has(info::PAIRWISE | info::ACK) && !key.has(info::MIC));
        assert_eq!(key.descriptor_version(), 2);
        // Padding after the frame is ignored; a cut frame is not read.
        let padded = [&bytes[..], &[0; 20]].concat();
        assert_eq!(Key::parse(&padded).unwrap(), key);
        for length in 0..bytes.len() {
            assert!(Key::parse(&bytes[..length]).is_err(), "{length} bytes");
        }
        // Not a key, not RSN's descriptor, a version not known.
        let mut other = bytes.clone();
        other[1] = 0;
        assert_eq!(Key::parse(&other), Err(Error::Unsupported));
        let mut other = bytes.clone();
        other[4] = 254;
        assert_eq!(Key::parse(&other), Err(Error::Unsupported));
        let mut other = bytes;
        other[0] = 9;
        assert_eq!(Key::parse(&other), Err(Error::Unsupported));
    }

    #[test]
    fn key_data_elements_and_padding() {
        let rsn = crate::element::Rsn::wpa2_psk().to_element();
        let mut data = rsn.clone();
        data.extend_from_slice(&gtk_kde(1, &[7; 16]));
        pad(&mut data);
        assert_eq!(data.len() % 8, 0);
        let found = kdes(&data).unwrap();
        assert_eq!(found[0], Kde::Element(48, &rsn[2..]));
        assert_eq!(found[1], Kde::Gtk { id: 1, transmit: true, key: &[7; 16] });
        assert_eq!(found.len(), 2, "the padding ends it: {found:?}");
        let igtk = [&[0xdd, 28, 0x00, 0x0f, 0xac, 9, 4, 0, 1, 2, 3, 4, 5, 6][..], &[3; 16]].concat();
        assert_eq!(kdes(&igtk).unwrap(), [Kde::Igtk { id: 4, pn: [1, 2, 3, 4, 5, 6], key: &[3; 16] }]);
        assert_eq!(igtk_kde(4, 0x0605_0403_0201, &[3; 16]), igtk);
        // The BIGTK's (k218-wifi-3): the same fields, data type 14; a
        // 32-byte key (the 256-bit ciphers) too.
        let bigtk = [&[0xdd, 44, 0x00, 0x0f, 0xac, 14, 6, 0, 9, 0, 0, 0, 0, 0][..], &[5; 32]].concat();
        assert_eq!(kdes(&bigtk).unwrap(), [Kde::Bigtk { id: 6, pn: [9, 0, 0, 0, 0, 0], key: &[5; 32] }]);
        assert_eq!(bigtk_kde(6, 9, &[5; 32]), bigtk);
        // An IGTK of no key, a GTK of 3 bytes: malformed.
        assert_eq!(kdes(&[0xdd, 12, 0x00, 0x0f, 0xac, 9, 4, 0, 1, 2, 3, 4, 5, 6]), Err(Error::Malformed));
        assert_eq!(kdes(&[0xdd, 9, 0x00, 0x0f, 0xac, 1, 0, 0, 1, 2, 3]), Err(Error::Malformed));
        assert_eq!(kdes(&[48, 10, 1]), Err(Error::Truncated));
        assert_eq!(kdes(&[0xdd, 4, 0x00, 0x50, 0xf2, 4]).unwrap(), [Kde::Other(0, &[0x00, 0x50, 0xf2, 4])]);
        let mut short = alloc::vec![1u8; 16];
        pad(&mut short);
        assert_eq!(short.len(), 16, "already whole blocks");
        let mut small = alloc::vec![1u8; 3];
        pad(&mut small);
        assert_eq!(small, [1, 1, 1, 0xdd, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    }
}
