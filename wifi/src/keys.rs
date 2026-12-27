//! WPA2's keys (802.11-2020 12.7.1): the PSK from a passphrase, the
//! PRF and KDF that expand the PMK into the pairwise keys, and the MIC
//! over EAPOL-Key frames.
//!
//! The pairwise transient key (PTK) for CCMP is 48 bytes: the KCK (the
//! MIC's key), the KEK (wraps the group key) and the TK (CCMP's key).

use crate::element::{Suite, AKM_8021X, AKM_8021X_SHA256, AKM_FT_8021X, AKM_FT_PSK, AKM_PSK, AKM_PSK_SHA256, AKM_SAE};
use crate::{Error, Mac};
use crypto::aes::Aes;
use crypto::hmac::Hmac;
use crypto::sha1::Sha1;
use crypto::sha2::Sha256;

/// PBKDF2's rounds for the PSK: 2^12, as the standard fixes it.
pub const PSK_ROUNDS: u32 = 1 << 12;

/// The PSK of a passphrase (8 to 63 printable ASCII characters) and an
/// SSID (1 to 32 bytes): PBKDF2-HMAC-SHA1, `PSK_ROUNDS` rounds, 32 bytes.
/// Slow on purpose (two HMACs a round): done once per network, and kept.
pub fn psk(passphrase: &[u8], ssid: &[u8]) -> Result<[u8; 32], Error> {
    if !(8..=63).contains(&passphrase.len()) || !passphrase.iter().all(|c| (32..=126).contains(c)) {
        return Err(Error::Length);
    }
    if !(1..=crate::element::SSID_MAX).contains(&ssid.len()) {
        return Err(Error::Length);
    }
    let mut out = [0u8; 32];
    crypto::pbkdf2::pbkdf2::<Sha1>(passphrase, ssid, PSK_ROUNDS, &mut out).map_err(|_| Error::Length)?;
    Ok(out)
}

/// 802.11's PRF (12.7.1.2): HMAC-SHA1 over the label, a zero byte, the
/// data and a counter byte, as many times as `out` needs.
pub fn prf_sha1(key: &[u8], label: &[u8], data: &[u8], out: &mut [u8]) {
    let mut block = [0u8; 20];
    for (counter, chunk) in out.chunks_mut(20).enumerate() {
        let mut mac = Hmac::<Sha1>::new(key);
        mac.update(label);
        mac.update(&[0]);
        mac.update(data);
        mac.update(&[counter as u8]);
        mac.finish_into(&mut block);
        chunk.copy_from_slice(&block[..chunk.len()]);
    }
    crypto::ct::wipe(&mut block);
}

/// 802.11's KDF with SHA-256 (12.7.1.7.2): a 16-bit counter from 1,
/// the label, the context and the length in bits, each block HMACed.
pub fn kdf_sha256(key: &[u8], label: &[u8], context: &[u8], out: &mut [u8]) {
    let bits = ((out.len() * 8) as u16).to_le_bytes();
    let mut block = [0u8; 32];
    for (index, chunk) in out.chunks_mut(32).enumerate() {
        let mut mac = Hmac::<Sha256>::new(key);
        mac.update(&(index as u16 + 1).to_le_bytes());
        mac.update(label);
        mac.update(context);
        mac.update(&bits);
        mac.finish_into(&mut block);
        chunk.copy_from_slice(&block[..chunk.len()]);
    }
    crypto::ct::wipe(&mut block);
}

/// The pairwise keys for CCMP-128.
#[derive(Clone)]
pub struct Ptk {
    pub kck: [u8; 16],
    pub kek: [u8; 16],
    pub tk: [u8; 16],
}

impl Drop for Ptk {
    fn drop(&mut self) {
        crypto::ct::wipe(&mut self.kck);
        crypto::ct::wipe(&mut self.kek);
        crypto::ct::wipe(&mut self.tk);
    }
}

/// How an AKM derives, signs and wraps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Akm {
    /// WPA2-Personal (00-0F-AC:2): PRF-SHA1, HMAC-SHA1 MIC, descriptor 2.
    Psk,
    /// 802.11w's PSK (00-0F-AC:6): KDF-SHA256, AES-CMAC, descriptor 3.
    PskSha256,
    /// WPA3-Personal (00-0F-AC:8): as PSK-SHA256 but descriptor 0; its
    /// PMK comes from SAE, not a passphrase.
    Sae,
    /// WPA2-Enterprise (00-0F-AC:1, k218-eap-1): as PSK, its PMK the
    /// MSK's first 32 bytes, from 802.1X's EAP.
    Ieee8021x,
    /// 802.1X with SHA-256 (00-0F-AC:5): as PSK-SHA256, the PMK as
    /// 802.1X's - WPA3-Enterprise's (with management frame protection).
    Ieee8021xSha256,
    /// Fast BSS transition (k218-auth-1): FT-PSK (00-0F-AC:4) and
    /// FT-802.1X (00-0F-AC:3) - KDF-SHA256, AES-CMAC, descriptor 3; their
    /// PMK is PMK-R1 (`ft`), their PTK FT's.
    FtPsk,
    Ft8021x,
}

impl Akm {
    pub fn from_suite(suite: Suite) -> Result<Akm, Error> {
        match suite {
            AKM_PSK => Ok(Akm::Psk),
            AKM_PSK_SHA256 => Ok(Akm::PskSha256),
            AKM_SAE => Ok(Akm::Sae),
            AKM_8021X => Ok(Akm::Ieee8021x),
            AKM_8021X_SHA256 => Ok(Akm::Ieee8021xSha256),
            AKM_FT_PSK => Ok(Akm::FtPsk),
            AKM_FT_8021X => Ok(Akm::Ft8021x),
            _ => Err(Error::Unsupported),
        }
    }

    /// Whether it is fast BSS transition's (k218-auth-1).
    pub fn is_ft(self) -> bool {
        matches!(self, Akm::FtPsk | Akm::Ft8021x)
    }

    /// The Key Descriptor Version its EAPOL-Key frames carry.
    pub fn descriptor_version(self) -> u16 {
        match self {
            Akm::Psk | Akm::Ieee8021x => 2,
            Akm::PskSha256 | Akm::Ieee8021xSha256 | Akm::FtPsk | Akm::Ft8021x => 3,
            Akm::Sae => 0,
        }
    }

    /// The PTK from the PMK, both addresses and both nonces - each pair
    /// in order, smaller first, so both sides compute the same.
    pub fn ptk(self, pmk: &[u8; 32], aa: &Mac, spa: &Mac, anonce: &[u8; 32], snonce: &[u8; 32]) -> Ptk {
        let mut context = [0u8; 76];
        let (low, high) = if aa <= spa { (aa, spa) } else { (spa, aa) };
        context[..6].copy_from_slice(low);
        context[6..12].copy_from_slice(high);
        let (low, high) = if anonce <= snonce { (anonce, snonce) } else { (snonce, anonce) };
        context[12..44].copy_from_slice(low);
        context[44..].copy_from_slice(high);
        let mut out = [0u8; 48];
        match self {
            Akm::Psk | Akm::Ieee8021x => prf_sha1(pmk, b"Pairwise key expansion", &context, &mut out),
            Akm::PskSha256 | Akm::Sae | Akm::Ieee8021xSha256 => kdf_sha256(pmk, b"Pairwise key expansion", &context, &mut out),
            // FT's PTK (12.7.1.7.5): from PMK-R1, SNonce first, unsorted.
            Akm::FtPsk | Akm::Ft8021x => {
                crypto::ct::wipe(&mut context);
                return crate::ft::ptk(pmk, snonce, anonce, aa, spa);
            }
        }
        let mut ptk = Ptk { kck: [0; 16], kek: [0; 16], tk: [0; 16] };
        ptk.kck.copy_from_slice(&out[..16]);
        ptk.kek.copy_from_slice(&out[16..32]);
        ptk.tk.copy_from_slice(&out[32..]);
        crypto::ct::wipe(&mut out);
        ptk
    }

    /// The MIC of an EAPOL-Key frame (its MIC field zeros).
    pub fn mic(self, kck: &[u8; 16], frame: &[u8]) -> [u8; 16] {
        match self {
            Akm::Psk | Akm::Ieee8021x => {
                let mut mac = Hmac::<Sha1>::new(kck);
                mac.update(frame);
                let mut out = [0u8; 16];
                mac.finish_into(&mut out);
                out
            }
            Akm::PskSha256 | Akm::Sae | Akm::Ieee8021xSha256 | Akm::FtPsk | Akm::Ft8021x => {
                let aes = Aes::new(kck).expect("a 16-byte key");
                crypto::cmac::cmac(&aes, frame)
            }
        }
    }

    /// Whether `mic` is the frame's, in constant time.
    pub fn verify(self, kck: &[u8; 16], frame: &[u8], mic: &[u8; 16]) -> bool {
        let mut mine = self.mic(kck, frame);
        let good = crypto::ct::equal(&mine, mic);
        crypto::ct::wipe(&mut mine);
        good
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hex;

    #[test]
    fn the_standards_psk_and_prf_examples() {
        // 802.11's Annex J passphrase examples (also computed with
        // Python's hashlib).
        assert_eq!(psk(b"password", b"IEEE").unwrap().to_vec(), hex("f42c6fc52df0ebef9ebb4b90b38a5f902e83fe1b135a70e23aed762e9710a12e"));
        assert_eq!(psk(b"ThisIsAPassword", b"ThisIsASSID").unwrap().to_vec(), hex("0dc0d6eb90555ed6419756b9a15ec3e3209b63df707dd508d14581f8982721af"));
        assert_eq!(psk(&[b'a'; 32], &[b'Z'; 32]).unwrap().to_vec(), hex("becb93866bb8c3832cb777c2f559807c8c59afcb6eae734885001300a981cc62"));
        // Annex J's PRF examples (also computed with Python's hmac).
        let mut out = [0u8; 64];
        prf_sha1(&[0x0b; 20], b"prefix", b"Hi There", &mut out);
        assert_eq!(out.to_vec(), hex("bcd4c650b30b9684951829e0d75f9d54b862175ed9f00606e17d8da35402ffee75df78c3d31e0f889f012120c0862beb67753e7439ae242edb8373698356cf5a"));
        prf_sha1(b"Jefe", b"prefix-2", b"what do ya want for nothing?", &mut out);
        assert_eq!(out.to_vec(), hex("47c4908e30c947521ad20be9053450ecbea23d3aa604b77326d8b3825ff7475c06f51fb9c5313d1e9f90d897d134b72e090fc23150bc8414382043418678e700"));
    }

    #[test]
    fn bad_passphrases_and_ssids() {
        assert_eq!(psk(b"short", b"net"), Err(Error::Length));
        assert_eq!(psk(&[b'a'; 64], b"net"), Err(Error::Length));
        assert_eq!(psk(b"with a tab\there", b"net"), Err(Error::Length));
        assert_eq!(psk(b"password", b""), Err(Error::Length));
        assert_eq!(psk(b"password", &[b's'; 33]), Err(Error::Length));
        assert!(psk(b"password", &[b's'; 32]).is_ok());
    }

    #[test]
    fn pairwise_keys_as_computed_elsewhere() {
        // Made by a separate Python script with hmac and hashlib.
        let pmk: [u8; 32] = psk(b"ThisIsAPassword", b"ThisIsASSID").unwrap();
        let aa = [2, 0, 0, 0, 0, 1];
        let spa = [2, 0, 0, 0, 0, 9];
        let anonce: [u8; 32] = core::array::from_fn(|i| i as u8);
        let snonce: [u8; 32] = core::array::from_fn(|i| 100 + i as u8);
        for (akm, expected) in [
            (Akm::Psk, "b0485b7711679f5e776efd826439c84610b1ad3383b773789a9dd7e53ca470c03a2505f0d565de509ffb2fd27e43532d"),
            (Akm::Sae, "80520f2c0ffb6a7110f28fa2621fa1947a27ae565f4769542a06ce92bbfdb6fd5862f81161705b5bae5ad3402e16cef7"),
        ] {
            let ptk = akm.ptk(&pmk, &aa, &spa, &anonce, &snonce);
            assert_eq!([&ptk.kck[..], &ptk.kek, &ptk.tk].concat(), hex(expected), "{akm:?}");
            // Both sides, whichever is which, get the same.
            let other = akm.ptk(&pmk, &spa, &aa, &snonce, &anonce);
            assert_eq!(other.tk, ptk.tk);
        }
        assert_eq!(Akm::from_suite(AKM_PSK_SHA256), Ok(Akm::PskSha256));
        // 802.1X's (k218-eap-1): PSK's and PSK-SHA256's derivations.
        assert_eq!(Akm::from_suite([0, 0x0f, 0xac, 1]), Ok(Akm::Ieee8021x));
        assert_eq!(Akm::from_suite([0, 0x0f, 0xac, 5]), Ok(Akm::Ieee8021xSha256));
        assert_eq!(Akm::from_suite([0, 0x0f, 0xac, 3]), Ok(Akm::Ft8021x));
        assert_eq!(Akm::from_suite([0, 0x0f, 0xac, 4]), Ok(Akm::FtPsk));
        assert_eq!(Akm::from_suite([0, 0x0f, 0xac, 7]), Err(Error::Unsupported), "TDLS");
        let (pmk, aa, spa) = ([3u8; 32], [1u8; 6], [2u8; 6]);
        assert_eq!(Akm::Ieee8021x.ptk(&pmk, &aa, &spa, &[4; 32], &[5; 32]).tk, Akm::Psk.ptk(&pmk, &aa, &spa, &[4; 32], &[5; 32]).tk);
        assert_eq!(Akm::Ieee8021xSha256.ptk(&pmk, &aa, &spa, &[4; 32], &[5; 32]).tk, Akm::PskSha256.ptk(&pmk, &aa, &spa, &[4; 32], &[5; 32]).tk);
        assert_eq!((Akm::Ieee8021x.descriptor_version(), Akm::Ieee8021xSha256.descriptor_version()), (2, 3));
        assert_eq!(Akm::Ieee8021x.mic(&[1; 16], b"frame"), Akm::Psk.mic(&[1; 16], b"frame"));
        assert_eq!(Akm::Ieee8021xSha256.mic(&[1; 16], b"frame"), Akm::PskSha256.mic(&[1; 16], b"frame"));
        let kck = [1u8; 16];
        for akm in [Akm::Psk, Akm::PskSha256] {
            let mic = akm.mic(&kck, b"frame");
            assert!(akm.verify(&kck, b"frame", &mic));
            assert!(!akm.verify(&kck, b"Frame", &mic));
        }
        assert_ne!(Akm::Psk.mic(&kck, b"x"), Akm::Sae.mic(&kck, b"x"));
    }
}
