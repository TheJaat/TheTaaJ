//! Information elements (802.11-2020 9.4.2): a byte of ID, a byte of
//! length, and that many bytes - the SSID, the rates, and the RSN
//! element that says which ciphers and key management a network uses.

use crate::{take, u16_le, Error};
use alloc::vec::Vec;

pub const SSID: u8 = 0;
pub const RATES: u8 = 1;
pub const DS_PARAMETERS: u8 = 3;
pub const RSN: u8 = 48;
pub const EXTENDED_RATES: u8 = 50;
/// The Timeout Interval element (9.4.2.49): a type (3, the association
/// comeback time) and a value in time units (k218-wifi-2).
pub const TIMEOUT_INTERVAL: u8 = 56;
/// The RSN Extension element (9.4.2.241): its first byte's bit 5 says
/// SAE's password element is made by hash-to-element (k218-wifi-1).
pub const RSNX: u8 = 244;
pub const RSNX_SAE_H2E: u8 = 0x20;
pub const VENDOR: u8 = 221;
/// The Extended Capabilities element (9.4.2.26), and its bit 84: Beacon
/// Protection Enabled (k218-wifi-3) - an access point that protects its
/// beacons says so in them, and a station that will check them says so
/// in its association request; then the BIGTK comes with the IGTK.
pub const EXTENDED_CAPABILITIES: u8 = 127;
pub const BEACON_PROTECTION_BIT: usize = 84;

/// The Extended Capabilities element with Beacon Protection Enabled.
pub fn beacon_protection_element() -> Vec<u8> {
    let mut body = alloc::vec![0u8; BEACON_PROTECTION_BIT / 8 + 1];
    body[BEACON_PROTECTION_BIT / 8] |= 1 << (BEACON_PROTECTION_BIT % 8);
    let mut out = alloc::vec![EXTENDED_CAPABILITIES, body.len() as u8];
    out.extend_from_slice(&body);
    out
}

/// The longest SSID: 32 bytes.
pub const SSID_MAX: usize = 32;

/// A frame's elements, checked once to lie whole inside it.
#[derive(Clone, Copy, Debug)]
pub struct Elements<'a> {
    bytes: &'a [u8],
}

impl<'a> Elements<'a> {
    /// The elements in `bytes`, which must hold whole ones only.
    pub fn new(bytes: &'a [u8]) -> Result<Elements<'a>, Error> {
        let mut at = 0;
        while at < bytes.len() {
            let length = *take(bytes, at + 1, 1)?.first().ok_or(Error::Truncated)? as usize;
            take(bytes, at + 2, length)?;
            at += 2 + length;
        }
        Ok(Elements { bytes })
    }

    /// Each element: its ID and its contents.
    pub fn iter(&self) -> impl Iterator<Item = (u8, &'a [u8])> {
        let bytes = self.bytes;
        let mut at = 0;
        core::iter::from_fn(move || {
            // (Checked whole by `new`.)
            let id = *bytes.get(at)?;
            let length = *bytes.get(at + 1)? as usize;
            let body = bytes.get(at + 2..at + 2 + length)?;
            at += 2 + length;
            Some((id, body))
        })
    }

    /// The first element with this ID.
    pub fn get(&self, id: u8) -> Option<&'a [u8]> {
        self.iter().find(|(element, _)| *element == id).map(|(_, body)| body)
    }

    /// Whether its Extended Capabilities say Beacon Protection Enabled
    /// (k218-wifi-3).
    pub fn beacon_protection(&self) -> bool {
        self.get(EXTENDED_CAPABILITIES).and_then(|body| body.get(BEACON_PROTECTION_BIT / 8)).is_some_and(|byte| byte & (1 << (BEACON_PROTECTION_BIT % 8)) != 0)
    }

    /// The SSID (empty for a hidden network's beacon).
    pub fn ssid(&self) -> Option<&'a [u8]> {
        self.get(SSID).filter(|ssid| ssid.len() <= SSID_MAX)
    }

    /// The channel, from the DS Parameter Set.
    pub fn channel(&self) -> Option<u8> {
        self.get(DS_PARAMETERS).and_then(|ds| ds.first().copied())
    }

    /// Whether the RSN Extension element says SAE hash-to-element: a
    /// station then makes SAE's PWE that way; else by hunting and
    /// pecking (12.4.4.2).
    pub fn sae_h2e(&self) -> bool {
        self.get(RSNX).and_then(|rsnx| rsnx.first()).is_some_and(|&first| first & RSNX_SAE_H2E != 0)
    }

    /// The RSN element, read.
    pub fn rsn(&self) -> Option<Result<Rsn, Error>> {
        self.get(RSN).map(Rsn::parse)
    }

    /// The RSN element's whole bytes (ID and length too), as the 4-way
    /// handshake compares them.
    pub fn rsn_bytes(&self) -> Option<&'a [u8]> {
        let mut at = 0;
        while let (Some(&id), Some(&length)) = (self.bytes.get(at), self.bytes.get(at + 1)) {
            if id == RSN {
                return self.bytes.get(at..at + 2 + length as usize);
            }
            at += 2 + length as usize;
        }
        None
    }
}

/// Appends an element; `Length` if its contents are over 255 bytes.
pub fn push(out: &mut Vec<u8>, id: u8, body: &[u8]) -> Result<(), Error> {
    let length = u8::try_from(body.len()).map_err(|_| Error::Length)?;
    out.push(id);
    out.push(length);
    out.extend_from_slice(body);
    Ok(())
}

/// A cipher or key management suite: an OUI and a type. 00-0F-AC is the
/// standard's own.
pub type Suite = [u8; 4];

pub const CIPHER_TKIP: Suite = [0x00, 0x0f, 0xac, 2];
pub const CIPHER_CCMP: Suite = [0x00, 0x0f, 0xac, 4];
pub const CIPHER_GCMP: Suite = [0x00, 0x0f, 0xac, 8];
/// Management frame protection's group cipher (BIP-CMAC-128).
pub const CIPHER_BIP_CMAC: Suite = [0x00, 0x0f, 0xac, 6];
/// WPA2-Personal: a pre-shared key, HMAC-SHA1 for the MIC.
pub const AKM_PSK: Suite = [0x00, 0x0f, 0xac, 2];
/// The same with SHA-256 and AES-CMAC (802.11w).
pub const AKM_PSK_SHA256: Suite = [0x00, 0x0f, 0xac, 6];
/// WPA3-Personal: SAE.
pub const AKM_SAE: Suite = [0x00, 0x0f, 0xac, 8];
/// 802.1X (WPA2-Enterprise) and 802.1X with SHA-256 (k218-eap-1).
pub const AKM_8021X: Suite = [0x00, 0x0f, 0xac, 1];
pub const AKM_8021X_SHA256: Suite = [0x00, 0x0f, 0xac, 5];
/// Fast BSS transition (802.11r, k218-auth-1): over 802.1X, and with a PSK.
pub const AKM_FT_8021X: Suite = [0x00, 0x0f, 0xac, 3];
pub const AKM_FT_PSK: Suite = [0x00, 0x0f, 0xac, 4];

/// RSN Capabilities: management frame protection required and capable.
pub const MFP_REQUIRED: u16 = 0x0040;
pub const MFP_CAPABLE: u16 = 0x0080;

/// An RSN element, read (9.4.2.24).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rsn {
    pub group: Suite,
    pub pairwise: Vec<Suite>,
    pub akm: Vec<Suite>,
    pub capabilities: u16,
    pub pmkids: Vec<[u8; 16]>,
    pub group_management: Option<Suite>,
}

impl Rsn {
    /// WPA2-Personal with CCMP: what a station asks for.
    pub fn wpa2_psk() -> Rsn {
        Rsn { group: CIPHER_CCMP, pairwise: alloc::vec![CIPHER_CCMP], akm: alloc::vec![AKM_PSK], capabilities: 0, pmkids: Vec::new(), group_management: None }
    }

    /// The element's contents (after ID and length). Everything after
    /// the group cipher is optional: what is there must be whole.
    pub fn parse(body: &[u8]) -> Result<Rsn, Error> {
        if u16_le(body, 0)? != 1 {
            return Err(Error::Unsupported);
        }
        let suite = |at: usize| -> Result<Suite, Error> { take(body, at, 4)?.try_into().map_err(|_| Error::Truncated) };
        let list = |at: &mut usize| -> Result<Vec<Suite>, Error> {
            let count = u16_le(body, *at)? as usize;
            *at += 2;
            let mut suites = Vec::new();
            for _ in 0..count {
                suites.push(suite(*at)?);
                *at += 4;
            }
            Ok(suites)
        };
        // A group cipher only: the default suites for the rest.
        let mut rsn = Rsn { group: CIPHER_CCMP, pairwise: alloc::vec![CIPHER_CCMP], akm: alloc::vec![[0x00, 0x0f, 0xac, 1]], capabilities: 0, pmkids: Vec::new(), group_management: None };
        let mut at = 2;
        if at == body.len() {
            return Ok(rsn);
        }
        rsn.group = suite(at)?;
        at += 4;
        if at == body.len() {
            return Ok(rsn);
        }
        rsn.pairwise = list(&mut at)?;
        if at == body.len() {
            return Ok(rsn);
        }
        rsn.akm = list(&mut at)?;
        if at == body.len() {
            return Ok(rsn);
        }
        rsn.capabilities = u16_le(body, at)?;
        at += 2;
        if at == body.len() {
            return Ok(rsn);
        }
        let count = u16_le(body, at)? as usize;
        at += 2;
        for _ in 0..count {
            rsn.pmkids.push(take(body, at, 16)?.try_into().map_err(|_| Error::Truncated)?);
            at += 16;
        }
        if at == body.len() {
            return Ok(rsn);
        }
        rsn.group_management = Some(suite(at)?);
        at += 4;
        // (Later fields would be a newer element: past here is ignored,
        // as the standard asks of a reader.)
        let _ = at;
        Ok(rsn)
    }

    /// The whole element: ID, length and contents.
    pub fn to_element(&self) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(&1u16.to_le_bytes());
        body.extend_from_slice(&self.group);
        for list in [&self.pairwise, &self.akm] {
            body.extend_from_slice(&(list.len() as u16).to_le_bytes());
            for suite in list.iter() {
                body.extend_from_slice(suite);
            }
        }
        body.extend_from_slice(&self.capabilities.to_le_bytes());
        if !self.pmkids.is_empty() || self.group_management.is_some() {
            body.extend_from_slice(&(self.pmkids.len() as u16).to_le_bytes());
            for pmkid in &self.pmkids {
                body.extend_from_slice(pmkid);
            }
        }
        if let Some(suite) = self.group_management {
            body.extend_from_slice(&suite);
        }
        let mut out = Vec::with_capacity(body.len() + 2);
        out.push(RSN);
        out.push(body.len() as u8);
        out.extend_from_slice(&body);
        out
    }

    /// What a station that can do CCMP and the given AKMs chooses from
    /// a network's element: CCMP for its pairwise cipher, and the
    /// strongest AKM both have (SAE, then PSK-SHA256, then PSK). None if
    /// they share none - a network with only TKIP is not joined.
    ///
    /// Management frame protection (802.11w, k218-wifi-2) is agreed
    /// whenever the network offers it (MFPC) with one of BIP's ciphers -
    /// CMAC-128 (named or not), CMAC-256, GMAC-128 or GMAC-256
    /// (k218-wifi-3). SAE is chosen only with it (WPA3
    /// requires it), and then asked for as required (MFPR); a network
    /// that requires it (MFPR) is joined only with it. MFPR without
    /// MFPC is not a valid element (12.6.3): not joined.
    pub fn choose(&self, ours: &[Suite]) -> Option<Rsn> {
        if !self.pairwise.contains(&CIPHER_CCMP) || !matches!(self.group, CIPHER_CCMP | CIPHER_TKIP) {
            return None;
        }
        let capable = self.capabilities & MFP_CAPABLE != 0;
        let required = self.capabilities & MFP_REQUIRED != 0;
        if required && !capable {
            return None;
        }
        // (Any of BIP's four ciphers, k218-wifi-3; none named is CMAC-128.)
        let cipher = match self.group_management {
            None => Some(CIPHER_BIP_CMAC),
            Some(suite) => crate::bip::Cipher::from_suite(suite).map(|_| suite),
        };
        let pmf = capable && cipher.is_some();
        if required && !pmf {
            return None;
        }
        // (FT after SAE: WPA3's protection of the password before a faster
        // roam - k218-auth-1.)
        let akm = [AKM_SAE, AKM_FT_8021X, AKM_8021X_SHA256, AKM_FT_PSK, AKM_PSK_SHA256, AKM_8021X, AKM_PSK].into_iter().find(|&akm| ours.contains(&akm) && self.akm.contains(&akm) && (akm != AKM_SAE || pmf))?;
        let capabilities = match (pmf, required || akm == AKM_SAE) {
            (false, _) => 0,
            (true, false) => MFP_CAPABLE,
            (true, true) => MFP_CAPABLE | MFP_REQUIRED,
        };
        Some(Rsn {
            group: self.group,
            pairwise: alloc::vec![CIPHER_CCMP],
            akm: alloc::vec![akm],
            capabilities,
            pmkids: Vec::new(),
            group_management: if pmf { cipher } else { None },
        })
    }

    /// Whether this (a station's chosen element) agrees to management
    /// frame protection.
    pub fn pmf(&self) -> bool {
        self.capabilities & MFP_CAPABLE != 0 && self.group_management.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hex;

    #[test]
    fn elements_are_walked_and_a_cut_one_refused() {
        let bytes = hex("0004 74616a6a 0108 82848b960c121824 030106 dd03 0050f2");
        let elements = Elements::new(&bytes).unwrap();
        assert_eq!(elements.ssid(), Some(&b"tajj"[..]));
        assert_eq!(elements.channel(), Some(6));
        assert_eq!(elements.iter().count(), 4);
        assert_eq!(elements.get(VENDOR), Some(&[0x00, 0x50, 0xf2][..]));
        assert!(elements.rsn().is_none() && elements.rsn_bytes().is_none());
        for length in 1..bytes.len() {
            let whole = [6, 16, 19, 24].contains(&length);
            assert_eq!(Elements::new(&bytes[..length]).is_ok(), whole, "{length} bytes");
        }
        assert!(Elements::new(&[]).unwrap().get(SSID).is_none());
        // Beacon protection's bit (k218-wifi-3): the 85th, in the 11th byte.
        let element = beacon_protection_element();
        assert_eq!(element, [EXTENDED_CAPABILITIES, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10]);
        assert!(Elements::new(&element).unwrap().beacon_protection());
        assert!(!Elements::new(&[EXTENDED_CAPABILITIES, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff]).unwrap().beacon_protection());
        assert!(!Elements::new(&bytes).unwrap().beacon_protection());
        // An SSID of more than 32 bytes is no SSID.
        let mut long = alloc::vec![SSID, 33];
        long.extend_from_slice(&[b'a'; 33]);
        assert!(Elements::new(&long).unwrap().ssid().is_none());
    }

    #[test]
    fn the_rsn_element_as_access_points_send_it() {
        // A WPA2/WPA3 transition network: CCMP, PSK and SAE, MFP capable,
        // BIP; as hostapd writes it.
        let element = hex("3018 0100 000fac04 0100 000fac04 0200 000fac02 000fac08 8000");
        let elements = Elements::new(&element).unwrap();
        assert_eq!(elements.rsn_bytes(), Some(&element[..]));
        let rsn = elements.rsn().unwrap().unwrap();
        assert_eq!((rsn.group, &rsn.pairwise[..], &rsn.akm[..], rsn.capabilities), (CIPHER_CCMP, &[CIPHER_CCMP][..], &[AKM_PSK, AKM_SAE][..], MFP_CAPABLE));
        assert_eq!(rsn.to_element(), element);
        // A station with PSK only takes PSK, with management frame
        // protection since the network offers it; one with SAE takes SAE,
        // and asks for protection as required (k218-wifi-2).
        let psk = rsn.choose(&[AKM_PSK]).unwrap();
        assert_eq!((&psk.akm[..], psk.capabilities, psk.group_management), (&[AKM_PSK][..], MFP_CAPABLE, Some(CIPHER_BIP_CMAC)));
        assert!(psk.pmf());
        let sae = rsn.choose(&[AKM_PSK, AKM_SAE]).unwrap();
        assert_eq!((&sae.akm[..], sae.capabilities, sae.group_management), (&[AKM_SAE][..], MFP_CAPABLE | MFP_REQUIRED, Some(CIPHER_BIP_CMAC)));
        assert_eq!(Rsn::parse(&sae.to_element()[2..]).unwrap(), sae);
        // Only TKIP, or no AKM in common: not joined.
        let tkip = Rsn { pairwise: alloc::vec![CIPHER_TKIP], ..rsn.clone() };
        assert!(tkip.choose(&[AKM_PSK]).is_none());
        assert!(rsn.choose(&[AKM_PSK_SHA256]).is_none());
        // Without MFPC: PSK without protection, and never SAE (WPA3
        // requires it).
        let unprotected = Rsn { capabilities: 0, ..rsn.clone() };
        let psk = unprotected.choose(&[AKM_PSK, AKM_SAE]).unwrap();
        assert_eq!((&psk.akm[..], psk.capabilities, psk.group_management, psk.pmf()), (&[AKM_PSK][..], 0, None, false));
        assert!(Rsn { akm: alloc::vec![AKM_SAE], ..unprotected.clone() }.choose(&[AKM_SAE]).is_none());
        // MFPR without MFPC is no valid element; MFPR with a group
        // management cipher not done here (suite 7, not BIP's) cannot be
        // met; with it only offered, the network is joined unprotected.
        assert!(Rsn { capabilities: MFP_REQUIRED, ..rsn.clone() }.choose(&[AKM_PSK]).is_none());
        let unknown = [0x00, 0x0f, 0xac, 7];
        assert!(Rsn { capabilities: MFP_CAPABLE | MFP_REQUIRED, group_management: Some(unknown), ..rsn.clone() }.choose(&[AKM_PSK, AKM_SAE]).is_none());
        let offered = Rsn { group_management: Some(unknown), ..rsn.clone() }.choose(&[AKM_PSK, AKM_SAE]).unwrap();
        assert_eq!((&offered.akm[..], offered.pmf()), (&[AKM_PSK][..], false));
        // BIP's other ciphers (k218-wifi-3): taken, and named back.
        for suite in [crate::bip::CIPHER_BIP_CMAC_256, crate::bip::CIPHER_BIP_GMAC_128, crate::bip::CIPHER_BIP_GMAC_256] {
            let chosen = Rsn { capabilities: MFP_CAPABLE | MFP_REQUIRED, group_management: Some(suite), ..rsn.clone() }.choose(&[AKM_SAE]).unwrap();
            assert_eq!((&chosen.akm[..], chosen.group_management, chosen.pmf()), (&[AKM_SAE][..], Some(suite), true));
        }
        // Required, and met.
        let required = Rsn { capabilities: MFP_CAPABLE | MFP_REQUIRED, ..rsn.clone() }.choose(&[AKM_PSK]).unwrap();
        assert_eq!(required.capabilities, MFP_CAPABLE | MFP_REQUIRED);
        // With PMKIDs and a group management cipher.
        let full = Rsn { pmkids: alloc::vec![[7; 16]], group_management: Some(CIPHER_BIP_CMAC), ..rsn.clone() };
        assert_eq!(Rsn::parse(&full.to_element()[2..]).unwrap(), full);
    }

    #[test]
    fn short_and_odd_rsn_elements() {
        // Version only: the defaults.
        assert_eq!(Rsn::parse(&hex("0100")).unwrap().pairwise, [CIPHER_CCMP]);
        assert_eq!(Rsn::parse(&hex("0200")), Err(Error::Unsupported));
        let element = hex("0100 000fac04 0100 000fac04 0100 000fac02 0000 0100 00112233445566778899aabbccddeeff 000fac06");
        for length in 0..element.len() {
            let whole = [2, 6, 12, 18, 20, 38, 42].contains(&length);
            assert_eq!(Rsn::parse(&element[..length]).is_ok(), whole, "{length} bytes");
        }
        // A count of suites past the end.
        assert_eq!(Rsn::parse(&hex("0100 000fac04 ff00 000fac04")), Err(Error::Truncated));
        assert_eq!(push(&mut Vec::new(), SSID, &[0; 256]), Err(Error::Length));
    }
}
