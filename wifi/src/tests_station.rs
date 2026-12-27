//! The station's refusals and errors, and the simulated access point's
//! and network's (k218-sim-1): what `tests_sim` does not reach by
//! joining the way a user does. Each frame from the access point is
//! made here by hand (or by `ap::Authenticator`, written from the
//! standard), so every state can be given what it should not get: a
//! refusal, silence, a frame from someone else, a deauthentication in
//! the middle, a downgraded message 3. Each test then checks the phase,
//! the failure, and what was sent.

use crate::ap::{self, Authenticator};
use crate::ccmp::{Receiver, Sender};
use crate::element::{self, Rsn, AKM_PSK, AKM_PSK_SHA256, AKM_SAE, CIPHER_CCMP, CIPHER_TKIP};
use crate::frame::{self, flag, subtype, Header, Kind};
use crate::handshake::{self, GroupKey, Supplicant};
use crate::keys::{self, Akm};
use crate::sim::{self, AccessPoint, Lan, LanCounters, SimRadio};
use crate::station::{Failure, Network, Out, Phase, Radio, Rx, Station, ANSWER_WAIT, CHANNELS, DWELL, HANDSHAKE_WAIT, NETWORKS_MAX, RATES, TRIES};
use crate::{eapol, llc, Error, Mac};
use alloc::vec::Vec;

const STA: Mac = [0x02, 0x54, 0x61, 0x61, 0x4a, 0x01];
const BSSID: Mac = [0x02, 0x54, 0x61, 0x61, 0x4a, 0xa0];
/// Another access point, or someone pretending.
const OTHER: Mac = [0x02, 0x54, 0x61, 0x61, 0x4a, 0xb0];
const SSID: &[u8] = b"TheTaaJ-sim";
const PASSPHRASE: &[u8] = b"correct horse battery";
const RX: Rx = Rx { channel: 6, signal: -50 };

fn nonces() -> [u8; 32] {
    [0x5e; 32]
}

fn clock() -> u64 {
    0
}

fn wpa2() -> Vec<u8> {
    Rsn::wpa2_psk().to_element()
}

/// A beacon from `bssid` for `ssid` on channel 6; with the whole RSN
/// element `rsn` (and Privacy) if given.
fn beacon(bssid: Mac, ssid: &[u8], rsn: Option<&[u8]>) -> Vec<u8> {
    let mut out = Header::management(subtype::BEACON, [0xff; 6], bssid, bssid, 1).to_bytes();
    out.extend_from_slice(&0u64.to_le_bytes());
    out.extend_from_slice(&100u16.to_le_bytes());
    let privacy = if rsn.is_some() { frame::CAPABILITY_PRIVACY } else { 0 };
    out.extend_from_slice(&(frame::CAPABILITY_ESS | privacy).to_le_bytes());
    element::push(&mut out, element::SSID, ssid).unwrap();
    element::push(&mut out, element::DS_PARAMETERS, &[6]).unwrap();
    out.extend_from_slice(rsn.unwrap_or(&[]));
    out
}

/// A management frame from `from` to the station, in `from`'s network.
fn management(kind: u8, from: Mac, body: &[u8]) -> Vec<u8> {
    [Header::management(kind, STA, from, from, 7).to_bytes(), body.to_vec()].concat()
}

fn auth_answer(from: Mac, algorithm: u16, sequence: u16, status: u16) -> Vec<u8> {
    management(subtype::AUTH, from, &[algorithm.to_le_bytes(), sequence.to_le_bytes(), status.to_le_bytes()].concat())
}

fn assoc_answer(status: u16) -> Vec<u8> {
    let capability = frame::CAPABILITY_ESS | frame::CAPABILITY_PRIVACY;
    management(subtype::ASSOC_RESPONSE, BSSID, &[capability.to_le_bytes(), status.to_le_bytes(), 0xc001u16.to_le_bytes()].concat())
}

fn deauth(from: Mac, reason: u16) -> Vec<u8> {
    management(subtype::DEAUTH, from, &reason.to_le_bytes())
}

/// The frames the station has to send, its tunes left out.
fn sent(station: &mut Station) -> Vec<Vec<u8>> {
    let mut frames = Vec::new();
    while let Some(out) = station.take_out() {
        if let Out::Send(frame) = out {
            frames.push(frame);
        }
    }
    frames
}

/// A management frame's subtype and receiver, and its body.
fn read(frame: &[u8]) -> (u8, Mac, Vec<u8>) {
    let header = Header::parse(frame).unwrap();
    assert_eq!(header.control.kind(), Kind::Management);
    (header.control.subtype(), header.addr1, frame[header.length..].to_vec())
}

/// The scan of a join or scan run to its end, `beacons` heard on its
/// first channel: the time it ended.
fn scan_hearing(station: &mut Station, beacons: &[Vec<u8>], mut now: u64) -> u64 {
    for beacon in beacons {
        station.receive(beacon, RX, now);
    }
    for _ in CHANNELS {
        now += DWELL;
        station.poll(now);
    }
    now
}

/// A station joining SSID, whose beacon has `rsn`, just past its scan:
/// its first authentication request sent (and taken), and the time.
fn authenticating(rsn: &[u8]) -> (Station, u64) {
    let mut station = Station::new(STA, nonces);
    station.join(SSID, PASSPHRASE, 0).unwrap();
    let now = scan_hearing(&mut station, &[beacon(BSSID, SSID, Some(rsn))], 0);
    assert!(matches!(station.phase(), Phase::Authenticating { tries: 1, .. }));
    let frames = sent(&mut station);
    assert_eq!(read(frames.last().unwrap()).0, subtype::AUTH);
    (station, now)
}

/// The same, authenticated: its association request sent (and taken).
fn associating(rsn: &[u8]) -> (Station, u64) {
    let (mut station, now) = authenticating(rsn);
    station.receive(&auth_answer(BSSID, frame::AUTH_OPEN, 2, 0), RX, now);
    assert!(matches!(station.phase(), Phase::Associating { tries: 1, .. }));
    let frames = sent(&mut station);
    assert_eq!(frames.len(), 1);
    let (kind, to, body) = read(&frames[0]);
    assert_eq!((kind, to), (subtype::ASSOC_REQUEST, BSSID));
    // The RSN element it chose, last.
    assert!(body.ends_with(rsn));
    (station, now)
}

/// An EAPOL frame from the access point to the station, as a data
/// frame in the clear.
fn eapol_frame(body: &[u8]) -> Vec<u8> {
    let ethernet = [&STA[..], &BSSID, &eapol::ETHERTYPE.to_be_bytes(), body].concat();
    llc::to_station(&ethernet, BSSID, None, 3).unwrap()
}

/// The EAPOL bodies among the frames the station sent; sealed ones
/// opened with `rx` (none: a sealed frame fails the test).
fn eapol_sent(station: &mut Station, rx: Option<&mut Receiver>) -> Vec<Vec<u8>> {
    let mut rx = rx;
    let mut out = Vec::new();
    for frame in sent(station) {
        let header = Header::parse(&frame).unwrap();
        assert_eq!(header.control.kind(), Kind::Data);
        let plain = if header.control.has(flag::PROTECTED) { rx.as_mut().expect("a key to open it").open(&frame).unwrap().0 } else { frame };
        let header = Header::parse(&plain).unwrap();
        let ethernet = llc::to_ethernet(&header, &plain[header.length..]).unwrap();
        if u16::from_be_bytes([ethernet[12], ethernet[13]]) == eapol::ETHERTYPE {
            out.push(ethernet[llc::ETHERNET_HEADER..].to_vec());
        }
    }
    out
}

/// A station that finished the 4-way handshake with an authenticator
/// held here (the beacon's element `wpa2`): the station, the
/// authenticator, the pairwise key, and the time.
fn connected() -> (Station, Authenticator, [u8; 16], u64) {
    let rsn = wpa2();
    let (mut station, now) = associating(&rsn);
    station.receive(&assoc_answer(0), RX, now);
    let pmk = keys::psk(PASSPHRASE, SSID).unwrap();
    let group = GroupKey { key: alloc::vec![0x11; 16], id: 1, rsc: 0, igtk: None, bigtk: None };
    let mut ap = Authenticator::new(Akm::Psk, pmk, BSSID, STA, &rsn, &rsn, [0x77; 32], &group);
    station.receive(&eapol_frame(&ap.message1().unwrap()), RX, now);
    let message2 = eapol_sent(&mut station, None);
    let Ok(ap::Step::Send(message3)) = ap.receive(&message2[0]) else { panic!("message 2 refused") };
    station.receive(&eapol_frame(&message3), RX, now);
    assert_eq!((station.phase(), station.failure()), (Phase::Connected, None));
    // Message 4 in the clear: the access point has no keys yet.
    let message4 = eapol_sent(&mut station, None);
    let Ok(ap::Step::Install(tk)) = ap.receive(&message4[0]) else { panic!("message 4 refused") };
    (station, ap, tk, now)
}

/// An Ethernet frame from `from` on the network to the station, as the
/// access point sends it (in the clear).
fn from_network(to: Mac, from: Mac, payload: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let ethernet = [&to[..], &from, &[0x08, 0x00], payload].concat();
    let frame = llc::to_station(&ethernet, BSSID, None, 5).unwrap();
    (ethernet, frame)
}

#[test]
fn security_names_and_failures_in_words() {
    let network = |rsn: Option<Vec<u8>>, privacy| Network { bssid: BSSID, ssid: b"caf\xc3\xa9\n".to_vec(), channel: 6, signal: -50, rsn, privacy, h2e: false, beacon_protection: false, mde: None };
    let with = |akm: &[[u8; 4]]| Some(Rsn { akm: akm.to_vec(), ..Rsn::wpa2_psk() }.to_element());
    assert_eq!(network(with(&[AKM_SAE, AKM_PSK]), true).security(), "WPA2/WPA3-Personal");
    assert_eq!(network(with(&[AKM_SAE]), true).security(), "WPA3-Personal");
    assert_eq!(network(with(&[AKM_PSK_SHA256]), true).security(), "WPA2-Personal");
    assert_eq!(network(with(&[[0x00, 0x0f, 0xac, 1]]), true).security(), "WPA2-Enterprise");
    assert_eq!(network(None, true).security(), "WEP or WPA");
    assert_eq!(network(None, false).security(), "open");
    // An RSN element that cannot be read (version 2) says nothing of
    // the network's security: only its Privacy bit is left.
    assert_eq!(network(Some(alloc::vec![element::RSN, 2, 2, 0]), true).security(), "WEP or WPA");
    // Anything but printable ASCII shown as '?', so a name cannot move
    // the terminal's cursor.
    assert_eq!(network(None, false).name(), "caf???");

    // Each failure says what happened, with its code.
    for (failure, says) in [
        (Failure::NotFound, "no network"),
        (Failure::Passphrase, "8 to 63"),
        (Failure::AuthRefused(17), "authentication (status 17)"),
        (Failure::AssocRefused(72), "association (status 72)"),
        (Failure::NoAnswer, "did not answer"),
        (Failure::Handshake, "passphrase is probably wrong"),
        (Failure::Password, "SAE's exchange failed: the password is probably wrong"),
        (Failure::Deauthenticated(7), "(reason 7)"),
        (Failure::Downgrade, "other security"),
        (Failure::Open, "open - not encrypted"),
        (Failure::Encrypted, "a passphrase is needed"),
        (Failure::LinkLost, "not heard for 2 s"),
        (Failure::NotSupported, "Enterprise with EAP-TLS"),
        (Failure::NotPinned, "its CA certificate, its server's name"),
        (Failure::Enterprise, "not a passphrase"),
        (Failure::NotEnterprise, "not an Enterprise"),
        (Failure::Eap(crate::eap::Why::ServerCa), "CA pinned"),
    ] {
        assert!(failure.describe().contains(says), "{failure:?}: {}", failure.describe());
    }
}

#[test]
fn a_scan_visits_every_channel_and_is_not_started_twice() {
    let mut station = Station::new(STA, nonces);
    assert_eq!(station.address(), STA);
    station.scan(0).unwrap();
    // Already scanning: refused, and the scan goes on where it was.
    assert_eq!(station.scan(5), Err(Error::Unexpected));
    assert_eq!(station.phase(), Phase::Scanning { channel: 1, until: DWELL });
    scan_hearing(&mut station, &[], 0);
    assert!(station.scanned() && station.networks().is_empty());
    assert_eq!(station.phase(), Phase::Idle);
    // A tune and a probe on each channel, 1 to 13, in order.
    let mut tunes = Vec::new();
    let mut probes = 0;
    while let Some(out) = station.take_out() {
        match out {
            Out::Tune(channel) => tunes.push(channel),
            Out::Send(frame) => {
                assert_eq!(read(&frame).0, subtype::PROBE_REQUEST);
                probes += 1;
            }
        }
    }
    assert_eq!((tunes, probes), (CHANNELS.collect::<Vec<_>>(), CHANNELS.count()));
}

#[test]
fn a_scan_skips_hidden_and_broken_beacons_and_keeps_at_most_32() {
    let mut station = Station::new(STA, nonces);
    station.scan(0).unwrap();
    // Hidden networks (no name, or a name of zeros), and a beacon cut
    // short, are not listed.
    station.receive(&beacon(OTHER, b"", None), RX, 0);
    station.receive(&beacon(OTHER, &[0; 8], None), RX, 0);
    let whole = beacon(OTHER, b"cut", None);
    station.receive(&whole[..24 + 6], RX, 0);
    // More networks than are kept, each a little stronger.
    for n in 0..NETWORKS_MAX as u8 + 8 {
        station.receive(&beacon([2, 0, 0, 0, 1, n], &[b'a' + n % 26, n], None), Rx { channel: 6, signal: -90 + n as i8 }, 0);
    }
    scan_hearing(&mut station, &[], 0);
    let found = station.networks();
    assert_eq!(found.len(), NETWORKS_MAX);
    // The first 32 heard, strongest first.
    assert_eq!((found[0].bssid, found[0].signal), ([2, 0, 0, 0, 1, 31], -59));
    assert!(found.windows(2).all(|pair| pair[0].signal >= pair[1].signal));
    assert!(found.iter().all(|network| network.security() == "open" && !network.ssid.is_empty()));
    // A beacon after the scan changes nothing.
    station.receive(&beacon(OTHER, b"late", None), RX, 0);
    assert_eq!(station.networks().len(), NETWORKS_MAX);
}

#[test]
fn networks_it_cannot_join_are_refused_after_the_scan() {
    // (WPA3-Personal is joined since k218-wifi-1; Enterprise since
    // k218-eap-1, but not with a passphrase.)
    let enterprise = Rsn { akm: alloc::vec![[0x00, 0x0f, 0xac, 1]], ..Rsn::wpa2_psk() }.to_element();
    let tkip = Rsn { pairwise: alloc::vec![CIPHER_TKIP], ..Rsn::wpa2_psk() }.to_element();
    for rsn in [None, Some(&enterprise[..]), Some(&tkip[..])] {
        let mut station = Station::new(STA, nonces);
        station.join(SSID, PASSPHRASE, 0).unwrap();
        scan_hearing(&mut station, &[beacon(BSSID, SSID, rsn)], 0);
        // (An open network, asked for with a passphrase: k218-wifi-2.)
        let why = match rsn {
            None => Failure::Open,
            Some(rsn) if rsn == &enterprise[..] => Failure::Enterprise,
            Some(_) => Failure::NotSupported,
        };
        assert_eq!((station.phase(), station.failure()), (Phase::Idle, Some(why)), "{rsn:?}");
        // Nothing sent to it: only the scan's probes.
        assert!(sent(&mut station).iter().all(|frame| read(frame).0 == subtype::PROBE_REQUEST));
        assert!(station.network().is_none());
    }
}

#[test]
fn authentication_refused_or_unanswered() {
    // Refused (17: too many stations), after frames it must ignore.
    let (mut station, now) = authenticating(&wpa2());
    let still = station.phase();
    for ignored in [
        // From another access point.
        auth_answer(OTHER, frame::AUTH_OPEN, 2, 0),
        // To another station.
        [Header::management(subtype::AUTH, OTHER, BSSID, BSSID, 1).to_bytes(), alloc::vec![0, 0, 2, 0, 0, 0]].concat(),
        // SAE's, or not the answer (sequence 4), or cut short.
        auth_answer(BSSID, 3, 2, 0),
        auth_answer(BSSID, frame::AUTH_OPEN, 4, 0),
        management(subtype::AUTH, BSSID, &[0, 0, 2]),
        // An association answer before authentication.
        assoc_answer(0),
    ] {
        station.receive(&ignored, RX, now);
        assert_eq!(station.phase(), still);
    }
    assert!(sent(&mut station).is_empty());
    station.receive(&auth_answer(BSSID, frame::AUTH_OPEN, 2, 17), RX, now);
    assert_eq!((station.phase(), station.failure()), (Phase::Idle, Some(Failure::AuthRefused(17))));
    assert!(station.network().is_none() && sent(&mut station).is_empty(), "no association asked for");

    // No answer: sent again on each timeout, TRIES in all, then given up.
    let (mut station, mut now) = authenticating(&wpa2());
    station.poll(now + ANSWER_WAIT - 1);
    assert!(sent(&mut station).is_empty(), "not before its time");
    for tries in 2..=TRIES {
        now += ANSWER_WAIT;
        station.poll(now);
        assert_eq!(station.phase(), Phase::Authenticating { tries, until: now + ANSWER_WAIT });
        let frames = sent(&mut station);
        assert_eq!(frames.len(), 1);
        assert_eq!((read(&frames[0]).0, read(&frames[0]).1), (subtype::AUTH, BSSID));
    }
    station.poll(now + ANSWER_WAIT);
    assert_eq!((station.phase(), station.failure()), (Phase::Idle, Some(Failure::NoAnswer)));
    assert!(sent(&mut station).is_empty());
}

#[test]
fn association_refused_unanswered_or_ended_by_the_access_point() {
    // Refused: 72, an RSN element it does not take.
    let (mut station, now) = associating(&wpa2());
    station.receive(&management(subtype::ASSOC_RESPONSE, BSSID, &[0x11, 0]), RX, now);
    assert!(matches!(station.phase(), Phase::Associating { .. }), "an answer cut short is ignored");
    // An EAPOL frame before the association's answer: ignored, nothing
    // sent, nothing counted.
    station.receive(&eapol_frame(&[2, 3, 0, 0]), RX, now);
    assert!(matches!(station.phase(), Phase::Associating { .. }));
    assert_eq!((sent(&mut station).len(), station.counters().dropped), (0, 0));
    station.receive(&assoc_answer(72), RX, now);
    assert_eq!((station.phase(), station.failure()), (Phase::Idle, Some(Failure::AssocRefused(72))));

    // No answer: asked again, then given up.
    let (mut station, mut now) = associating(&wpa2());
    for tries in 2..=TRIES {
        now += ANSWER_WAIT;
        station.poll(now);
        assert_eq!(station.phase(), Phase::Associating { tries, until: now + ANSWER_WAIT });
        let frames = sent(&mut station);
        assert_eq!((frames.len(), read(&frames[0]).0), (1, subtype::ASSOC_REQUEST));
    }
    station.poll(now + ANSWER_WAIT);
    assert_eq!((station.phase(), station.failure()), (Phase::Idle, Some(Failure::NoAnswer)));

    // A deauthentication instead of an answer (reason 6: the access
    // point has no authentication for it - what the simulated one says).
    let (mut station, now) = associating(&wpa2());
    station.receive(&deauth(OTHER, 6), RX, now);
    assert!(matches!(station.phase(), Phase::Associating { .. }), "not from its access point");
    station.receive(&deauth(BSSID, 6), RX, now);
    assert_eq!((station.phase(), station.failure()), (Phase::Idle, Some(Failure::Deauthenticated(6))));
}

#[test]
fn the_handshake_times_out_drops_bad_frames_and_is_ended_by_a_deauthentication() {
    let (mut station, now) = associating(&wpa2());
    station.receive(&assoc_answer(0), RX, now);
    assert_eq!(station.phase(), Phase::Handshake { until: now + HANDSHAKE_WAIT });
    // An EAPOL frame that is not a key frame: dropped and counted, the
    // handshake still waiting.
    station.receive(&eapol_frame(&[2, 3, 0, 4, 1, 2, 3, 4]), RX, now);
    assert_eq!((station.counters().dropped, station.phase()), (1, Phase::Handshake { until: now + HANDSHAKE_WAIT }));
    assert!(sent(&mut station).is_empty());
    // No message 1 in time: failed.
    station.poll(now + HANDSHAKE_WAIT - 1);
    assert!(matches!(station.phase(), Phase::Handshake { .. }));
    station.poll(now + HANDSHAKE_WAIT);
    assert_eq!((station.phase(), station.failure()), (Phase::Idle, Some(Failure::Handshake)));

    // A deauthentication in the middle (an access point giving up on
    // message 2, reason 15): the handshake failed.
    let (mut station, now) = associating(&wpa2());
    station.receive(&assoc_answer(0), RX, now);
    station.receive(&management(subtype::DISASSOC, BSSID, &15u16.to_le_bytes()), RX, now);
    assert_eq!((station.phase(), station.failure()), (Phase::Idle, Some(Failure::Handshake)));
}

#[test]
fn a_message_3_with_other_security_than_the_beacon_leaves_at_once() {
    // The beacon offers CCMP only; message 3 says TKIP or CCMP - someone
    // in between, who would have the station choose the weaker cipher.
    let rsn = wpa2();
    let (mut station, now) = associating(&rsn);
    station.receive(&assoc_answer(0), RX, now);
    let downgraded = Rsn { pairwise: alloc::vec![CIPHER_TKIP, CIPHER_CCMP], ..Rsn::wpa2_psk() }.to_element();
    let group = GroupKey { key: alloc::vec![0x11; 16], id: 1, rsc: 0, igtk: None, bigtk: None };
    let mut ap = Authenticator::new(Akm::Psk, keys::psk(PASSPHRASE, SSID).unwrap(), BSSID, STA, &downgraded, &rsn, [0x77; 32], &group);
    station.receive(&eapol_frame(&ap.message1().unwrap()), RX, now);
    let message2 = eapol_sent(&mut station, None);
    let Ok(ap::Step::Send(message3)) = ap.receive(&message2[0]) else { panic!("message 2 refused") };
    station.receive(&eapol_frame(&message3), RX, now);
    assert_eq!((station.phase(), station.failure()), (Phase::Idle, Some(Failure::Downgrade)));
    // Left: a deauthentication (3, leaving), no message 4, no keys.
    let frames = sent(&mut station);
    assert_eq!(frames.len(), 1);
    assert_eq!(read(&frames[0]), (subtype::DEAUTH, BSSID, 3u16.to_le_bytes().to_vec()));
    assert!(station.network().is_none());
    assert_eq!(station.send_ethernet(&[&BSSID[..], &STA, &[0x08, 0], &[0; 46]].concat()), Err(Error::Unexpected));
}

#[test]
fn a_new_group_key_is_taken_under_the_pairwise_key() {
    let (mut station, mut ap, tk, now) = connected();
    let (mut to_station, mut from_station) = (Sender::new(&tk, 0), Receiver::new(&tk));
    // The group handshake: its message sealed, the answer sealed too.
    let new = GroupKey { key: alloc::vec![0x22; 16], id: 2, rsc: 0, igtk: None, bigtk: None };
    let message = ap.group_message(&new).unwrap();
    station.receive(&to_station.seal(&eapol_frame(&message)).unwrap(), RX, now);
    let answer = eapol_sent(&mut station, Some(&mut from_station));
    assert_eq!(answer.len(), 1);
    assert_eq!(ap.receive(&answer[0]), Ok(ap::Step::GroupDone));
    assert_eq!(station.phase(), Phase::Connected);
    // A broadcast under the new key (ID 2) reaches the network service.
    let (ethernet, plain) = from_network([0xff; 6], sim::ROUTER_MAC, &[0x45; 28]);
    station.receive(&Sender::new(&[0x22; 16], 2).seal(&plain).unwrap(), RX, now);
    assert_eq!(station.take_ethernet(), Some(ethernet));
}

#[test]
fn data_from_the_wrong_side_or_its_own_echo_or_too_much_is_not_taken() {
    let (mut station, _ap, tk, now) = connected();
    let mut to_station = Sender::new(&tk, 0);
    // A frame going to the access point (To DS), not from it: ignored.
    let ethernet = [&BSSID[..], &STA, &[0x08, 0x00], &[0u8; 46]].concat();
    let up = llc::from_ethernet(&ethernet, STA, BSSID, None, 1).unwrap();
    station.receive(&to_station.seal(&up).unwrap(), RX, now);
    // From another access point: ignored.
    let (_, mut other) = from_network(STA, sim::ROUTER_MAC, &[0; 46]);
    other[10..16].copy_from_slice(&OTHER);
    station.receive(&other, RX, now);
    assert_eq!((station.counters().dropped, station.take_ethernet()), (0, None));
    // Its own broadcast, sent back to everyone: not taken again, and not
    // counted as an attack either.
    let (_, echo) = from_network([0xff; 6], STA, &[0; 46]);
    station.receive(&echo, RX, now);
    assert_eq!((station.counters().dropped, station.take_ethernet()), (0, None));
    // 256 frames wait for the network service; the next is dropped.
    for n in 0..=256u16 {
        let (_, plain) = from_network(STA, sim::ROUTER_MAC, &n.to_be_bytes());
        station.receive(&to_station.seal(&plain).unwrap(), RX, now);
    }
    assert_eq!((station.counters().opened, station.counters().dropped), (257, 1));
    let mut taken = 0;
    while let Some(frame) = station.take_ethernet() {
        assert_eq!(frame[14..16], (taken as u16).to_be_bytes(), "in order");
        taken += 1;
    }
    assert_eq!(taken, 256);
}

#[test]
fn leaving_in_each_phase() {
    // Idle: nothing to say.
    let mut station = Station::new(STA, nonces);
    station.leave();
    assert!(sent(&mut station).is_empty());

    // Scanning for a join: stopped, nothing sent to anyone, and the end
    // of the scan joins nothing.
    station.join(SSID, PASSPHRASE, 0).unwrap();
    sent(&mut station);
    station.leave();
    assert_eq!(station.phase(), Phase::Idle);
    scan_hearing(&mut station, &[beacon(BSSID, SSID, Some(&wpa2()))], 0);
    assert_eq!((station.phase(), station.failure()), (Phase::Idle, None));
    assert!(sent(&mut station).is_empty());

    // Authenticating, or in the handshake: a deauthentication (reason 3,
    // leaving) to the access point, and no more requests.
    let (mut station, now) = authenticating(&wpa2());
    station.leave();
    assert_eq!(read(&sent(&mut station)[0]), (subtype::DEAUTH, BSSID, 3u16.to_le_bytes().to_vec()));
    station.poll(now + 10 * ANSWER_WAIT);
    assert!(sent(&mut station).is_empty() && station.network().is_none());
    assert_eq!(station.failure(), None, "left, not failed");

    // Connected, then a join elsewhere: the old network left first.
    let (mut station, _ap, _tk, now) = connected();
    station.join(b"elsewhere", PASSPHRASE, now).unwrap();
    let frames = sent(&mut station);
    assert_eq!(read(&frames[0]), (subtype::DEAUTH, BSSID, 3u16.to_le_bytes().to_vec()));
    assert_eq!(read(&frames[1]).0, subtype::PROBE_REQUEST);
    assert!(matches!(station.phase(), Phase::Scanning { channel: 1, .. }));
}

#[test]
fn sent_away_when_connected() {
    let (mut station, _ap, _tk, now) = connected();
    // From someone else, or to someone else: ignored.
    station.receive(&deauth(OTHER, 7), RX, now);
    let mut elsewhere = deauth(BSSID, 7);
    elsewhere[4..10].copy_from_slice(&OTHER);
    station.receive(&elsewhere, RX, now);
    // Frames of no use once connected: ignored.
    station.receive(&auth_answer(BSSID, frame::AUTH_OPEN, 2, 0), RX, now);
    station.receive(&management(subtype::PROBE_REQUEST, BSSID, &[]), RX, now);
    assert_eq!(station.phase(), Phase::Connected);
    // Its access point's: the connection is over, with its reason.
    station.receive(&deauth(BSSID, 7), RX, now);
    assert_eq!((station.phase(), station.failure()), (Phase::Idle, Some(Failure::Deauthenticated(7))));
    assert!(station.network().is_none() && sent(&mut station).is_empty());
    assert_eq!(station.send_ethernet(&[&BSSID[..], &STA, &[0x08, 0], &[0; 46]].concat()), Err(Error::Unexpected));
}

// The simulated access point.

/// The access point's frames on the air.
fn air(ap: &mut AccessPoint) -> Vec<Vec<u8>> {
    core::iter::from_fn(|| ap.take_air()).collect()
}

fn auth_request(from: Mac, algorithm: u16, sequence: u16) -> Vec<u8> {
    [Header::management(subtype::AUTH, BSSID, from, BSSID, 1).to_bytes(), [algorithm.to_le_bytes(), sequence.to_le_bytes(), [0, 0]].concat()].concat()
}

/// An authentication answer's algorithm, sequence and status.
fn auth_fields(frame: &[u8]) -> (u16, u16, u16) {
    let (kind, _, body) = read(frame);
    assert_eq!(kind, subtype::AUTH);
    let auth = frame::Auth::parse(&body).unwrap();
    (auth.algorithm, auth.sequence, auth.status)
}

fn access_point() -> AccessPoint {
    let mut ap = AccessPoint::new(SSID, PASSPHRASE, 6, BSSID, nonces).unwrap();
    // Its first beacon.
    ap.poll(0);
    let beacons = air(&mut ap);
    assert_eq!((beacons.len(), read(&beacons[0]).0), (1, subtype::BEACON));
    ap
}

/// An Ethernet frame from `from` sent to the access point as a data
/// frame (To DS), in the clear.
fn to_ap(from: Mac, kind: u16, payload: &[u8]) -> Vec<u8> {
    llc::from_ethernet(&[&BSSID[..], &from, &kind.to_be_bytes(), payload].concat(), from, BSSID, None, 2).unwrap()
}

/// The EAPOL bodies among the access point's frames.
fn eapol_on_air(frames: &[Vec<u8>]) -> Vec<Vec<u8>> {
    frames
        .iter()
        .filter_map(|frame| {
            let header = Header::parse(frame).ok().filter(|header| header.control.kind() == Kind::Data)?;
            let ethernet = llc::to_ethernet(&header, &frame[header.length..]).ok()?;
            (u16::from_be_bytes([ethernet[12], ethernet[13]]) == eapol::ETHERTYPE).then(|| ethernet[14..].to_vec())
        })
        .collect()
}

#[test]
fn the_access_point_refuses_what_it_does_not_do() {
    let mut ap = access_point();
    assert_eq!(ap.bssid(), BSSID);
    // To another access point: not its business.
    ap.receive(&frame::open_auth_request(STA, OTHER, 1), 0);
    // Not a first authentication frame.
    ap.receive(&auth_request(STA, frame::AUTH_OPEN, 3), 0);
    assert!(air(&mut ap).is_empty());
    // SAE: not done here (13, algorithm not supported).
    ap.receive(&auth_request(STA, 3, 1), 0);
    let answer = air(&mut ap);
    assert_eq!(auth_fields(&answer[0]), (3, 2, 13));
    // A probe for another network is not answered; one for it, or for
    // any network, is.
    let probe = |ssid: &[u8]| frame::probe_request(STA, ssid, &RATES, 1).unwrap();
    ap.receive(&probe(b"elsewhere"), 0);
    assert!(air(&mut ap).is_empty());
    for ssid in [SSID, b""] {
        ap.receive(&probe(ssid), 0);
        let answer = air(&mut ap);
        assert_eq!((answer.len(), read(&answer[0]).0, read(&answer[0]).1), (1, subtype::PROBE_RESPONSE, STA));
    }
    // An association without authentication: a deauthentication, reason
    // 6 (a class 2 frame from a station not authenticated).
    ap.receive(&frame::assoc_request(STA, BSSID, SSID, &RATES, &wpa2(), 2).unwrap(), 0);
    let answer = air(&mut ap);
    assert_eq!(read(&answer[0]), (subtype::DEAUTH, STA, 6u16.to_le_bytes().to_vec()));
    // A reassociation (roaming between access points, k218-wifi-3) is
    // an association: from a station not authenticated, reason 6 too.
    ap.receive(&[Header::management(subtype::REASSOC_REQUEST, BSSID, STA, BSSID, 3).to_bytes(), alloc::vec![0; 10]].concat(), 0);
    assert_eq!(read(&air(&mut ap)[0]), (subtype::DEAUTH, STA, 6u16.to_le_bytes().to_vec()));
    // Eight stations at most: the ninth is refused (1), one already
    // there may authenticate again.
    for n in 0..sim::STATIONS_MAX as u8 {
        ap.receive(&auth_request([2, 0, 0, 0, 2, n], frame::AUTH_OPEN, 1), 0);
        assert_eq!(auth_fields(&air(&mut ap)[0]).2, 0);
    }
    ap.receive(&auth_request(STA, frame::AUTH_OPEN, 1), 0);
    assert_eq!(auth_fields(&air(&mut ap)[0]), (frame::AUTH_OPEN, 2, 1));
    ap.receive(&auth_request([2, 0, 0, 0, 2, 0], frame::AUTH_OPEN, 1), 0);
    assert_eq!(auth_fields(&air(&mut ap)[0]).2, 0);
    // One leaving makes room.
    ap.receive(&[Header::management(subtype::DEAUTH, BSSID, [2, 0, 0, 0, 2, 1], BSSID, 1).to_bytes(), alloc::vec![3, 0]].concat(), 0);
    ap.receive(&auth_request(STA, frame::AUTH_OPEN, 1), 0);
    assert_eq!(auth_fields(&air(&mut ap)[0]).2, 0);
}

#[test]
fn the_access_point_refuses_an_association_with_other_security() {
    let sha256 = Rsn { akm: alloc::vec![AKM_PSK_SHA256], ..Rsn::wpa2_psk() }.to_element();
    let tkip = Rsn { pairwise: alloc::vec![CIPHER_TKIP], ..Rsn::wpa2_psk() }.to_element();
    let asks: [(&[u8], &[u8]); 4] = [(SSID, &sha256), (SSID, &tkip), (b"elsewhere", &wpa2()), (SSID, &[])];
    for (ssid, rsn) in asks {
        let mut ap = access_point();
        ap.receive(&auth_request(STA, frame::AUTH_OPEN, 1), 0);
        air(&mut ap);
        ap.receive(&frame::assoc_request(STA, BSSID, ssid, &RATES, rsn, 2).unwrap(), 0);
        // 72: invalid RSN element; and no handshake begun.
        let answer = air(&mut ap);
        assert_eq!(answer.len(), 1, "{rsn:?}");
        let (kind, to, body) = read(&answer[0]);
        assert_eq!((kind, to, frame::AssocResponse::parse(&body).unwrap().status), (subtype::ASSOC_RESPONSE, STA, 72));
    }
    // What it does take: CCMP and PSK, then message 1 at once.
    let mut ap = access_point();
    ap.receive(&auth_request(STA, frame::AUTH_OPEN, 1), 0);
    air(&mut ap);
    ap.receive(&frame::assoc_request(STA, BSSID, SSID, &RATES, &wpa2(), 2).unwrap(), 0);
    let answer = air(&mut ap);
    assert_eq!(eapol_on_air(&answer).len(), 1);
}

/// The simulated access point with STA associated (CCMP, PSK), and its
/// message 1.
fn associated_ap() -> (AccessPoint, Vec<u8>) {
    let mut ap = access_point();
    ap.receive(&auth_request(STA, frame::AUTH_OPEN, 1), 0);
    air(&mut ap);
    ap.receive(&frame::assoc_request(STA, BSSID, SSID, &RATES, &wpa2(), 2).unwrap(), 0);
    let message1 = eapol_on_air(&air(&mut ap)).remove(0);
    (ap, message1)
}

fn supplicant(ours: &[u8]) -> Supplicant {
    Supplicant::new(Akm::Psk, keys::psk(PASSPHRASE, SSID).unwrap(), STA, BSSID, ours, &wpa2(), || [0x9a; 32])
}

#[test]
fn the_access_point_sends_away_a_station_whose_message_2_has_other_security() {
    let (mut ap, message1) = associated_ap();
    // Associated with CCMP and PSK; message 2 says otherwise (with the
    // right passphrase: its MIC is good).
    let other = Rsn { capabilities: element::MFP_CAPABLE, ..Rsn::wpa2_psk() }.to_element();
    let Ok(handshake::Step::Send(message2)) = supplicant(&other).receive(&message1) else { panic!("message 1 refused") };
    ap.receive(&to_ap(STA, eapol::ETHERTYPE, &message2), 10);
    let answer = air(&mut ap);
    assert_eq!(answer.len(), 1);
    assert_eq!(read(&answer[0]), (subtype::DEAUTH, STA, 17u16.to_le_bytes().to_vec()));
    assert!(!ap.is_connected(STA));
    assert_eq!(ap.counters().bad_mic, 0);
}

#[test]
fn the_access_point_ignores_replays_unsealed_data_and_frames_the_wrong_way() {
    let (mut ap, message1) = associated_ap();
    let mut station = supplicant(&wpa2());
    let Ok(handshake::Step::Send(message2)) = station.receive(&message1) else { panic!("message 1 refused") };
    let message2 = to_ap(STA, eapol::ETHERTYPE, &message2);
    // Message 2 the wrong way (From DS, as from an access point): ignored.
    let mut wrong = message2.clone();
    wrong[1] = flag::FROM_DS;
    ap.receive(&wrong, 10);
    assert!(air(&mut ap).is_empty());
    // Data before the keys: not taken (no ARP answer).
    let mut arp = Vec::from([0, 1, 8, 0, 6, 4, 0, 1]);
    arp.extend_from_slice(&STA);
    arp.extend_from_slice(&[192, 168, 50, 20, 0, 0, 0, 0, 0, 0]);
    arp.extend_from_slice(&sim::ROUTER);
    ap.receive(&to_ap(STA, 0x0806, &arp), 10);
    assert!(air(&mut ap).is_empty());
    // Message 2: message 3 back. The same message 2 again: an old
    // replay counter, dropped without an answer.
    ap.receive(&message2, 10);
    let message3 = eapol_on_air(&air(&mut ap));
    assert_eq!(message3.len(), 1);
    ap.receive(&message2, 20);
    assert!(air(&mut ap).is_empty());
    // Message 4 (in the clear): connected. Unsealed data is still not
    // taken from it.
    let Ok(handshake::Step::Install(message4, _)) = station.receive(&message3[0]) else { panic!("message 3 refused") };
    ap.receive(&to_ap(STA, eapol::ETHERTYPE, &message4), 20);
    assert!(ap.is_connected(STA));
    ap.receive(&to_ap(STA, 0x0806, &arp), 30);
    assert!(air(&mut ap).is_empty());
    assert_eq!(ap.lan().counters().arp_answered, 0);
}

#[test]
fn the_access_point_sends_message_3_again_then_gives_up() {
    // Message 4 never reaches the access point: message 3 is sent
    // SENDS times, RESEND_AFTER apart, then the station is sent away
    // (15, 4-way handshake timeout).
    let (mut ap, message1) = associated_ap();
    let mut station = supplicant(&wpa2());
    let Ok(handshake::Step::Send(message2)) = station.receive(&message1) else { panic!("message 1 refused") };
    ap.receive(&to_ap(STA, eapol::ETHERTYPE, &message2), 0);
    let mut threes = eapol_on_air(&air(&mut ap)).len();
    let mut now = 0;
    let deauthenticated = loop {
        now += 10;
        ap.poll(now);
        let frames = air(&mut ap);
        threes += eapol_on_air(&frames).len();
        if let Some(frame) = frames.iter().find(|frame| Header::parse(frame).unwrap().control.kind() == Kind::Management && read(frame).0 == subtype::DEAUTH) {
            break read(frame);
        }
        assert!(now < 10_000, "never given up");
    };
    assert_eq!(deauthenticated, (subtype::DEAUTH, STA, sim::REASON_HANDSHAKE_TIMEOUT.to_le_bytes().to_vec()));
    assert_eq!(threes, usize::from(sim::SENDS));
    assert_eq!(now, u64::from(sim::SENDS) * sim::RESEND_AFTER);
    let counters = ap.counters();
    assert_eq!((counters.timed_out, counters.joined), (1, 0));
    assert!(!ap.is_connected(STA));
}

#[test]
fn the_sim_radio_is_its_card() {
    let ap = AccessPoint::new(SSID, PASSPHRASE, 6, BSSID, nonces).unwrap();
    let radio = SimRadio::new(STA, ap, clock);
    assert_eq!((radio.address(), radio.access_point().bssid()), (STA, BSSID));
}

// The network behind it.

/// An IPv4 packet from `source` (Ethernet) as the router gets it.
fn packet(source: Mac, protocol: u8, to: [u8; 4], data: &[u8]) -> Vec<u8> {
    [&sim::ROUTER_MAC[..], &source, &[0x08, 0x00], &sim::ipv4(protocol, [0; 4], to, data)].concat()
}

/// A DHCP message of `kind` (option 53) from `mac`, with `pad` Pad
/// options before it.
fn dhcp(mac: Mac, kind: u8, pad: usize) -> Vec<u8> {
    let mut message = alloc::vec![0u8; 240];
    message[0] = 1;
    message[4..8].copy_from_slice(&[1, 2, 3, 4]);
    message[28..34].copy_from_slice(&mac);
    message[236..240].copy_from_slice(&[99, 130, 83, 99]);
    message.extend(core::iter::repeat_n(0, pad));
    message.extend_from_slice(&[53, 1, kind, 255]);
    packet(mac, 17, [255; 4], &sim::udp(68, 67, [0; 4], [255; 4], &message))
}

/// The address and message type an OFFER or ACK gives.
fn dhcp_answer(frame: &[u8]) -> ([u8; 4], u8) {
    let message = &frame[14 + 20 + 8..];
    (message[16..20].try_into().unwrap(), message[242])
}

#[test]
fn the_lan_answers_only_what_it_should() {
    let mut lan = Lan::default();
    assert_eq!(lan.counters(), LanCounters::default());
    let arp = |op: u8, target: [u8; 4]| {
        let mut payload = Vec::from([0, 1, 8, 0, 6, 4, 0, op]);
        payload.extend_from_slice(&STA);
        payload.extend_from_slice(&[192, 168, 50, 20, 0, 0, 0, 0, 0, 0]);
        payload.extend_from_slice(&target);
        [&[0xff; 6][..], &STA, &[0x08, 0x06], &payload].concat()
    };
    let echo = |kind: u8| {
        let mut echo = alloc::vec![kind, 0, 0, 0, 0, 1, 0, 1];
        let sum = sim::checksum(&echo, 0);
        echo[2..4].copy_from_slice(&sum.to_be_bytes());
        echo
    };
    let mut bad_version = packet(STA, 1, sim::ROUTER, &echo(8));
    bad_version[14] = 0x65;
    let mut short_header = packet(STA, 1, sim::ROUTER, &echo(8));
    short_header[14] = 0x44;
    let mut not_dhcp = dhcp(STA, 1, 0);
    not_dhcp[14 + 20 + 8 + 236] = 0;
    let mut a_reply = dhcp(STA, 1, 0);
    a_reply[14 + 20 + 8] = 2;
    for (what, frame) in [
        ("shorter than a header", alloc::vec![0xff; 10]),
        ("IPv6", [&sim::ROUTER_MAC[..], &STA, &[0x86, 0xdd], &[0; 40]].concat()),
        ("ARP for another address", arp(1, [192, 168, 50, 9])),
        ("an ARP answer", arp(2, sim::ROUTER)),
        ("an IP header cut short", [&sim::ROUTER_MAC[..], &STA, &[0x08, 0x00], &[0x45; 12]].concat()),
        ("IP version 6 in an IPv4 frame", bad_version),
        ("a header length under 20", short_header),
        ("a ping for someone else", packet(STA, 1, [192, 168, 50, 9], &echo(8))),
        ("a ping's answer", packet(STA, 1, sim::ROUTER, &echo(0))),
        ("TCP", packet(STA, 6, sim::ROUTER, &[0; 20])),
        ("UDP to another port", packet(STA, 17, sim::ROUTER, &sim::udp(68, 53, [0; 4], sim::ROUTER, &[0; 240]))),
        ("DHCP without its magic", not_dhcp),
        ("a DHCP answer", a_reply),
        ("a DHCP message cut short", packet(STA, 17, [255; 4], &sim::udp(68, 67, [0; 4], [255; 4], &[1; 100]))),
        ("a DHCP RELEASE", dhcp(STA, 7, 0)),
    ] {
        assert!(lan.receive(&frame).is_empty(), "{what}");
    }
    assert_eq!(lan.counters(), LanCounters::default());
    assert_eq!(lan.leased(STA), None, "nothing leased by a RELEASE");

    // A DISCOVER with Pad options before its type is read; asked again,
    // the same address; another station, the next one.
    let first = lan.receive(&dhcp(STA, 1, 3));
    assert_eq!(dhcp_answer(&first[0]), ([192, 168, 50, 20], 2));
    assert_eq!(dhcp_answer(&lan.receive(&dhcp(STA, 3, 0))[0]), ([192, 168, 50, 20], 5));
    assert_eq!(dhcp_answer(&lan.receive(&dhcp(OTHER, 1, 0))[0]), ([192, 168, 50, 21], 2));
    assert_eq!((lan.leased(STA), lan.leased(OTHER)), (Some([192, 168, 50, 20]), Some([192, 168, 50, 21])));
    let counters = lan.counters();
    assert_eq!((counters.offers, counters.acks, counters.arp_answered, counters.pings_answered), (2, 1, 0, 0));
}

#[test]
fn a_udp_checksum_of_zero_is_sent_as_all_ones() {
    // RFC 768: a computed checksum of 0 is sent as 0xffff (0 says "none").
    // Two data bytes equal to the checksum without them make it 0.
    let (from, to) = (sim::ROUTER, [255; 4]);
    let without = sim::udp(67, 68, from, to, &[0, 0]);
    let fill = [without[6], without[7]];
    let datagram = sim::udp(67, 68, from, to, &fill);
    assert_eq!(datagram[6..8], [0xff, 0xff]);
    // And it checks: the sum over the pseudo-header and all of it is
    // all ones.
    let mut pseudo = 0u32;
    for pair in [from, to].concat().chunks(2) {
        pseudo += u32::from(u16::from_be_bytes([pair[0], pair[1]]));
    }
    pseudo += 17 + datagram.len() as u32;
    assert_eq!(sim::checksum(&datagram, pseudo), 0);
}

// SAE (k218-wifi-1): the station's commit and confirm, and the
// simulated access point's side, given what they should not get.

/// WPA3-Personal's element: SAE, with management frame protection
/// required (k218-wifi-2: SAE is chosen only with it).
fn wpa3() -> Vec<u8> {
    Rsn { akm: alloc::vec![AKM_SAE], capabilities: element::MFP_CAPABLE | element::MFP_REQUIRED, group_management: Some(element::CIPHER_BIP_CMAC), ..Rsn::wpa2_psk() }.to_element()
}

/// A station joining SSID with SAE, just past its scan, its commit sent:
/// the station, the time and the commit's body. `h2e`: the beacon has
/// the RSN Extension element saying hash-to-element.
fn committing(h2e: bool) -> (Station, u64, Vec<u8>) {
    let mut station = Station::new(STA, nonces);
    station.join(SSID, PASSPHRASE, 0).unwrap();
    let mut heard = beacon(BSSID, SSID, Some(&wpa3()));
    if h2e {
        element::push(&mut heard, element::RSNX, &[element::RSNX_SAE_H2E]).unwrap();
    }
    let now = scan_hearing(&mut station, &[heard], 0);
    assert!(matches!(station.phase(), Phase::Authenticating { tries: 1, .. }));
    let (kind, to, body) = read(sent(&mut station).last().unwrap());
    assert_eq!((kind, to), (subtype::AUTH, BSSID));
    (station, now, body)
}

fn sae_frame(body: &[u8]) -> Vec<u8> {
    management(subtype::AUTH, BSSID, body)
}

#[test]
fn the_station_commits_with_sae_hash_to_element_or_hunting_and_pecking() {
    for (h2e, status) in [(false, crate::sae::status::SUCCESS), (true, crate::sae::status::HASH_TO_ELEMENT)] {
        let (station, _, commit) = committing(h2e);
        let auth = frame::Auth::parse(&commit).unwrap();
        assert_eq!((auth.algorithm, auth.sequence, auth.status), (frame::AUTH_SAE, 1, status));
        // Group 19, a scalar, an element: 2 + 32 + 64 bytes.
        assert_eq!((&auth.rest[..2], auth.rest.len()), (&19u16.to_le_bytes()[..], 98));
        assert_eq!(station.network().unwrap().h2e, h2e);
    }
}

#[test]
fn sae_refused_unanswered_or_given_a_token() {
    // An open system answer while SAE runs: ignored. A refusal of its
    // commit (77, another group wanted) ends the join.
    let (mut station, now, _) = committing(true);
    station.receive(&auth_answer(BSSID, frame::AUTH_OPEN, 2, 0), RX, now);
    assert!(matches!(station.phase(), Phase::Authenticating { .. }) && sent(&mut station).is_empty());
    station.receive(&sae_frame(&[3, 0, 1, 0, 77, 0, 20, 0]), RX, now);
    assert_eq!((station.phase(), station.failure()), (Phase::Idle, Some(Failure::AuthRefused(77))));

    // No answer: the commit TRIES times, then given up - NoAnswer, not
    // the password's fault (no commit came back).
    let (mut station, mut now, commit) = committing(false);
    for tries in 2..=TRIES {
        now += ANSWER_WAIT;
        station.poll(now);
        assert_eq!(station.phase(), Phase::Authenticating { tries, until: now + ANSWER_WAIT });
        assert_eq!(read(&sent(&mut station)[0]).2, commit, "the same commit again");
    }
    station.poll(now + ANSWER_WAIT);
    assert_eq!(station.failure(), Some(Failure::NoAnswer));

    // An anti-clogging token asked for (76): the commit again with it,
    // and the step's tries start over.
    let (mut station, now, commit) = committing(false);
    station.receive(&sae_frame(&[&[3u8, 0, 1, 0, 76, 0, 19, 0][..], b"token"].concat()), RX, now + 100);
    assert_eq!(station.phase(), Phase::Authenticating { tries: 1, until: now + 100 + ANSWER_WAIT });
    let again = read(&sent(&mut station)[0]).2;
    assert_eq!(again.len(), commit.len() + 5);
    assert_eq!(&again[8..13], b"token");
}

#[test]
fn sae_with_another_password_ends_as_the_passwords_failure() {
    let (mut station, mut now, commit) = committing(false);
    // The access point's side, with another password (hunting and
    // pecking, as the beacon had no RSN Extension element).
    let mut theirs = crate::sae::Sae::hunting(b"another password", BSSID, STA, None, || [0x33; 32]).unwrap();
    let their_commit = theirs.commit().unwrap();
    let Ok(crate::sae::Step::Send(their_confirm)) = theirs.receive(&commit) else { panic!("our commit refused") };
    // Its commit: our confirm. Its confirm does not check: dropped.
    station.receive(&sae_frame(&their_commit), RX, now);
    let confirm = read(&sent(&mut station)[0]).2;
    assert_eq!(&confirm[..6], &[3, 0, 2, 0, 0, 0]);
    station.receive(&sae_frame(&their_confirm), RX, now);
    assert!(matches!(station.phase(), Phase::Authenticating { tries: 1, .. }));
    assert!(sent(&mut station).is_empty(), "no association");
    // Our confirm again (a new send-confirm counter) until TRIES, then
    // the password's failure.
    for _ in 2..=TRIES {
        now += ANSWER_WAIT;
        station.poll(now);
        let again = read(&sent(&mut station)[0]).2;
        assert_eq!(&again[..4], &[3, 0, 2, 0]);
        assert_ne!(again, confirm);
    }
    station.poll(now + ANSWER_WAIT);
    assert_eq!((station.phase(), station.failure()), (Phase::Idle, Some(Failure::Password)));
    assert!(station.network().is_none());
}

fn access_point_with(security: sim::Security) -> AccessPoint {
    let mut ap = AccessPoint::with_security(SSID, PASSPHRASE, security, 6, BSSID, nonces).unwrap();
    ap.poll(0);
    let beacon = air(&mut ap).remove(0);
    // An SAE network's beacon says hash-to-element.
    let elements = element::Elements::new(&beacon[24 + 12..]).unwrap();
    assert_eq!(elements.sae_h2e(), security != sim::Security::Wpa2);
    ap
}

/// SAE run by hand against the access point, the station's side with
/// `password`: the access point's frames after the station's confirm.
fn sae_with(ap: &mut AccessPoint, password: &[u8]) -> Vec<Vec<u8>> {
    let mut ours = crate::sae::Sae::new(&crate::sae::Pt::derive(SSID, password, None), STA, BSSID, None, || [0x44; 32]).unwrap();
    let commit = ours.commit().unwrap();
    let wrap = |body: &[u8]| [Header::management(subtype::AUTH, BSSID, STA, BSSID, 1).to_bytes(), body.to_vec()].concat();
    ap.receive(&wrap(&commit), 0);
    let answers = air(ap);
    assert_eq!(answers.len(), 2, "its commit and its confirm");
    let Ok(crate::sae::Step::Send(confirm)) = ours.receive(&read(&answers[0]).2) else { panic!("its commit refused") };
    let _ = ours.receive(&read(&answers[1]).2);
    ap.receive(&wrap(&confirm), 0);
    air(ap)
}

#[test]
fn the_access_point_takes_sae_and_refuses_what_does_not_match_it() {
    // WPA3 alone: open system is answered (k218-wifi-3: a station with a
    // PMKSA cached uses it), but no association follows it without a
    // PMKID the access point has (53).
    let mut ap = access_point_with(sim::Security::Wpa3);
    ap.receive(&auth_request(STA, frame::AUTH_OPEN, 1), 0);
    assert_eq!(auth_fields(&air(&mut ap)[0]), (frame::AUTH_OPEN, 2, 0));
    for rsn in [wpa3(), wpa2()] {
        ap.receive(&frame::assoc_request(STA, BSSID, SSID, &RATES, &rsn, 2).unwrap(), 0);
        let answer = air(&mut ap);
        assert_eq!((answer.len(), &read(&answer[0]).2[2..4]), (1, &53u16.to_le_bytes()[..]));
    }
    // Another SAE algorithm number than 0 or 3 is refused (13).
    ap.receive(&auth_request(STA, 1, 1), 0);
    assert_eq!(auth_fields(&air(&mut ap)[0]), (1, 2, 13));
    // A commit of another group: refused (77), with the group it does.
    let mut bad = Vec::from([3u8, 0, 1, 0, 126, 0, 20, 0]);
    bad.extend_from_slice(&[1; 96]);
    ap.receive(&[Header::management(subtype::AUTH, BSSID, STA, BSSID, 1).to_bytes(), bad].concat(), 0);
    let refusal = read(&air(&mut ap)[0]).2;
    assert_eq!(refusal, [3, 0, 1, 0, 77, 0, 19, 0]);
    // Associating before its confirm: not authenticated (6).
    let mut ours = crate::sae::Sae::new(&crate::sae::Pt::derive(SSID, PASSPHRASE, None), STA, BSSID, None, || [0x44; 32]).unwrap();
    let commit = ours.commit().unwrap();
    ap.receive(&[Header::management(subtype::AUTH, BSSID, STA, BSSID, 1).to_bytes(), commit].concat(), 0);
    assert_eq!(air(&mut ap).len(), 2);
    ap.receive(&frame::assoc_request(STA, BSSID, SSID, &RATES, &wpa3(), 2).unwrap(), 0);
    assert_eq!(read(&air(&mut ap)[0]), (subtype::DEAUTH, STA, 6u16.to_le_bytes().to_vec()));

    // The wrong password: its confirm does not check; counted, nothing
    // answered, and an association is still refused.
    let mut ap = access_point_with(sim::Security::Wpa3);
    assert!(sae_with(&mut ap, b"wrong horse battery").is_empty());
    assert_eq!((ap.counters().bad_confirm, ap.counters().sae_accepted), (1, 0));
    ap.receive(&frame::assoc_request(STA, BSSID, SSID, &RATES, &wpa3(), 2).unwrap(), 0);
    assert_eq!(read(&air(&mut ap)[0]).0, subtype::DEAUTH);

    // The right one: accepted. Associating with PSK's AKM after SAE is
    // refused (72); with SAE's, message 1 comes.
    let mut ap = access_point_with(sim::Security::Wpa3);
    assert!(sae_with(&mut ap, PASSPHRASE).is_empty());
    assert_eq!(ap.counters().sae_accepted, 1);
    ap.receive(&frame::assoc_request(STA, BSSID, SSID, &RATES, &wpa2(), 2).unwrap(), 0);
    let answer = air(&mut ap);
    assert_eq!((answer.len(), &read(&answer[0]).2[2..4]), (1, &72u16.to_le_bytes()[..]));
    ap.receive(&frame::assoc_request(STA, BSSID, SSID, &RATES, &wpa3(), 3).unwrap(), 0);
    let answer = air(&mut ap);
    assert_eq!(&read(&answer[0]).2[2..4], &[0, 0]);
    assert_eq!(eapol_on_air(&answer).len(), 1, "message 1");

    // Transition: a station authenticated with open system associates
    // with PSK's AKM, not SAE's without a PMKSA cached (53).
    let mut ap = access_point_with(sim::Security::Transition);
    ap.receive(&auth_request(STA, frame::AUTH_OPEN, 1), 0);
    assert_eq!(auth_fields(&air(&mut ap)[0]).2, 0);
    ap.receive(&frame::assoc_request(STA, BSSID, SSID, &RATES, &wpa3(), 2).unwrap(), 0);
    assert_eq!(&read(&air(&mut ap)[0]).2[2..4], &53u16.to_le_bytes()[..]);
    ap.receive(&frame::assoc_request(STA, BSSID, SSID, &RATES, &wpa2(), 3).unwrap(), 0);
    assert_eq!(eapol_on_air(&air(&mut ap)).len(), 1);

    // Full: the ninth station's commit is refused (1).
    let mut ap = access_point_with(sim::Security::Wpa3);
    for n in 0..sim::STATIONS_MAX as u8 {
        ap.receive(&auth_request([2, 0, 0, 0, 2, n], 1, 1), 0);
    }
    assert!(air(&mut ap).iter().all(|frame| auth_fields(frame).2 == 13), "shared key: no client made");
    let commit = crate::sae::Sae::new(&crate::sae::Pt::derive(SSID, PASSPHRASE, None), STA, BSSID, None, || [0x44; 32]).unwrap().commit().unwrap();
    for n in 0..sim::STATIONS_MAX as u8 {
        ap.receive(&[Header::management(subtype::AUTH, BSSID, [2, 0, 0, 0, 3, n], BSSID, 1).to_bytes(), commit.clone()].concat(), 0);
    }
    assert_eq!(air(&mut ap).len(), 2 * sim::STATIONS_MAX);
    ap.receive(&[Header::management(subtype::AUTH, BSSID, STA, BSSID, 1).to_bytes(), commit].concat(), 0);
    assert_eq!(read(&air(&mut ap)[0]).2, [3, 0, 1, 0, 1, 0]);
}

#[test]
fn the_access_point_takes_a_pmksa_it_has_and_only_that() {
    // SAE with the access point: both sides have the PMKID.
    let mut ap = access_point_with(sim::Security::Wpa3);
    let mut ours = crate::sae::Sae::new(&crate::sae::Pt::derive(SSID, PASSPHRASE, None), STA, BSSID, None, || [0x44; 32]).unwrap();
    let commit = ours.commit().unwrap();
    let wrap = |body: &[u8]| [Header::management(subtype::AUTH, BSSID, STA, BSSID, 1).to_bytes(), body.to_vec()].concat();
    ap.receive(&wrap(&commit), 0);
    let answers = air(&mut ap);
    let Ok(crate::sae::Step::Send(confirm)) = ours.receive(&read(&answers[0]).2) else { panic!("its commit refused") };
    let Ok(crate::sae::Step::Accepted { pmkid, .. }) = ours.receive(&read(&answers[1]).2) else { panic!("its confirm refused") };
    ap.receive(&wrap(&confirm), 0);
    assert_eq!(ap.counters().sae_accepted, 1);
    // Back later with open system (k218-wifi-3): a PMKID it does not have
    // is refused (53), its own is taken - message 1, no SAE - and in a
    // reassociation as in an association.
    let with = |pmkid: [u8; 16]| Rsn { pmkids: alloc::vec![pmkid], ..Rsn::parse(&wpa3()[2..]).unwrap() }.to_element();
    let mut wrong = pmkid;
    wrong[0] ^= 1;
    ap.receive(&auth_request(STA, frame::AUTH_OPEN, 1), 0);
    assert_eq!(auth_fields(&air(&mut ap)[0]).2, 0);
    ap.receive(&frame::reassoc_request(STA, BSSID, [2, 0, 0, 0, 0, 9], SSID, &RATES, &with(wrong), 2).unwrap(), 0);
    let answer = air(&mut ap);
    assert_eq!((read(&answer[0]).0, &read(&answer[0]).2[2..4]), (subtype::REASSOC_RESPONSE, &53u16.to_le_bytes()[..]));
    ap.receive(&frame::reassoc_request(STA, BSSID, [2, 0, 0, 0, 0, 9], SSID, &RATES, &with(pmkid), 3).unwrap(), 0);
    let answer = air(&mut ap);
    assert_eq!((read(&answer[0]).0, &read(&answer[0]).2[2..4]), (subtype::REASSOC_RESPONSE, &[0u8, 0][..]));
    assert_eq!(eapol_on_air(&answer).len(), 1, "message 1");
    let counters = ap.counters();
    assert_eq!((counters.pmkid_refused, counters.pmksa_used, counters.reassociations, counters.sae_accepted), (1, 1, 1, 1));
    // Another station naming that PMKID: not its PMKSA.
    let other = [2, 0, 0, 0, 0, 7];
    ap.receive(&auth_request(other, frame::AUTH_OPEN, 1), 0);
    air(&mut ap);
    ap.receive(&frame::assoc_request(other, BSSID, SSID, &RATES, &with(pmkid), 2).unwrap(), 0);
    assert_eq!(&read(&air(&mut ap)[0]).2[2..4], &53u16.to_le_bytes()[..]);
}
