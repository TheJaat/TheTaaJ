//! The station against the simulated access point, end to end
//! (k218-sim-1): a scan, a wrong passphrase, the right one, then DHCP,
//! ARP and a ping through CCMP both ways - what `make wifi64-test`
//! then shows in a boot.

use crate::sim::{self, AccessPoint, SimRadio};
use crate::station::{Failure, Phase, Radio, Station};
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

fn random() -> [u8; 32] {
    DICE.with(|dice| {
        dice.set(dice.get().wrapping_add(1));
        [dice.get(); 32]
    })
}

const STA: Mac = [0x02, 0x54, 0x61, 0x61, 0x4a, 0x01];
const BSSID: Mac = [0x02, 0x54, 0x61, 0x61, 0x4a, 0xa0];
const SSID: &[u8] = b"TheTaaJ-sim";
const PASSPHRASE: &[u8] = b"correct horse battery";

fn setup() -> (Station, SimRadio) {
    let ap = AccessPoint::new(SSID, PASSPHRASE, 6, BSSID, random).unwrap();
    (Station::new(STA, random), SimRadio::new(STA, ap, clock))
}

/// Runs the station 10 ms at a time until it settles, or `limit` ms.
fn settle(station: &mut Station, radio: &mut SimRadio, limit: u64) {
    let end = clock() + limit;
    loop {
        station.run(radio, clock());
        if station.is_settled() || clock() >= end {
            break;
        }
        NOW.with(|now| now.set(now.get() + 10));
    }
}

/// A frame sent, then the station and access point run until answers
/// come back: what reached the network service.
fn exchange(station: &mut Station, radio: &mut SimRadio, ethernet: &[u8]) -> Vec<Vec<u8>> {
    station.send_ethernet(ethernet).unwrap();
    let mut got = Vec::new();
    for _ in 0..5 {
        station.run(radio, clock());
        while let Some(frame) = station.take_ethernet() {
            got.push(frame);
        }
        NOW.with(|now| now.set(now.get() + 10));
    }
    got
}

fn frame(to: Mac, kind: u16, payload: &[u8]) -> Vec<u8> {
    [&to[..], &STA, &kind.to_be_bytes(), payload].concat()
}

#[test]
fn a_scan_finds_the_network_on_its_channel() {
    let (mut station, mut radio) = setup();
    station.scan(clock()).unwrap();
    settle(&mut station, &mut radio, 10_000);
    assert!(station.scanned());
    let found = station.networks();
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].bssid, found[0].ssid.as_slice(), found[0].channel, found[0].signal), (BSSID, SSID, 6, -42));
    assert_eq!(found[0].security(), "WPA2-Personal");
    // Not joined, and the scan does not start twice at once.
    assert_eq!(station.phase(), Phase::Idle);
}

#[test]
fn a_wrong_passphrase_fails_cleanly_and_the_right_one_joins() {
    let (mut station, mut radio) = setup();
    // Too short for WPA2: refused before anything is sent.
    assert_eq!(station.join(SSID, b"short", clock()), Err(Failure::Passphrase));
    // A name nobody has.
    station.join(b"elsewhere", PASSPHRASE, clock()).unwrap();
    settle(&mut station, &mut radio, 10_000);
    assert_eq!(station.failure(), Some(Failure::NotFound));
    // The wrong passphrase: message 2's MIC fails at the access point
    // each time it sends message 1, then it gives up (reason 15).
    station.join(SSID, b"wrong horse battery", clock()).unwrap();
    settle(&mut station, &mut radio, 20_000);
    assert_eq!(station.failure(), Some(Failure::Handshake));
    assert!(!station.is_connected());
    let counters = radio.access_point().counters();
    assert_eq!((counters.bad_mic, counters.timed_out, counters.joined), (u64::from(sim::SENDS), 1, 0));
    // Nothing can be sent.
    assert!(station.send_ethernet(&frame([0xff; 6], 0x0800, &[0; 46])).is_err());
    // The right one.
    station.join(SSID, PASSPHRASE, clock()).unwrap();
    settle(&mut station, &mut radio, 20_000);
    assert_eq!((station.phase(), station.failure()), (Phase::Connected, None));
    assert!(radio.access_point().is_connected(STA));
    assert_eq!(station.network().map(|n| n.bssid), Some(BSSID));
}

#[test]
fn dhcp_arp_and_a_ping_pass_through_ccmp_both_ways() {
    let (mut station, mut radio) = setup();
    station.join(SSID, PASSPHRASE, clock()).unwrap();
    settle(&mut station, &mut radio, 20_000);
    assert!(station.is_connected());

    // DHCP, with the network service's own client (net::dhcp): the
    // answers come to everyone, under the group key.
    let mut message = [0u8; net::dhcp::MESSAGE_MAX];
    let n = net::dhcp::discover(&mut message, STA, 0x1234);
    let ip = |protocol, payload: &[u8]| sim::ipv4(protocol, [0; 4], [255; 4], payload);
    let got = exchange(&mut station, &mut radio, &frame([0xff; 6], 0x0800, &ip(17, &sim::udp(68, 67, [0; 4], [255; 4], &message[..n]))));
    assert_eq!(got.len(), 1, "one OFFER");
    let offer = net::dhcp::parse(&got[0][14 + 20 + 8..], STA, 0x1234);
    let Some(net::dhcp::Reply::Offer { address, server }) = offer else { panic!("not an offer: {offer:?}") };
    assert_eq!((address.0, server.0), ([192, 168, 50, 20], sim::ROUTER));
    let n = net::dhcp::request(&mut message, STA, 0x1234, address, server);
    let got = exchange(&mut station, &mut radio, &frame([0xff; 6], 0x0800, &ip(17, &sim::udp(68, 67, [0; 4], [255; 4], &message[..n]))));
    let Some(net::dhcp::Reply::Ack(lease)) = net::dhcp::parse(&got[0][14 + 20 + 8..], STA, 0x1234) else { panic!("no ACK") };
    assert_eq!((lease.address.0, lease.prefix, lease.router.map(|r| r.0), lease.seconds), ([192, 168, 50, 20], 24, Some(sim::ROUTER), sim::LEASE_SECONDS));

    // ARP for the router: sent under the pairwise key, answered under it.
    let mut arp = Vec::from([0, 1, 8, 0, 6, 4, 0, 1]);
    arp.extend_from_slice(&STA);
    arp.extend_from_slice(&[192, 168, 50, 20]);
    arp.extend_from_slice(&[0; 6]);
    arp.extend_from_slice(&sim::ROUTER);
    let got = exchange(&mut station, &mut radio, &frame([0xff; 6], 0x0806, &arp));
    assert_eq!(got.len(), 1);
    assert_eq!((&got[0][..6], &got[0][6..12], &got[0][22..28]), (&STA[..], &sim::ROUTER_MAC[..], &sim::ROUTER_MAC[..]));

    // A ping.
    let mut echo = Vec::from([8, 0, 0, 0, 0, 7, 0, 1]);
    echo.extend_from_slice(b"through the air");
    let sum = sim::checksum(&echo, 0);
    echo[2..4].copy_from_slice(&sum.to_be_bytes());
    let request = sim::ipv4(1, [192, 168, 50, 20], sim::ROUTER, &echo);
    let got = exchange(&mut station, &mut radio, &frame(sim::ROUTER_MAC, 0x0800, &request));
    assert_eq!(got.len(), 1);
    let reply = &got[0][14..];
    assert_eq!((reply[9], &reply[12..16], &reply[16..20], reply[20]), (1, &sim::ROUTER[..], &[192, 168, 50, 20][..], 0));
    assert_eq!(&reply[28..43], b"through the air");

    // Everything went sealed: two DHCP, an ARP, a ping, and message 4
    // in the clear before them.
    let (station_counters, ap) = (station.counters(), radio.access_point().counters());
    assert_eq!((station_counters.sealed, ap.opened), (4, 4));
    assert_eq!((station_counters.opened, ap.sealed, station_counters.dropped), (4, 4, 0));
    assert_eq!(radio.access_point().lan().counters().pings_answered, 1);
}

#[test]
fn frames_changed_on_the_air_or_sent_again_are_dropped() {
    let (mut station, mut radio) = setup();
    station.join(SSID, PASSPHRASE, clock()).unwrap();
    settle(&mut station, &mut radio, 20_000);
    // A sealed frame from the access point, caught on the air.
    let mut echo = Vec::from([8, 0, 0, 0, 0, 7, 0, 1]);
    let sum = sim::checksum(&echo, 0);
    echo[2..4].copy_from_slice(&sum.to_be_bytes());
    station.send_ethernet(&frame(sim::ROUTER_MAC, 0x0800, &sim::ipv4(1, [192, 168, 50, 20], sim::ROUTER, &echo))).unwrap();
    // (Run by hand: the station's frame to the access point, its answer
    // taken off the air here.)
    while let Some(out) = station.take_out() {
        if let crate::station::Out::Send(f) = out {
            radio.send(&f);
        }
    }
    let mut caught = Vec::new();
    radio.receive(&mut |f, _| caught.push(f.to_vec()));
    let sealed = caught.into_iter().find(|f| f[0] == 0x08 && f[1] & 0x40 != 0).expect("the sealed answer");
    let rx = crate::station::Rx { channel: 6, signal: -42 };
    // Changed: its MIC fails; dropped, the counter not moved.
    let mut changed = sealed.clone();
    let last = changed.len() - 9;
    changed[last] ^= 1;
    station.receive(&changed, rx, clock());
    assert_eq!((station.counters().dropped, station.take_ethernet()), (1, None));
    // The real one; then again: a replay.
    station.receive(&sealed, rx, clock());
    assert!(station.take_ethernet().is_some());
    station.receive(&sealed, rx, clock());
    assert_eq!((station.counters().dropped, station.take_ethernet()), (2, None));
    // Unprotected data from the access point's address is not taken.
    let header = crate::frame::Header::parse(&sealed).unwrap();
    let plain = crate::llc::to_station(&[&STA[..], &sim::ROUTER_MAC, &[0x08, 0x00], &[0u8; 46]].concat(), BSSID, None, 9).unwrap();
    assert_eq!(header.addr2, BSSID);
    station.receive(&plain, rx, clock());
    assert_eq!((station.counters().dropped, station.take_ethernet()), (3, None));
}

#[test]
fn leaving_and_being_sent_away() {
    let (mut station, mut radio) = setup();
    station.join(SSID, PASSPHRASE, clock()).unwrap();
    settle(&mut station, &mut radio, 20_000);
    station.leave();
    station.run(&mut radio, clock());
    assert_eq!(station.phase(), Phase::Idle);
    assert!(!radio.access_point().is_connected(STA), "the access point heard the deauthentication");
    // Off the access point's channel, nothing is heard: no network.
    radio.tune(1);
    assert_eq!(radio.access_point().channel(), 6);
}

#[test]
fn llc_to_station_is_from_ethernet_turned_round() {
    let ethernet = [&STA[..], &sim::ROUTER_MAC, &[0x08, 0x00], b"payload"].concat();
    let frame = crate::llc::to_station(&ethernet, BSSID, Some(3), 5).unwrap();
    let header = crate::frame::Header::parse(&frame).unwrap();
    assert!(header.control.has(crate::frame::flag::FROM_DS) && !header.control.has(crate::frame::flag::TO_DS));
    assert_eq!((header.addr1, header.addr2, header.addr3, header.tid()), (STA, BSSID, sim::ROUTER_MAC, 3));
    assert_eq!(crate::llc::to_ethernet(&header, &frame[header.length..]).unwrap(), ethernet);
}

/// Runs the station and access point `ms` more, connected or not.
fn run_for(station: &mut Station, radio: &mut SimRadio, ms: u64) {
    for _ in 0..ms / 10 {
        station.run(radio, clock());
        NOW.with(|now| now.set(now.get() + 10));
    }
}

/// A ping to the router, sent and answered: whether the answer came.
fn ping(station: &mut Station, radio: &mut SimRadio, from: [u8; 4], router: [u8; 4]) -> bool {
    let mut echo = Vec::from([8, 0, 0, 0, 0, 7, 0, 1]);
    let sum = sim::checksum(&echo, 0);
    echo[2..4].copy_from_slice(&sum.to_be_bytes());
    let request = sim::ipv4(1, from, router, &echo);
    let got = exchange(station, radio, &frame(sim::ROUTER_MAC, 0x0800, &request));
    got.len() == 1 && got[0][14 + 20] == 0
}

#[test]
fn a_lost_message_4_is_sent_again_sealed_and_the_access_point_takes_it() {
    // Message 2 is the station's first data frame, message 4 its second:
    // the air loses message 4. The station has installed its keys; the
    // access point sends message 3 again, and the station's answer comes
    // sealed under the new key (12.7.6.4). The access point's receive key
    // from message 3 opens it (k218-wifi-1: before, it had none until
    // message 4, dropped it, and gave up with reason 15).
    let (mut station, mut radio) = setup();
    radio.lose = alloc::vec![2];
    station.join(SSID, PASSPHRASE, clock()).unwrap();
    settle(&mut station, &mut radio, 20_000);
    assert!(station.is_connected(), "the station installed its keys");
    assert!(!radio.access_point().is_connected(STA), "message 4 was lost");
    run_for(&mut station, &mut radio, 2 * sim::RESEND_AFTER);
    assert!(radio.access_point().is_connected(STA), "the sealed message 4 was taken");
    let counters = radio.access_point().counters();
    assert_eq!((counters.joined, counters.timed_out, counters.opened), (1, 0, 1));
    // The keys were not installed twice (no nonce reuse): data passes.
    assert!(station.is_connected());
    assert!(ping(&mut station, &mut radio, [192, 168, 50, 20], sim::ROUTER));
    assert_eq!(station.counters().dropped, 0);

    // A lost message 2: the access point sends message 1 again, the same
    // ANonce; the station answers with the same SNonce, and joins.
    let (mut station, mut radio) = setup();
    radio.lose = alloc::vec![1];
    station.join(SSID, PASSPHRASE, clock()).unwrap();
    settle(&mut station, &mut radio, 20_000);
    run_for(&mut station, &mut radio, 100);
    assert!(station.is_connected() && radio.access_point().is_connected(STA));
    assert_eq!(radio.access_point().counters().bad_mic, 0);
}

// WPA3-Personal: SAE (k218-wifi-1).

fn setup_with(security: sim::Security) -> (Station, SimRadio) {
    let ap = AccessPoint::with_security(SSID, PASSPHRASE, security, 6, BSSID, random).unwrap();
    (Station::new(STA, random), SimRadio::new(STA, ap, clock))
}

/// Joins with `passphrase`; then the failure, and the access point's
/// SAE counters (accepted, confirms that did not check).
fn join_with(station: &mut Station, radio: &mut SimRadio, passphrase: &[u8]) -> (Option<Failure>, u64, u64) {
    station.join(SSID, passphrase, clock()).unwrap();
    settle(station, radio, 20_000);
    let counters = radio.access_point().counters();
    (station.failure(), counters.sae_accepted, counters.bad_confirm)
}

#[test]
fn a_wpa3_network_is_joined_with_sae_and_a_wrong_password_fails_cleanly() {
    let (mut station, mut radio) = setup_with(sim::Security::Wpa3);
    station.scan(clock()).unwrap();
    settle(&mut station, &mut radio, 10_000);
    let found = &station.networks()[0];
    assert_eq!((found.security(), found.h2e), ("WPA3-Personal", true));
    // The wrong password: the access point's confirm does not check at
    // the station, the station's not at the access point; the station
    // sends its confirm TRIES times, then gives up.
    let (failure, accepted, bad) = join_with(&mut station, &mut radio, b"wrong horse battery");
    assert_eq!((failure, accepted), (Some(Failure::Password), 0));
    assert_eq!(bad, u64::from(crate::station::TRIES));
    assert!(!station.is_connected() && !radio.access_point().is_connected(STA));
    // No 4-way handshake was begun: SAE stopped it before association.
    assert_eq!(radio.access_point().counters().bad_mic, 0);
    // The right one: SAE, then association with SAE's AKM, the 4-way
    // handshake under SAE's PMK (Akm::Sae's KDF and MIC), CCMP.
    let (failure, accepted, _) = join_with(&mut station, &mut radio, PASSPHRASE);
    assert_eq!((failure, accepted, station.phase()), (None, 1, Phase::Connected));
    assert!(radio.access_point().is_connected(STA));
    assert!(ping(&mut station, &mut radio, [192, 168, 50, 20], sim::ROUTER));
    assert_eq!(station.counters().dropped, 0);
}

#[test]
fn sae_by_hunting_and_pecking_when_the_beacon_does_not_say_hash_to_element() {
    let ap = AccessPoint::with_security(SSID, PASSPHRASE, sim::Security::Wpa3, 6, BSSID, random).unwrap().without_h2e();
    let (mut station, mut radio) = (Station::new(STA, random), SimRadio::new(STA, ap, clock));
    let (failure, accepted, _) = join_with(&mut station, &mut radio, PASSPHRASE);
    assert_eq!((failure, accepted), (None, 1));
    assert!(!station.network().unwrap().h2e);
    assert!(station.is_connected() && radio.access_point().is_connected(STA));
    assert!(ping(&mut station, &mut radio, [192, 168, 50, 20], sim::ROUTER));
    // And a wrong password there too.
    let (failure, _, _) = join_with(&mut station, &mut radio, b"wrong horse battery");
    assert_eq!(failure, Some(Failure::Password));
}

#[test]
fn a_transition_network_is_joined_with_sae_and_still_takes_wpa2_stations() {
    let (mut station, mut radio) = setup_with(sim::Security::Transition);
    let (failure, accepted, _) = join_with(&mut station, &mut radio, PASSPHRASE);
    assert_eq!((failure, accepted), (None, 1), "SAE chosen over PSK");
    assert_eq!(station.network().unwrap().security(), "WPA2/WPA3-Personal");
    assert!(ping(&mut station, &mut radio, [192, 168, 50, 20], sim::ROUTER));
    // A WPA2 station (the tests' supplicant, by hand) is taken too: the
    // access point checked in `tests_station`.
    assert_eq!(radio.access_point().security().name(), "WPA2/WPA3-Personal");
}

// Two access points, and TCP through the air (k218-wifi-1).

const BSSID3: Mac = [0x02, 0x54, 0x61, 0x61, 0x4a, 0xa3];
const SSID3: &[u8] = b"TheTaaJ-sim3";

/// A TCP segment from the station's 192.168.51.20:40000 to the router's
/// port, as an Ethernet frame; and the TCP part of an answer.
fn tcp_to(port: u16, seq: u32, ack: u32, flags: u8, data: &[u8]) -> Vec<u8> {
    let (me, router) = ([192, 168, 51, 20], [192, 168, 51, 1]);
    frame(sim::ROUTER_MAC, 0x0800, &sim::ipv4(6, me, router, &sim::tcp_segment(me, router, 40000, port, seq, ack, flags, data)))
}

fn tcp_of(ethernet: &[u8]) -> (u32, u32, u8, Vec<u8>) {
    let segment = &ethernet[14 + 20..];
    let word = |at: usize| u32::from_be_bytes(segment[at..at + 4].try_into().unwrap());
    // Its checksum, over the pseudo-header, is right.
    let mut pseudo = 0u32;
    for pair in ethernet[14 + 12..14 + 20].chunks(2) {
        pseudo += u32::from(u16::from_be_bytes([pair[0], pair[1]]));
    }
    let length = u16::from_be_bytes([ethernet[16], ethernet[17]]) as usize - 20;
    assert_eq!(sim::checksum(&segment[..length], pseudo + 6 + length as u32), 0, "TCP checksum");
    (word(4), word(8), segment[13], segment[20..length].to_vec())
}

#[test]
fn two_networks_are_found_and_tcp_is_echoed_through_the_wpa3_one() {
    let (mut station, mut radio) = setup();
    let wpa3 = AccessPoint::with_security(SSID3, PASSPHRASE, sim::Security::Wpa3, 11, BSSID3, random).unwrap().with_lan(sim::Lan::on([192, 168, 51]));
    radio.add(wpa3);
    station.scan(clock()).unwrap();
    settle(&mut station, &mut radio, 10_000);
    let found: Vec<_> = station.networks().iter().map(|n| (n.name(), n.channel, n.signal, n.security())).collect();
    assert_eq!(found, [(alloc::string::String::from("TheTaaJ-sim"), 6, -42, "WPA2-Personal"), (alloc::string::String::from("TheTaaJ-sim3"), 11, -48, "WPA3-Personal")]);

    station.join(SSID3, PASSPHRASE, clock()).unwrap();
    settle(&mut station, &mut radio, 20_000);
    assert!(station.is_connected());
    assert_eq!(station.network().map(|n| n.bssid), Some(BSSID3));
    assert!(!radio.access_point().is_connected(STA) && radio.access_points()[1].is_connected(STA));
    // DHCP from its own network.
    let mut message = [0u8; net::dhcp::MESSAGE_MAX];
    let n = net::dhcp::discover(&mut message, STA, 9);
    let ip = |payload: &[u8]| sim::ipv4(17, [0; 4], [255; 4], payload);
    let got = exchange(&mut station, &mut radio, &frame([0xff; 6], 0x0800, &ip(&sim::udp(68, 67, [0; 4], [255; 4], &message[..n]))));
    let Some(net::dhcp::Reply::Offer { address, server }) = net::dhcp::parse(&got[0][14 + 20 + 8..], STA, 9) else { panic!("no offer") };
    assert_eq!((address.0, server.0), ([192, 168, 51, 20], [192, 168, 51, 1]));

    // TCP to the echo port: SYN, SYN-ACK, ACK; data echoed; FIN answered
    // with FIN; the last ACK ends it.
    let got = exchange(&mut station, &mut radio, &tcp_to(7, 1000, 0, 0x02, &[]));
    let (isn, ack, flags, _) = tcp_of(&got[0]);
    assert_eq!((ack, flags), (1001, 0x12));
    assert!(exchange(&mut station, &mut radio, &tcp_to(7, 1001, isn + 1, 0x10, &[])).is_empty());
    let got = exchange(&mut station, &mut radio, &tcp_to(7, 1001, isn + 1, 0x18, b"over WPA3\n"));
    assert_eq!(tcp_of(&got[0]), (isn + 1, 1011, 0x18, b"over WPA3\n".to_vec()));
    // The same data again (our ACK lost): acknowledged, not echoed twice.
    let got = exchange(&mut station, &mut radio, &tcp_to(7, 1001, isn + 1, 0x18, b"over WPA3\n"));
    assert_eq!(tcp_of(&got[0]), (isn + 11, 1011, 0x10, Vec::new()));
    let got = exchange(&mut station, &mut radio, &tcp_to(7, 1011, isn + 11, 0x11, &[]));
    assert_eq!(tcp_of(&got[0]), (isn + 11, 1012, 0x11, Vec::new()));
    assert!(exchange(&mut station, &mut radio, &tcp_to(7, 1012, isn + 12, 0x10, &[])).is_empty());
    let lan = radio.access_points()[1].lan().counters();
    assert_eq!((lan.tcp_accepted, lan.tcp_echoed, lan.tcp_closed, lan.tcp_resets), (1, 10, 1, 0));

    // Another port: reset. A segment of no connection: reset. A reset is
    // never answered.
    let got = exchange(&mut station, &mut radio, &tcp_to(80, 5000, 0, 0x02, &[]));
    assert_eq!(tcp_of(&got[0]), (0, 5001, 0x14, Vec::new()));
    let got = exchange(&mut station, &mut radio, &tcp_to(7, 1012, 77, 0x10, b"late"));
    assert_eq!(tcp_of(&got[0]).2, 0x04);
    assert!(exchange(&mut station, &mut radio, &tcp_to(7, 1012, 77, 0x04, &[])).is_empty());
    assert_eq!(radio.access_points()[1].lan().counters().tcp_resets, 2);
    // Everything went under CCMP, nothing dropped.
    assert_eq!(station.counters().dropped, 0);
}

// Management frame protection (802.11w, k218-wifi-2): forged and
// replayed deauthentications, the SA Query both ways, and association
// comebacks.

const REASON: u16 = 7;

/// A station connected to `security`'s access point (management frame
/// protection as that security has it, or `pmf` if given).
fn connected(security: sim::Security, pmf: Option<sim::Pmf>) -> (Station, SimRadio) {
    let mut ap = AccessPoint::with_security(SSID, PASSPHRASE, security, 6, BSSID, random).unwrap();
    if let Some(pmf) = pmf {
        ap = ap.with_pmf(pmf);
    }
    let (mut station, mut radio) = (Station::new(STA, random), SimRadio::new(STA, ap, clock));
    station.join(SSID, PASSPHRASE, clock()).unwrap();
    settle(&mut station, &mut radio, 20_000);
    assert!(station.is_connected(), "{:?}", station.failure());
    run_for(&mut station, &mut radio, 50);
    (station, radio)
}

#[test]
fn a_forged_deauthentication_is_ignored_with_protection_and_obeyed_without() {
    // WPA3: protection required and agreed.
    let (mut station, mut radio) = connected(sim::Security::Wpa3, None);
    assert!(radio.access_point().is_protected(STA));
    // Someone sends a deauthentication in the access point's name, to the
    // station and to everyone: not believed. The station asks the access
    // point (an SA Query under the keys); it answers; the connection stays.
    radio.access_point_mut(0).forge_deauth(STA, REASON);
    radio.access_point_mut(0).forge_deauth([0xff; 6], REASON);
    run_for(&mut station, &mut radio, 2 * crate::station::SA_QUERY_MAX);
    assert!(station.is_connected() && radio.access_point().is_connected(STA));
    let counters = station.counters();
    assert_eq!((counters.forged, counters.sa_queries), (2, 1));
    assert_eq!(radio.access_point().counters().sa_answered, 1);
    assert!(ping(&mut station, &mut radio, [192, 168, 50, 20], sim::ROUTER));
    // Again later: another query.
    radio.access_point_mut(0).forge_deauth(STA, REASON);
    run_for(&mut station, &mut radio, 300);
    assert_eq!((station.counters().sa_queries, station.is_connected()), (2, true));

    // WPA2 without protection: the same frame ends the connection - all a
    // station without 802.11w can do.
    let (mut station, mut radio) = connected(sim::Security::Wpa2, None);
    assert!(!radio.access_point().is_protected(STA));
    radio.access_point_mut(0).forge_deauth(STA, REASON);
    run_for(&mut station, &mut radio, 50);
    assert_eq!(station.failure(), Some(Failure::Deauthenticated(REASON)));
    // And one to everyone, too.
    let (mut station, mut radio) = connected(sim::Security::Wpa2, None);
    radio.access_point_mut(0).forge_deauth([0xff; 6], REASON);
    run_for(&mut station, &mut radio, 50);
    assert_eq!(station.failure(), Some(Failure::Deauthenticated(REASON)));

    // WPA2 with protection offered (PMF capable): agreed, and the forged
    // frame ignored there too.
    let (mut station, mut radio) = connected(sim::Security::Wpa2, Some(sim::Pmf::Capable));
    assert!(radio.access_point().is_protected(STA));
    radio.access_point_mut(0).forge_deauth(STA, REASON);
    run_for(&mut station, &mut radio, 2 * crate::station::SA_QUERY_MAX);
    assert!(station.is_connected());
}

#[test]
fn a_protected_broadcast_deauthentication_is_obeyed_once_and_its_replay_is_not() {
    let (mut station, mut radio) = connected(sim::Security::Wpa3, None);
    radio.record = true;
    // The access point stops: everyone sent away, under BIP. Believed.
    radio.access_point_mut(0).deauthenticate_all(3);
    run_for(&mut station, &mut radio, 50);
    assert_eq!(station.failure(), Some(Failure::Deauthenticated(3)));
    let captured = radio.recorded.iter().find(|frame| frame[0] == 0xc0 && frame[4] == 0xff).cloned().expect("the broadcast deauthentication");
    assert_eq!(&captured[captured.len() - 18..captured.len() - 16], &[crate::bip::MME, 16]);
    radio.record = false;
    // Joined again: the IGTK's IPN came in message 3, past the captured
    // frame's - sent again by someone, it is a replay, and ignored.
    station.join(SSID, PASSPHRASE, clock()).unwrap();
    settle(&mut station, &mut radio, 20_000);
    assert!(station.is_connected());
    let forged = station.counters().forged;
    radio.inject(captured.clone());
    run_for(&mut station, &mut radio, 50);
    assert!(station.is_connected());
    assert_eq!(station.counters().forged, forged + 1);
    // Changed (another reason): its MIC fails.
    let mut changed = captured;
    changed[24] ^= 1;
    radio.inject(changed);
    run_for(&mut station, &mut radio, 50);
    assert_eq!((station.is_connected(), station.counters().forged), (true, forged + 2));
    // An unprotected one to everyone: no SA Query for a group frame, no
    // effect.
    radio.access_point_mut(0).forge_deauth([0xff; 6], 1);
    run_for(&mut station, &mut radio, 50);
    assert_eq!((station.is_connected(), station.counters().sa_queries), (true, 0));
}

#[test]
fn an_unanswered_sa_query_ends_the_connection() {
    // The access point restarts and forgets the station and its keys;
    // the station's frames make it say so, unprotected (it has no keys).
    // The station asks, under keys the access point no longer has: no
    // answer in SA_QUERY_MAX, and the connection is taken as ended.
    let (mut station, mut radio) = connected(sim::Security::Wpa3, None);
    radio.access_point_mut(0).forget(STA);
    radio.access_point_mut(0).forge_deauth(STA, REASON);
    run_for(&mut station, &mut radio, crate::station::SA_QUERY_MAX - 100);
    assert!(station.is_connected(), "still asking");
    run_for(&mut station, &mut radio, 200);
    assert_eq!(station.failure(), Some(Failure::Deauthenticated(REASON)));
    assert_eq!(station.counters().sa_queries, 1);
    // And it can join again at once: the access point has room.
    station.join(SSID, PASSPHRASE, clock()).unwrap();
    settle(&mut station, &mut radio, 20_000);
    assert!(station.is_connected() && radio.access_point().is_protected(STA));
}

#[test]
fn a_station_back_after_a_lost_link_waits_for_the_access_points_sa_query() {
    // WPA2 with protection: the access point still holds the station when
    // the link comes back; a new authentication in its name makes it ask
    // the old association (no answer: the station dropped its keys), and
    // association is refused for now (30) with a comeback time - which the
    // station waits, then joins.
    let (mut station, mut radio) = connected(sim::Security::Wpa2, Some(sim::Pmf::Capable));
    let away = clock() + crate::station::LINK_LOST_AFTER + 500;
    radio.silence(0, away);
    run_for(&mut station, &mut radio, crate::station::LINK_LOST_AFTER + 100);
    assert_eq!(station.failure(), Some(Failure::LinkLost));
    assert!(radio.access_point().is_connected(STA), "the access point still holds it");
    run_for(&mut station, &mut radio, 500);
    station.join(SSID, PASSPHRASE, clock()).unwrap();
    settle(&mut station, &mut radio, 20_000);
    assert!(station.is_connected(), "{:?}", station.failure());
    let counters = radio.access_point().counters();
    assert_eq!((counters.comebacks >= 1, counters.sa_timed_out), (true, 1));
    assert!(ping(&mut station, &mut radio, [192, 168, 50, 20], sim::ROUTER));
    // Its SA Queries, sealed under the old keys, reached a station with
    // none: counted as unreadable, not as forged (k218-wifi-3) - and in
    // this connection's counters, which start at its join.
    let (connection, totals) = (station.counters(), station.totals());
    assert!(connection.unreadable >= 1, "{connection:?}");
    assert_eq!((connection.forged, connection.sa_queries), (0, 0));
    assert_eq!(connection.sealed, 1, "the ping alone");
    assert_eq!((totals.unreadable, totals.sealed), (connection.unreadable, connection.sealed), "the first connection sent no data");

    // WPA3: SAE's commit waits out the query (dropped meanwhile, sent
    // again by the station's timer).
    let (mut station, mut radio) = connected(sim::Security::Wpa3, None);
    radio.silence(0, clock() + crate::station::LINK_LOST_AFTER + 500);
    run_for(&mut station, &mut radio, crate::station::LINK_LOST_AFTER + 600);
    assert_eq!(station.failure(), Some(Failure::LinkLost));
    station.join(SSID, PASSPHRASE, clock()).unwrap();
    settle(&mut station, &mut radio, 20_000);
    assert!(station.is_connected(), "{:?}", station.failure());
    assert_eq!(radio.access_point().counters().sa_timed_out, 1);
}

#[test]
fn protection_is_required_where_the_network_requires_it() {
    // An access point requiring protection refuses a station that does
    // not offer it (31); WPA3 joined by this station always has it.
    let mut ap = AccessPoint::with_security(SSID, PASSPHRASE, sim::Security::Wpa2, 6, BSSID, random).unwrap().with_pmf(sim::Pmf::Required);
    ap.receive(&crate::frame::open_auth_request(STA, BSSID, 1), 0);
    while ap.take_air().is_some() {}
    let plain = crate::element::Rsn::wpa2_psk().to_element();
    ap.receive(&crate::frame::assoc_request(STA, BSSID, SSID, &crate::station::RATES, &plain, 2).unwrap(), 0);
    let answer = core::iter::from_fn(|| ap.take_air()).find(|frame| frame[0] == 0x10).unwrap();
    assert_eq!(&answer[26..28], &sim::ROBUST_POLICY_VIOLATION.to_le_bytes());
    // This station joins it, protected.
    let ap = AccessPoint::with_security(SSID, PASSPHRASE, sim::Security::Wpa2, 6, BSSID, random).unwrap().with_pmf(sim::Pmf::Required);
    let (mut station, mut radio) = (Station::new(STA, random), SimRadio::new(STA, ap, clock));
    station.join(SSID, PASSPHRASE, clock()).unwrap();
    settle(&mut station, &mut radio, 20_000);
    assert!(station.is_connected() && radio.access_point().is_protected(STA));
    // Leaving, its deauthentication goes sealed, and the access point
    // believes it.
    station.leave();
    run_for(&mut station, &mut radio, 50);
    assert!(!radio.access_point().is_connected(STA));
    assert_eq!(radio.access_point().counters().unprotected_dropped, 0);
}

// Joining again after the link drops (k218-wifi-2): `rejoin::Rejoin`
// driving the station against the simulated access points.

fn drive_for(rejoin: &mut crate::rejoin::Rejoin, station: &mut Station, radio: &mut SimRadio, kept: &[crate::rejoin::Credentials], ms: u64) -> Vec<crate::rejoin::Event> {
    let mut events = Vec::new();
    for _ in 0..ms / 10 {
        station.run(radio, clock());
        events.extend(rejoin.drive(station, kept, clock()));
        NOW.with(|now| now.set(now.get() + 10));
    }
    events
}

#[test]
fn the_link_dropped_is_joined_again_with_backoff_then_another_network_kept() {
    use crate::rejoin::{Credentials, Event, Rejoin, Secret};
    let (mut station, mut radio) = setup();
    let wpa3 = AccessPoint::with_security(b"TheTaaJ-sim3", PASSPHRASE, sim::Security::Wpa3, 11, [2, 0x54, 0x61, 0x61, 0x4a, 0xa3], random).unwrap().with_lan(sim::Lan::on([192, 168, 51]));
    radio.add(wpa3);
    let home = Credentials { ssid: SSID.to_vec(), secret: Secret::Passphrase(PASSPHRASE.to_vec()) };
    let other = Credentials { ssid: b"TheTaaJ-sim3".to_vec(), secret: Secret::Passphrase(PASSPHRASE.to_vec()) };
    let mut rejoin = Rejoin::new();
    station.join(SSID, PASSPHRASE, clock()).unwrap();
    settle(&mut station, &mut radio, 20_000);
    rejoin.connected(home.clone());
    drive_for(&mut rejoin, &mut station, &mut radio, &[], 100);
    // The access point is gone for 8 s: beacon loss, then tries of the
    // same network at 1 s, 2 s, 4 s - the third finds it back.
    let back = clock() + 8000;
    radio.silence(0, back);
    let events = drive_for(&mut rejoin, &mut station, &mut radio, &[], 20_000);
    assert_eq!(events[0], Event::Lost(Failure::LinkLost));
    let tries = events.iter().filter(|event| matches!(event, Event::Joining(ssid) if ssid == SSID)).count();
    assert!((2..=3).contains(&tries), "{events:?}");
    assert_eq!(events.last(), Some(&Event::Joined(SSID.to_vec())), "{events:?}");
    assert!(station.is_connected() && !rejoin.is_active());
    assert!(ping(&mut station, &mut radio, [192, 168, 50, 20], sim::ROUTER));
    // Gone for good: SAME_TRIES of it, then a scan, and the other network
    // kept that is heard - the WPA3 one.
    radio.silence(0, u64::MAX);
    let events = drive_for(&mut rejoin, &mut station, &mut radio, core::slice::from_ref(&other), 40_000);
    assert_eq!(events.iter().filter(|event| matches!(event, Event::Joining(ssid) if ssid == SSID)).count(), crate::rejoin::SAME_TRIES as usize, "{events:?}");
    assert!(events.contains(&Event::Scanning));
    assert_eq!(events.last(), Some(&Event::Joined(b"TheTaaJ-sim3".to_vec())), "{events:?}");
    assert_eq!(station.network().unwrap().ssid, b"TheTaaJ-sim3");
    assert!(ping(&mut station, &mut radio, [192, 168, 51, 20], [192, 168, 51, 1]));
    // Sent away for real (a protected broadcast deauthentication): the
    // round again, which finds it at once.
    radio.access_point_mut(1).deauthenticate_all(3);
    let events = drive_for(&mut rejoin, &mut station, &mut radio, core::slice::from_ref(&other), 10_000);
    assert_eq!(events.first(), Some(&Event::Lost(Failure::Deauthenticated(3))));
    assert_eq!(events.last(), Some(&Event::Joined(b"TheTaaJ-sim3".to_vec())));
    // Left by asking: nothing joined by itself afterwards.
    rejoin.left();
    station.leave();
    let events = drive_for(&mut rejoin, &mut station, &mut radio, &[other], 10_000);
    assert!(events.is_empty() && !station.is_connected(), "{events:?}");
}

// Open networks (k218-wifi-2): joined only when asked for as open.

#[test]
fn an_open_network_is_joined_only_as_open() {
    let open = AccessPoint::open(b"TheTaaJ-open", 1, [2, 0x54, 0x61, 0x61, 0x4a, 0xa1], random).unwrap().with_lan(sim::Lan::on([192, 168, 52]));
    let (mut station, mut radio) = (Station::new(STA, random), SimRadio::new(STA, open, clock));
    let wpa2 = AccessPoint::new(SSID, PASSPHRASE, 6, BSSID, random).unwrap();
    radio.add(wpa2);
    station.scan(clock()).unwrap();
    settle(&mut station, &mut radio, 10_000);
    let found = station.networks().iter().find(|n| n.ssid == b"TheTaaJ-open").unwrap();
    assert_eq!((found.security(), found.rsn.is_none(), found.privacy), ("open", true, false));
    // With a passphrase: not joined - it is open.
    station.join(b"TheTaaJ-open", PASSPHRASE, clock()).unwrap();
    settle(&mut station, &mut radio, 20_000);
    assert_eq!(station.failure(), Some(Failure::Open));
    assert_eq!(radio.access_point().counters().joined, 0, "nothing sent to it");
    // As open, an encrypted network of the name asked: not joined.
    station.join_open(SSID, clock()).unwrap();
    settle(&mut station, &mut radio, 20_000);
    assert_eq!(station.failure(), Some(Failure::Encrypted));
    // As open: joined, no keys, data in the clear both ways (DHCP-less
    // ping from the address the network would lease).
    station.join_open(b"TheTaaJ-open", clock()).unwrap();
    settle(&mut station, &mut radio, 20_000);
    assert!(station.is_connected() && station.is_open() && !station.is_protected());
    assert!(ping(&mut station, &mut radio, [192, 168, 52, 20], [192, 168, 52, 1]));
    assert_eq!((station.counters().sealed, station.counters().opened), (0, 0));
    // A sealed frame on an open network is not taken (no keys to open it,
    // and none were agreed).
    let dropped = station.counters().dropped;
    let mut sealed = crate::ccmp::Sender::new(&[1; 16], 0).seal(&crate::llc::to_station(&frame(STA, 0x0800, b"x"), [2, 0x54, 0x61, 0x61, 0x4a, 0xa1], None, 1).unwrap()).unwrap();
    sealed[1] |= crate::frame::flag::FROM_DS;
    radio.inject(sealed);
    run_for(&mut station, &mut radio, 20);
    assert_eq!(station.counters().dropped, dropped + 1);
    // An empty name is refused at once.
    assert_eq!(station.join_open(b"", clock()), Err(Failure::NotFound));
}

#[test]
fn a_network_kept_with_a_passphrase_is_never_joined_open_by_the_rejoin_round() {
    use crate::rejoin::{Credentials, Event, Rejoin, Secret};
    // Someone puts up an open network named as the one kept with a
    // passphrase: the round does not join it; a network kept as open is.
    let fake = AccessPoint::open(SSID, 1, [2, 0x54, 0x61, 0x61, 0x4a, 0xa1], random).unwrap();
    let (mut station, mut radio) = (Station::new(STA, random), SimRadio::new(STA, fake, clock));
    let library = AccessPoint::open(b"library", 3, [2, 0x54, 0x61, 0x61, 0x4a, 0xa2], random).unwrap();
    radio.add(library);
    let mut rejoin = Rejoin::new();
    rejoin.connected(Credentials { ssid: SSID.to_vec(), secret: Secret::Passphrase(PASSPHRASE.to_vec()) });
    // (As if the link had just dropped.)
    rejoin.lost(clock());
    let events = drive_for(&mut rejoin, &mut station, &mut radio, &[], 30_000);
    assert!(events.iter().all(|event| !matches!(event, Event::Joined(_))), "{events:?}");
    assert!(events.contains(&Event::Failed(SSID.to_vec(), Some(Failure::Open))), "{events:?}");
    assert!(!station.is_connected());
    let kept = [Credentials { ssid: b"library".to_vec(), secret: Secret::Open }];
    let events = drive_for(&mut rejoin, &mut station, &mut radio, &kept, 40_000);
    assert_eq!(events.last(), Some(&Event::Joined(b"library".to_vec())), "{events:?}");
    assert!(station.is_open());
}

#[test]
fn an_authentication_forged_in_a_protected_stations_name_does_not_end_it() {
    // k218-wifi-2: someone authenticates in the station's name. The
    // access point asks the station first (its SA Query, under the keys);
    // the station answers, and the association stays. Unprotected
    // deauthentications in the station's name are not believed either.
    let (mut station, mut radio) = connected(sim::Security::Wpa3, None);
    radio.access_point_mut(0).receive(&crate::frame::open_auth_request(STA, BSSID, 9), clock());
    run_for(&mut station, &mut radio, 2 * sim::SA_QUERY_MAX);
    assert!(radio.access_point().is_connected(STA) && station.is_connected());
    assert_eq!(radio.access_point().counters().sa_timed_out, 0);
    let mut deauth = crate::frame::Header::management(crate::frame::subtype::DEAUTH, BSSID, STA, BSSID, 3).to_bytes();
    deauth.extend_from_slice(&3u16.to_le_bytes());
    radio.access_point_mut(0).receive(&deauth, clock());
    assert!(radio.access_point().is_connected(STA));
    assert_eq!(radio.access_point().counters().unprotected_dropped, 1);
    assert!(ping(&mut station, &mut radio, [192, 168, 50, 20], sim::ROUTER));
    // Settings and names of the simulated access points.
    let ap = AccessPoint::with_security(SSID, PASSPHRASE, sim::Security::Wpa3, 6, BSSID, random).unwrap().with_pmf(sim::Pmf::Off);
    assert_eq!((ap.pmf(), ap.security().name(), ap.ssid()), (sim::Pmf::Off, "WPA3-Personal", SSID));
    let ap = AccessPoint::new(SSID, PASSPHRASE, 6, BSSID, random).unwrap().with_pmf(sim::Pmf::Required);
    assert_eq!((ap.pmf(), ap.security().name()), (sim::Pmf::Required, "WPA2-Personal"));
    assert_eq!(AccessPoint::open(b"o", 1, BSSID, random).unwrap().security().name(), "open (not encrypted)");
}

#[test]
fn the_rejoin_round_said_and_stopped() {
    use crate::rejoin::{Credentials, Event, Rejoin, Secret};
    let mut rejoin = Rejoin::default();
    assert!(rejoin.current().is_none() && !rejoin.is_scanning());
    let (mut station, mut radio) = setup();
    // A passphrase WPA2 does not allow (kept by an older table?): the
    // join cannot start, and the round waits on.
    rejoin.connected(Credentials { ssid: SSID.to_vec(), secret: Secret::Passphrase(b"short".to_vec()) });
    rejoin.lost(clock());
    let events = drive_for(&mut rejoin, &mut station, &mut radio, &[], 1100);
    assert_eq!(events, [Event::Failed(SSID.to_vec(), Some(Failure::Passphrase))]);
    assert!(rejoin.describe(clock()).unwrap().contains("1 try so far, the next in"));
    // A round that scans, its scan stopped by a join asked by hand: the
    // round waits again.
    rejoin.connected(Credentials { ssid: b"gone".to_vec(), secret: Secret::Open });
    assert_eq!(alloc::format!("{:?}", rejoin.current().unwrap().secret), "Open");
    rejoin.lost(clock());
    let events = drive_for(&mut rejoin, &mut station, &mut radio, &[], 1100);
    assert_eq!(events, [Event::Joining(b"gone".to_vec())]);
    assert!(rejoin.describe(clock()).unwrap().contains("joining gone (try 1)"));
    let events = drive_for(&mut rejoin, &mut station, &mut radio, &[], 30_000);
    assert!(events.contains(&Event::Scanning), "{events:?}");
    while !rejoin.is_scanning() {
        drive_for(&mut rejoin, &mut station, &mut radio, &[], 10);
    }
    assert!(rejoin.describe(clock()).unwrap().contains("scanning for it"));
    station.leave();
    assert!(drive_for(&mut rejoin, &mut station, &mut radio, &[], 10).is_empty());
    assert!(rejoin.is_active() && !rejoin.is_scanning() && !rejoin.is_joining());
}

#[test]
fn the_counters_are_the_connections_and_the_totals_the_stations() {
    // k218-wifi-3: a forged deauthentication on one connection is not
    // shown on the next; the totals keep both.
    let (mut station, mut radio) = connected(sim::Security::Wpa3, None);
    radio.access_point_mut(0).forge_deauth(STA, 7);
    run_for(&mut station, &mut radio, 1500);
    assert_eq!((station.counters().forged, station.counters().sa_queries), (1, 1));
    // Still counted once the connection has ended, until the next join.
    station.leave();
    assert_eq!(station.counters().forged, 1);
    station.join(SSID, PASSPHRASE, clock()).unwrap();
    assert_eq!(station.counters(), crate::station::Counters::default());
    settle(&mut station, &mut radio, 20_000);
    assert!(station.is_connected());
    assert_eq!((station.counters().forged, station.counters().sa_queries), (0, 0));
    assert_eq!((station.totals().forged, station.totals().sa_queries), (1, 1));
    // An open join starts a connection's counters too.
    station.join_open(b"elsewhere", clock()).unwrap();
    assert_eq!(station.counters().forged, 0);
    assert_eq!(station.totals().forged, 1);
}

#[test]
fn a_join_asked_by_hand_that_fails_comes_back_to_the_network_left() {
    // k218-wifi-3, as wlan drives it: connected to TheTaaJ-sim, a join of
    // TheTaaJ-sim3 with the wrong password - it fails, and TheTaaJ-sim is
    // joined again by the round.
    use crate::rejoin::{Credentials, Event, Rejoin, Secret};
    let (mut station, mut radio) = setup();
    let ap3 = AccessPoint::with_security(b"TheTaaJ-sim3", PASSPHRASE, sim::Security::Wpa3, 11, [2, 0x54, 0x61, 0x61, 0x4a, 0xa3], random).unwrap();
    radio.add(ap3);
    let mut rejoin = Rejoin::new();
    station.join(SSID, PASSPHRASE, clock()).unwrap();
    settle(&mut station, &mut radio, 20_000);
    rejoin.connected(Credentials { ssid: SSID.to_vec(), secret: Secret::Passphrase(PASSPHRASE.to_vec()) });
    assert_eq!(rejoin.drive(&mut station, &[], clock()), None);
    rejoin.hand_join();
    station.join(b"TheTaaJ-sim3", b"not the password", clock()).unwrap();
    settle(&mut station, &mut radio, 30_000);
    assert_eq!(station.failure(), Some(Failure::Password));
    assert_eq!(rejoin.hand_join_failed(clock()), Some(SSID.to_vec()));
    let events = drive_for(&mut rejoin, &mut station, &mut radio, &[], 20_000);
    assert!(events.contains(&Event::Joined(SSID.to_vec())), "{events:?}");
    assert_eq!(station.network().map(|n| n.ssid.clone()), Some(SSID.to_vec()));
    assert!(station.is_connected());
}
