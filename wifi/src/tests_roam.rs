//! Scanning while connected and roaming between the access points of
//! one network, end to end against the simulated ones (k218-wifi-3).

use crate::rejoin::{Credentials, Event as RejoinEvent, Rejoin, Secret};
use crate::roam::{Event, Roamer};
use crate::sim::{self, AccessPoint, Security, SimRadio};
use crate::station::{Failure, Phase, Station};
use crate::Mac;
use alloc::vec::Vec;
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
const A: Mac = [0x02, 0x54, 0x61, 0x61, 0x4a, 0xa0];
const B: Mac = [0x02, 0x54, 0x61, 0x61, 0x4a, 0xa4];
const SSID: &[u8] = b"TheTaaJ-roam";
const PASSPHRASE: &[u8] = b"correct horse battery";

/// Two access points of one network - A on channel 6, B on channel 1,
/// one LAN behind both - and the station joined to A.
fn two(security: Security) -> (Station, SimRadio) {
    let a = AccessPoint::with_security(SSID, PASSPHRASE, security, 6, A, random).unwrap();
    let b = AccessPoint::with_security(SSID, PASSPHRASE, security, 1, B, random).unwrap().sharing_lan_with(&a);
    let mut radio = SimRadio::new(STA, a, clock);
    radio.add(b);
    radio.set_signal(0, Some(-45));
    radio.set_signal(1, Some(-60));
    let mut station = Station::new(STA, random);
    station.join(SSID, PASSPHRASE, clock()).unwrap();
    run_until(&mut station, &mut radio, 20_000, |station| station.is_settled());
    assert!(station.is_connected(), "{:?}", station.failure());
    assert_eq!(station.network().map(|n| n.bssid), Some(A));
    (station, radio)
}

fn run_until(station: &mut Station, radio: &mut SimRadio, limit: u64, done: impl Fn(&Station) -> bool) {
    let end = clock() + limit;
    while !done(station) && clock() < end {
        station.run(radio, clock());
        tick(10);
    }
}

/// The station, its roaming policy and its rejoin round run `ms`: what
/// the policy did.
fn roam_for(station: &mut Station, radio: &mut SimRadio, roamer: &mut Roamer, ms: u64) -> Vec<Event> {
    let mut events = Vec::new();
    for _ in 0..ms / 10 {
        station.run(radio, clock());
        events.extend(roamer.drive(station, clock()));
        tick(10);
    }
    events
}

fn ethernet(to: Mac, kind: u16, payload: &[u8]) -> Vec<u8> {
    [&to[..], &STA, &kind.to_be_bytes(), payload].concat()
}

/// A ping to the router from `from`: sent, and whether its answer came
/// within 50 ms.
fn ping(station: &mut Station, radio: &mut SimRadio, from: [u8; 4]) -> bool {
    let mut echo = Vec::from([8, 0, 0, 0, 0, 7, 0, 1]);
    let sum = sim::checksum(&echo, 0);
    echo[2..4].copy_from_slice(&sum.to_be_bytes());
    if station.send_ethernet(&ethernet(sim::ROUTER_MAC, 0x0800, &sim::ipv4(1, from, sim::ROUTER, &echo))).is_err() {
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

#[test]
fn a_scan_while_connected_keeps_the_connection_and_its_frames() {
    let (mut station, mut radio) = two(Security::Wpa2);
    station.scan(clock()).unwrap();
    // Busy meanwhile: no second scan, no roam.
    assert!(!station.is_settled());
    assert!(station.scan(clock()).is_err());
    let target = station.network().cloned().unwrap();
    assert!(station.roam(&target, clock()).is_err());
    // Away on another channel (once what it said is sent: the access
    // point told it dozes): a frame from the network service is held, one
    // from the network kept by the access point.
    station.run(&mut radio, clock());
    tick(10);
    assert!(station.is_away() && station.is_connected());
    let echo = {
        let mut echo = Vec::from([8, 0, 0, 0, 0, 7, 0, 1]);
        let sum = sim::checksum(&echo, 0);
        echo[2..4].copy_from_slice(&sum.to_be_bytes());
        sim::ipv4(1, [192, 168, 50, 20], sim::ROUTER, &echo)
    };
    station.send_ethernet(&ethernet(sim::ROUTER_MAC, 0x0800, &echo)).unwrap();
    let unasked = [&STA[..], &sim::ROUTER_MAC, &0x0800u16.to_be_bytes(), &[0x45; 40]].concat();
    radio.access_point_mut(0).send_to(&unasked);
    assert_eq!(radio.access_point().counters().opened, 0, "nothing reached the access point yet");
    let mut got = Vec::new();
    while !station.is_settled() && clock() < 10_000 {
        station.run(&mut radio, clock());
        while let Some(frame) = station.take_ethernet() {
            got.push(frame);
        }
        tick(10);
    }
    // Both networks' access points found, ours too; still connected,
    // nothing dropped, the frame held sent and answered, the frame kept
    // delivered.
    assert!(station.scanned() && station.is_connected());
    assert_eq!(station.scans(), 2, "the join's scan and this one");
    let found: Vec<(Mac, u8, i8)> = station.networks().iter().map(|n| (n.bssid, n.channel, n.signal)).collect();
    assert_eq!(found, [(A, 6, -45), (B, 1, -60)]);
    assert_eq!(station.counters().dropped, 0);
    assert!(got.iter().any(|frame| frame == &unasked), "the frame kept while away was delivered");
    assert!(got.iter().any(|frame| frame.get(14 + 20) == Some(&0)), "the ping held while away was answered");
    assert!(radio.access_point().counters().kept_while_dozing >= 1);
    // The scan took 13 channels' time, longer than beacon loss's 2 s at
    // home would allow - the time away is not counted as unheard.
    assert!(clock() > crate::station::LINK_LOST_AFTER);
    assert!(ping(&mut station, &mut radio, [192, 168, 50, 20]));
    // Leaving during a scan stops it.
    station.scan(clock()).unwrap();
    run_until(&mut station, &mut radio, 1000, Station::is_away);
    station.leave();
    assert!(station.is_settled() && !station.is_away());
}

#[test]
fn weak_then_a_stronger_access_point_of_the_network_is_roamed_to_with_the_psk() {
    let (mut station, mut radio) = two(Security::Wpa2);
    let mut roamer = Roamer::new();
    // Heard well: nothing, however strong B becomes - not even after a
    // scan asked by hand that hears it. Nor is A itself roamed to.
    radio.set_signal(1, Some(-30));
    assert!(roam_for(&mut station, &mut radio, &mut roamer, 3000).is_empty());
    station.scan(clock()).unwrap();
    assert!(roam_for(&mut station, &mut radio, &mut roamer, 3000).is_empty());
    assert!(station.scanned() && station.networks().iter().any(|n| n.bssid == B && n.signal == -30));
    let a = station.networks().iter().find(|n| n.bssid == A).cloned().unwrap();
    assert!(station.roam(&a, clock()).is_err());
    assert_eq!(station.network().map(|n| n.bssid), Some(A));
    // A weakens below -70: a scan, then a roam to B, which is stronger by
    // more than the margin.
    radio.set_signal(0, Some(-80));
    radio.set_signal(1, Some(-50));
    let events = roam_for(&mut station, &mut radio, &mut roamer, 6000);
    assert!(matches!(events[0], Event::Scanning(signal) if signal < crate::roam::ROAM_BELOW), "{events:?}");
    assert!(matches!(events[1], Event::Roaming { from: A, to: B, channel: 1, heard: -50, .. }), "{events:?}");
    assert_eq!(events.len(), 2);
    // Connected to B: reassociated (no SAE - PSK's PMK kept), new keys;
    // A told (Disassociation), the counters say one roam.
    assert!(station.is_connected());
    assert_eq!(station.network().map(|n| n.bssid), Some(B));
    assert_eq!(station.roamed(), Some((A, false)));
    assert_eq!(station.counters().roams, 1);
    let (a, b) = (radio.access_points()[0].counters(), radio.access_points()[1].counters());
    assert_eq!((b.reassociations, b.joined, a.joined), (1, 1, 1));
    assert!(!radio.access_points()[0].is_connected(STA) && radio.access_points()[1].is_connected(STA));
    // The same LAN behind both: the ping goes through B.
    assert!(ping(&mut station, &mut radio, [192, 168, 50, 20]));
    assert_eq!(radio.access_points()[1].lan().counters().pings_answered, 1);
    // B heard well now: no more scans while it is.
    assert!(roam_for(&mut station, &mut radio, &mut roamer, 15_000).is_empty());
}

#[test]
fn an_access_point_offering_other_security_is_never_roamed_to() {
    // B named as A's network, but WPA2 where A is WPA3: stronger by far,
    // and never roamed to - that would be a downgrade.
    let a = AccessPoint::with_security(SSID, PASSPHRASE, Security::Wpa3, 6, A, random).unwrap();
    let b = AccessPoint::with_security(SSID, PASSPHRASE, Security::Wpa2, 1, B, random).unwrap();
    let mut radio = SimRadio::new(STA, a, clock);
    radio.add(b);
    radio.set_signal(1, Some(-90));
    let mut station = Station::new(STA, random);
    station.join(SSID, PASSPHRASE, clock()).unwrap();
    run_until(&mut station, &mut radio, 20_000, |station| station.is_settled());
    assert_eq!(station.network().map(|n| n.bssid), Some(A));
    radio.set_signal(0, Some(-85));
    radio.set_signal(1, Some(-30));
    let mut roamer = Roamer::new();
    let events = roam_for(&mut station, &mut radio, &mut roamer, 25_000);
    assert!(events.iter().all(|event| matches!(event, Event::Scanning(_))), "{events:?}");
    assert_eq!(events.len(), 3, "a scan every SCAN_EVERY (10 s) while weak: at the start, 10 s and 20 s");
    assert_eq!(station.network().map(|n| n.bssid), Some(A));
    assert!(station.networks().iter().any(|n| n.bssid == B));
    // Asked by hand, it is refused too.
    let b = station.networks().iter().find(|n| n.bssid == B).cloned().unwrap();
    assert!(station.roam(&b, clock()).is_err());
}

#[test]
fn sae_roams_with_a_new_exchange_and_back_with_the_pmksa_cached() {
    let (mut station, mut radio) = two(Security::Wpa3);
    assert!(station.is_protected());
    let mut roamer = Roamer::new();
    radio.set_signal(0, Some(-80));
    radio.set_signal(1, Some(-50));
    let events = roam_for(&mut station, &mut radio, &mut roamer, 6000);
    assert!(events.iter().any(|event| matches!(event, Event::Roaming { to: B, .. })), "{events:?}");
    // SAE with B (it had no PMKSA for us), protected again; A believed
    // the sealed Disassociation.
    assert_eq!(station.network().map(|n| n.bssid), Some(B));
    assert_eq!(station.roamed(), Some((A, false)));
    assert!(station.is_protected());
    let (a, b) = (radio.access_points()[0].counters(), radio.access_points()[1].counters());
    assert_eq!((a.sae_accepted, b.sae_accepted, b.pmksa_used, b.reassociations), (1, 1, 0, 1));
    assert!(!radio.access_points()[0].is_connected(STA));
    assert_eq!(a.unprotected_dropped, 0);
    assert!(ping(&mut station, &mut radio, [192, 168, 50, 20]));
    // Back to A: its PMKSA is cached - open system, the PMKID in the
    // reassociation, no SAE exchange.
    radio.set_signal(0, Some(-40));
    radio.set_signal(1, Some(-85));
    let events = roam_for(&mut station, &mut radio, &mut roamer, 15_000);
    assert!(events.iter().any(|event| matches!(event, Event::Roaming { to: A, .. })), "{events:?}");
    assert_eq!(station.network().map(|n| n.bssid), Some(A));
    assert_eq!(station.roamed(), Some((B, true)));
    let a = radio.access_points()[0].counters();
    assert_eq!((a.sae_accepted, a.pmksa_used, a.reassociations), (1, 1, 1));
    assert_eq!(station.counters().roams, 2);
    assert!(station.is_protected());
    assert!(ping(&mut station, &mut radio, [192, 168, 50, 20]));
}

#[test]
fn a_pmksa_the_access_point_forgot_falls_back_to_sae() {
    let (mut station, mut radio) = two(Security::Wpa3);
    let mut roamer = Roamer::new();
    radio.set_signal(0, Some(-80));
    radio.set_signal(1, Some(-50));
    roam_for(&mut station, &mut radio, &mut roamer, 6000);
    assert_eq!(station.network().map(|n| n.bssid), Some(B));
    // A restarts: it has forgotten our PMKSA. Going back, the PMKID is
    // refused (53) and SAE is made with it again.
    radio.access_point_mut(0).forget(STA);
    radio.set_signal(0, Some(-40));
    radio.set_signal(1, Some(-85));
    roam_for(&mut station, &mut radio, &mut roamer, 15_000);
    assert_eq!(station.network().map(|n| n.bssid), Some(A));
    assert_eq!(station.roamed(), Some((B, false)));
    let a = radio.access_points()[0].counters();
    assert_eq!((a.pmkid_refused, a.sae_accepted, a.pmksa_used), (1, 2, 0));
    assert!(station.is_protected());
    assert!(ping(&mut station, &mut radio, [192, 168, 50, 20]));
}

#[test]
fn a_roam_that_fails_is_a_link_lost_and_the_round_joins_again() {
    let (mut station, mut radio) = two(Security::Wpa2);
    let mut rejoin = Rejoin::new();
    rejoin.connected(Credentials { ssid: SSID.to_vec(), secret: Secret::Passphrase(PASSPHRASE.to_vec()) });
    assert_eq!(rejoin.drive(&mut station, &[], clock()), None);
    // B goes out of range the moment the station turns to it: nothing
    // answers its authentication.
    let b = station.networks().iter().find(|n| n.bssid == B).cloned().unwrap();
    radio.set_signal(1, None);
    station.roam(&b, clock()).unwrap();
    assert!(station.is_roaming() && !station.is_connected() && !station.is_settled());
    let mut events = Vec::new();
    for _ in 0..1000 {
        station.run(&mut radio, clock());
        events.extend(rejoin.drive(&mut station, &[], clock()));
        tick(10);
        if station.is_connected() {
            break;
        }
    }
    assert!(matches!(events[0], RejoinEvent::Lost(Failure::NoAnswer)), "{events:?}");
    assert!(events.contains(&RejoinEvent::Joined(SSID.to_vec())), "{events:?}");
    assert_eq!(station.network().map(|n| n.bssid), Some(A));
    assert_eq!(station.phase(), Phase::Connected);
}


#[test]
fn the_time_away_scanning_is_not_counted_as_the_access_point_unheard() {
    let (mut station, mut radio) = two(Security::Wpa2);
    // A silent 2.3 s from the start of a scan: it lasts about 1.9 s, of
    // which the station listened on A's channel about 1.2 s - so it heard
    // nothing for about 1.6 s of listening: the link stays.
    radio.silence(0, clock() + 2300);
    station.scan(clock()).unwrap();
    run_until(&mut station, &mut radio, 10_000, |station| station.is_settled());
    let end = clock() + 1000;
    run_until(&mut station, &mut radio, 1000, |_| clock() >= end);
    assert!(station.is_connected(), "{:?}", station.failure());
    // Silent for 2 s of listening: lost.
    radio.silence(0, clock() + 3000);
    run_until(&mut station, &mut radio, 3000, |station| !station.is_connected());
    assert_eq!(station.failure(), Some(Failure::LinkLost));
}

/// A WPA3 access point (beacon protection on, as the sim's WPA3 ones
/// are) and the station joined to it.
fn wpa3_joined(cipher: Option<crate::bip::Cipher>, beacons: bool) -> (Station, SimRadio) {
    let mut ap = AccessPoint::with_security(SSID, PASSPHRASE, Security::Wpa3, 6, A, random).unwrap().with_beacon_protection(beacons);
    if let Some(cipher) = cipher {
        ap = ap.with_management_cipher(cipher).unwrap();
    }
    let mut radio = SimRadio::new(STA, ap, clock);
    let mut station = Station::new(STA, random);
    station.join(SSID, PASSPHRASE, clock()).unwrap();
    run_until(&mut station, &mut radio, 20_000, |station| station.is_settled());
    assert!(station.is_connected() && station.is_protected(), "{:?}", station.failure());
    (station, radio)
}

#[test]
fn forged_unprotected_and_replayed_beacons_are_counted_and_ignored() {
    let (mut station, mut radio) = wpa3_joined(None, true);
    assert!(station.checks_beacons());
    assert!(station.network().is_some_and(|network| network.beacon_protection));
    // Its real beacons check: a second of them, nothing counted.
    radio.record = true;
    let end = clock() + 1000;
    run_until(&mut station, &mut radio, 1000, |_| clock() >= end);
    assert_eq!(station.counters().beacons_forged, 0);
    let real = radio.recorded.iter().find(|frame| frame[0] == 0x80).cloned().expect("a beacon heard");
    radio.record = false;
    // A beacon under a made-up key, one with no MME, a real one again.
    radio.access_point_mut(0).forge_beacon(clock(), false);
    radio.access_point_mut(0).forge_beacon(clock(), true);
    radio.inject(real);
    station.run(&mut radio, clock());
    assert_eq!(station.counters().beacons_forged, 3);
    assert!(station.is_connected());
    // The access point gone and a forger sending beacons in its name: the
    // link is still lost - forged beacons keep nothing alive.
    radio.silence(0, clock() + 10_000);
    for _ in 0..300 {
        if !station.is_connected() {
            break;
        }
        // A beacon under a made-up key, and a probe response in its name
        // (probe responses are never protected: they count for nothing
        // under beacon protection).
        let mut forged = AccessPoint::with_security(SSID, PASSPHRASE, Security::Wpa3, 6, A, random).unwrap();
        forged.forge_beacon(clock(), false);
        forged.forge_beacon(clock(), true);
        let beacon = forged.take_air().unwrap();
        let mut probe_response = forged.take_air().unwrap();
        probe_response[0] = 0x50;
        probe_response[4..10].copy_from_slice(&STA);
        radio.inject(beacon);
        radio.inject(probe_response);
        station.run(&mut radio, clock());
        tick(10);
    }
    assert_eq!(station.failure(), Some(Failure::LinkLost));
    assert!(station.counters().beacons_forged > 100);
}

#[test]
fn an_access_point_without_beacon_protection_is_not_checked() {
    let (mut station, mut radio) = wpa3_joined(None, false);
    assert!(!station.checks_beacons());
    radio.access_point_mut(0).forge_beacon(clock(), true);
    station.run(&mut radio, clock());
    assert_eq!(station.counters().beacons_forged, 0);
}

#[test]
fn each_bip_cipher_protects_deauthentications_and_beacons() {
    for cipher in [crate::bip::Cipher::Cmac128, crate::bip::Cipher::Cmac256, crate::bip::Cipher::Gmac128, crate::bip::Cipher::Gmac256] {
        let (mut station, mut radio) = wpa3_joined(Some(cipher), true);
        assert!(station.checks_beacons(), "{cipher:?}");
        // Beacons a second, checked; a forged one counted.
        let end = clock() + 1000;
        run_until(&mut station, &mut radio, 1000, |_| clock() >= end);
        radio.access_point_mut(0).forge_beacon(clock(), false);
        station.run(&mut radio, clock());
        assert_eq!(station.counters().beacons_forged, 1, "{cipher:?}");
        // A forged deauthentication: ignored (SA Query answered).
        radio.access_point_mut(0).forge_deauth(STA, 7);
        let end = clock() + 1500;
        run_until(&mut station, &mut radio, 1500, |_| clock() >= end);
        assert!(station.is_connected(), "{cipher:?}");
        // The access point's own broadcast deauthentication under BIP with
        // this cipher: obeyed.
        radio.access_point_mut(0).deauthenticate_all(3);
        station.run(&mut radio, clock());
        assert_eq!(station.failure(), Some(Failure::Deauthenticated(3)), "{cipher:?}");
    }
}
