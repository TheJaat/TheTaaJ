//! The 4-way handshake and the group key handshake, as the station -
//! the supplicant (802.11-2020 12.7.6, 12.7.7).
//!
//! The access point sends message 1 (its nonce, ANonce); the station
//! derives the PTK from the PMK and both nonces and answers with
//! message 2 (its nonce, SNonce, and the RSN element it associated
//! with, under a MIC). Message 3 proves the access point has the PMK
//! too (its MIC), repeats the RSN element of its beacon - compared, so
//! nobody in between can have offered a weaker one - and carries the
//! group key, wrapped under the KEK. Message 4 says the station
//! installs the keys.
//!
//! A message 3 sent again after the keys are installed is answered
//! again, but the keys are not installed a second time: installing them
//! again would reset CCMP's packet number to zero, and reuse the
//! keystream - the KRACK attack (Vanhoef and Piessens, 2017).

use crate::eapol::{self, info, Kde, Key};
use crate::bip::{self, Igtk};
use crate::element::{Rsn, MFP_CAPABLE};
use crate::keys::{Akm, Ptk};
use crate::{Error, Mac};
use alloc::boxed::Box;
use alloc::vec::Vec;
use crypto::aes::Aes;

/// A group key: for frames the access point sends to every station.
#[derive(Clone)]
pub struct GroupKey {
    pub key: Vec<u8>,
    /// Its key ID (1 to 3): which of the keys a frame's CCMP header names.
    pub id: u8,
    /// The last packet number the access point sent with it (the RSC):
    /// frames at or below it are replays (`ccmp::Receiver::with_start`).
    pub rsc: u64,
    /// BIP's key, sent beside it once management frame protection was
    /// agreed (k218-wifi-2): group-addressed robust management frames
    /// are checked with it (`bip::Receiver`).
    pub igtk: Option<Igtk>,
    /// Beacon protection's key (k218-wifi-3), beside the IGTK when both
    /// sides said Beacon Protection Enabled: the access point's beacons
    /// are checked with it.
    pub bigtk: Option<Igtk>,
}

impl Drop for GroupKey {
    fn drop(&mut self) {
        crypto::ct::wipe(&mut self.key);
    }
}

/// The keys a finished 4-way handshake gives.
#[derive(Clone)]
pub struct Keys {
    /// CCMP's pairwise key.
    pub tk: [u8; 16],
    pub group: GroupKey,
    /// Which of the group keys (GTK, IGTK, BIGTK) are not the ones in use
    /// (k218-auth-1): only those are installed - a rekey's or a
    /// reauthentication's message 3 carries the keys in use, and
    /// installing them again would reset their replay counters.
    pub fresh: [bool; 3],
}

impl Drop for Keys {
    fn drop(&mut self) {
        crypto::ct::wipe(&mut self.tk);
    }
}

/// What the station does after a message.
pub enum Step {
    /// Send this EAPOL frame back; nothing to install.
    Send(Vec<u8>),
    /// Send this frame (message 4), then install the keys.
    Install(Vec<u8>, Keys),
    /// Send this frame (the group handshake's message 2), then install
    /// the new group key.
    Group(Vec<u8>, GroupKey),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// Waiting for message 1.
    Start,
    /// Message 2 sent: waiting for message 3.
    Sent2,
    /// Keys installed.
    Done,
}

/// One station's side of the handshakes with one access point.
pub struct Supplicant {
    akm: Akm,
    pmk: [u8; 32],
    station: Mac,
    ap: Mac,
    /// The RSN element the station associated with (sent in message 2),
    /// and the one the access point's beacon had (compared in message 3).
    ours: Vec<u8>,
    theirs: Vec<u8>,
    /// Where SNonces come from: the system's random source, given by the
    /// caller. Every handshake takes a new one (12.7.6.2).
    nonces: Box<dyn FnMut() -> [u8; 32] + Send>,
    /// The SNonce of the handshake in progress (the temporary keys').
    snonce: [u8; 32],
    state: State,
    /// The last replay counter of a message whose MIC was good. (Not of
    /// a message 1: it has no MIC, and anyone could send one with a high
    /// counter to make the access point's real messages look old.)
    replay: Option<u64>,
    /// The keys of the last message 1 (temporary, TPTK) and its ANonce:
    /// installed only when a message 3 with that ANonce proves the
    /// access point made them too. A message 1 from anyone can change
    /// these, never the installed ones.
    temporary: Option<(Ptk, [u8; 32])>,
    /// The installed keys and their ANonce.
    ptk: Option<(Ptk, [u8; 32])>,
    gtk: Vec<u8>,
    /// Whether management frame protection was agreed (our element says
    /// MFPC and a group management cipher: `Rsn::choose` sets them only
    /// when the network offered it): then every message carrying the
    /// group key must carry the IGTK too (k218-wifi-2).
    pmf: bool,
    /// The group management cipher agreed (CMAC-128 unless the element
    /// names another, k218-wifi-3), and whether beacon protection was:
    /// then the BIGTK comes with the IGTK, and must.
    cipher: crate::bip::Cipher,
    beacons: bool,
    /// The IGTK and BIGTK installed, compared as the GTK is.
    igtk: Option<Vec<u8>>,
    bigtk: Option<Vec<u8>>,
    /// FT (k218-auth-1): what message 3 must carry - the beacon's RSN
    /// element with PMKR1Name and the MDE of the (re)association
    /// response, byte for byte, and an FTE naming the same R0KH-ID and
    /// R1KH-ID.
    ft: Option<FtExpected>,
}

/// What an FT network's message 3 must carry (12.7.6.4).
#[derive(Clone)]
pub struct FtExpected {
    pub rsn: Rsn,
    pub mde: Vec<u8>,
    pub fte: Vec<u8>,
}

/// The RSN element at the start of `elements` (an RSN element alone, or
/// followed by an MDE and FTE for FT), read.
pub fn first_rsn(elements: &[u8]) -> Option<Rsn> {
    let length = usize::from(*elements.get(1)?);
    (elements.first() == Some(&crate::element::RSN)).then_some(())?;
    Rsn::parse(elements.get(2..2 + length)?).ok()
}

impl Drop for Supplicant {
    fn drop(&mut self) {
        for key in [self.igtk.as_mut(), self.bigtk.as_mut()].into_iter().flatten() {
            crypto::ct::wipe(key);
        }
        crypto::ct::wipe(&mut self.pmk);
        crypto::ct::wipe(&mut self.gtk);
        crypto::ct::wipe(&mut self.snonce);
    }
}

impl Supplicant {
    /// A station `station` joining `ap` with `pmk` (the PSK, or SAE's),
    /// having sent `ours` in its association request after reading
    /// `theirs` in the beacon. `nonces` gives 32 random bytes each time
    /// it is called (the system's random source): one SNonce for each
    /// handshake, rekeys included.
    pub fn new(akm: Akm, pmk: [u8; 32], station: Mac, ap: Mac, ours: &[u8], theirs: &[u8], nonces: impl FnMut() -> [u8; 32] + Send + 'static) -> Supplicant {
        Supplicant {
            akm,
            pmk,
            station,
            ap,
            ours: ours.to_vec(),
            theirs: theirs.to_vec(),
            nonces: Box::new(nonces),
            snonce: [0; 32],
            state: State::Start,
            replay: None,
            temporary: None,
            ptk: None,
            gtk: Vec::new(),
            igtk: None,
            bigtk: None,
            pmf: first_rsn(ours).is_some_and(|rsn| rsn.capabilities & MFP_CAPABLE != 0 && rsn.group_management.is_some()),
            cipher: first_rsn(ours).and_then(|rsn| rsn.group_management).and_then(crate::bip::Cipher::from_suite).unwrap_or(crate::bip::Cipher::Cmac128),
            beacons: false,
            ft: None,
        }
    }

    /// FT's initial mobility domain association (k218-auth-1): message 3
    /// checked for these instead of the beacon's RSN element alone.
    pub fn with_ft(mut self, expected: FtExpected) -> Supplicant {
        self.ft = Some(expected);
        self
    }

    /// A new handshake's supplicant for the same connection (a
    /// reauthentication's new PMK, k218-auth-1): the group keys in use
    /// and the replay counter carried over, so that its message 3 does
    /// not install the group keys again (their replay counters reset) and
    /// an old frame is still a replay.
    pub fn carrying(mut self, old: &Supplicant) -> Supplicant {
        self.gtk = old.gtk.clone();
        self.igtk = old.igtk.clone();
        self.bigtk = old.bigtk.clone();
        self.replay = old.replay;
        self
    }

    /// The keys a fast BSS transition installed (k218-auth-1): the
    /// handshake done, so that the access point's group key handshakes
    /// are taken under this PTK.
    pub fn after_fast_transition(mut self, ptk: Ptk, anonce: [u8; 32], group: &GroupKey) -> Supplicant {
        self.ptk = Some((ptk, anonce));
        self.state = State::Done;
        self.gtk = group.key.clone();
        self.igtk = group.igtk.as_ref().map(|igtk| igtk.key.clone());
        self.bigtk = group.bigtk.as_ref().map(|bigtk| bigtk.key.clone());
        self
    }

    /// Beacon protection agreed (k218-wifi-3: the station said Beacon
    /// Protection Enabled in its association request, to an access point
    /// whose beacons said it): the BIGTK must then come with the IGTK.
    /// Only with management frame protection.
    pub fn with_beacon_protection(mut self) -> Supplicant {
        self.beacons = self.pmf;
        self
    }

    /// Whether the pairwise keys are installed.
    pub fn is_done(&self) -> bool {
        self.state == State::Done
    }

    /// Takes an EAPOL frame from the access point. An error means the
    /// frame is dropped: nothing about the handshake changed.
    pub fn receive(&mut self, frame: &[u8]) -> Result<Step, Error> {
        let key = Key::parse(frame)?;
        if !key.has(info::ACK) || key.has(info::REQUEST) || key.has(info::ERROR) {
            return Err(Error::Unexpected);
        }
        if key.descriptor_version() != self.akm.descriptor_version() {
            return Err(Error::Unsupported);
        }
        if self.replay.is_some_and(|last| key.replay <= last) {
            return Err(Error::Replay);
        }
        match (key.has(info::PAIRWISE), key.has(info::MIC)) {
            (true, false) => self.message1(&key),
            (true, true) => self.message3(&key),
            (false, true) => self.group1(&key),
            (false, false) => Err(Error::Unexpected),
        }
    }

    fn message1(&mut self, key: &Key) -> Result<Step, Error> {
        if key.has(info::INSTALL) {
            return Err(Error::Malformed);
        }
        // A new message 1 starts over (a rekey, or a first one): a new
        // SNonce, new keys, none installed until message 3. The same
        // message 1 again (message 2 was lost) keeps its SNonce, so the
        // access point's retry still matches. Reusing an SNonce across
        // handshakes would let an old ANonce give the old keys again.
        let again = self.temporary.as_ref().is_some_and(|(_, anonce)| *anonce == key.nonce);
        if !again {
            crypto::ct::wipe(&mut self.snonce);
            self.snonce = (self.nonces)();
        }
        let ptk = self.akm.ptk(&self.pmk, &self.ap, &self.station, &key.nonce, &self.snonce);
        let reply = Key {
            version: key.version,
            info: self.akm.descriptor_version() | info::PAIRWISE | info::MIC,
            key_length: 0,
            replay: key.replay,
            nonce: self.snonce,
            iv: [0; 16],
            rsc: [0; 8],
            mic: [0; eapol::MIC],
            data: self.ours.clone(),
        };
        let reply = self.signed(&ptk.kck, reply);
        self.temporary = Some((ptk, key.nonce));
        if self.state == State::Start {
            self.state = State::Sent2;
        }
        Ok(Step::Send(reply))
    }

    fn message3(&mut self, key: &Key) -> Result<Step, Error> {
        if !key.has(info::INSTALL | info::SECURE | info::ENCRYPTED) {
            return Err(Error::Unexpected);
        }
        // The keys its ANonce is of: the last message 1's, or (sent
        // again after message 4 was lost) the installed ones.
        let with = |keys: &Option<(Ptk, [u8; 32])>| keys.as_ref().filter(|(_, anonce)| *anonce == key.nonce).map(|(ptk, _)| ptk.clone());
        let (ptk, fresh) = match (with(&self.temporary), with(&self.ptk)) {
            (Some(ptk), _) => (ptk, true),
            (None, Some(ptk)) => (ptk, false),
            (None, None) => return Err(Error::Unexpected),
        };
        if !self.akm.verify(&ptk.kck, &key.for_mic(), &key.mic) {
            return Err(Error::Mic);
        }
        let data = unwrap(&ptk.kek, &key.data)?;
        let found = eapol::kdes(&data)?;
        let element = |id: u8| {
            found.iter().find_map(|kde| match kde {
                Kde::Element(found, body) if *found == id => Some(*body),
                _ => None,
            })
        };
        let rsn = element(crate::element::RSN);
        match self.ft.as_ref() {
            // FT (k218-auth-1): the beacon's element with PMKR1Name, and the
            // association response's MDE and FTE (12.7.6.4).
            // The FTE's key holders only (k218-auth-1): an access point may
            // copy its (re)association response's FTE, MIC, nonces and
            // wrapped keys and all (hostapd, when it kept it), or write
            // one with the R0KH-ID and R1KH-ID alone (hostapd otherwise);
            // the rest means nothing here, and this message's MIC under
            // the new KCK covers what is in it.
            Some(ft) => {
                let holders = |body: &[u8]| crate::ft::Fte::parse(body).ok().map(|fte| (fte.r0kh_id, fte.r1kh_id));
                let expected = ft.fte.get(2..).and_then(holders);
                let fte_same = expected.is_some() && element(crate::ft::FTE).and_then(holders) == expected;
                let same = rsn.and_then(|body| Rsn::parse(body).ok()).as_ref() == Some(&ft.rsn) && element(crate::ft::MDE) == ft.mde.get(2..) && fte_same;
                if !same {
                    return Err(Error::Downgrade);
                }
            }
            None if rsn != self.theirs.get(2..) => return Err(Error::Downgrade),
            None => {}
        }
        let group = group_key(&found, key, self.pmf.then_some(self.cipher), self.beacons)?;
        self.replay = Some(key.replay);
        let reply = Key {
            version: key.version,
            info: self.akm.descriptor_version() | info::PAIRWISE | info::MIC | info::SECURE,
            key_length: 0,
            replay: key.replay,
            nonce: [0; 32],
            iv: [0; 16],
            rsc: [0; 8],
            mic: [0; eapol::MIC],
            data: Vec::new(),
        };
        let reply = self.signed(&ptk.kck, reply);
        // Keys already in use - sent again, or a message 1 replayed with
        // the same ANonce - are never installed again (KRACK).
        let in_use = self.ptk.as_ref().is_some_and(|(installed, _)| crypto::ct::equal(&installed.tk, &ptk.tk));
        if !fresh || in_use {
            return Ok(Step::Send(reply));
        }
        self.ptk = self.temporary.take();
        self.state = State::Done;
        let other = |new: &Option<Igtk>, old: &Option<Vec<u8>>| match (new, old) {
            (Some(new), Some(old)) => !crypto::ct::equal(&new.key, old),
            (new, _) => new.is_some(),
        };
        let fresh = [!crypto::ct::equal(&group.key, &self.gtk), other(&group.igtk, &self.igtk), other(&group.bigtk, &self.bigtk)];
        self.gtk = group.key.clone();
        self.igtk = group.igtk.as_ref().map(|igtk| igtk.key.clone());
        self.bigtk = group.bigtk.as_ref().map(|bigtk| bigtk.key.clone());
        Ok(Step::Install(reply, Keys { tk: ptk.tk, group, fresh }))
    }

    fn group1(&mut self, key: &Key) -> Result<Step, Error> {
        if !key.has(info::SECURE | info::ENCRYPTED) {
            return Err(Error::Unexpected);
        }
        let ptk = self.ptk.as_ref().map(|(ptk, _)| ptk.clone()).ok_or(Error::Unexpected)?;
        if !self.akm.verify(&ptk.kck, &key.for_mic(), &key.mic) {
            return Err(Error::Mic);
        }
        let data = unwrap(&ptk.kek, &key.data)?;
        let group = group_key(&eapol::kdes(&data)?, key, self.pmf.then_some(self.cipher), self.beacons)?;
        self.replay = Some(key.replay);
        let reply = Key {
            version: key.version,
            info: self.akm.descriptor_version() | info::MIC | info::SECURE,
            key_length: 0,
            replay: key.replay,
            nonce: [0; 32],
            iv: [0; 16],
            rsc: [0; 8],
            mic: [0; eapol::MIC],
            data: Vec::new(),
        };
        let reply = self.signed(&ptk.kck, reply);
        // The keys in use, sent again: not installed again, which would
        // reset their replay counters (KRACK's group key form) - the
        // IGTK's IPN as the GTK's PN.
        let same = |new: &Option<Igtk>, old: &Option<Vec<u8>>| match (new, old) {
            (Some(new), Some(old)) => crypto::ct::equal(&new.key, old),
            (None, _) => true,
            (Some(_), None) => false,
        };
        if crypto::ct::equal(&group.key, &self.gtk) && same(&group.igtk, &self.igtk) && same(&group.bigtk, &self.bigtk) {
            return Ok(Step::Send(reply));
        }
        self.gtk = group.key.clone();
        self.igtk = group.igtk.as_ref().map(|igtk| igtk.key.clone());
        self.bigtk = group.bigtk.as_ref().map(|bigtk| bigtk.key.clone());
        Ok(Step::Group(reply, group))
    }

    /// `key` as a frame, with its MIC under `kck`.
    fn signed(&self, kck: &[u8; 16], mut key: Key) -> Vec<u8> {
        key.mic = self.akm.mic(kck, &key.to_bytes());
        key.to_bytes()
    }
}

/// The GTK KDE in key data, with the RSC of the frame that carried it
/// (6 bytes of packet number, low byte first); and the IGTK KDE, which
/// must be there with management frame protection (`pmf`) - a message
/// without it would leave broadcast deauthentications unchecked - and
/// is ignored without (k218-wifi-2).
///
/// With beacon protection (`beacons`, k218-wifi-3) the BIGTK KDE must be
/// there too, key ID 6 or 7. Each key is its cipher's length (`pmf`: the
/// group management cipher agreed).
fn group_key(found: &[Kde], key: &Key, pmf: Option<crate::bip::Cipher>, beacons: bool) -> Result<GroupKey, Error> {
    let (gtk, id) = found
        .iter()
        .find_map(|kde| match kde {
            Kde::Gtk { id, key, .. } => Some((key.to_vec(), *id)),
            _ => None,
        })
        .ok_or(Error::Malformed)?;
    let mut rsc = [0u8; 8];
    rsc[..6].copy_from_slice(&key.rsc[..6]);
    let (igtk, bigtk) = match pmf {
        Some(cipher) => {
            // The cipher's key length (16 bytes for CMAC-128); key IDs 4
            // and 5 for the IGTK, 6 and 7 for the BIGTK (12.7.2).
            let igtk = found.iter().find_map(|kde| match kde {
                Kde::Igtk { id, pn, key } if matches!(id, 4 | 5) && key.len() == cipher.key_length() => Some(Igtk { key: key.to_vec(), id: *id, ipn: bip::ipn(*pn), cipher }),
                _ => None,
            });
            let bigtk = found.iter().find_map(|kde| match kde {
                Kde::Bigtk { id, pn, key } if matches!(id, 6 | 7) && key.len() == cipher.key_length() => Some(Igtk { key: key.to_vec(), id: *id, ipn: bip::ipn(*pn), cipher }),
                _ => None,
            });
            (Some(igtk.ok_or(Error::Malformed)?), if beacons { Some(bigtk.ok_or(Error::Malformed)?) } else { None })
        }
        None => (None, None),
    };
    Ok(GroupKey { key: gtk, id, rsc: u64::from_le_bytes(rsc), igtk, bigtk })
}

/// Key data, unwrapped with the KEK.
fn unwrap(kek: &[u8; 16], data: &[u8]) -> Result<Vec<u8>, Error> {
    if data.len() < 24 || data.len() % 8 != 0 {
        return Err(Error::Malformed);
    }
    let aes = Aes::new(kek).map_err(|_| Error::Malformed)?;
    let mut out = alloc::vec![0u8; data.len() - 8];
    crypto::keywrap::unwrap(&aes, data, &mut out).map_err(|_| Error::Mic)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::element::Rsn;
    use crate::keys::psk;


    use crate::test_ap::{Authenticator, AP, STATION};

    fn pair(akm: Akm) -> (Authenticator, Supplicant, Vec<u8>) {
        let pmk = psk(b"correct horse", b"TheTaaJ").unwrap();
        let beacon = Rsn::wpa2_psk().to_element();
        let ap = Authenticator::new(akm, pmk, beacon.clone());
        let mut count = 0u8;
        let station = Supplicant::new(akm, pmk, STATION, AP, &beacon, &beacon, move || {
            count += 1;
            [count; 32]
        });
        (ap, station, beacon)
    }

    fn installed(step: Step) -> (Vec<u8>, Keys) {
        match step {
            Step::Install(reply, keys) => (reply, keys),
            _ => panic!("not installed"),
        }
    }

    fn sent(step: Step) -> Vec<u8> {
        match step {
            Step::Send(reply) => reply,
            _ => panic!("not a reply only"),
        }
    }

    #[test]
    fn the_4_way_handshake_with_an_access_point() {
        for akm in [Akm::Psk, Akm::PskSha256, Akm::Sae] {
            let (mut ap, mut station, beacon) = pair(akm);
            let message2 = sent(station.receive(&ap.message1()).unwrap());
            assert!(ap.take2(&message2, &beacon), "{akm:?}: message 2's MIC");
            assert!(!station.is_done());
            let (message4, keys) = installed(station.receive(&ap.message3()).unwrap());
            assert!(ap.take4(&message4), "{akm:?}: message 4");
            assert!(station.is_done());
            assert_eq!(keys.tk, ap.ptk.as_ref().unwrap().tk);
            // The keys carry traffic: the access point's frame, sealed
            // with its TK, opens with the station's.
            let ethernet = [&STATION[..], &AP, &[0x08, 0x00], b"hello"].concat();
            let mut plain = crate::llc::from_ethernet(&ethernet, AP, STATION, Some(0), 1).unwrap();
            plain[1] = crate::frame::flag::FROM_DS;
            plain[4..10].copy_from_slice(&STATION);
            plain[10..16].copy_from_slice(&AP);
            plain[16..22].copy_from_slice(&AP);
            let sealed = crate::ccmp::Sender::new(&ap.ptk.as_ref().unwrap().tk, 0).seal(&plain).unwrap();
            let (opened, from) = crate::ccmp::Receiver::new(&keys.tk).open(&sealed).unwrap();
            let header = crate::frame::Header::parse(&opened).unwrap();
            assert_eq!(from, AP);
            assert_eq!(crate::llc::to_ethernet(&header, &opened[header.length..]).unwrap(), ethernet);
            assert_eq!((keys.group.key.as_slice(), keys.group.id, keys.group.rsc), (&[0x77; 16][..], 1, 0x0504_0302_0100));
            // The group key changes later.
            match station.receive(&ap.group1([0x88; 16])).unwrap() {
                Step::Group(reply, group) => {
                    assert_eq!((group.key.as_slice(), group.id, group.rsc), (&[0x88; 16][..], 2, 0x0504_0302_0100));
                    let reply = Key::parse(&reply).unwrap();
                    assert!(akm.verify(&ap.ptk.as_ref().unwrap().kck, &reply.for_mic(), &reply.mic));
                }
                _ => panic!("no group key"),
            }
        }
    }

    #[test]
    fn a_message_3_sent_again_is_answered_and_not_installed_again() {
        let (mut ap, mut station, beacon) = pair(Akm::Psk);
        let message2 = sent(station.receive(&ap.message1()).unwrap());
        assert!(ap.take2(&message2, &beacon));
        let first = ap.message3();
        installed(station.receive(&first).unwrap());
        // The same frame again is a replay; a new one (its counter
        // higher), sent because message 4 was lost, is answered only.
        assert_eq!(station.receive(&first).err(), Some(Error::Replay));
        let again = sent(station.receive(&ap.message3()).unwrap());
        assert!(ap.take4(&again));
        // A group message with the same key: answered, not installed.
        let same = ap.group1([0x77; 16]);
        assert!(matches!(station.receive(&same).unwrap(), Step::Send(_)));
        // A message 1 from anyone (it has no MIC) with a high counter
        // does not make the access point's next messages old.
        let mut injected = Key::parse(&ap.message1()).unwrap();
        injected.replay = u64::MAX;
        sent(station.receive(&injected.to_bytes()).unwrap());
        // Nor one with another ANonce: the installed keys still check the
        // access point's group messages.
        let mut forged = Key::parse(&ap.message1()).unwrap();
        forged.nonce = [0x13; 32];
        sent(station.receive(&forged.to_bytes()).unwrap());
        assert!(matches!(station.receive(&ap.group1([0x66; 16])).unwrap(), Step::Group(..)));
        // The access point rekeys: a new ANonce, so a new PTK - which is
        // installed, though the group key is the same.
        let old_tk = ap.ptk.as_ref().unwrap().tk;
        ap.anonce = [0x55; 32];
        let message2 = sent(station.receive(&ap.message1()).unwrap());
        assert!(ap.take2(&message2, &beacon));
        let (message4, keys) = installed(station.receive(&ap.message3()).unwrap());
        assert!(ap.take4(&message4));
        assert_ne!(keys.tk, old_tk);
        assert_eq!(keys.tk, ap.ptk.as_ref().unwrap().tk);
    }

    #[test]
    fn keys_in_use_are_not_installed_again_even_by_a_new_handshake() {
        // A random source that gives the same bytes each time, on both
        // sides: a rekey then makes the same PTK. Installing it again
        // would start its packet numbers over under the same key (KRACK's
        // nonce reuse): answered, not installed (k218-wifi-1's mutants:
        // nothing tested this before).
        let pmk = psk(b"correct horse", b"TheTaaJ").unwrap();
        let beacon = Rsn::wpa2_psk().to_element();
        let mut ap = Authenticator::new(Akm::Psk, pmk, beacon.clone());
        let mut station = Supplicant::new(Akm::Psk, pmk, STATION, AP, &beacon, &beacon, || [0x9a; 32]);
        let message2 = sent(station.receive(&ap.message1()).unwrap());
        assert!(ap.take2(&message2, &beacon));
        let (message4, keys) = installed(station.receive(&ap.message3()).unwrap());
        assert!(ap.take4(&message4));
        // The rekey, the same ANonce, the same SNonce: the same keys.
        let message2 = sent(station.receive(&ap.message1()).unwrap());
        assert!(ap.take2(&message2, &beacon));
        assert_eq!(ap.ptk.as_ref().unwrap().tk, keys.tk);
        assert!(matches!(station.receive(&ap.message3()).unwrap(), Step::Send(_)), "the same keys installed again");
    }

    #[test]
    fn every_handshake_takes_a_new_snonce() {
        let (mut ap, mut station, beacon) = pair(Akm::Psk);
        // Message 1 sent again with the same ANonce (message 2 lost):
        // the same message 2.
        let first = ap.message1();
        let message2 = sent(station.receive(&first).unwrap());
        let mut again = Key::parse(&first).unwrap();
        again.replay += 1;
        ap.replay += 1;
        let resent = sent(station.receive(&again.to_bytes()).unwrap());
        let (one, two) = (Key::parse(&message2).unwrap(), Key::parse(&resent).unwrap());
        assert_eq!((one.nonce, one.data), (two.nonce, two.data));
        assert!(ap.take2(&resent, &beacon));
        let old_message3 = ap.message3();
        let (_, old_keys) = installed(station.receive(&old_message3).unwrap());
        let old_ptk = ap.ptk.clone().unwrap();
        // A rekey: a new ANonce gives a new SNonce and a new PTK.
        ap.anonce = [0x55; 32];
        let rekey2 = sent(station.receive(&ap.message1()).unwrap());
        assert_ne!(Key::parse(&rekey2).unwrap().nonce, one.nonce);
        assert!(ap.take2(&rekey2, &beacon));
        let (_, new_keys) = installed(station.receive(&ap.message3()).unwrap());
        assert_ne!(new_keys.tk, old_keys.tk);
        // The old message 1 replayed (its old ANonce, a counter forged
        // high): a fresh SNonce again, so the old keys are not derived,
        // and the old access point's message 3 - even with a new counter,
        // as the old keys would sign it - fails its MIC.
        let mut replayed = Key::parse(&first).unwrap();
        replayed.replay = 1000;
        let reply = sent(station.receive(&replayed.to_bytes()).unwrap());
        let snonce = Key::parse(&reply).unwrap().nonce;
        assert!(snonce != one.nonce && snonce != Key::parse(&rekey2).unwrap().nonce);
        ap.anonce = [0x42; 32];
        ap.ptk = Some(old_ptk);
        ap.replay = 1001;
        assert_eq!(station.receive(&ap.message3()).err(), Some(Error::Mic));
    }

    #[test]
    fn forged_replayed_and_downgraded_messages_are_dropped() {
        let (mut ap, mut station, beacon) = pair(Akm::Psk);
        // Message 3 before message 1, a group message before the keys.
        let mut early = Authenticator::new(Akm::Psk, [1; 32], beacon.clone());
        early.ptk = Some(Akm::Psk.ptk(&[1; 32], &AP, &STATION, &[0x42; 32], &[0x99; 32]));
        assert_eq!(station.receive(&early.message3()).err(), Some(Error::Unexpected));
        assert_eq!(station.receive(&early.group1([1; 16])).err(), Some(Error::Unexpected));
        let message2 = sent(station.receive(&ap.message1()).unwrap());
        assert!(ap.take2(&message2, &beacon));
        // A message 3 from someone without the PMK: its MIC is wrong.
        early.replay = ap.replay;
        early.ptk = Some(Akm::Psk.ptk(&[2; 32], &AP, &STATION, &[0x42; 32], &[0x99; 32]));
        assert_eq!(station.receive(&early.message3()).err(), Some(Error::Mic));
        // A changed byte anywhere in a good message 3.
        let good = ap.message3();
        for at in [6, 20, 60, 99, good.len() - 1] {
            let mut changed = good.clone();
            changed[at] ^= 1;
            assert!(station.receive(&changed).is_err(), "byte {at}");
        }
        // The RSN element in message 3 not the beacon's: TKIP offered.
        let mut weaker = Rsn::wpa2_psk();
        weaker.pairwise = alloc::vec![crate::element::CIPHER_TKIP];
        ap.rsn = weaker.to_element();
        assert_eq!(station.receive(&ap.message3()).err(), Some(Error::Downgrade));
        assert!(!station.is_done());
        // A message 3 with another ANonce.
        ap.rsn = beacon.clone();
        ap.anonce = [0x43; 32];
        assert_eq!(station.receive(&ap.message3()).err(), Some(Error::Unexpected));
        ap.anonce = [0x42; 32];
        installed(station.receive(&ap.message3()).unwrap());
        // Old counters, other descriptor versions, requests.
        let mut old = Key::parse(&ap.message1()).unwrap();
        old.replay = 1;
        assert_eq!(station.receive(&old.to_bytes()).err(), Some(Error::Replay));
        old.replay = 100;
        old.info = (old.info & !info::VERSION_MASK) | 3;
        assert_eq!(station.receive(&old.to_bytes()).err(), Some(Error::Unsupported));
        old.info = 2 | info::PAIRWISE | info::ACK | info::REQUEST;
        assert_eq!(station.receive(&old.to_bytes()).err(), Some(Error::Unexpected));
        old.info = 2 | info::PAIRWISE;
        assert_eq!(station.receive(&old.to_bytes()).err(), Some(Error::Unexpected));
        old.info = 2 | info::ACK;
        assert_eq!(station.receive(&old.to_bytes()).err(), Some(Error::Unexpected));
        old.info = 2 | info::PAIRWISE | info::ACK | info::INSTALL;
        assert_eq!(station.receive(&old.to_bytes()).err(), Some(Error::Malformed));
        assert_eq!(station.receive(&[1, 3, 0]).err(), Some(Error::Truncated));
        assert!(unwrap(&[0; 16], &[0; 16]).is_err());
    }
}
