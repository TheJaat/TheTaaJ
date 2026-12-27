//! The 4-way and group key handshakes as the access point - the
//! authenticator (802.11-2020 12.7.6, 12.7.7): the other side of
//! `handshake::Supplicant` (k218-sim-1).
//!
//! Written from the standard's state machine (12.7.6.2-12.7.6.5,
//! 12.7.7), not from the supplicant's code: the two are tested against
//! each other, and against `test_ap` (the tests' own, older access
//! point), so a mistake cannot hide in both.
//!
//! What it does with each message:
//!
//!   - message 1: its ANonce, the replay counter one higher; no MIC.
//!   - message 2: the PTK from the PMK and both nonces, the MIC checked
//!     under its KCK (a wrong passphrase fails here: `Error::Mic`, and
//!     the frame is dropped, as 12.7.6.3 says), and the RSN element in
//!     it compared with the one the station associated with - another
//!     one is someone in between (`Error::Downgrade`).
//!   - message 3: its own RSN element (the beacon's) and the group key,
//!     wrapped under the KEK, under a MIC.
//!   - message 4: its MIC checked; then the pairwise key is installed.
//!   - the group handshake: a new group key wrapped and signed; the
//!     station's answer checked.
//!
//! Each message from the station must carry the replay counter of the
//! message it answers (12.7.6.1): an old one is `Error::Replay`.
//!
//! No randomness of its own: each ANonce is given by the caller (the
//! system's random source), as the supplicant's SNonces are.

use crate::eapol::{self, info, Key};
use crate::handshake::GroupKey;
use crate::keys::{Akm, Ptk};
use crate::{Error, Mac};
use alloc::vec::Vec;
use crypto::aes::Aes;

/// Where the authenticator is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Message 1 sent: waiting for message 2.
    Sent1,
    /// Message 3 sent: waiting for message 4.
    Sent3,
    /// The pairwise key installed.
    Done,
    /// A group key message sent: waiting for its answer (the pairwise
    /// key stays installed).
    GroupSent,
}

/// What the access point does after a frame from the station.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// Send this EAPOL frame (message 3).
    Send(Vec<u8>),
    /// Message 4 was good: install this pairwise key (the TK).
    Install([u8; 16]),
    /// The group handshake's answer was good: the new group key is in
    /// use at the station.
    GroupDone,
}

/// One station's handshakes, as its access point.
pub struct Authenticator {
    akm: Akm,
    pmk: [u8; 32],
    /// The access point's address (AA) and the station's (SPA).
    aa: Mac,
    spa: Mac,
    /// The access point's RSN element (its beacon's), whole, sent again
    /// in message 3; and the station's, whole, from its association
    /// request, which message 2 must repeat.
    ours: Vec<u8>,
    theirs: Vec<u8>,
    anonce: [u8; 32],
    /// The replay counter of the last message sent.
    replay: u64,
    ptk: Option<Ptk>,
    group: GroupKey,
    state: State,
    /// Whether the station's element agreed to management frame
    /// protection (MFPC, and a group management cipher): then the IGTK
    /// goes with the group key (k218-wifi-2).
    pmf: bool,
    /// Beacon protection agreed (k218-wifi-3): the BIGTK goes with the IGTK.
    beacons: bool,
}

impl Drop for Authenticator {
    fn drop(&mut self) {
        crypto::ct::wipe(&mut self.pmk);
        crypto::ct::wipe(&mut self.anonce);
    }
}

impl Authenticator {
    /// The access point `aa` with `pmk` (the PSK), for the station `spa`
    /// that associated with `theirs`; `ours` is the beacon's RSN element,
    /// `anonce` random (the caller's), `group` the group key in use.
    pub fn new(akm: Akm, pmk: [u8; 32], aa: Mac, spa: Mac, ours: &[u8], theirs: &[u8], anonce: [u8; 32], group: &GroupKey) -> Authenticator {
        let pmf = crate::handshake::first_rsn(theirs).is_some_and(|rsn| rsn.capabilities & crate::element::MFP_CAPABLE != 0 && rsn.group_management.is_some());
        Authenticator { akm, pmk, aa, spa, ours: ours.to_vec(), theirs: theirs.to_vec(), anonce, replay: 0, ptk: None, group: group.clone(), state: State::Sent1, pmf, beacons: false }
    }

    /// The handshakes with a station that came by fast BSS transition
    /// (k218-auth-1): its PTK made at the FT authentication, installed at
    /// the reassociation - the pairwise key done, group key handshakes
    /// from here as after a 4-way handshake.
    #[allow(clippy::too_many_arguments)] // (as `new`, with the PTK)
    pub fn after_fast_transition(akm: Akm, pmk: [u8; 32], aa: Mac, spa: Mac, ours: &[u8], theirs: &[u8], ptk: Ptk, group: &GroupKey) -> Authenticator {
        let mut authenticator = Authenticator::new(akm, pmk, aa, spa, ours, theirs, [0; 32], group);
        authenticator.ptk = Some(ptk);
        authenticator.state = State::Done;
        authenticator
    }

    /// A new handshake for the same station (a reauthentication's new
    /// PMK, k218-auth-1): its replay counter goes on from `old`'s, as one
    /// state machine's would.
    pub fn continuing(mut self, old: &Authenticator) -> Authenticator {
        self.replay = old.replay;
        self
    }

    /// Whether management frame protection was agreed with the station.
    pub fn pmf(&self) -> bool {
        self.pmf
    }

    /// The IGTK's last IPN, as the access point has used it since: what
    /// the next message carrying the IGTK says (k218-wifi-2).
    pub fn igtk_ipn(&mut self, ipn: u64) {
        if let Some(igtk) = self.group.igtk.as_mut() {
            igtk.ipn = ipn;
        }
    }

    /// The group key's KDE, and the IGTK's when management frame
    /// protection was agreed.
    fn group_kdes(&self, group: &GroupKey) -> Vec<u8> {
        let mut out = eapol::gtk_kde(group.id, &group.key);
        if let (true, Some(igtk)) = (self.pmf, group.igtk.as_ref()) {
            out.extend_from_slice(&eapol::igtk_kde(igtk.id, igtk.ipn, &igtk.key));
            // The BIGTK with it, to a station that asked for beacon
            // protection (k218-wifi-3).
            if let (true, Some(bigtk)) = (self.beacons, group.bigtk.as_ref()) {
                out.extend_from_slice(&eapol::bigtk_kde(bigtk.id, bigtk.ipn, &bigtk.key));
            }
        }
        out
    }

    /// The station said Beacon Protection Enabled in its association
    /// request (k218-wifi-3): the BIGTK goes with the IGTK.
    pub fn with_beacon_protection(mut self) -> Authenticator {
        self.beacons = self.pmf;
        self
    }

    /// The BIGTK's last BIPN, as the access point has used it (its last
    /// protected beacon's).
    pub fn bigtk_ipn(&mut self, ipn: u64) {
        if let Some(bigtk) = self.group.bigtk.as_mut() {
            bigtk.ipn = ipn;
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// Whether the pairwise key is installed.
    pub fn is_done(&self) -> bool {
        matches!(self.state, State::Done | State::GroupSent)
    }

    /// The pairwise key message 3 tells the station to install, once
    /// message 2 was good and until message 4 comes. An access point
    /// takes frames under it from then on: a station that installed its
    /// keys and whose message 4 was lost seals that message when it
    /// answers message 3 again (12.7.6.4), and only this key opens it.
    /// Nothing is sent under it before message 4.
    pub fn pending_tk(&self) -> Option<[u8; 16]> {
        match self.state {
            State::Sent3 => self.ptk.as_ref().map(|ptk| ptk.tk),
            _ => None,
        }
    }

    /// A key frame from the access point, its counter one past the last.
    fn key(&mut self, bits: u16, nonce: [u8; 32], rsc: u64, data: Vec<u8>) -> Key {
        self.replay += 1;
        let mut rsc_bytes = [0u8; 8];
        rsc_bytes[..6].copy_from_slice(&rsc.to_le_bytes()[..6]);
        Key { version: 2, info: self.akm.descriptor_version() | bits, key_length: if bits & info::PAIRWISE != 0 { 16 } else { 0 }, replay: self.replay, nonce, iv: [0; 16], rsc: rsc_bytes, mic: [0; eapol::MIC], data }
    }

    /// Message 1: the first, or sent again (message 2 lost, or wrong) -
    /// the same ANonce, a new replay counter. Only before message 2 was
    /// good; after that, message 3 is what is sent again.
    pub fn message1(&mut self) -> Result<Vec<u8>, Error> {
        if self.state != State::Sent1 {
            return Err(Error::Unexpected);
        }
        let anonce = self.anonce;
        Ok(self.key(info::PAIRWISE | info::ACK, anonce, 0, Vec::new()).to_bytes())
    }

    /// A PTK rekey (12.7.6.1, k218-auth-1): a new 4-way handshake with
    /// a new ANonce from an installed pairwise key - its message 1, the
    /// replay counter going on. The keys in use stay until message 4.
    pub fn rekey(&mut self, anonce: [u8; 32]) -> Result<Vec<u8>, Error> {
        if !self.is_done() {
            return Err(Error::Unexpected);
        }
        crypto::ct::wipe(&mut self.anonce);
        self.anonce = anonce;
        self.state = State::Sent1;
        self.message1()
    }

    /// Message 3 (again, if message 4 did not come): the beacon's RSN
    /// element and the group key, wrapped, under a MIC.
    pub fn message3(&mut self) -> Result<Vec<u8>, Error> {
        if self.state != State::Sent3 {
            return Err(Error::Unexpected);
        }
        let data = self.wrap([&self.ours[..], &self.group_kdes(&self.group)].concat())?;
        let (anonce, rsc) = (self.anonce, self.group.rsc);
        let key = self.key(info::PAIRWISE | info::ACK | info::MIC | info::INSTALL | info::SECURE | info::ENCRYPTED, anonce, rsc, data);
        self.signed(key)
    }

    /// The group key handshake's first message: `group` wrapped for this
    /// station. Only once the pairwise key is installed.
    pub fn group_message(&mut self, group: &GroupKey) -> Result<Vec<u8>, Error> {
        if !self.is_done() {
            return Err(Error::Unexpected);
        }
        self.group = group.clone();
        let data = self.wrap(self.group_kdes(group))?;
        let key = self.key(info::ACK | info::MIC | info::SECURE | info::ENCRYPTED, [0; 32], group.rsc, data);
        self.state = State::GroupSent;
        self.signed(key)
    }

    /// Takes an EAPOL frame from the station. An error means it is
    /// dropped and nothing changed: the caller sends again on its timer,
    /// and gives up (a deauthentication) after a few tries.
    pub fn receive(&mut self, frame: &[u8]) -> Result<Step, Error> {
        let key = Key::parse(frame)?;
        // From a station: a MIC, never ACK; requests and error reports
        // (TKIP's countermeasures, rekey asks) are not taken here.
        if !key.has(info::MIC) || key.has(info::ACK) || key.has(info::REQUEST) || key.has(info::ERROR) {
            return Err(Error::Unexpected);
        }
        if key.descriptor_version() != self.akm.descriptor_version() {
            return Err(Error::Unsupported);
        }
        if key.replay != self.replay {
            return Err(Error::Replay);
        }
        match (self.state, key.has(info::PAIRWISE), key.has(info::SECURE)) {
            (State::Sent1, true, false) => self.message2(&key),
            (State::Sent3, true, true) => self.message4(&key),
            (State::GroupSent, false, true) => {
                let ptk = self.ptk.as_ref().ok_or(Error::Unexpected)?;
                if !self.akm.verify(&ptk.kck, &key.for_mic(), &key.mic) {
                    return Err(Error::Mic);
                }
                self.state = State::Done;
                Ok(Step::GroupDone)
            }
            _ => Err(Error::Unexpected),
        }
    }

    fn message2(&mut self, key: &Key) -> Result<Step, Error> {
        let ptk = self.akm.ptk(&self.pmk, &self.aa, &self.spa, &self.anonce, &key.nonce);
        // The MIC first: only a station with the PMK gets further. A
        // wrong passphrase ends here, every time.
        if !self.akm.verify(&ptk.kck, &key.for_mic(), &key.mic) {
            return Err(Error::Mic);
        }
        // Then the element it associated with (12.7.6.3: "if not
        // identical ... the Authenticator shall deauthenticate").
        if key.data != self.theirs {
            return Err(Error::Downgrade);
        }
        self.ptk = Some(ptk);
        self.state = State::Sent3;
        Ok(Step::Send(self.message3()?))
    }

    fn message4(&mut self, key: &Key) -> Result<Step, Error> {
        let ptk = self.ptk.as_ref().ok_or(Error::Unexpected)?;
        if !self.akm.verify(&ptk.kck, &key.for_mic(), &key.mic) {
            return Err(Error::Mic);
        }
        self.state = State::Done;
        Ok(Step::Install(ptk.tk))
    }

    /// Key data padded and wrapped under the KEK.
    fn wrap(&self, mut data: Vec<u8>) -> Result<Vec<u8>, Error> {
        let ptk = self.ptk.as_ref().ok_or(Error::Unexpected)?;
        eapol::pad(&mut data);
        let aes = Aes::new(&ptk.kek).map_err(|_| Error::Malformed)?;
        let mut out = alloc::vec![0u8; data.len() + 8];
        let wrapped = crypto::keywrap::wrap(&aes, &data, &mut out).map_err(|_| Error::Malformed);
        crypto::ct::wipe(&mut data);
        wrapped?;
        Ok(out)
    }

    fn signed(&self, mut key: Key) -> Result<Vec<u8>, Error> {
        let ptk = self.ptk.as_ref().ok_or(Error::Unexpected)?;
        key.mic = self.akm.mic(&ptk.kck, &key.to_bytes());
        Ok(key.to_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::element::Rsn;
    use crate::handshake::{Step as Station, Supplicant};
    use crate::keys::psk;

    const AP: Mac = [2, 0, 0, 0, 0, 1];
    const STA: Mac = [2, 0, 0, 0, 0, 9];

    fn group() -> GroupKey {
        GroupKey { key: alloc::vec![0x5a; 16], id: 1, rsc: 7, igtk: None, bigtk: None }
    }

    fn pair(akm: Akm, station_pass: &[u8]) -> (Authenticator, Supplicant) {
        let rsn = Rsn::wpa2_psk().to_element();
        let ap = Authenticator::new(akm, psk(b"correct horse", b"TheTaaJ").unwrap(), AP, STA, &rsn, &rsn, [0x42; 32], &group());
        let mut n = 0u8;
        let sta = Supplicant::new(akm, psk(station_pass, b"TheTaaJ").unwrap(), STA, AP, &rsn, &rsn, move || {
            n += 1;
            [n; 32]
        });
        (ap, sta)
    }

    fn sent(step: Station) -> Vec<u8> {
        match step {
            Station::Send(frame) => frame,
            _ => panic!("not a reply only"),
        }
    }

    #[test]
    fn the_4_way_and_group_handshakes_with_the_supplicant() {
        for akm in [Akm::Psk, Akm::PskSha256, Akm::Sae] {
            let (mut ap, mut sta) = pair(akm, b"correct horse");
            let m2 = sent(sta.receive(&ap.message1().unwrap()).unwrap());
            let Step::Send(m3) = ap.receive(&m2).unwrap() else { panic!("{akm:?}: no message 3") };
            let Station::Install(m4, keys) = sta.receive(&m3).unwrap() else { panic!("{akm:?}: not installed") };
            assert_eq!((keys.group.key.as_slice(), keys.group.id, keys.group.rsc), (&[0x5a; 16][..], 1, 7));
            let Step::Install(tk) = ap.receive(&m4).unwrap() else { panic!("{akm:?}: message 4") };
            assert_eq!(tk, keys.tk);
            assert!(ap.is_done() && sta.is_done());
            // A new group key.
            let next = GroupKey { key: alloc::vec![0x6b; 16], id: 2, rsc: 0, igtk: None, bigtk: None };
            let Station::Group(answer, got) = sta.receive(&ap.group_message(&next).unwrap()).unwrap() else { panic!("no group key") };
            assert_eq!((got.key.as_slice(), got.id), (&[0x6b; 16][..], 2));
            assert_eq!(ap.receive(&answer), Ok(Step::GroupDone));
            assert_eq!(ap.state(), State::Done);
        }
    }

    #[test]
    fn the_igtk_goes_with_the_group_key_once_protection_is_agreed() {
        // k218-wifi-2: a station whose element agrees to management frame
        // protection gets BIP's key in message 3 and in group messages,
        // with the IPN the access point last used; one that does not, does
        // not; and a protected station refuses a message 3 without it.
        let protected = Rsn { capabilities: crate::element::MFP_CAPABLE, group_management: Some(crate::element::CIPHER_BIP_CMAC), ..Rsn::wpa2_psk() }.to_element();
        let igtk = crate::bip::Igtk { key: alloc::vec![0x3c; 16], id: 4, ipn: 41, cipher: crate::bip::Cipher::Cmac128 };
        let mut with_igtk = group();
        with_igtk.igtk = Some(igtk.clone());
        let pmk = psk(b"correct horse", b"TheTaaJ").unwrap();
        let mut ap = Authenticator::new(Akm::Psk, pmk, AP, STA, &protected, &protected, [0x42; 32], &with_igtk);
        assert!(ap.pmf());
        ap.igtk_ipn(57);
        let mut sta = Supplicant::new(Akm::Psk, pmk, STA, AP, &protected, &protected, || [7; 32]);
        let m2 = sent(sta.receive(&ap.message1().unwrap()).unwrap());
        let Step::Send(m3) = ap.receive(&m2).unwrap() else { panic!() };
        let Station::Install(m4, keys) = sta.receive(&m3).unwrap() else { panic!("not installed") };
        let got = keys.group.igtk.as_ref().expect("the IGTK");
        assert_eq!((got.key.clone(), got.id, got.ipn), (alloc::vec![0x3c; 16], 4, 57));
        assert!(matches!(ap.receive(&m4), Ok(Step::Install(_))));
        // A rekey of the IGTK alone (the GTK the same): installed.
        let mut next = with_igtk.clone();
        next.igtk = Some(crate::bip::Igtk { key: alloc::vec![0x4d; 16], id: 5, ipn: 0, cipher: crate::bip::Cipher::Cmac128 });
        let Station::Group(_, got) = sta.receive(&ap.group_message(&next).unwrap()).unwrap() else { panic!("the new IGTK not installed") };
        assert_eq!(got.igtk.as_ref().map(|igtk| igtk.id), Some(5));
        // The same keys again: answered, not installed (KRACK).
        assert!(matches!(sta.receive(&ap.group_message(&next).unwrap()).unwrap(), Station::Send(_)));
        // No protection agreed: no IGTK sent, none asked for.
        let (mut ap, mut sta) = pair(Akm::Psk, b"correct horse");
        ap.group = with_igtk.clone();
        let m2 = sent(sta.receive(&ap.message1().unwrap()).unwrap());
        let Step::Send(m3) = ap.receive(&m2).unwrap() else { panic!() };
        let Station::Install(_, keys) = sta.receive(&m3).unwrap() else { panic!() };
        assert!(keys.group.igtk.is_none());
        // Protection agreed, and a message 3 without the IGTK: refused.
        let mut ap = Authenticator::new(Akm::Psk, pmk, AP, STA, &protected, &protected, [0x42; 32], &group());
        let mut sta = Supplicant::new(Akm::Psk, pmk, STA, AP, &protected, &protected, || [7; 32]);
        let m2 = sent(sta.receive(&ap.message1().unwrap()).unwrap());
        let Step::Send(m3) = ap.receive(&m2).unwrap() else { panic!() };
        assert_eq!(sta.receive(&m3).err(), Some(Error::Malformed));
        assert!(!sta.is_done());
    }

    #[test]
    fn the_bigtk_goes_with_the_igtk_when_beacon_protection_is_agreed() {
        // k218-wifi-3: with both sides agreeing beacon protection, the
        // BIGTK (key ID 6) comes in message 3 with its BIPN; required by
        // the station then; never installed twice; and with BIP-GMAC-256
        // both are 32-byte keys.
        for cipher in [crate::bip::Cipher::Cmac128, crate::bip::Cipher::Gmac256] {
            let protected = Rsn { capabilities: crate::element::MFP_CAPABLE, group_management: Some(cipher.suite()), ..Rsn::wpa2_psk() }.to_element();
            let key = |byte: u8| alloc::vec![byte; cipher.key_length()];
            let mut keys = group();
            keys.igtk = Some(crate::bip::Igtk { key: key(0x3c), id: 4, ipn: 0, cipher });
            keys.bigtk = Some(crate::bip::Igtk { key: key(0x5e), id: 6, ipn: 0, cipher });
            let pmk = psk(b"correct horse", b"TheTaaJ").unwrap();
            let mut ap = Authenticator::new(Akm::Psk, pmk, AP, STA, &protected, &protected, [0x42; 32], &keys).with_beacon_protection();
            ap.bigtk_ipn(300);
            let mut sta = Supplicant::new(Akm::Psk, pmk, STA, AP, &protected, &protected, || [7; 32]).with_beacon_protection();
            let m2 = sent(sta.receive(&ap.message1().unwrap()).unwrap());
            let Step::Send(m3) = ap.receive(&m2).unwrap() else { panic!() };
            let Station::Install(m4, got) = sta.receive(&m3).unwrap() else { panic!("not installed") };
            assert!(matches!(ap.receive(&m4), Ok(Step::Install(_))));
            let bigtk = got.group.bigtk.as_ref().expect("the BIGTK");
            assert_eq!((bigtk.key.clone(), bigtk.id, bigtk.ipn, bigtk.cipher), (key(0x5e), 6, 300, cipher));
            assert_eq!(got.group.igtk.as_ref().map(|igtk| igtk.cipher), Some(cipher));
            // A new BIGTK alone in a group message: installed; again: not.
            let mut next = keys.clone();
            next.bigtk = Some(crate::bip::Igtk { key: key(0x6f), id: 7, ipn: 0, cipher });
            let Station::Group(_, got) = sta.receive(&ap.group_message(&next).unwrap()).unwrap() else { panic!("the new BIGTK not installed") };
            assert_eq!(got.bigtk.as_ref().map(|bigtk| bigtk.id), Some(7));
            assert!(matches!(sta.receive(&ap.group_message(&next).unwrap()).unwrap(), Station::Send(_)));
            // The station asked, the access point did not send it: refused.
            let mut ap = Authenticator::new(Akm::Psk, pmk, AP, STA, &protected, &protected, [0x42; 32], &keys);
            let mut sta = Supplicant::new(Akm::Psk, pmk, STA, AP, &protected, &protected, || [7; 32]).with_beacon_protection();
            let m2 = sent(sta.receive(&ap.message1().unwrap()).unwrap());
            let Step::Send(m3) = ap.receive(&m2).unwrap() else { panic!() };
            assert_eq!(sta.receive(&m3).err(), Some(Error::Malformed));
            // A key of the wrong length for the cipher agreed: refused too.
            let mut wrong = keys.clone();
            wrong.igtk = Some(crate::bip::Igtk { key: alloc::vec![1; 48 - cipher.key_length()], id: 4, ipn: 0, cipher });
            let mut ap = Authenticator::new(Akm::Psk, pmk, AP, STA, &protected, &protected, [0x42; 32], &wrong);
            let mut sta = Supplicant::new(Akm::Psk, pmk, STA, AP, &protected, &protected, || [7; 32]);
            let m2 = sent(sta.receive(&ap.message1().unwrap()).unwrap());
            let Step::Send(m3) = ap.receive(&m2).unwrap() else { panic!() };
            assert_eq!(sta.receive(&m3).err(), Some(Error::Malformed), "{cipher:?}");
        }
        // Not asked for by the station: not sent, not wanted.
        let protected = Rsn { capabilities: crate::element::MFP_CAPABLE, group_management: Some(crate::element::CIPHER_BIP_CMAC), ..Rsn::wpa2_psk() }.to_element();
        let mut keys = group();
        keys.igtk = Some(crate::bip::Igtk { key: alloc::vec![0x3c; 16], id: 4, ipn: 0, cipher: crate::bip::Cipher::Cmac128 });
        keys.bigtk = Some(crate::bip::Igtk { key: alloc::vec![0x5e; 16], id: 6, ipn: 0, cipher: crate::bip::Cipher::Cmac128 });
        let pmk = psk(b"correct horse", b"TheTaaJ").unwrap();
        let mut ap = Authenticator::new(Akm::Psk, pmk, AP, STA, &protected, &protected, [0x42; 32], &keys);
        let mut sta = Supplicant::new(Akm::Psk, pmk, STA, AP, &protected, &protected, || [7; 32]);
        let m2 = sent(sta.receive(&ap.message1().unwrap()).unwrap());
        let Step::Send(m3) = ap.receive(&m2).unwrap() else { panic!() };
        let Station::Install(_, got) = sta.receive(&m3).unwrap() else { panic!() };
        assert!(got.group.bigtk.is_none() && got.group.igtk.is_some());
    }

    #[test]
    fn a_wrong_passphrase_fails_at_message_2_every_time() {
        let (mut ap, mut sta) = pair(Akm::Psk, b"wrong horse!");
        for _ in 0..3 {
            let m2 = sent(sta.receive(&ap.message1().unwrap()).unwrap());
            assert_eq!(ap.receive(&m2), Err(Error::Mic));
            assert_eq!(ap.state(), State::Sent1);
        }
        assert!(!sta.is_done());
    }

    #[test]
    fn old_counters_another_element_and_out_of_order_messages_are_dropped() {
        let (mut ap, mut sta) = pair(Akm::Psk, b"correct horse");
        let m2 = sent(sta.receive(&ap.message1().unwrap()).unwrap());
        // Message 1 sent again: the first answer's counter is old now.
        let m2_again = sent(sta.receive(&ap.message1().unwrap()).unwrap());
        assert_eq!(ap.receive(&m2), Err(Error::Replay));
        // Message 2 with another RSN element (under a good MIC: the
        // station's own keys) is someone in between.
        let other = Rsn { akm: alloc::vec![crate::element::AKM_PSK_SHA256], ..Rsn::wpa2_psk() }.to_element();
        let mut ap2 = Authenticator::new(Akm::Psk, psk(b"correct horse", b"TheTaaJ").unwrap(), AP, STA, &Rsn::wpa2_psk().to_element(), &other, [0x42; 32], &group());
        let mut sta2 = pair(Akm::Psk, b"correct horse").1;
        let m2_other = sent(sta2.receive(&ap2.message1().unwrap()).unwrap());
        assert_eq!(ap2.receive(&m2_other), Err(Error::Downgrade));
        // The right one goes on; a message 4 before message 3 is not one.
        assert!(matches!(ap.receive(&m2_again), Ok(Step::Send(_))));
        assert_eq!(ap.message1(), Err(Error::Unexpected));
        assert_eq!(ap.group_message(&group()), Err(Error::Unexpected));
        // A frame flagged as from an access point is not taken.
        let mut forged = Key::parse(&m2_again).unwrap();
        forged.info |= info::ACK;
        assert_eq!(ap.receive(&forged.to_bytes()), Err(Error::Unexpected));
    }

    #[test]
    fn the_supplicant_and_the_tests_access_point_agree_with_it() {
        // This authenticator's message 3, for the same keys, is what the
        // tests' own access point (test_ap, written apart) makes, but for
        // the counter and the RSC: both read by the same supplicant.
        let (mut ap, mut sta) = pair(Akm::Psk, b"correct horse");
        let m2 = sent(sta.receive(&ap.message1().unwrap()).unwrap());
        let mut theirs = crate::test_ap::Authenticator::new(Akm::Psk, psk(b"correct horse", b"TheTaaJ").unwrap(), Rsn::wpa2_psk().to_element());
        theirs.replay = 1;
        assert!(theirs.take2(&m2, &Rsn::wpa2_psk().to_element()), "the tests' access point takes the same message 2");
        let Step::Send(m3) = ap.receive(&m2).unwrap() else { panic!() };
        let ours = Key::parse(&m3).unwrap();
        assert!(ours.has(info::PAIRWISE | info::ACK | info::MIC | info::INSTALL | info::SECURE | info::ENCRYPTED));
        assert_eq!(theirs.ptk.as_ref().unwrap().tk, ap.ptk.as_ref().unwrap().tk);
    }
}
