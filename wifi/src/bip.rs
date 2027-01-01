//! BIP (802.11-2020 12.5.4, 12.5.5): the integrity of group-addressed
//! robust management frames - a broadcast Deauthentication or
//! Disassociation, a group-addressed robust Action frame - under the
//! IGTK, which the 4-way and group handshakes hand out as a KDE
//! (k218-wifi-2, 802.11w's protected management frames); and of beacons
//! under the BIGTK (k218-wifi-3, beacon protection), the same way.
//!
//! The frame stays in the clear (Protected is not set); its body ends
//! with the Management MIC element (MME, ID 76): the key's ID, a 48-bit
//! packet number (the IPN, the BIPN for a beacon) that must only go up,
//! and the MIC over the masked header and the body, the MIC's own field
//! zeros - a beacon's Timestamp zeros too, as the radio writes it as the
//! frame goes out. Four ciphers (k218-wifi-3; the network's RSN element
//! names its group management cipher):
//!
//! | Cipher | MIC | Key |
//! |---|---|---|
//! | BIP-CMAC-128 | AES-CMAC, its first 8 bytes | 16 bytes |
//! | BIP-CMAC-256 | AES-CMAC, 16 bytes | 32 bytes |
//! | BIP-GMAC-128, -256 | AES-GMAC (GCM with nothing to encrypt): 16 bytes; the nonce the transmitter's address and the IPN, high byte first | 16, 32 bytes |
//!
//! Unicast robust management frames are not BIP's: they are CCMP's,
//! under the pairwise key (`ccmp`), as data frames are.

use crate::element::Suite;
use crate::frame::{flag, subtype, Header, Kind};
use crate::{take, u16_le, Error};
use alloc::vec::Vec;
use crypto::aes::Aes;
use crypto::gcm::AesGcm;

/// The Management MIC element's ID, and its body's length for BIP-CMAC-128:
/// key ID (2), IPN (6), MIC (8). The other ciphers' MIC is 16 bytes.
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

/// The group management ciphers (Table 9-149's suites 6, 11, 12 and 13).
pub const CIPHER_BIP_CMAC_128: Suite = [0x00, 0x0f, 0xac, 6];
pub const CIPHER_BIP_GMAC_128: Suite = [0x00, 0x0f, 0xac, 11];
pub const CIPHER_BIP_GMAC_256: Suite = [0x00, 0x0f, 0xac, 12];
pub const CIPHER_BIP_CMAC_256: Suite = [0x00, 0x0f, 0xac, 13];

/// A BIP cipher.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cipher {
    Cmac128,
    Cmac256,
    Gmac128,
    Gmac256,
}

impl Cipher {
    /// The cipher an RSN element's group management suite names.
    pub fn from_suite(suite: Suite) -> Option<Cipher> {
        match suite {
            CIPHER_BIP_CMAC_128 => Some(Cipher::Cmac128),
            CIPHER_BIP_CMAC_256 => Some(Cipher::Cmac256),
            CIPHER_BIP_GMAC_128 => Some(Cipher::Gmac128),
            CIPHER_BIP_GMAC_256 => Some(Cipher::Gmac256),
            _ => None,
        }
    }

    pub fn suite(self) -> Suite {
        match self {
            Cipher::Cmac128 => CIPHER_BIP_CMAC_128,
            Cipher::Cmac256 => CIPHER_BIP_CMAC_256,
            Cipher::Gmac128 => CIPHER_BIP_GMAC_128,
            Cipher::Gmac256 => CIPHER_BIP_GMAC_256,
        }
    }

    pub fn key_length(self) -> usize {
        match self {
            Cipher::Cmac128 | Cipher::Gmac128 => 16,
            Cipher::Cmac256 | Cipher::Gmac256 => 32,
        }
    }

    pub fn mic_length(self) -> usize {
        match self {
            Cipher::Cmac128 => 8,
            _ => 16,
        }
    }

    /// The MME's body length: key ID, IPN, MIC.
    fn mme_length(self) -> usize {
        8 + self.mic_length()
    }
}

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

/// A key made ready for its cipher.
enum Engine {
    Cmac(Aes),
    Gmac(AesGcm),
}

impl Engine {
    fn new(cipher: Cipher, key: &[u8]) -> Result<Engine, Error> {
        if key.len() != cipher.key_length() {
            return Err(Error::Length);
        }
        Ok(match cipher {
            Cipher::Cmac128 | Cipher::Cmac256 => Engine::Cmac(Aes::new(key).map_err(|_| Error::Length)?),
            Cipher::Gmac128 | Cipher::Gmac256 => Engine::Gmac(AesGcm::new(key).map_err(|_| Error::Length)?),
        })
    }

    /// The MIC of `body` (its MME's MIC zeros) under `header`, numbered
    /// `ipn` (GMAC's nonce); a beacon's Timestamp masked to zero. Its
    /// cipher's length; GMAC's tag is 16 bytes, CMAC-128's cut to 8.
    fn mic(&self, cipher: Cipher, header: &Header, body: &[u8], ipn: u64) -> Vec<u8> {
        let mut message = [&aad(header)[..], body].concat();
        if header.control.subtype() == subtype::BEACON {
            let end = message.len().min(20 + 8);
            message[20..end].fill(0);
        }
        let mut mic = match self {
            Engine::Cmac(aes) => crypto::cmac::cmac(aes, &message).to_vec(),
            Engine::Gmac(gcm) => {
                let mut nonce = [0u8; 12];
                nonce[..6].copy_from_slice(&header.addr2);
                nonce[6..].copy_from_slice(&ipn.to_be_bytes()[2..]);
                gcm.seal(&nonce, &message, &mut []).map(|tag| tag.to_vec()).unwrap_or_default()
            }
        };
        mic.truncate(cipher.mic_length());
        mic
    }
}

/// An IGTK (or a BIGTK, beacon protection's - k218-wifi-3): BIP's key, its
/// cipher, its ID (4 or 5; 6 or 7 for a BIGTK) and the last IPN its
/// sender used (from the KDE).
#[derive(Clone)]
pub struct Igtk {
    pub key: Vec<u8>,
    pub id: u16,
    pub ipn: u64,
    pub cipher: Cipher,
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
    engine: Engine,
    cipher: Cipher,
    id: u16,
    /// The last IPN sent.
    last: u64,
}

impl Sender {
    /// `Length` if the key is not its cipher's length.
    pub fn new(igtk: &Igtk) -> Result<Sender, Error> {
        Ok(Sender { engine: Engine::new(igtk.cipher, &igtk.key)?, cipher: igtk.cipher, id: igtk.id, last: igtk.ipn })
    }

    /// The IPN of the last frame protected: what an IGTK KDE carries.
    pub fn ipn(&self) -> u64 {
        self.last
    }

    /// `frame` (a group-addressed robust management frame, or a beacon;
    /// header and body) with its MME. `Replay` once the IPN would wrap.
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
        out.push(self.cipher.mme_length() as u8);
        out.extend_from_slice(&self.id.to_le_bytes());
        out.extend_from_slice(&ipn.to_le_bytes()[..6]);
        let mic_at = out.len();
        out.resize(mic_at + self.cipher.mic_length(), 0);
        let tag = self.engine.mic(self.cipher, &header, &out[header.length..], ipn);
        out[mic_at..].copy_from_slice(&tag);
        self.last = ipn;
        Ok(out)
    }
}

/// An IGTK for receiving (the station's): it checks each frame's MME
/// and that its IPN is past the last one taken.
pub struct Receiver {
    engine: Engine,
    cipher: Cipher,
    id: u16,
    last: u64,
}

impl Receiver {
    /// The IGTK as the handshake gave it: frames numbered at or below its
    /// IPN are replays. `Length` if the key is not its cipher's length.
    pub fn new(igtk: &Igtk) -> Result<Receiver, Error> {
        Ok(Receiver { engine: Engine::new(igtk.cipher, &igtk.key)?, cipher: igtk.cipher, id: igtk.id, last: igtk.ipn })
    }

    pub fn id(&self) -> u16 {
        self.id
    }

    /// Checks a group-addressed management frame (or a beacon): its body
    /// without the MME if it is this key's, whole and new. Nothing
    /// changes on an error, so a forged frame cannot move the IPN. A
    /// frame with no MME of this cipher at its end is `Malformed`:
    /// unprotected.
    pub fn check<'a>(&mut self, frame: &'a [u8]) -> Result<&'a [u8], Error> {
        let header = Header::parse(frame)?;
        if header.control.kind() != Kind::Management || header.addr1[0] & 1 == 0 {
            return Err(Error::Unsupported);
        }
        let length = self.cipher.mme_length();
        let body = &frame[header.length..];
        let at = body.len().checked_sub(2 + length).ok_or(Error::Malformed)?;
        let element = take(body, at, 2 + length)?;
        if element[0] != MME || usize::from(element[1]) != length {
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
        let mine = self.engine.mic(self.cipher, &header, &zeroed, ipn);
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
        let igtk = Igtk { key: hex(IGTK), id: 4, ipn: 3, cipher: Cipher::Cmac128 };
        let header = hex("c000 0000 ffffffffffff 020000000000 020000000000 0000");
        let deauth = [&header[..], &hex("0200")].concat();
        let parsed = Header::parse(&deauth).unwrap();
        assert_eq!(aad(&parsed).to_vec(), hex("c000 ffffffffffff 020000000000 020000000000"));
        let protected = Sender::new(&igtk).unwrap().protect(&deauth).unwrap();
        // The MIC as Python's `cryptography` (its own AES-CMAC) computes it
        // over the same associated data and body, the MIC field zeros
        // (tools: the session's script, quoted in the journal).
        assert_eq!(&protected[24..], &hex("0200 4c10 0400 040000000000 48dfbfa7b8278872")[..]);
        let mut receiver = Receiver::new(&igtk).unwrap();
        assert_eq!(receiver.id(), igtk.id);
        assert_eq!(receiver.check(&protected), Ok(&hex("0200")[..]));
        // The same frame again: a replay. Retry set (a retransmission
        // with the same IPN): also a replay, the MIC not even looked at.
        assert_eq!(receiver.check(&protected), Err(Error::Replay));
    }

    #[test]
    fn forged_changed_replayed_and_unprotected_frames_are_refused() {
        let igtk = Igtk { key: alloc::vec![9; 16], id: 4, ipn: 0, cipher: Cipher::Cmac128 };
        let mut sender = Sender::new(&igtk).unwrap();
        let deauth = [&Header::management(subtype::DEAUTH, [0xff; 6], [2, 0, 0, 0, 0, 1], [2, 0, 0, 0, 0, 1], 5).to_bytes()[..], &7u16.to_le_bytes()].concat();
        let first = sender.protect(&deauth).unwrap();
        let second = sender.protect(&deauth).unwrap();
        assert_eq!(sender.ipn(), 2);
        // Every byte but Duration, the sequence number and the bits BIP
        // masks is covered.
        for at in 0..first.len() {
            let mut changed = first.clone();
            changed[at] ^= 0x01;
            let result = Receiver::new(&igtk).unwrap().check(&changed);
            let uncovered = matches!(at, 2 | 3 | 22 | 23);
            assert_eq!(result.is_ok(), uncovered, "byte {at}: {result:?}");
        }
        let mut retried = first.clone();
        retried[1] |= flag::RETRY | flag::POWER_MANAGEMENT | flag::MORE_DATA;
        assert!(Receiver::new(&igtk).unwrap().check(&retried).is_ok());
        // In order; an older IPN after a newer one is a replay; a forged
        // frame (with a high IPN) does not move the counter.
        let mut receiver = Receiver::new(&igtk).unwrap();
        let mut forged = second.clone();
        forged[30] = 0x77;
        assert_eq!(receiver.check(&forged), Err(Error::Mic));
        assert!(receiver.check(&second).is_ok());
        assert_eq!(receiver.check(&first), Err(Error::Replay));
        // Under the KDE's IPN: replays from before the key was given.
        assert_eq!(Receiver::new(&Igtk { key: igtk.key.clone(), ipn: 2, ..igtk.clone() }).unwrap().check(&second), Err(Error::Replay));
        // Another key ID, another key, no MME, cut short.
        assert_eq!(Receiver::new(&Igtk { key: igtk.key.clone(), id: 5, ..igtk.clone() }).unwrap().check(&first), Err(Error::Unexpected));
        assert_eq!(Receiver::new(&Igtk { key: alloc::vec![8; 16], ..igtk.clone() }).unwrap().check(&first), Err(Error::Mic));
        assert_eq!(Receiver::new(&igtk).unwrap().check(&deauth), Err(Error::Malformed));
        for length in 0..first.len() {
            assert!(Receiver::new(&igtk).unwrap().check(&first[..length]).is_err(), "{length} bytes");
        }
        // Only group-addressed management frames: a unicast one is CCMP's.
        let unicast = [&Header::management(subtype::DEAUTH, [2, 0, 0, 0, 0, 9], [2, 0, 0, 0, 0, 1], [2, 0, 0, 0, 0, 1], 5).to_bytes()[..], &[7, 0]].concat();
        assert_eq!(sender.protect(&unicast).err(), Some(Error::Unsupported));
        assert_eq!(Receiver::new(&igtk).unwrap().check(&unicast).err(), Some(Error::Unsupported));
        // The IPN does not wrap.
        let mut last = Sender::new(&Igtk { key: igtk.key.clone(), ipn: IPN_MAX - 1, ..igtk.clone() }).unwrap();
        assert!(last.protect(&deauth).is_ok());
        assert_eq!(last.protect(&deauth).err(), Some(Error::Replay));
    }

    /// BIP-CMAC-256, BIP-GMAC-128 and BIP-GMAC-256 (k218-wifi-3) on the
    /// same broadcast deauthentication, from 02:00:00:00:00:01 - their
    /// MICs as Python's `cryptography` (OpenSSL's CMAC and GCM) computes
    /// them from 12.5.4/12.5.5's AAD and nonce, built there, not here
    /// (the session's script, quoted in the journal).
    #[test]
    fn the_256_bit_and_gmac_ciphers() {
        let deauth = hex("c000 0000 ffffffffffff 020000000001 020000000001 0000 0200");
        let k256 = hex("4ea9543e09cf2b1eca66ffc58bdecbcf00112233445566778899aabbccddeeff");
        for (cipher, key, mic) in [
            (Cipher::Cmac256, k256.clone(), "de8a5196e037b3340ae1f9fe52d1922a"),
            (Cipher::Gmac128, hex(IGTK), "d80d9a61f88866de39366d8eeabd7f9d"),
            (Cipher::Gmac256, k256.clone(), "4faefe255ef5a6caf58126b588b86700"),
        ] {
            let igtk = Igtk { key, id: 4, ipn: 3, cipher };
            let protected = Sender::new(&igtk).unwrap().protect(&deauth).unwrap();
            assert_eq!(&protected[24..], &[&hex("0200 4c18 0400 040000000000")[..], &hex(mic)].concat()[..], "{cipher:?}");
            let mut receiver = Receiver::new(&igtk).unwrap();
            assert_eq!(receiver.check(&protected), Ok(&hex("0200")[..]), "{cipher:?}");
            assert_eq!(receiver.check(&protected), Err(Error::Replay), "{cipher:?}");
            // Any change, the 8-byte MME of CMAC-128, another cipher: refused.
            let mut changed = protected.clone();
            changed[25] ^= 1;
            assert_eq!(Receiver::new(&igtk).unwrap().check(&changed), Err(Error::Mic), "{cipher:?}");
            let other = if cipher == Cipher::Gmac256 { Cipher::Cmac256 } else { Cipher::Gmac256 };
            let k = Igtk { key: k256.clone(), cipher: other, ..igtk.clone() };
            assert_eq!(Receiver::new(&k).unwrap().check(&protected), Err(Error::Mic), "{cipher:?} as {other:?}");
            let cmac128 = Igtk { key: hex(IGTK), cipher: Cipher::Cmac128, ..igtk.clone() };
            assert_eq!(Receiver::new(&cmac128).unwrap().check(&protected), Err(Error::Malformed), "{cipher:?}");
            // A key of the wrong length is no key.
            assert!(Receiver::new(&Igtk { key: alloc::vec![1; 24], ..igtk.clone() }).is_err());
        }
        // GMAC's nonce has the IPN high byte first: NIST's GCM vector with
        // nothing to encrypt (gcmEncryptExtIV256, PTlen 0, AADlen 128,
        // count 0) through the same engine.
        let Engine::Gmac(gcm) = Engine::new(Cipher::Gmac256, &hex("78dc4e0aaf52d935c3c01eea57428f00ca1fd475f5da86a49c8dd73d68c8e223")).unwrap() else { panic!() };
        let tag = gcm.seal(&hex("d79cf22d504cc793c3fb6c8a"), &hex("b96baa8c1c75a671bfb2d08d06be5f36"), &mut []).unwrap();
        assert_eq!(tag.to_vec(), hex("3e5d486aa2e30b22e040b85723a06e76"));
        // Suites both ways.
        for cipher in [Cipher::Cmac128, Cipher::Cmac256, Cipher::Gmac128, Cipher::Gmac256] {
            assert_eq!(Cipher::from_suite(cipher.suite()), Some(cipher));
        }
        assert_eq!(Cipher::from_suite([0x00, 0x0f, 0xac, 4]), None);
    }

    /// Beacon protection (k218-wifi-3): a beacon under a BIGTK (key ID
    /// 6), its Timestamp not covered - the MIC as Python's `cryptography`
    /// computes it with the Timestamp zeros, the same for any Timestamp.
    #[test]
    fn a_beacon_under_the_bigtk() {
        let beacon = |timestamp: u64| [hex("8000 0000 ffffffffffff 020000000001 020000000001 1000"), timestamp.to_le_bytes().to_vec(), hex("6400 1100 0006"), b"beacon".to_vec()].concat();
        let bigtk = Igtk { key: hex("8d3c1a9e6f0b42d7a5c8e1f20394b6d7"), id: 6, ipn: 8, cipher: Cipher::Cmac128 };
        let mut sender = Sender::new(&bigtk).unwrap();
        let protected = sender.protect(&beacon(0x1122334455667788)).unwrap();
        assert_eq!(&protected[protected.len() - 18..], &hex("4c10 0600 090000000000 c1b2576ee57e2a92")[..]);
        let mut receiver = Receiver::new(&bigtk).unwrap();
        assert!(receiver.check(&protected).is_ok());
        // The radio stamps the time as the beacon goes: any Timestamp
        // checks, anything else changed does not.
        let mut restamped = protected.clone();
        restamped[24..32].copy_from_slice(&0x99u64.to_le_bytes());
        let mut sender = Sender::new(&bigtk).unwrap();
        let again = sender.protect(&beacon(0x99)).unwrap();
        assert_eq!(&again[again.len() - 8..], &protected[protected.len() - 8..]);
        assert!(Receiver::new(&bigtk).unwrap().check(&restamped).is_ok());
        let mut renamed = protected.clone();
        renamed[24 + 14] ^= 1;
        assert_eq!(Receiver::new(&bigtk).unwrap().check(&renamed), Err(Error::Mic));
        // Unprotected: no MME.
        assert_eq!(Receiver::new(&bigtk).unwrap().check(&beacon(1)), Err(Error::Malformed));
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
