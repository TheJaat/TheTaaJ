//! 802.11r fast BSS transition (k218-auth-1): the key hierarchy, the
//! Mobility Domain and Fast BSS Transition elements, the FTE's MIC and
//! the group keys it carries - 802.11-2020 12.7.1.7, 13, 9.4.2.46-47.
//!
//! ```text
//!   XXKey (the PSK, or the MSK's second 256 bits)
//!     PMK-R0  = L(KDF-SHA256(XXKey, "FT-R0", SSIDlen||SSID||MDID||R0KHlen||R0KH-ID||S0KH-ID), 0, 256)
//!     salt    = the next 128 bits;  PMKR0Name = Truncate-128(SHA-256("FT-R0N" || salt))
//!     PMK-R1  = KDF-SHA256(PMK-R0, "FT-R1", R1KH-ID || S1KH-ID)
//!               PMKR1Name = Truncate-128(SHA-256("FT-R1N" || PMKR0Name || R1KH-ID || S1KH-ID))
//!     PTK     = KDF-SHA256(PMK-R1, "FT-PTK", SNonce || ANonce || BSSID || STA-ADDR)
//! ```
//!
//! The station is the S0KH and S1KH (its own address both): it keeps
//! PMK-R0 for the mobility domain and makes a PMK-R1 for each access
//! point it moves to; the access point named R1KH-ID gets the same PMK-R1
//! from the R0KH (in `sim`, the access points of one mobility domain
//! share a key holder).
//!
//! The roam over the air: an FT authentication (algorithm 2) - the
//! station's RSNE naming PMKR0Name, the MDE, an FTE with its SNonce and
//! R0KH-ID; the access point's answer adds its ANonce and R1KH-ID - then
//! the Reassociation Request and Response, their FTEs under a MIC
//! (AES-128-CMAC with the KCK over STA || BSSID || sequence (5, 6) ||
//! RSNE || MDE || FTE with its MIC zero), the response carrying the GTK,
//! IGTK and BIGTK wrapped under the KEK. No 4-way handshake.

use crate::keys::{kdf_sha256, Ptk};
use crate::{take, Error, Mac};
use alloc::vec::Vec;
use crypto::aes::Aes;
use crypto::sha2::Sha256;

/// The elements' IDs.
pub const MDE: u8 = 54;
pub const FTE: u8 = 55;
/// FT's authentication algorithm.
pub const AUTH_FT: u16 = 2;
/// The FTE's subelements (9.4.2.47).
pub const R1KH_ID: u8 = 1;
pub const GTK: u8 = 2;
pub const R0KH_ID: u8 = 3;
pub const IGTK: u8 = 4;
pub const BIGTK: u8 = 6;
/// The MIC's transaction sequence numbers: the reassociation request's
/// and response's (13.8.4, 13.8.5).
pub const SEQUENCE_REQUEST: u8 = 5;
pub const SEQUENCE_RESPONSE: u8 = 6;
/// The longest R0KH-ID.
pub const R0KH_ID_MAX: usize = 48;
/// The MDE's FT Capability and Policy: FT over the DS (not done here).
pub const OVER_DS: u8 = 0x01;

/// The Mobility Domain element: its MDID and FT capability and policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mde {
    pub mdid: [u8; 2],
    pub capability: u8,
}

impl Mde {
    pub fn parse(body: &[u8]) -> Result<Mde, Error> {
        let body = take(body, 0, 3)?;
        Ok(Mde { mdid: [body[0], body[1]], capability: body[2] })
    }

    pub fn body(&self) -> [u8; 3] {
        [self.mdid[0], self.mdid[1], self.capability]
    }

    /// The whole element.
    pub fn to_element(&self) -> Vec<u8> {
        let mut out = alloc::vec![MDE, 3];
        out.extend_from_slice(&self.body());
        out
    }
}

/// The Fast BSS Transition element.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fte {
    /// MIC Control's element count: how many elements the MIC covers
    /// (RSNE, MDE, FTE: 3), or 0 for an FTE with no MIC.
    pub element_count: u8,
    pub mic: [u8; 16],
    pub anonce: [u8; 32],
    pub snonce: [u8; 32],
    pub r1kh_id: Option<Mac>,
    pub r0kh_id: Option<Vec<u8>>,
    /// The subelements' bodies, the keys in them wrapped.
    pub gtk: Option<Vec<u8>>,
    pub igtk: Option<Vec<u8>>,
    pub bigtk: Option<Vec<u8>>,
}

impl Fte {
    /// The element's body read: its fixed fields, then its subelements -
    /// each known one at most once, R1KH-ID 6 bytes, R0KH-ID 1 to 48.
    pub fn parse(body: &[u8]) -> Result<Fte, Error> {
        let fixed = take(body, 0, 82)?;
        let mut fte = Fte { element_count: fixed[1], ..Fte::default() };
        fte.mic.copy_from_slice(&fixed[2..18]);
        fte.anonce.copy_from_slice(&fixed[18..50]);
        fte.snonce.copy_from_slice(&fixed[50..82]);
        let mut at = 82;
        while at < body.len() {
            let id = body[at];
            let length = usize::from(*body.get(at + 1).ok_or(Error::Truncated)?);
            let data = take(body, at + 2, length)?;
            let twice = || Error::Malformed;
            match id {
                R1KH_ID if length == 6 && fte.r1kh_id.is_none() => fte.r1kh_id = Some(crate::mac(data, 0)?),
                R0KH_ID if (1..=R0KH_ID_MAX).contains(&length) && fte.r0kh_id.is_none() => fte.r0kh_id = Some(data.to_vec()),
                GTK if fte.gtk.is_none() => fte.gtk = Some(data.to_vec()),
                IGTK if fte.igtk.is_none() => fte.igtk = Some(data.to_vec()),
                BIGTK if fte.bigtk.is_none() => fte.bigtk = Some(data.to_vec()),
                R1KH_ID | R0KH_ID | GTK | IGTK | BIGTK => return Err(twice()),
                // (OCI and others: passed over.)
                _ => {}
            }
            at += 2 + length;
        }
        Ok(fte)
    }

    /// The whole element.
    pub fn to_element(&self) -> Result<Vec<u8>, Error> {
        let mut body = Vec::with_capacity(200);
        body.extend_from_slice(&[0, self.element_count]);
        body.extend_from_slice(&self.mic);
        body.extend_from_slice(&self.anonce);
        body.extend_from_slice(&self.snonce);
        let mut sub = |id: u8, data: &[u8]| -> Result<(), Error> { crate::element::push(&mut body, id, data) };
        if let Some(r1kh) = self.r1kh_id {
            sub(R1KH_ID, &r1kh)?;
        }
        if let Some(gtk) = self.gtk.as_ref() {
            sub(GTK, gtk)?;
        }
        if let Some(r0kh) = self.r0kh_id.as_ref() {
            sub(R0KH_ID, r0kh)?;
        }
        if let Some(igtk) = self.igtk.as_ref() {
            sub(IGTK, igtk)?;
        }
        if let Some(bigtk) = self.bigtk.as_ref() {
            sub(BIGTK, bigtk)?;
        }
        let mut out = Vec::with_capacity(body.len() + 2);
        crate::element::push(&mut out, FTE, &body)?;
        Ok(out)
    }

    /// The same with its MIC zero, as the MIC is computed over it.
    pub fn without_mic(&self) -> Result<Vec<u8>, Error> {
        Fte { mic: [0; 16], ..self.clone() }.to_element()
    }
}

/// PMK-R0 and its name: wiped when dropped.
pub struct PmkR0 {
    pub key: [u8; 32],
    pub name: [u8; 16],
}

impl Drop for PmkR0 {
    fn drop(&mut self) {
        crypto::ct::wipe(&mut self.key);
    }
}

/// PMK-R1 and its name: wiped when dropped.
pub struct PmkR1 {
    pub key: [u8; 32],
    pub name: [u8; 16],
}

impl Drop for PmkR1 {
    fn drop(&mut self) {
        crypto::ct::wipe(&mut self.key);
    }
}

fn truncated_sha256(parts: &[&[u8]]) -> [u8; 16] {
    let mut sha = Sha256::new();
    for part in parts {
        sha.update(part);
    }
    let digest = sha.finish();
    let mut out = [0u8; 16];
    out.copy_from_slice(&digest[..16]);
    out
}

/// PMK-R0 and PMKR0Name (12.7.1.7.3) from XXKey - the PSK, or the MSK's
/// second 256 bits - for the station `s0kh_id`.
pub fn pmk_r0(xxkey: &[u8; 32], ssid: &[u8], mdid: [u8; 2], r0kh_id: &[u8], s0kh_id: Mac) -> Result<PmkR0, Error> {
    if !(1..=crate::element::SSID_MAX).contains(&ssid.len()) || !(1..=R0KH_ID_MAX).contains(&r0kh_id.len()) {
        return Err(Error::Length);
    }
    let mut context = Vec::with_capacity(1 + ssid.len() + 2 + 1 + r0kh_id.len() + 6);
    context.push(ssid.len() as u8);
    context.extend_from_slice(ssid);
    context.extend_from_slice(&mdid);
    context.push(r0kh_id.len() as u8);
    context.extend_from_slice(r0kh_id);
    context.extend_from_slice(&s0kh_id);
    let mut data = [0u8; 48];
    kdf_sha256(xxkey, b"FT-R0", &context, &mut data);
    let mut r0 = PmkR0 { key: [0; 32], name: truncated_sha256(&[b"FT-R0N", &data[32..]]) };
    r0.key.copy_from_slice(&data[..32]);
    crypto::ct::wipe(&mut data);
    Ok(r0)
}

/// PMK-R1 and PMKR1Name (12.7.1.7.4) for the access point `r1kh_id` and
/// the station `s1kh_id`.
pub fn pmk_r1(r0: &PmkR0, r1kh_id: Mac, s1kh_id: Mac) -> PmkR1 {
    let mut context = [0u8; 12];
    context[..6].copy_from_slice(&r1kh_id);
    context[6..].copy_from_slice(&s1kh_id);
    let mut r1 = PmkR1 { key: [0; 32], name: truncated_sha256(&[b"FT-R1N", &r0.name, &r1kh_id, &s1kh_id]) };
    kdf_sha256(&r0.key, b"FT-R1", &context, &mut r1.key);
    r1
}

/// The PTK (12.7.1.7.5): KCK, KEK and TK of 128 bits each (CCMP).
pub fn ptk(r1: &[u8; 32], snonce: &[u8; 32], anonce: &[u8; 32], bssid: &Mac, sta: &Mac) -> Ptk {
    let mut context = [0u8; 76];
    context[..32].copy_from_slice(snonce);
    context[32..64].copy_from_slice(anonce);
    context[64..70].copy_from_slice(bssid);
    context[70..].copy_from_slice(sta);
    let mut out = [0u8; 48];
    kdf_sha256(r1, b"FT-PTK", &context, &mut out);
    let mut ptk = Ptk { kck: [0; 16], kek: [0; 16], tk: [0; 16] };
    ptk.kck.copy_from_slice(&out[..16]);
    ptk.kek.copy_from_slice(&out[16..32]);
    ptk.tk.copy_from_slice(&out[32..]);
    crypto::ct::wipe(&mut out);
    ptk
}

/// The FTE's MIC (13.8.4, 13.8.5): AES-128-CMAC under the KCK over the
/// station's address, the access point's, the transaction sequence
/// number, and the RSNE, MDE and FTE (its MIC zero), whole.
pub fn mic(kck: &[u8; 16], sta: &Mac, bssid: &Mac, sequence: u8, rsne: &[u8], mde: &[u8], fte_without_mic: &[u8]) -> [u8; 16] {
    let mut data = Vec::with_capacity(13 + rsne.len() + mde.len() + fte_without_mic.len());
    data.extend_from_slice(sta);
    data.extend_from_slice(bssid);
    data.push(sequence);
    data.extend_from_slice(rsne);
    data.extend_from_slice(mde);
    data.extend_from_slice(fte_without_mic);
    let aes = Aes::new(kck).expect("a 16-byte key");
    crypto::cmac::cmac(&aes, &data)
}

fn wrap(kek: &[u8; 16], key: &[u8]) -> Result<Vec<u8>, Error> {
    let aes = Aes::new(kek).map_err(|_| Error::Length)?;
    let mut out = alloc::vec![0u8; key.len() + 8];
    crypto::keywrap::wrap(&aes, key, &mut out).map_err(|_| Error::Length)?;
    Ok(out)
}

fn unwrap(kek: &[u8; 16], wrapped: &[u8]) -> Result<Vec<u8>, Error> {
    if wrapped.len() < 24 || wrapped.len() % 8 != 0 {
        return Err(Error::Malformed);
    }
    let aes = Aes::new(kek).map_err(|_| Error::Length)?;
    let mut out = alloc::vec![0u8; wrapped.len() - 8];
    // The key wrap's check fails for a key not wrapped under this KEK.
    crypto::keywrap::unwrap(&aes, wrapped, &mut out).map_err(|_| Error::Mic)?;
    Ok(out)
}

/// A GTK subelement's body: Key Info (its key ID), Key Length, RSC, and
/// the key wrapped under the KEK. (16-byte keys need no padding.)
pub fn gtk_subelement(kek: &[u8; 16], id: u8, rsc: u64, key: &[u8]) -> Result<Vec<u8>, Error> {
    let mut out = Vec::with_capacity(11 + key.len() + 8);
    out.extend_from_slice(&u16::from(id & 3).to_le_bytes());
    out.push(key.len() as u8);
    out.extend_from_slice(&rsc.to_le_bytes());
    out.extend_from_slice(&wrap(kek, key)?);
    Ok(out)
}

/// A GTK subelement read: its key ID, RSC and key.
pub fn read_gtk(kek: &[u8; 16], body: &[u8]) -> Result<(u8, u64, Vec<u8>), Error> {
    let head = take(body, 0, 11)?;
    let id = head[0] & 3;
    let length = usize::from(head[2]);
    let rsc = u64::from_le_bytes(head[3..11].try_into().map_err(|_| Error::Truncated)?);
    let mut key = unwrap(kek, &body[11..])?;
    if length > key.len() || id == 0 {
        crypto::ct::wipe(&mut key);
        return Err(Error::Malformed);
    }
    key.truncate(length);
    Ok((id, rsc, key))
}

/// An IGTK or BIGTK subelement's body: Key ID, IPN (6 bytes), Key
/// Length, the key wrapped.
pub fn igtk_subelement(kek: &[u8; 16], id: u16, ipn: u64, key: &[u8]) -> Result<Vec<u8>, Error> {
    let mut out = Vec::with_capacity(9 + key.len() + 8);
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(&ipn.to_le_bytes()[..6]);
    out.push(key.len() as u8);
    out.extend_from_slice(&wrap(kek, key)?);
    Ok(out)
}

/// An IGTK or BIGTK subelement read: its key ID, IPN and key.
pub fn read_igtk(kek: &[u8; 16], body: &[u8]) -> Result<(u16, u64, Vec<u8>), Error> {
    let head = take(body, 0, 9)?;
    let id = u16::from_le_bytes([head[0], head[1]]);
    let mut ipn = [0u8; 8];
    ipn[..6].copy_from_slice(&head[2..8]);
    let length = usize::from(head[8]);
    let mut key = unwrap(kek, &body[9..])?;
    if length != key.len() {
        crypto::ct::wipe(&mut key);
        return Err(Error::Malformed);
    }
    Ok((id, u64::from_le_bytes(ipn), key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hex;

    /// The key hierarchy against an independent computation: Python's
    /// hashlib and hmac, from 802.11-2020 12.7.1.7's formulas (the
    /// standard's Annex J has no FT vector to be had here, hostapd's
    /// module tests none either), for an FT-PSK join of "TheTaaJ-ft".
    #[test]
    fn the_key_hierarchy_as_computed_elsewhere() {
        let xxkey = crate::keys::psk(b"taaj-ft-test-pass", b"TheTaaJ-ft").unwrap();
        assert_eq!(xxkey.to_vec(), hex(XXKEY));
        let sta = [0x02, 0x54, 0x61, 0x61, 0x4a, 0x01];
        let r1kh = [0x02, 0x54, 0x61, 0x61, 0x4a, 0xa9];
        let r0 = pmk_r0(&xxkey, b"TheTaaJ-ft", [0x54, 0x61], b"r0kh.taaj.test", sta).unwrap();
        assert_eq!(r0.key.to_vec(), hex(PMK_R0));
        assert_eq!(r0.name.to_vec(), hex(PMK_R0_NAME));
        let r1 = pmk_r1(&r0, r1kh, sta);
        assert_eq!(r1.key.to_vec(), hex(PMK_R1));
        assert_eq!(r1.name.to_vec(), hex(PMK_R1_NAME));
        let snonce: [u8; 32] = core::array::from_fn(|i| i as u8);
        let anonce: [u8; 32] = core::array::from_fn(|i| 0x80 + i as u8);
        let ptk = ptk(&r1.key, &snonce, &anonce, &r1kh, &sta);
        assert_eq!([&ptk.kck[..], &ptk.kek, &ptk.tk].concat(), hex(PTK));
        // The same through the AKM, as the 4-way handshake makes it.
        let through = crate::keys::Akm::FtPsk.ptk(&r1.key, &r1kh, &sta, &anonce, &snonce);
        assert_eq!([&through.kck[..], &through.kek, &through.tk].concat(), hex(PTK));
        // The MIC over three elements.
        let mic = mic(&ptk.kck, &sta, &r1kh, SEQUENCE_REQUEST, &[48, 2, 1, 0], &[54, 3, 0x54, 0x61, 0], &[55, 2, 0, 3]);
        assert_eq!(mic.to_vec(), hex(MIC));
        // Each input matters.
        assert_ne!(pmk_r0(&xxkey, b"TheTaaJ-fu", [0x54, 0x61], b"r0kh.taaj.test", sta).unwrap().key, r0.key);
        assert_ne!(pmk_r0(&xxkey, b"TheTaaJ-ft", [0x54, 0x62], b"r0kh.taaj.test", sta).unwrap().name, r0.name);
        assert_ne!(pmk_r1(&r0, sta, r1kh).key, r1.key);
        assert_eq!(pmk_r0(&xxkey, b"", [0, 0], b"x", sta).err(), Some(Error::Length));
        assert_eq!(pmk_r0(&xxkey, b"x", [0, 0], &[1; 49], sta).err(), Some(Error::Length));
    }

    // Python's hashlib and hmac (and OpenSSL's CMAC for the MIC): the
    // values of the test above, computed from the formulas alone.
    const XXKEY: &str = "20a83677b4381d644f152355d8bfa25ef533a5635a77e4a3012977aa10787fa6";
    const PMK_R0: &str = "ed3735dd0600bcb4c3d6d799ad2227dec69fe5234ba53514bd56eb4d29aaf74d";
    const PMK_R0_NAME: &str = "d40ba1d8d94d1832cbf755b41ed4ea20";
    const PMK_R1: &str = "a46fd94e5ebe5d9c22a89537c8243527f1349873411ebeeb8f9d7a0b8f6ebd79";
    const PMK_R1_NAME: &str = "e61407ed3a679ed8037fcbc711ecd07d";
    const PTK: &str = "5dd9ac29075cfb62b10c0207018b6bc178b1d42ca2603a6695194c1bd7c2b40d816deab35451cc4219ab64376eda4edc";
    const MIC: &str = "4b9010ea7f03438b0d4c36c9e58967ef";

    #[test]
    fn elements_are_written_and_read_back() {
        let mde = Mde { mdid: [0x54, 0x61], capability: 0 };
        assert_eq!(mde.to_element(), [54, 3, 0x54, 0x61, 0]);
        assert_eq!(Mde::parse(&[1, 2, 3, 4]).unwrap(), Mde { mdid: [1, 2], capability: 3 });
        assert_eq!(Mde::parse(&[1, 2]), Err(Error::Truncated));
        let fte = Fte { element_count: 3, mic: [7; 16], anonce: [1; 32], snonce: [2; 32], r1kh_id: Some([9; 6]), r0kh_id: Some(b"r0kh".to_vec()), gtk: Some(alloc::vec![5; 35]), igtk: None, bigtk: None };
        let element = fte.to_element().unwrap();
        assert_eq!(element[0], FTE);
        assert_eq!(Fte::parse(&element[2..]).unwrap(), fte);
        assert_eq!(fte.without_mic().unwrap()[4..20], [0; 16]);
        // Twice, cut short, or of the wrong length.
        let mut twice = element[2..].to_vec();
        twice.extend_from_slice(&[R1KH_ID, 6, 1, 2, 3, 4, 5, 6]);
        assert_eq!(Fte::parse(&twice), Err(Error::Malformed));
        assert_eq!(Fte::parse(&element[2..element.len() - 1]), Err(Error::Truncated));
        let mut short_r1 = element[2..84].to_vec();
        short_r1.extend_from_slice(&[R1KH_ID, 5, 1, 2, 3, 4, 5]);
        assert_eq!(Fte::parse(&short_r1), Err(Error::Malformed));
        assert_eq!(Fte::parse(&[0; 81]), Err(Error::Truncated));
        // An unknown subelement is passed over.
        let mut other = element[2..84].to_vec();
        other.extend_from_slice(&[5, 2, 0, 0]);
        assert!(Fte::parse(&other).is_ok());
    }

    #[test]
    fn group_keys_wrapped_and_unwrapped() {
        let kek = [3u8; 16];
        let gtk = gtk_subelement(&kek, 2, 77, &[8; 16]).unwrap();
        assert_eq!(gtk.len(), 11 + 24);
        assert_eq!(read_gtk(&kek, &gtk).unwrap(), (2, 77, alloc::vec![8; 16]));
        assert_eq!(read_gtk(&[4; 16], &gtk), Err(Error::Mic));
        let igtk = igtk_subelement(&kek, 4, 0x0102_0304_0506, &[6; 16]).unwrap();
        assert_eq!(read_igtk(&kek, &igtk).unwrap(), (4, 0x0102_0304_0506, alloc::vec![6; 16]));
        let mut cut = igtk.clone();
        cut.pop();
        assert_eq!(read_igtk(&kek, &cut), Err(Error::Malformed));
        assert_eq!(read_gtk(&kek, &gtk_subelement(&kek, 0, 0, &[8; 16]).unwrap()), Err(Error::Malformed));
    }
}
