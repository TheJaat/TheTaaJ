//! An access point's side of the 4-way and group handshakes, for tests:
//! written from the standard, not from the supplicant's code, so one
//! mistake cannot hide in both. Used by `handshake`'s tests and by
//! `sae`'s, which run the 4-way handshake after SAE.

use crate::eapol::{self, info, Key};
use crate::keys::{Akm, Ptk};
use crate::Mac;
use alloc::vec::Vec;
use crypto::aes::Aes;

pub(crate) const STATION: Mac = [2, 0, 0, 0, 0, 9];
pub(crate) const AP: Mac = [2, 0, 0, 0, 0, 1];

/// The access point: its keys, nonce, RSN element and replay counter.
pub(crate) struct Authenticator {
    pub(crate) akm: Akm,
    pub(crate) pmk: [u8; 32],
    pub(crate) anonce: [u8; 32],
    pub(crate) rsn: Vec<u8>,
    pub(crate) replay: u64,
    pub(crate) ptk: Option<Ptk>,
    pub(crate) gtk: [u8; 16],
}

impl Authenticator {
    pub(crate) fn new(akm: Akm, pmk: [u8; 32], rsn: Vec<u8>) -> Authenticator {
        Authenticator { akm, pmk, anonce: [0x42; 32], rsn, replay: 0, ptk: None, gtk: [0x77; 16] }
    }

    pub(crate) fn key(&mut self, info: u16, nonce: [u8; 32], data: Vec<u8>) -> Key {
        self.replay += 1;
        Key { version: 2, info: self.akm.descriptor_version() | info, key_length: 16, replay: self.replay, nonce, iv: [0; 16], rsc: [0, 1, 2, 3, 4, 5, 0, 0], mic: [0; 16], data }
    }

    pub(crate) fn message1(&mut self) -> Vec<u8> {
        self.key(info::PAIRWISE | info::ACK, self.anonce, Vec::new()).to_bytes()
    }

    /// Checks message 2 as an access point does; true if good.
    pub(crate) fn take2(&mut self, frame: &[u8], ours: &[u8]) -> bool {
        let key = Key::parse(frame).unwrap();
        let ptk = self.akm.ptk(&self.pmk, &AP, &STATION, &self.anonce, &key.nonce);
        let good = key.replay == self.replay && key.data == ours && self.akm.verify(&ptk.kck, &key.for_mic(), &key.mic);
        self.ptk = Some(ptk);
        good
    }

    pub(crate) fn wrapped(&self, mut data: Vec<u8>) -> Vec<u8> {
        eapol::pad(&mut data);
        let aes = Aes::new(&self.ptk.as_ref().unwrap().kek).unwrap();
        let mut out = alloc::vec![0u8; data.len() + 8];
        crypto::keywrap::wrap(&aes, &data, &mut out).unwrap();
        out
    }

    pub(crate) fn sign(&self, mut key: Key) -> Vec<u8> {
        key.mic = self.akm.mic(&self.ptk.as_ref().unwrap().kck, &key.to_bytes());
        key.to_bytes()
    }

    pub(crate) fn message3(&mut self) -> Vec<u8> {
        let data = self.wrapped([&self.rsn[..], &eapol::gtk_kde(1, &self.gtk)].concat());
        let key = self.key(info::PAIRWISE | info::ACK | info::MIC | info::INSTALL | info::SECURE | info::ENCRYPTED, self.anonce, data);
        self.sign(key)
    }

    pub(crate) fn take4(&self, frame: &[u8]) -> bool {
        let key = Key::parse(frame).unwrap();
        key.replay == self.replay && key.has(info::SECURE) && self.akm.verify(&self.ptk.as_ref().unwrap().kck, &key.for_mic(), &key.mic)
    }

    pub(crate) fn group1(&mut self, gtk: [u8; 16]) -> Vec<u8> {
        self.gtk = gtk;
        let data = self.wrapped(eapol::gtk_kde(2, &gtk));
        let key = self.key(info::ACK | info::MIC | info::SECURE | info::ENCRYPTED, [0; 32], data);
        self.sign(key)
    }
}
