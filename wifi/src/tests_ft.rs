//! Fast BSS transition end to end (k218-auth-1): the station against two
//! simulated access points of one mobility domain - FT-PSK and
//! FT-802.1X (PEAP underneath) joined, roamed with no 4-way handshake
//! and no EAP, and every way an access point or someone in between could
//! make it fall back refused.

use crate::eap::{self, Credentials, Enterprise, Method, Password};
use crate::element::{self, Rsn};
use crate::ft;
use crate::frame::{self, subtype, Header};
use crate::keys::Akm;
use crate::sim::{self, eap_test, AccessPoint, Pmf, Security, SimRadio};
use crate::station::{Failure, Network, Station};
use crate::{Error, Mac};
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use crypto::Ours;
use std::cell::Cell;

std::thread_local! {
    static NOW: Cell<u64> = const { Cell::new(0) };
    static DICE: Cell<u8> = const { Cell::new(0) };
}

fn clock() -> u64 {
    NOW.with(Cell::get)
}

fn tick(ms: u64) {
    NOW.with(|now| now.set(now.get() + ms));
}

fn random() -> [u8; 32] {
    DICE.with(|dice| {
        dice.set(dice.get().wrapping_add(1));
        [dice.get(); 32]
    })
}

const STA: Mac = [0x02, 0x54, 0x61, 0x61, 0x4a, 0x01];
const A: Mac = [0x02, 0x54, 0x61, 0x61, 0x4a, 0xa8];
const B: Mac = [0x02, 0x54, 0x61, 0x61, 0x4a, 0xa9];
const SSID: &[u8] = b"TheTaaJ-ft";
const PASSPHRASE: &[u8] = b"taaj-ft-test-pass";
const MDID: [u8; 2] = [0x54, 0x61];

fn run_until(station: &mut Station, radio: &mut SimRadio, limit: u64, done: impl Fn(&Station) -> bool) {
    let end = clock() + limit;
    while !done(station) && clock() < end {
        station.run(radio, clock());
        tick(10);
    }
}

fn pair(a: AccessPoint, b: AccessPoint) -> SimRadio {
    let mut radio = SimRadio::new(STA, a, clock);
    radio.add(b);
    radio.set_signal(0, Some(-45));
    radio.set_signal(1, Some(-60));
    radio
}

/// A and B of one mobility domain, FT-PSK beside PSK; `pmf` offered.
fn psk_pair(pmf: Pmf) -> SimRadio {
    let a = AccessPoint::with_security(SSID, PASSPHRASE, Security::Wpa2, 2, A, random).unwrap().with_pmf(pmf).with_ft(MDID, b"r0kh.taaj.test");
    let b = AccessPoint::with_security(SSID, PASSPHRASE, Security::Wpa2, 10, B, random).unwrap().with_pmf(pmf).sharing_lan_with(&a).in_mobility_domain_of(&a);
    pair(a, b)
}

fn joined_psk(radio: &mut SimRadio) -> Station {
    let mut station = Station::new(STA, random);
    station.join(SSID, PASSPHRASE, clock()).unwrap();
    run_until(&mut station, radio, 20_000, Station::is_settled);
    assert!(station.is_connected(), "{:?}", station.failure());
    station
}

fn network(station: &Station, bssid: Mac) -> Network {
    station.networks().iter().find(|network| network.bssid == bssid).cloned().unwrap()
}

/// A ping to the router: whether it was answered.
fn ping(station: &mut Station, radio: &mut SimRadio) -> bool {
    let mut echo = Vec::from([8, 0, 0, 0, 0, 7, 0, 1]);
    let sum = sim::checksum(&echo, 0);
    echo[2..4].copy_from_slice(&sum.to_be_bytes());
    let ip = sim::ipv4(1, [192, 168, 50, 20], sim::ROUTER, &echo);
    if station.send_ethernet(&[&sim::ROUTER_MAC[..], &STA, &0x0800u16.to_be_bytes(), &ip].concat()).is_err() {
        return false;
    }
    let mut answered = false;
    for _ in 0..5 {
        station.run(radio, clock());
        while let Some(frame) = station.take_ethernet() {
            answered |= frame.get(14 + 20) == Some(&0);
        }
        tick(10);
    }
    answered
}

fn akm_of(radio: &SimRadio, n: usize) -> Vec<element::Suite> {
    let rsn = radio.access_points()[n].rsn_element();
    Rsn::parse(&rsn[2..]).unwrap().akm
}

#[test]
fn ft_psk_joins_and_roams_with_no_handshake() {
    for pmf in [Pmf::Off, Pmf::Capable] {
        let mut radio = psk_pair(pmf);
        assert_eq!(akm_of(&radio, 0), [element::AKM_PSK, element::AKM_FT_PSK]);
        let mut station = joined_psk(&mut radio);
        // Joined with FT-PSK, by a 4-way handshake whose message 2 and 3
        // carried the MDE and FTE.
        assert_eq!(station.akm(), Some(Akm::FtPsk));
        assert_eq!((station.counters().handshakes, station.counters().fast_roams), (1, 0));
        assert!(ping(&mut station, &mut radio));
        // To B: FT authentication and reassociation, keys in its answer.
        let b = network(&station, B);
        assert_eq!(b.mde, Some([0x54, 0x61, 0]));
        station.roam(&b, clock()).unwrap();
        run_until(&mut station, &mut radio, 2000, Station::is_settled);
        assert!(station.is_connected(), "{:?}", station.failure());
        assert_eq!(station.network().map(|n| n.bssid), Some(B));
        let counters = station.counters();
        assert_eq!((counters.handshakes, counters.fast_roams, counters.roams), (1, 1, 1), "no second handshake");
        let at_b = radio.access_points()[1].counters();
        assert_eq!((at_b.ft_authentications, at_b.fast_transitions, at_b.joined), (1, 1, 0));
        assert!(radio.access_points()[1].is_connected(STA));
        assert_eq!(radio.access_points()[1].is_protected(STA), pmf == Pmf::Capable);
        // The pairwise key works both ways, the group key too (the GTK
        // from the FTE): a ping, and the ARP broadcast behind it.
        assert!(ping(&mut station, &mut radio));
        assert_eq!(station.counters().dropped, 0);
        // And back to A, which the same R0KH serves.
        let a = network(&station, A);
        station.roam(&a, clock()).unwrap();
        run_until(&mut station, &mut radio, 2000, Station::is_settled);
        assert_eq!((station.network().map(|n| n.bssid), station.counters().fast_roams, station.counters().handshakes), (Some(A), 2, 1));
        assert!(ping(&mut station, &mut radio));
    }
}

/// The access point's group key handshake after an FT roam: under the
/// PTK the roam made.
#[test]
fn group_rekeys_after_a_fast_roam() {
    let mut radio = psk_pair(Pmf::Capable);
    let mut station = joined_psk(&mut radio);
    station.roam(&network(&station, B), clock()).unwrap();
    run_until(&mut station, &mut radio, 2000, Station::is_settled);
    assert!(station.is_connected());
    radio.access_point_mut(1).rekey_group();
    for _ in 0..50 {
        station.run(&mut radio, clock());
        tick(10);
    }
    assert!(station.is_connected());
    assert!(ping(&mut station, &mut radio));
}

struct Bob;

impl Credentials for Bob {
    fn identity(&mut self) -> Option<tls::ClientIdentity> {
        None
    }

    fn now(&self) -> i64 {
        crate::tests_eap::WALL
    }

    fn password(&mut self) -> Option<Password> {
        Some(Password::new(eap_test::PASSWORD.to_vec()))
    }
}

#[test]
fn ft_8021x_roams_with_no_eap_and_no_handshake() {
    let server = || eap_test::password_server(crate::tests_eap::WALL);
    let a = AccessPoint::enterprise(b"TheTaaJ-peap", server(), 4, A, random).unwrap().with_ft([0x54, 0x62], b"radius.taaj.test");
    let b = AccessPoint::enterprise(b"TheTaaJ-peap", server(), 8, B, random).unwrap().sharing_lan_with(&a).in_mobility_domain_of(&a);
    let mut radio = pair(a, b);
    let mut station = Station::new(STA, random);
    let settings = Enterprise { identity: eap_test::USER.to_vec(), ca: alloc::vec![eap_test::CA.to_vec()], server_name: String::from(eap_test::SERVER_NAME), credentials: Box::new(Bob), connect: eap::connect::<Ours>, method: Method::Peap };
    station.join_enterprise(b"TheTaaJ-peap", settings, clock()).unwrap();
    run_until(&mut station, &mut radio, 30_000, Station::is_settled);
    assert!(station.is_connected(), "{:?}", station.failure());
    assert_eq!(station.akm(), Some(Akm::Ft8021x));
    let log = radio.access_point_mut(0).take_eap_log().join("\n");
    assert!(log.contains("PEAP: the tunnel is up") && log.contains("MS-CHAPv2 answer checked for bob@taaj.test"), "{log}");
    station.roam(&network(&station, B), clock()).unwrap();
    run_until(&mut station, &mut radio, 2000, Station::is_settled);
    assert!(station.is_connected(), "{:?}", station.failure());
    assert_eq!(station.network().map(|n| n.bssid), Some(B));
    assert_eq!((station.counters().handshakes, station.counters().fast_roams), (1, 1));
    let at_b = radio.access_points()[1].counters();
    assert_eq!((at_b.eap_succeeded, at_b.joined, at_b.fast_transitions), (0, 0, 1), "no EAP, no handshake at B");
    assert!(radio.access_point_mut(1).take_eap_log().is_empty());
    assert!(ping(&mut station, &mut radio));
}

/// An access point of another mobility domain, or none, is not roamed
/// to - and not with a plain roam instead.
#[test]
fn no_roam_out_of_the_mobility_domain() {
    let a = AccessPoint::with_security(SSID, PASSPHRASE, Security::Wpa2, 2, A, random).unwrap().with_ft(MDID, b"r0kh.taaj.test");
    let b = AccessPoint::with_security(SSID, PASSPHRASE, Security::Wpa2, 10, B, random).unwrap().sharing_lan_with(&a).with_ft([0x99, 0x99], b"r0kh.taaj.test");
    let mut radio = pair(a, b);
    let mut station = joined_psk(&mut radio);
    let b = network(&station, B);
    assert_eq!(station.roam(&b, clock()), Err(Error::Unsupported));
    // Its MDE gone as well: still not.
    let no_domain = Network { mde: None, ..b };
    assert_eq!(station.roam(&no_domain, clock()), Err(Error::Unsupported));
    assert_eq!(station.network().map(|n| n.bssid), Some(A));
    assert!(crate::roam::candidate(station.network().unwrap(), -90, station.networks()).is_none());
}

/// Frames from the access points changed in between, one way each.
fn tampered(tamper: fn(&mut Vec<u8>), roam: bool) -> (Station, SimRadio) {
    let mut radio = psk_pair(Pmf::Capable);
    if !roam {
        radio.tamper = Some(tamper);
    }
    let mut station = Station::new(STA, random);
    station.join(SSID, PASSPHRASE, clock()).unwrap();
    run_until(&mut station, &mut radio, 20_000, Station::is_settled);
    if roam {
        assert!(station.is_connected());
        radio.tamper = Some(tamper);
        station.roam(&network(&station, B), clock()).unwrap();
        run_until(&mut station, &mut radio, 3000, Station::is_settled);
    }
    (station, radio)
}

/// The elements after a management frame's fixed fields, with `id`'s body
/// changed by `change`.
fn change_element(frame: &mut [u8], kind: u8, fixed: usize, id: u8, change: fn(&mut [u8])) {
    let Ok(header) = Header::parse(frame) else { return };
    if header.control.subtype() != kind {
        return;
    }
    let mut at = header.length + fixed;
    while at + 2 <= frame.len() {
        let length = usize::from(frame[at + 1]);
        if frame[at] == id && at + 2 + length <= frame.len() {
            change(&mut frame[at + 2..at + 2 + length]);
            return;
        }
        at += 2 + length;
    }
}

fn strip_element(frame: &mut Vec<u8>, kind: u8, fixed: usize, id: u8) {
    let Ok(header) = Header::parse(frame) else { return };
    if header.control.subtype() != kind {
        return;
    }
    let mut at = header.length + fixed;
    while at + 2 <= frame.len() {
        let length = usize::from(frame[at + 1]);
        if frame[at] == id {
            frame.drain(at..(at + 2 + length).min(frame.len()));
            return;
        }
        at += 2 + length;
    }
}

#[test]
fn an_association_without_ft_on_an_ft_network_is_left() {
    // The first association's answer without its FTE, or with another
    // mobility domain: left, not joined without FT.
    let cases: [fn(&mut Vec<u8>); 2] = [|frame| strip_element(frame, subtype::ASSOC_RESPONSE, 6, ft::FTE), |frame| change_element(frame, subtype::ASSOC_RESPONSE, 6, ft::MDE, |mde| mde[0] ^= 1)];
    for tamper in cases {
        let (station, _) = tampered(tamper, false);
        assert_eq!(station.failure(), Some(Failure::FastTransition));
        assert!(!station.is_connected());
    }
}

#[test]
fn ft_elements_that_differ_in_the_handshake_end_it() {
    // The association response's FTE changed on the way (its R0KH-ID's
    // last byte): message 2 carries what the station heard, the access
    // point's own differs - it ends the handshake (reason 17), or message
    // 3 does not match: never connected.
    let (station, _) = tampered(|frame| change_element(frame, subtype::ASSOC_RESPONSE, 6, ft::FTE, |fte| fte[fte.len() - 1] ^= 1), false);
    assert!(matches!(station.failure(), Some(Failure::Downgrade | Failure::Handshake)), "{:?}", station.failure());
    assert!(!station.is_connected());
}

#[test]
fn a_fast_roam_that_does_not_check_is_left() {
    let cases: [fn(&mut Vec<u8>); 6] = [
        // The authentication's answer: another SNonce, another domain.
        |frame| change_element(frame, subtype::AUTH, 6, ft::FTE, |fte| fte[60] ^= 1),
        |frame| change_element(frame, subtype::AUTH, 6, ft::MDE, |mde| mde[1] ^= 1),
        // The reassociation's answer: its MIC, its ANonce, a GTK not
        // under the KEK, its FTE gone.
        |frame| change_element(frame, subtype::REASSOC_RESPONSE, 6, ft::FTE, |fte| fte[5] ^= 1),
        |frame| change_element(frame, subtype::REASSOC_RESPONSE, 6, ft::FTE, |fte| fte[20] ^= 1),
        |frame| change_element(frame, subtype::REASSOC_RESPONSE, 6, ft::FTE, |fte| {
            let last = fte.len() - 1;
            fte[last] ^= 1
        }),
        |frame| strip_element(frame, subtype::REASSOC_RESPONSE, 6, ft::FTE),
    ];
    for (n, tamper) in cases.into_iter().enumerate() {
        let (station, radio) = tampered(tamper, true);
        assert_eq!(station.failure(), Some(Failure::FastTransition), "case {n}");
        assert!(!station.is_connected(), "case {n}");
        assert_eq!(station.counters().handshakes, 1, "case {n}: no handshake tried instead");
        let _ = radio;
    }
    // The reassociation's RSN element offering less than the beacon's
    // (management frame protection's bit cleared), or naming another
    // PMKR1Name: left too.
    let (station, _) = tampered(|frame| change_element(frame, subtype::REASSOC_RESPONSE, 6, element::RSN, |rsn| rsn[rsn.len() - 24] ^= 0x80), true);
    assert_eq!(station.failure(), Some(Failure::FastTransition));
    let (station, _) = tampered(|frame| change_element(frame, subtype::REASSOC_RESPONSE, 6, element::RSN, |rsn| rsn[rsn.len() - 10] ^= 1), true);
    assert_eq!(station.failure(), Some(Failure::FastTransition));
}

/// The access point's side: a reassociation whose MIC does not check, or
/// an FT authentication naming a PMKR0Name it does not have, is refused.
#[test]
fn the_access_point_refuses_what_does_not_check() {
    let mut radio = psk_pair(Pmf::Off);
    let mut station = joined_psk(&mut radio);
    // An FT authentication from another address (no PMK-R0 for it).
    let mut forged = Header::management(subtype::AUTH, B, [2, 0, 0, 0, 0, 9], B, 1).to_bytes();
    forged.extend_from_slice(&ft::AUTH_FT.to_le_bytes());
    forged.extend_from_slice(&[1, 0, 0, 0]);
    forged.extend_from_slice(&Rsn { akm: alloc::vec![element::AKM_FT_PSK], pmkids: alloc::vec![[7; 16]], ..Rsn::wpa2_psk() }.to_element());
    forged.extend_from_slice(&ft::Mde { mdid: MDID, capability: 0 }.to_element());
    forged.extend_from_slice(&ft::Fte { snonce: [1; 32], r0kh_id: Some(b"r0kh.taaj.test".to_vec()), ..ft::Fte::default() }.to_element().unwrap());
    radio.access_point_mut(1).receive(&forged, clock());
    let mut answer = None;
    while let Some(frame) = radio.access_point_mut(1).take_air() {
        let header = Header::parse(&frame).unwrap();
        if header.control.subtype() == subtype::AUTH {
            answer = frame::Auth::parse(&frame[header.length..]).ok().map(|auth| (auth.algorithm, auth.status));
        }
    }
    assert_eq!(answer, Some((ft::AUTH_FT, sim::INVALID_PMKID)));
    assert_eq!(radio.access_points()[1].counters().ft_refused, 1);
    // The station's own reassociation with its MIC changed on the way:
    // refused (55), the station not let in and told so.
    radio.tamper_sent = Some(|frame| change_element(frame, subtype::REASSOC_REQUEST, 10, ft::FTE, |fte| fte[3] ^= 1));
    station.roam(&network(&station, B), clock()).unwrap();
    run_until(&mut station, &mut radio, 3000, Station::is_settled);
    assert_eq!(station.failure(), Some(Failure::AssocRefused(sim::INVALID_FTE)));
    assert_eq!(radio.access_points()[1].counters().ft_refused, 2);
    assert!(!radio.access_points()[1].is_connected(STA));
}

/// Message 3 of FT's first association (12.7.6.4): the RSN element must
/// be the beacon's with PMKR1Name, the MDE the association response's,
/// and the FTE name its key holders - an access point that gives others (or
/// someone who made the response say others) is a downgrade, and no key
/// is installed.
#[test]
fn message_3_must_carry_the_association_responses_ft_elements() {
    use crate::handshake::{FtExpected, GroupKey, Step, Supplicant};
    let pmk = [7u8; 32];
    let rsn = Rsn { akm: alloc::vec![element::AKM_FT_PSK], ..Rsn::wpa2_psk() };
    let named = Rsn { pmkids: alloc::vec![[9; 16]], ..rsn.clone() };
    let mde = ft::Mde { mdid: MDID, capability: 0 }.to_element();
    let fte = ft::Fte { r1kh_id: Some(A), r0kh_id: Some(b"r0kh.taaj.test".to_vec()), ..ft::Fte::default() }.to_element().unwrap();
    let station = [named.to_element(), mde.clone(), fte.clone()].concat();
    let other_mde = ft::Mde { mdid: [0x99, 0x99], capability: 0 }.to_element();
    let other_fte = ft::Fte { r1kh_id: Some(B), r0kh_id: Some(b"r0kh.taaj.test".to_vec()), ..ft::Fte::default() }.to_element().unwrap();
    let other_rsn = Rsn { pmkids: alloc::vec![[8; 16]], ..rsn.clone() }.to_element();
    let cases = [
        (named.to_element(), mde.clone(), fte.clone(), true),
        (named.to_element(), other_mde, fte.clone(), false),
        (named.to_element(), mde.clone(), other_fte, false),
        (other_rsn, mde.clone(), fte.clone(), false),
        (named.to_element(), Vec::new(), fte.clone(), false),
    ];
    for (n, (ap_rsn, ap_mde, ap_fte, good)) in cases.into_iter().enumerate() {
        let group = GroupKey { key: alloc::vec![5; 16], id: 1, rsc: 0, igtk: None, bigtk: None };
        let ours = [ap_rsn, ap_mde, ap_fte].concat();
        let mut ap = crate::ap::Authenticator::new(Akm::FtPsk, pmk, A, STA, &ours, &station, [3; 32], &group);
        let expected = FtExpected { rsn: named.clone(), mde: mde.clone(), fte: fte.clone() };
        let mut supplicant = Supplicant::new(Akm::FtPsk, pmk, STA, A, &station, &rsn.to_element(), random).with_ft(expected);
        let Ok(Step::Send(message2)) = supplicant.receive(&ap.message1().unwrap()) else { panic!("case {n}: no message 2") };
        let Ok(crate::ap::Step::Send(message3)) = ap.receive(&message2) else { panic!("case {n}: no message 3") };
        let got = supplicant.receive(&message3);
        if good {
            assert!(matches!(got, Ok(Step::Install(..))), "case {n}");
        } else {
            assert!(matches!(got, Err(Error::Downgrade)), "case {n}");
        }
    }
}

/// A beacon (and probe answer) without its MDE - someone in between, or
/// an access point that does not say it: the RSN element offers FT-PSK
/// and PSK, and the station joins with PSK - never with an FT AKM and no
/// mobility domain, which the access point refuses (54).
#[test]
fn no_mobility_domain_said_no_ft() {
    let (station, radio) = tampered(
        |frame| {
            strip_element(frame, subtype::BEACON, 12, ft::MDE);
            strip_element(frame, subtype::PROBE_RESPONSE, 12, ft::MDE);
        },
        false,
    );
    assert!(station.is_connected(), "{:?}", station.failure());
    assert_eq!(station.akm(), Some(Akm::Psk));
    assert_eq!(station.network().and_then(|network| network.mde), None);
    assert_eq!(radio.access_points()[0].counters().joined, 1);
}

/// With 802.11w agreed, an FT reassociation response without the IGTK -
/// its MIC right, the access point's own doing - is not taken: management
/// frames would go unprotected.
#[test]
fn a_fast_roam_without_the_igtk_is_left() {
    let a = AccessPoint::with_security(SSID, PASSPHRASE, Security::Wpa2, 2, A, random).unwrap().with_pmf(Pmf::Capable).with_ft(MDID, b"r0kh.taaj.test");
    let b = AccessPoint::with_security(SSID, PASSPHRASE, Security::Wpa2, 10, B, random).unwrap().with_pmf(Pmf::Capable).sharing_lan_with(&a).in_mobility_domain_of(&a).without_ft_igtk();
    let mut radio = pair(a, b);
    let mut station = joined_psk(&mut radio);
    assert!(station.is_protected());
    station.roam(&network(&station, B), clock()).unwrap();
    run_until(&mut station, &mut radio, 3000, Station::is_settled);
    assert_eq!(station.failure(), Some(Failure::FastTransition));
    assert!(!station.is_connected());
}

fn peap(credentials: Box<dyn Credentials>) -> Enterprise {
    Enterprise { identity: eap_test::USER.to_vec(), ca: alloc::vec![eap_test::CA.to_vec()], server_name: String::from(eap_test::SERVER_NAME), credentials, connect: eap::connect::<Ours>, method: Method::Peap }
}

/// Bob's password, counting how often it was asked for.
struct Counted(std::rc::Rc<Cell<u32>>);

impl Credentials for Counted {
    fn identity(&mut self) -> Option<tls::ClientIdentity> {
        None
    }

    fn now(&self) -> i64 {
        crate::tests_eap::WALL
    }

    fn password(&mut self) -> Option<Password> {
        self.0.set(self.0.get() + 1);
        Some(Password::new(eap_test::PASSWORD.to_vec()))
    }
}

/// The network's 802.1X reauthentication at `at` (a RADIUS
/// Session-Timeout): EAP again under the keys in use, then the new PMK's
/// 4-way handshake - the station stays joined, with new keys.
fn reauthenticated(station: &mut Station, radio: &mut SimRadio, at: usize) {
    let before = radio.access_points()[at].counters();
    let reauthentications = station.counters().reauthentications;
    assert!(radio.access_point_mut(at).reauthenticate(STA));
    for _ in 0..300 {
        station.run(radio, clock());
        tick(10);
    }
    assert!(station.is_connected(), "{:?}", station.failure());
    let after = radio.access_points()[at].counters();
    assert_eq!(after.eap_succeeded - before.eap_succeeded, 1, "EAP again");
    assert_eq!((after.reauthenticated - before.reauthenticated, after.ptk_rekeyed - before.ptk_rekeyed), (1, 1), "the new PMK's keys installed");
    assert_eq!(station.counters().reauthentications, reauthentications + 1);
    assert!(ping(station, radio), "data under the new keys");
}

/// k218-auth-1: the network's reauthentication is answered - EAP-TLS and
/// PEAP (the password kept for the join, asked for again inside the new
/// tunnel), TTLS - and twice; before this, a joined station dropped it
/// and the access point sent it away.
#[test]
fn a_reauthentication_keeps_the_connection_with_new_keys() {
    let asked = std::rc::Rc::new(Cell::new(0));
    let cases: [(Enterprise, eap::server::Config); 3] = [
        (crate::tests_eap::good(), eap_test::server(crate::tests_eap::WALL)),
        (peap(Box::new(Counted(asked.clone()))), eap_test::password_server(crate::tests_eap::WALL)),
        (Enterprise { method: Method::TtlsMschapv2, ..peap(Box::new(Bob)) }, eap_test::password_server(crate::tests_eap::WALL)),
    ];
    for (n, (settings, server)) in cases.into_iter().enumerate() {
        let a = AccessPoint::enterprise(b"TheTaaJ-eap", server, 4, A, random).unwrap();
        let mut radio = SimRadio::new(STA, a, clock);
        radio.set_signal(0, Some(-45));
        let mut station = Station::new(STA, random);
        station.join_enterprise(b"TheTaaJ-eap", settings, clock()).unwrap();
        run_until(&mut station, &mut radio, 30_000, Station::is_settled);
        assert!(station.is_connected(), "case {n}: {:?}", station.failure());
        reauthenticated(&mut station, &mut radio, 0);
        reauthenticated(&mut station, &mut radio, 0);
    }
    assert_eq!(asked.get(), 3, "PEAP: the password once in each tunnel");
}

/// FT-802.1X: a reauthentication after a fast roam - a new PMK-R0 from
/// the new MSK, the 4-way handshake with the reassociation's FTE - and a
/// fast roam back under that new PMK-R0.
#[test]
fn a_reauthentication_after_a_fast_roam() {
    for holders_only in [false, true] {
        reauthentication_after_a_fast_roam(holders_only);
    }
}

fn reauthentication_after_a_fast_roam(holders_only: bool) {
    let server = || eap_test::password_server(crate::tests_eap::WALL);
    let mut a = AccessPoint::enterprise(b"TheTaaJ-peap", server(), 4, A, random).unwrap().with_ft([0x54, 0x62], b"radius.taaj.test");
    let mut b = AccessPoint::enterprise(b"TheTaaJ-peap", server(), 8, B, random).unwrap().sharing_lan_with(&a).in_mobility_domain_of(&a);
    if holders_only {
        (a, b) = (a.with_ft_holders_only(), b.with_ft_holders_only());
    }
    let mut radio = pair(a, b);
    let mut station = Station::new(STA, random);
    station.join_enterprise(b"TheTaaJ-peap", peap(Box::new(Bob)), clock()).unwrap();
    run_until(&mut station, &mut radio, 30_000, Station::is_settled);
    assert_eq!(station.akm(), Some(Akm::Ft8021x));
    reauthenticated(&mut station, &mut radio, 0);
    station.roam(&network(&station, B), clock()).unwrap();
    run_until(&mut station, &mut radio, 2000, Station::is_settled);
    assert_eq!(station.counters().fast_roams, 1);
    reauthenticated(&mut station, &mut radio, 1);
    station.roam(&network(&station, A), clock()).unwrap();
    run_until(&mut station, &mut radio, 2000, Station::is_settled);
    assert!(station.is_connected(), "{:?}", station.failure());
    assert_eq!((station.network().map(|n| n.bssid), station.counters().fast_roams), (Some(A), 2));
    assert!(ping(&mut station, &mut radio));
}

/// A PTK rekey (a new 4-way handshake, the same PMK-R1) after FT's first
/// association and after a fast roam: message 2 and 3 carry the FT
/// elements, and the connection stays (k218-auth-1).
#[test]
fn a_ptk_rekey_after_a_fast_roam_keeps_the_connection() {
    // Message 3's FTE both ways hostapd writes it: its (re)association
    // response's copied, or the key holders alone.
    for (pmf, holders_only) in [(Pmf::Off, false), (Pmf::Capable, false), (Pmf::Off, true), (Pmf::Capable, true)] {
        let mut radio = psk_pair(pmf);
        if holders_only {
            for at in 0..2 {
                let ap = core::mem::replace(radio.access_point_mut(at), AccessPoint::with_security(SSID, PASSPHRASE, Security::Wpa2, 1, [2, 0, 0, 0, 0, 0], random).unwrap());
                *radio.access_point_mut(at) = ap.with_ft_holders_only();
            }
        }
        let mut station = joined_psk(&mut radio);
        for (at, bssid) in [(0, A), (1, B), (0, A)] {
            if station.network().map(|n| n.bssid) != Some(bssid) {
                station.roam(&network(&station, bssid), clock()).unwrap();
                run_until(&mut station, &mut radio, 2000, Station::is_settled);
            }
            assert!(radio.access_point_mut(at).rekey_pairwise(STA));
            for _ in 0..100 {
                station.run(&mut radio, clock());
                tick(10);
            }
            assert!(station.is_connected(), "{pmf:?} at {at}: {:?}", station.failure());
            assert!(ping(&mut station, &mut radio), "{pmf:?} at {at}");
        }
        assert_eq!(radio.access_points()[0].counters().ptk_rekeyed + radio.access_points()[1].counters().ptk_rekeyed, 3);
        assert_eq!(station.counters().fast_roams, 2);
    }
}

/// Two access points of one mobility domain whose MDEs differ in the
/// capability bits (B says FT over the DS): roamed by FT, B's own MDE in
/// the FT authentication and checked in its answers (k218-auth-1).
#[test]
fn a_fast_roam_to_an_mde_with_other_capability_bits() {
    let a = AccessPoint::with_security(SSID, PASSPHRASE, Security::Wpa2, 2, A, random).unwrap().with_ft(MDID, b"r0kh.taaj.test");
    let b = AccessPoint::with_security(SSID, PASSPHRASE, Security::Wpa2, 10, B, random).unwrap().sharing_lan_with(&a).in_mobility_domain_of(&a).with_mde_capability(1);
    let mut radio = pair(a, b);
    let mut station = joined_psk(&mut radio);
    let target = network(&station, B);
    assert_eq!(target.mde, Some([MDID[0], MDID[1], 1]));
    station.roam(&target, clock()).unwrap();
    run_until(&mut station, &mut radio, 2000, Station::is_settled);
    assert!(station.is_connected(), "{:?}", station.failure());
    assert_eq!((station.network().map(|n| n.bssid), station.counters().fast_roams), (Some(B), 1));
}


const BROADCAST: Mac = [0xff; 6];

/// k218-auth-1: EAPOL to the group - under the GTK, which every station
/// of the network has, so anyone's in the access point's name - is
/// dropped: an EAP-Failure or a Request/Identity for everyone does
/// nothing, and the first is noticed once.
#[test]
fn eapol_to_the_group_is_dropped() {
    let a = AccessPoint::enterprise(b"TheTaaJ-eap", eap_test::server(crate::tests_eap::WALL), 4, A, random).unwrap();
    let mut radio = SimRadio::new(STA, a, clock);
    radio.set_signal(0, Some(-45));
    let mut station = Station::new(STA, random);
    station.join_enterprise(b"TheTaaJ-eap", crate::tests_eap::good(), clock()).unwrap();
    run_until(&mut station, &mut radio, 30_000, Station::is_settled);
    assert!(station.is_connected());
    assert_eq!(station.take_notice(), None);
    let before = (station.counters().dropped, radio.access_points()[0].counters().eap_succeeded);
    for (code, kind) in [(eap::FAILURE, None), (eap::REQUEST, Some(eap::IDENTITY))] {
        let eapol = eap::eapol(eap::EAPOL_PACKET, &eap::packet(code, 7, kind, &[]));
        let ethernet = [&BROADCAST[..], &A, &crate::eapol::ETHERTYPE.to_be_bytes(), &eapol].concat();
        let frame = radio.access_point_mut(0).group_frame(&ethernet).unwrap();
        radio.inject(frame);
        for _ in 0..50 {
            station.run(&mut radio, clock());
            tick(10);
        }
        assert!(station.is_connected(), "{:?}", station.failure());
    }
    assert_eq!(station.counters().dropped, before.0 + 2);
    assert_eq!(radio.access_points()[0].counters().eap_succeeded, before.1, "no reauthentication forced");
    assert!(station.take_notice().is_some_and(|notice| notice.contains("group")));
    assert_eq!(station.take_notice(), None, "said once");
    assert!(ping(&mut station, &mut radio));
}

/// k218-auth-1: a reauthentication's handshake and a PTK rekey carry the
/// group keys in use; they are not installed again, so a group frame
/// heard before is still a replay after (KRACK's group form).
#[test]
fn group_keys_are_not_installed_again() {
    let a = AccessPoint::enterprise(b"TheTaaJ-eap", eap_test::server(crate::tests_eap::WALL), 4, A, random).unwrap();
    let mut radio = SimRadio::new(STA, a, clock);
    radio.set_signal(0, Some(-45));
    let mut station = Station::new(STA, random);
    station.join_enterprise(b"TheTaaJ-eap", crate::tests_eap::good(), clock()).unwrap();
    run_until(&mut station, &mut radio, 30_000, Station::is_settled);
    let ethernet = [&BROADCAST[..], &sim::ROUTER_MAC[..], &0x88b5u16.to_be_bytes(), b"to everyone"].concat();
    let heard = radio.access_point_mut(0).group_frame(&ethernet).unwrap();
    let delivered = |station: &mut Station, radio: &mut SimRadio, frame: &[u8]| {
        radio.inject(frame.to_vec());
        let mut got = 0;
        for _ in 0..20 {
            station.run(radio, clock());
            while let Some(frame) = station.take_ethernet() {
                got += usize::from(frame[12..14] == [0x88, 0xb5]);
            }
            tick(10);
        }
        got
    };
    assert_eq!(delivered(&mut station, &mut radio, &heard), 1);
    reauthenticated(&mut station, &mut radio, 0);
    assert_eq!(delivered(&mut station, &mut radio, &heard), 0, "a replay after the reauthentication");
    assert!(radio.access_point_mut(0).rekey_pairwise(STA));
    for _ in 0..100 {
        station.run(&mut radio, clock());
        tick(10);
    }
    assert!(station.is_connected());
    assert_eq!(delivered(&mut station, &mut radio, &heard), 0, "a replay after the rekey");
    let next = radio.access_point_mut(0).group_frame(&ethernet).unwrap();
    assert_eq!(delivered(&mut station, &mut radio, &next), 1, "a new one taken");
}
