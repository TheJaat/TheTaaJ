use super::*;
use crate::handshake::{Step as HandshakeStep, Supplicant};
use crate::hex;
use crate::keys::Akm;
use crate::test_ap::{Authenticator, AP, STATION};
use alloc::vec;

/// A random source giving these values in turn, then counting.
fn values(list: Vec<[u8; 32]>) -> impl FnMut() -> [u8; 32] + Send + 'static {
    let mut list = list.into_iter();
    let mut count = 0u8;
    move || {
        list.next().unwrap_or_else(|| {
            count = count.wrapping_add(1);
            let mut value = [0x5a; 32];
            value[31] = count;
            value
        })
    }
}

fn array(text: &str) -> [u8; 32] {
    hex(text).try_into().unwrap()
}

fn frame(sequence: u16, status: u16, rest: &[u8]) -> Vec<u8> {
    let mut out = header(sequence, status);
    out.extend_from_slice(rest);
    out
}

#[test]
fn the_standards_hunting_and_pecking_example() {
    // 802.11-2020 Annex J.10, as hostapd's own tests carry it
    // (src/common/common_module_tests.c, sae_tests): the station's
    // rand and mask, its commit, the peer's commit, KCK, PMK and PMKID.
    let own: Mac = [0x4d, 0x3f, 0x2f, 0xff, 0xe3, 0x87];
    let peer: Mac = [0xa5, 0xd8, 0xaa, 0x95, 0x8e, 0x3c];
    let rand = array("992465fd3daa3c60aa6565b7f62a2a7f2e12dd12f198faf4fbed89d7ff1ace94");
    let mask = array("9507a90f777a044d6a0830b91ea3d5dd70bece44e1acffb86983b5e1bf9fb322");
    let mut sae = Sae::hunting(b"mekmitasdigoat", own, peer, None, values(vec![rand, mask])).unwrap();
    let commit = sae.commit().unwrap();
    assert_eq!(&commit[..6], [3, 0, 1, 0, 0, 0]);
    assert_eq!(
        commit[6..],
        hex("1300 2e2c0f0db52440ad146d967114ce005ce1eab0aa2c2e5c2871b774f6c2575c65d5ad9e00829707aa36ba8b859738fc961d08243505f47c035376d7ac4bc8
             d7b95083bf43827d0fc31ed778dd3671fd21a46d1091d64b6f9a1e1272621325dbe1")
    );
    let peer_commit = hex(
        "1300 591b96f3397fb945100848e7b550543b6720d88337ee93fc49fd6df7e08b5223e71b9bb048d3873f20556953a96c91536fd8ee6ca9b4a68a148b056a909b
         e03e83ae208f60f8ef5537858074db066870323998629 99b511e0a1552a5fea317c2",
    );
    assert!(matches!(sae.receive(&frame(1, status::SUCCESS, &peer_commit)).unwrap(), Step::Send(_)));
    assert_eq!(sae.kck.to_vec(), hex("1e733f6d9bd5325628730433883 1b09a39406d121017073a5c30db36f36cb81a"));
    assert_eq!(sae.pmk.to_vec(), hex("4e4dfab1a2dd8ac1a91790f953faaa452ae5c6873ab75b63605ba663f8a7fe59"));
    assert_eq!(sae.pmkid.to_vec(), hex("8747a600eea3f9f22475df58ca1e5498"));
    assert_eq!(sae.state(), State::Confirmed);
}

#[test]
fn the_standards_hash_to_element_example() {
    // Annex J.10's PT, and the PWE from it for two addresses (hostapd's
    // pwe_19_x and pwe_19_y).
    let pt = Pt::derive(b"byteme", b"mekmitasdigoat", Some(b"psk4internet"));
    let pwe = pt.pwe(&[0x00, 0x09, 0x5b, 0x66, 0xec, 0x1e], &[0x00, 0x0b, 0x6b, 0xd9, 0x02, 0x46]);
    assert_eq!(
        pwe.to_bytes().unwrap().to_vec(),
        hex("c93049b9e64000f848201649e999f2b5c22dea69b5632c9df4d633b8aa1f6c1e 73634e94b53d82e7383a8d258199d9dc1a5ee8269d060382ccbf33e614ff59a0")
    );
    // The order of the addresses does not matter.
    let other = pt.pwe(&[0x00, 0x0b, 0x6b, 0xd9, 0x02, 0x46], &[0x00, 0x09, 0x5b, 0x66, 0xec, 0x1e]);
    assert!(other.equal(&pwe));
}

/// An access point's side of SAE, written for the test from 12.4.5 and
/// 12.4.6 with `crypto::p256` directly, not from `Sae`'s code.
struct AccessPoint {
    pwe: EcPoint,
    rand: Scalar,
    scalar: Scalar,
    element: [u8; 64],
    kck: [u8; 32],
    pmk: [u8; 32],
    peer: Option<(Scalar, [u8; 64])>,
    token: Vec<u8>,
}

impl AccessPoint {
    fn new(pt: &Pt) -> AccessPoint {
        let pwe = pt.pwe(&AP, &STATION);
        let rand = Scalar::from_bytes(&[0x21; 32]).unwrap();
        let mask = Scalar::from_bytes(&[0x43; 32]).unwrap();
        let element = pwe.multiply(&mask).negate().to_bytes().unwrap();
        AccessPoint { pwe, rand, scalar: rand.add(mask), element, kck: [0; 32], pmk: [0; 32], peer: None, token: b"busy: come back with this".to_vec() }
    }

    /// The station's first commit: refused until it carries our token.
    fn first(&self, commit: &[u8]) -> Vec<u8> {
        assert_eq!(commit.len(), 6 + 2 + 32 + 64, "no token yet");
        let mut rest = GROUP.to_le_bytes().to_vec();
        rest.extend_from_slice(&[255, self.token.len() as u8 + 1, 93]);
        rest.extend_from_slice(&self.token);
        frame(1, status::ANTI_CLOGGING_TOKEN_REQUIRED, &rest)
    }

    /// The station's commit with the token: ours back, and the keys.
    fn commit(&mut self, commit: &[u8]) -> Vec<u8> {
        assert_eq!(&commit[..6], [3, 0, 1, 0, 126, 0]);
        let body = &commit[6..];
        let token_at = 2 + 32 + 64;
        assert_eq!(&body[token_at..token_at + 3], [255, self.token.len() as u8 + 1, 93]);
        assert_eq!(&body[token_at + 3..], self.token);
        let scalar = Scalar::from_bytes(&body[2..34].try_into().unwrap()).unwrap();
        let element: [u8; 64] = body[34..98].try_into().unwrap();
        let k = self.pwe.multiply(&scalar).add(&EcPoint::from_bytes(&element).unwrap()).multiply(&self.rand).to_bytes().unwrap();
        let mut keyseed = [0u8; 32];
        crypto::hmac::hmac::<Sha256>(&[0; 32], &k[..32], &mut keyseed);
        let mut keys = [0u8; 64];
        crate::keys::kdf_sha256(&keyseed, b"SAE KCK and PMK", &self.scalar.add(scalar).to_bytes(), &mut keys);
        self.kck.copy_from_slice(&keys[..32]);
        self.pmk.copy_from_slice(&keys[32..]);
        self.peer = Some((scalar, element));
        let mut rest = GROUP.to_le_bytes().to_vec();
        rest.extend_from_slice(&self.scalar.to_bytes());
        rest.extend_from_slice(&self.element);
        frame(1, status::HASH_TO_ELEMENT, &rest)
    }

    fn cn(&self, send_confirm: u16, first: (&Scalar, &[u8; 64]), second: (&Scalar, &[u8; 64])) -> [u8; 32] {
        let mut data = send_confirm.to_le_bytes().to_vec();
        data.extend_from_slice(&first.0.to_bytes());
        data.extend_from_slice(first.1);
        data.extend_from_slice(&second.0.to_bytes());
        data.extend_from_slice(second.1);
        crypto::hmac::hmac_sha256(&self.kck, &data)
    }

    /// The station's confirm checked; ours back.
    fn confirm(&self, confirm: &[u8]) -> Vec<u8> {
        let (scalar, element) = self.peer.unwrap();
        let send_confirm = u16::from_le_bytes([confirm[6], confirm[7]]);
        assert_eq!(confirm[8..], self.cn(send_confirm, (&scalar, &element), (&self.scalar, &self.element)), "the station's confirm");
        let mut rest = 1u16.to_le_bytes().to_vec();
        rest.extend_from_slice(&self.cn(1, (&self.scalar, &self.element), (&scalar, &element)));
        frame(2, status::SUCCESS, &rest)
    }
}

fn station(pt: &Pt) -> Sae {
    Sae::new(pt, STATION, AP, None, values(Vec::new())).unwrap()
}

#[test]
fn sae_then_the_4_way_handshake_with_an_access_point() {
    let pt = Pt::derive(b"TheTaaJ", b"a password, not a passphrase", None);
    let mut ap = AccessPoint::new(&pt);
    let mut sae = station(&pt);
    // Commit, refused for a token; again with it; the access point's
    // commit; our confirm; its confirm.
    let commit = sae.commit().unwrap();
    let Step::Send(commit) = sae.receive(&ap.first(&commit)).unwrap() else { panic!("no second commit") };
    let Step::Send(confirm) = sae.receive(&ap.commit(&commit)).unwrap() else { panic!("no confirm") };
    let Step::Accepted { pmk, pmkid } = sae.receive(&ap.confirm(&confirm)).unwrap() else { panic!("not accepted") };
    assert_eq!(pmk, ap.pmk);
    assert_eq!(pmkid.to_vec(), ap.scalar.add(ap.peer.unwrap().0).to_bytes()[..16].to_vec());
    assert_eq!(sae.state(), State::Accepted);
    assert_eq!(sae.receive(&ap.confirm(&confirm)).err(), Some(Error::Unexpected));
    // Then the 4-way handshake with SAE's PMK (AKM 8: KDF-SHA-256 and
    // AES-CMAC).
    let mut rsn = crate::element::Rsn::wpa2_psk();
    rsn.akm = vec![crate::element::AKM_SAE];
    let rsn = rsn.to_element();
    let mut authenticator = Authenticator::new(Akm::Sae, ap.pmk, rsn.clone());
    let mut count = 0u8;
    let mut supplicant = Supplicant::new(Akm::Sae, pmk, STATION, AP, &rsn, &rsn, move || {
        count += 1;
        [count; 32]
    });
    let HandshakeStep::Send(message2) = supplicant.receive(&authenticator.message1()).unwrap() else { panic!("no message 2") };
    assert!(authenticator.take2(&message2, &rsn));
    let HandshakeStep::Install(message4, keys) = supplicant.receive(&authenticator.message3()).unwrap() else { panic!("no keys") };
    assert!(authenticator.take4(&message4));
    assert_eq!(keys.tk, authenticator.ptk.as_ref().unwrap().tk);
}

#[test]
fn a_wrong_password_fails_at_the_confirm() {
    let mut ap = AccessPoint::new(&Pt::derive(b"TheTaaJ", b"the right one", None));
    let mut sae = station(&Pt::derive(b"TheTaaJ", b"a wrong one", None));
    let commit = sae.commit().unwrap();
    let Step::Send(commit) = sae.receive(&ap.first(&commit)).unwrap() else { panic!() };
    let Step::Send(_) = sae.receive(&ap.commit(&commit)).unwrap() else { panic!() };
    // The access point's confirm (made with its keys) does not check.
    let (scalar, element) = ap.peer.unwrap();
    let mut rest = 1u16.to_le_bytes().to_vec();
    rest.extend_from_slice(&ap.cn(1, (&ap.scalar, &ap.element), (&scalar, &element)));
    let theirs = frame(2, status::SUCCESS, &rest);
    // Counted: five are dropped, the sixth gives up.
    for _ in 0..SYNC_MAX {
        assert_eq!(sae.receive(&theirs).err(), Some(Error::Mic));
    }
    assert_eq!(sae.receive(&theirs).err(), Some(Error::Failed));
    assert_eq!(sae.state(), State::Failed);
    assert_eq!(sae.receive(&theirs).err(), Some(Error::Failed));
}

/// A station that has sent its commit, and a valid peer commit body.
fn committed() -> (Sae, Vec<u8>) {
    let pt = Pt::derive(b"TheTaaJ", b"password", None);
    let mut ap = AccessPoint::new(&pt);
    let mut sae = station(&pt);
    let commit = sae.commit().unwrap();
    let Step::Send(commit) = sae.receive(&ap.first(&commit)).unwrap() else { panic!() };
    let peer = ap.commit(&commit);
    (sae, peer)
}

#[test]
fn bad_peer_commits_are_dropped() {
    let (mut sae, peer) = committed();
    let n = hex("ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551");
    let with_scalar = |scalar: &[u8]| {
        let mut out = peer.clone();
        out[8..40].copy_from_slice(scalar);
        out
    };
    // Scalars 0, 1, r and above.
    for scalar in [vec![0u8; 32], { let mut one = vec![0u8; 32]; one[31] = 1; one }, n.clone(), vec![0xff; 32]] {
        assert_eq!(sae.receive(&with_scalar(&scalar)).err(), Some(Error::Malformed));
    }
    // An element off the curve, or with a coordinate of p or above.
    let mut off = peer.clone();
    off[103] ^= 1;
    assert_eq!(sae.receive(&off).err(), Some(Error::Malformed));
    let mut big = peer.clone();
    big[40..72].copy_from_slice(&[0xff; 32]);
    assert_eq!(sae.receive(&big).err(), Some(Error::Malformed));
    // The identity has no x and y: all zeros is no point.
    let mut zero = peer.clone();
    zero[40..104].copy_from_slice(&[0; 64]);
    assert_eq!(sae.receive(&zero).err(), Some(Error::Malformed));
    // Another group; the wrong status for H2E; cut short anywhere.
    let mut group = peer.clone();
    group[6] = 20;
    assert_eq!(sae.receive(&group).err(), Some(Error::Unsupported));
    let mut status = peer.clone();
    status[4] = 0;
    assert_eq!(sae.receive(&status).err(), Some(Error::Unexpected));
    for length in 0..104 {
        assert!(sae.receive(&peer[..length]).is_err(), "{length} bytes");
    }
    // Not SAE; a confirm before any commit.
    let mut other = peer.clone();
    other[0] = 0;
    assert_eq!(sae.receive(&other).err(), Some(Error::Unsupported));
    assert_eq!(sae.receive(&frame(2, 0, &[0; 34])).err(), Some(Error::Unexpected));
    // None of these changed anything: the good commit still works.
    assert_eq!(sae.state(), State::Committed);
    assert!(matches!(sae.receive(&peer).unwrap(), Step::Send(_)));
}

#[test]
fn a_reflected_commit_is_dropped() {
    let pt = Pt::derive(b"TheTaaJ", b"password", None);
    let mut sae = station(&pt);
    let commit = sae.commit().unwrap();
    // Our own commit sent back to us.
    assert_eq!(sae.receive(&commit).err(), Some(Error::Malformed));
    // Our scalar with another element, or our element with another scalar.
    let other = AccessPoint::new(&pt);
    let mut scalar_only = commit.clone();
    scalar_only[40..104].copy_from_slice(&other.element);
    assert_eq!(sae.receive(&scalar_only).err(), Some(Error::Malformed));
    let mut element_only = commit.clone();
    element_only[8..40].copy_from_slice(&other.scalar.to_bytes());
    assert_eq!(sae.receive(&element_only).err(), Some(Error::Malformed));
    assert_eq!(sae.state(), State::Committed);
}

#[test]
fn retransmissions_are_counted_and_limited() {
    let (mut sae, peer) = committed();
    // Our commit again on each timeout, then give up.
    for _ in 0..SYNC_MAX {
        assert_eq!(sae.timeout().unwrap()[..6], [3, 0, 1, 0, 126, 0]);
    }
    assert_eq!(sae.timeout().err(), Some(Error::Failed));
    assert_eq!(sae.receive(&peer).err(), Some(Error::Failed));

    // In Confirmed: the peer's commit again (our confirm was lost) and
    // timeouts both send our confirm again, its counter up each time.
    let (mut sae, peer) = committed();
    let Step::Send(first) = sae.receive(&peer).unwrap() else { panic!() };
    assert_eq!(first[6..8], [1, 0]);
    let Step::Send(second) = sae.receive(&peer).unwrap() else { panic!() };
    assert_eq!(second[6..8], [2, 0]);
    assert_eq!(sae.timeout().unwrap()[6..8], [3, 0]);
    // Another commit in Confirmed: not the one we answered.
    let mut changed = peer.clone();
    changed[39] ^= 1;
    assert!(sae.receive(&changed).is_err());
    for _ in 0..SYNC_MAX - 2 {
        sae.timeout().unwrap();
    }
    assert_eq!(sae.timeout().err(), Some(Error::Failed));
}

#[test]
fn refusals_and_tokens() {
    let pt = Pt::derive(b"TheTaaJ", b"password", None);
    // Unsupported group or identifier: given up, with the status.
    for code in [status::UNSUPPORTED_GROUP, status::UNKNOWN_PASSWORD_IDENTIFIER, 1] {
        let mut sae = station(&pt);
        sae.commit().unwrap();
        assert_eq!(sae.receive(&frame(1, code, &GROUP.to_le_bytes())).err(), Some(Error::Refused(code)));
        assert_eq!(sae.state(), State::Failed);
    }
    // Tokens: a malformed container, an empty one, then too many.
    let mut sae = station(&pt);
    sae.commit().unwrap();
    let token = |body: &[u8]| frame(1, status::ANTI_CLOGGING_TOKEN_REQUIRED, &[&GROUP.to_le_bytes()[..], body].concat());
    assert_eq!(sae.receive(&token(&[255, 3, 92, 1, 2])).err(), Some(Error::Malformed));
    assert_eq!(sae.receive(&token(&[255, 1, 93])).err(), Some(Error::Malformed));
    assert_eq!(sae.receive(&token(&[255, 9, 93, 1])).err(), Some(Error::Truncated));
    for _ in 0..SYNC_MAX {
        assert!(matches!(sae.receive(&token(&[255, 3, 93, 7, 7])).unwrap(), Step::Send(_)));
    }
    assert_eq!(sae.receive(&token(&[255, 3, 93, 7, 7])).err(), Some(Error::Failed));
    // Without H2E the token follows the group, and goes back after it.
    let mut sae = Sae::hunting(b"password", STATION, AP, None, values(Vec::new())).unwrap();
    sae.commit().unwrap();
    let Step::Send(again) = sae.receive(&frame(1, status::ANTI_CLOGGING_TOKEN_REQUIRED, &[19, 0, 9, 8, 7])).unwrap() else { panic!() };
    assert_eq!(&again[4..11], [0, 0, 19, 0, 9, 8, 7]);
    assert_eq!(again.len(), 6 + 2 + 3 + 32 + 64);
}

#[test]
fn identifiers_and_the_random_source() {
    let pt = Pt::derive(b"TheTaaJ", b"password", Some(b"guest"));
    // The identifier goes in the commit, in its element.
    let mut sae = Sae::new(&pt, STATION, AP, Some(b"guest"), values(Vec::new())).unwrap();
    let commit = sae.commit().unwrap();
    assert_eq!(&commit[6 + 98..], [255, 6, 33, b'g', b'u', b'e', b's', b't']);
    assert_eq!(sae.commit().err(), Some(Error::Unexpected), "once");
    assert!(Sae::new(&pt, STATION, AP, Some(&[b'x'; 254]), values(Vec::new())).is_err());
    assert!(Sae::new(&pt, STATION, AP, Some(b""), values(Vec::new())).is_err());
    // Values not in 1 < s < r are drawn again: 0, 1 and r are skipped.
    let n = array("ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551");
    let mut one = [0u8; 32];
    one[31] = 1;
    let two = { let mut two = [0u8; 32]; two[31] = 2; two };
    let three = { let mut three = [0u8; 32]; three[31] = 3; three };
    let mut sae = Sae::new(&pt, STATION, AP, None, values(vec![[0; 32], one, n, two, three])).unwrap();
    let commit = sae.commit().unwrap();
    assert_eq!(commit[8..40], { let mut five = [0u8; 32]; five[31] = 5; five });
    // A source that only gives zeros is not random: given up.
    let mut broken = Sae::new(&pt, STATION, AP, None, || [0; 32]).unwrap();
    assert_eq!(broken.commit().err(), Some(Error::Failed));
    // A hunting-and-pecking PWE and an H2E one differ.
    let hunted = hunting_and_pecking(b"password", None, &STATION, &AP).unwrap();
    assert!(!hunted.equal(&Pt::derive(b"TheTaaJ", b"password", None).pwe(&STATION, &AP)));
    assert!(EcPoint::from_bytes(&hunted.to_bytes().unwrap()).is_some());
}
