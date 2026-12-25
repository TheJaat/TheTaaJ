//! The station: finding networks and joining one, then carrying
//! Ethernet frames over it (k218-sim-1) - the "join sequence" wifi-1's
//! journal left for later, above the radio.
//!
//! ```text
//!   Idle --scan--> Scanning (each channel: tune, probe, listen)
//!   Idle --join--> Scanning --found--> Authenticating (open system)
//!        --> Associating (the RSN element chosen) --> Handshake
//!        (handshake::Supplicant) --> Connected (CCMP both ways)
//!   any --deauthenticated, refused, no answer--> Idle, with a Failure
//! ```
//!
//! The radio is behind `Radio`, four calls wide - an address, tune,
//! send, receive - so that a real card's driver (the AR9271's, Intel's:
//! wifi-card-1's plan) replaces only that, and the simulated one
//! (`sim`) proves everything above it. The station has no clock and no
//! randomness of its own: the time comes with each call, in ms, and
//! nonces from the function it is given (the system's random source).
//!
//! WPA2-Personal (PSK, PSK-SHA256) and WPA3-Personal (SAE) are joined
//! (k218-wifi-1: SAE's commit and confirm in the authentication frames,
//! hash-to-element when the network's RSN Extension element says so,
//! else hunting and pecking); a network offering both is joined with
//! SAE. Open networks (no RSN element) only when asked for as open
//! (`join_open`, k218-wifi-2): a join with a passphrase never ends on an
//! open network of that name - someone else's, perhaps - and a join as
//! open never on an encrypted one.

use crate::bip;
use crate::ccmp::{self, Receiver, Sender};
use crate::element::{Rsn, AKM_PSK, AKM_PSK_SHA256, AKM_SAE};
use crate::frame::{self, flag, subtype, Auth, AssocResponse, Beacon, Header, Kind};
use crate::handshake::{Step, Supplicant};
use crate::keys::{self, Akm};
use crate::sae::{self, Pt, Sae};
use crate::{eapol, llc, Error, Mac};
use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;

/// A received frame's radio facts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rx {
    pub channel: u8,
    /// The signal, in dBm.
    pub signal: i8,
}

/// What the station needs of a card (wifi-card-1's `wlan` protocol's
/// Info, Tune, Tx and Rx, in-process). A soft-MAC card hands over
/// every frame it hears, without its FCS; filtering by address is the
/// station's.
pub trait Radio {
    /// The card's own address.
    fn address(&self) -> Mac;
    /// Listen and send on `channel` (2.4 GHz, 1-13) from now on.
    fn tune(&mut self, channel: u8);
    /// Sends a whole 802.11 frame (no FCS). False if the card has no
    /// room: the frame is lost, as on the air.
    fn send(&mut self, frame: &[u8]) -> bool;
    /// Every frame heard since the last call, in order.
    fn receive(&mut self, pass: &mut dyn FnMut(&[u8], Rx));
}

/// The channels a scan visits: 2.4 GHz's 1 to 13.
pub const CHANNELS: core::ops::RangeInclusive<u8> = 1..=13;
/// How long a scan listens on each channel, in ms (a beacon comes every
/// ~102 ms; a probe's answer at once).
pub const DWELL: u64 = 120;
/// How long to wait for an authentication or association answer, in ms,
/// and how many times the request is sent.
pub const ANSWER_WAIT: u64 = 300;
pub const TRIES: u8 = 3;
/// How long the 4-way handshake may take, in ms (an access point tries
/// message 1 a few times before giving up, ~1 s each in hostapd).
pub const HANDSHAKE_WAIT: u64 = 5000;
/// The rates offered: 1, 2, 5.5 and 11 Mb/s basic, 6, 9, 12 and 18.
pub const RATES: [u8; 8] = [0x82, 0x84, 0x8b, 0x96, 0x0c, 0x12, 0x18, 0x24];
/// The most networks a scan keeps.
pub const NETWORKS_MAX: usize = 32;
/// Beacon loss (k218-wifi-2): connected, and nothing heard from the
/// access point - no beacon, no frame - for this long, in ms (about 20
/// beacons): the link is lost.
pub const LINK_LOST_AFTER: u64 = 2000;
/// The SA Query procedure, as the station (802.11-2020 11.13, k218-wifi-2):
/// an unprotected Deauthentication or Disassociation on a protected
/// connection is checked by asking the access point, under the keys; no
/// answer in this long (dot11AssociationSAQueryMaximumTimeout, in ms)
/// and the connection is taken as ended. Asked again this often.
pub const SA_QUERY_MAX: u64 = 1000;
pub const SA_QUERY_RETRY: u64 = 201;
/// Association refused for now (status 30: the access point is checking
/// an old association of ours) is tried again after its comeback time,
/// this many times in one join.
pub const COMEBACKS_MAX: u8 = 4;
/// Status 30, and the Timeout Interval element's type for the comeback.
const REFUSED_TEMPORARILY: u16 = 30;
const COMEBACK: u8 = 3;

/// A network found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Network {
    pub bssid: Mac,
    pub ssid: Vec<u8>,
    pub channel: u8,
    pub signal: i8,
    /// The RSN element, whole, if it has one.
    pub rsn: Option<Vec<u8>>,
    /// Its capability's Privacy bit.
    pub privacy: bool,
    /// Whether its RSN Extension element says SAE hash-to-element.
    pub h2e: bool,
}

impl Network {
    /// What it asks of a station, in words.
    pub fn security(&self) -> &'static str {
        let akm = self.rsn.as_ref().and_then(|rsn| Rsn::parse(rsn.get(2..)?).ok()).map(|rsn| rsn.akm);
        match akm {
            Some(akm) if akm.contains(&AKM_SAE) && (akm.contains(&AKM_PSK) || akm.contains(&AKM_PSK_SHA256)) => "WPA2/WPA3-Personal",
            Some(akm) if akm.contains(&AKM_SAE) => "WPA3-Personal",
            Some(akm) if akm.contains(&AKM_PSK) || akm.contains(&AKM_PSK_SHA256) => "WPA2-Personal",
            Some(_) => "WPA2-Enterprise",
            None if self.privacy => "WEP or WPA",
            None => "open",
        }
    }

    /// The SSID as text, with anything unprintable as '?'.
    pub fn name(&self) -> String {
        printable(&self.ssid)
    }
}

/// The SSID as text: printable ASCII, anything else '?'.
pub fn printable(ssid: &[u8]) -> String {
    ssid.iter().map(|&b| if (0x20..0x7f).contains(&b) { b as char } else { '?' }).collect()
}

/// Why a join ended, or a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// No network of that name answered the scan.
    NotFound,
    /// It asks for what this station does not do (WPA3 alone, TKIP,
    /// Enterprise, an open network).
    NotSupported,
    /// A passphrase WPA2 does not allow: 8 to 63 printable characters.
    Passphrase,
    /// The access point refused authentication, or association, with
    /// this status code.
    AuthRefused(u16),
    AssocRefused(u16),
    /// No answer to authentication or association.
    NoAnswer,
    /// The 4-way handshake did not finish: the access point gave up on
    /// it, or it took too long. With WPA2-Personal that is nearly always
    /// a wrong passphrase.
    Handshake,
    /// SAE's exchange did not finish once both commits were made: the
    /// access point's confirm did not check, or ours was never answered
    /// (k218-wifi-1). With WPA3-Personal, a wrong password.
    Password,
    /// Sent away (Deauthentication or Disassociation) with this reason
    /// code: connected, or while authenticating or associating.
    Deauthenticated(u16),
    /// The access point's message 3 had another RSN element than its
    /// beacon: someone in between. Left at once.
    Downgrade,
    /// Connected, and the access point was not heard for
    /// `LINK_LOST_AFTER` (k218-wifi-2): out of range, or switched off.
    LinkLost,
    /// Joined with a passphrase, and the network of that name is open:
    /// not joined (k218-wifi-2). Only `join_open` joins an open network.
    Open,
    /// Joined as open, and the network of that name is encrypted.
    Encrypted,
}

impl Failure {
    pub fn describe(self) -> String {
        match self {
            Failure::NotFound => String::from("no network of that name answered"),
            Failure::NotSupported => String::from("the network asks for security this station does not do (only WPA2- and WPA3-Personal so far)"),
            Failure::Passphrase => String::from("a WPA2 passphrase is 8 to 63 printable characters"),
            Failure::AuthRefused(status) => alloc::format!("the access point refused authentication (status {status})"),
            Failure::AssocRefused(status) => alloc::format!("the access point refused association (status {status})"),
            Failure::NoAnswer => String::from("the access point did not answer"),
            Failure::Handshake => String::from("the 4-way handshake failed: the passphrase is probably wrong"),
            Failure::Password => String::from("SAE's exchange failed: the password is probably wrong"),
            Failure::Deauthenticated(reason) => alloc::format!("the access point ended the connection (reason {reason})"),
            Failure::Downgrade => String::from("the access point's keys came with other security than its beacon's: left"),
            Failure::Open => String::from("the network is open - not encrypted: joined only when asked for as open (wifi join SSID open)"),
            Failure::Encrypted => String::from("the network is encrypted: a passphrase is needed"),
            Failure::LinkLost => alloc::format!("the access point was not heard for {} s: the link was lost", LINK_LOST_AFTER / 1000),
        }
    }
}

/// Where the station is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    /// On `channel` until `until` (ms).
    Scanning { channel: u8, until: u64 },
    Authenticating { tries: u8, until: u64 },
    Associating { tries: u8, until: u64 },
    Handshake { until: u64 },
    Connected,
}

/// What to do with the radio, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Out {
    Tune(u8),
    Send(Vec<u8>),
}

/// The counters since the station started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    /// Data frames sent and received under CCMP.
    pub sealed: u64,
    pub opened: u64,
    /// Frames dropped: a bad MIC, a replay, unprotected data while
    /// keys are installed, or not for this station.
    pub dropped: u64,
    /// Management frame protection (k218-wifi-2): robust management
    /// frames dropped - unprotected on a protected connection, or failing
    /// BIP's or CCMP's check (a forged deauthentication, a replay) - and
    /// SA Queries started to check one.
    pub forged: u64,
    pub sa_queries: u64,
}

/// A join asked for, waiting for its scan to end.
struct Wanted {
    ssid: Vec<u8>,
    pmk: [u8; 32],
    /// The passphrase itself, for SAE (its PWE needs it, and the access
    /// point's address): kept until the scan has chosen, then wiped.
    password: Vec<u8>,
    /// An open network asked for (`join_open`): no passphrase.
    open: bool,
}

impl Drop for Wanted {
    fn drop(&mut self) {
        crypto::ct::wipe(&mut self.pmk);
        crypto::ct::wipe(&mut self.password);
    }
}

/// The network being joined or joined.
struct Joined {
    network: Network,
    akm: Akm,
    /// The RSN element sent in the association request (none for an
    /// open network).
    ours: Vec<u8>,
    /// An open network (k218-wifi-2): no keys, nothing encrypted.
    open: bool,
    /// The PSK; with SAE, SAE's PMK once its exchange is accepted.
    pmk: [u8; 32],
    /// SAE's exchange, while authenticating with it; and whether both
    /// commits were made (a failure from then on is the password's).
    sae: Option<Sae>,
    committed: bool,
    supplicant: Option<Supplicant>,
    tx: Option<Sender>,
    rx: Option<Receiver>,
    /// The group keys, by key ID.
    group: [Option<Receiver>; 4],
    /// Management frame protection agreed (k218-wifi-2), the IGTKs by key
    /// ID (4 and 5), and an SA Query under way.
    pmf: bool,
    igtk: [Option<bip::Receiver>; 2],
    sa_query: Option<SaQuery>,
    /// When the access point was last heard (beacon loss), and the
    /// association comebacks taken in this join.
    heard: u64,
    comebacks: u8,
}

/// An SA Query the station started: its transaction ID, when, when to
/// ask again, and the reason the unprotected frame gave.
#[derive(Clone, Copy)]
struct SaQuery {
    id: u16,
    started: u64,
    next: u64,
    reason: u16,
}

impl Drop for Joined {
    fn drop(&mut self) {
        crypto::ct::wipe(&mut self.pmk);
    }
}

pub struct Station {
    mac: Mac,
    phase: Phase,
    networks: Vec<Network>,
    wanted: Option<Wanted>,
    joined: Option<Joined>,
    failure: Option<Failure>,
    /// Whether a scan has ended since `scan` or `join` asked for one.
    scanned: bool,
    sequence: u16,
    nonces: fn() -> [u8; 32],
    out: VecDeque<Out>,
    delivered: VecDeque<Vec<u8>>,
    counters: Counters,
    /// The time of the last call that gave one (ms): for the paths that
    /// are not given it (data, EAPOL), when the access point was heard.
    clock_hint: u64,
}

impl Station {
    /// The station with the card's address `mac`; `nonces` gives 32
    /// random bytes a call (the system's random source).
    pub fn new(mac: Mac, nonces: fn() -> [u8; 32]) -> Station {
        Station { mac, phase: Phase::Idle, networks: Vec::new(), wanted: None, joined: None, failure: None, scanned: false, sequence: 0, nonces, out: VecDeque::new(), delivered: VecDeque::new(), counters: Counters::default(), clock_hint: 0 }
    }

    pub fn address(&self) -> Mac {
        self.mac
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn is_connected(&self) -> bool {
        self.phase == Phase::Connected
    }

    /// Whether nothing is in progress: a scan or a join has ended.
    pub fn is_settled(&self) -> bool {
        matches!(self.phase, Phase::Idle | Phase::Connected)
    }

    /// Why the last join or connection ended; None if it has not.
    pub fn failure(&self) -> Option<Failure> {
        self.failure
    }

    /// What the last scan found, strongest first.
    pub fn networks(&self) -> &[Network] {
        &self.networks
    }

    /// Whether a scan has ended since the last ask.
    pub fn scanned(&self) -> bool {
        self.scanned
    }

    /// The network joined (or being joined).
    pub fn network(&self) -> Option<&Network> {
        self.joined.as_ref().map(|joined| &joined.network)
    }

    pub fn counters(&self) -> Counters {
        self.counters
    }

    /// Looks for networks on every channel. Only when nothing else is in
    /// progress: a connection stays (it goes off channel only between
    /// its own frames... not yet: a connected station does not scan).
    pub fn scan(&mut self, now: u64) -> Result<(), Error> {
        if self.phase != Phase::Idle {
            return Err(Error::Unexpected);
        }
        self.start_scan(now);
        Ok(())
    }

    fn start_scan(&mut self, now: u64) {
        self.networks.clear();
        self.scanned = false;
        self.visit(*CHANNELS.start(), now);
    }

    fn visit(&mut self, channel: u8, now: u64) {
        self.phase = Phase::Scanning { channel, until: now + DWELL };
        self.out.push_back(Out::Tune(channel));
        let sequence = self.next_sequence();
        if let Ok(probe) = frame::probe_request(self.mac, &[], &RATES, sequence) {
            self.out.push_back(Out::Send(probe));
        }
    }

    /// Joins the network named `ssid` with `passphrase`: a scan first,
    /// then authentication, association and the 4-way handshake, as the
    /// station is run. A connection there was is left first. The
    /// passphrase is turned into the PSK here and not kept.
    pub fn join(&mut self, ssid: &[u8], passphrase: &[u8], now: u64) -> Result<(), Failure> {
        let pmk = keys::psk(passphrase, ssid).map_err(|_| Failure::Passphrase)?;
        self.leave();
        self.failure = None;
        self.wanted = Some(Wanted { ssid: ssid.to_vec(), pmk, password: passphrase.to_vec(), open: false });
        self.start_scan(now);
        Ok(())
    }

    /// Joins the open network named `ssid` (k218-wifi-2): no passphrase,
    /// no keys - everything sent in the clear, for anyone near to read.
    /// Only a network with no RSN element and no Privacy bit is joined
    /// so; an encrypted one of that name ends the join (`Encrypted`).
    pub fn join_open(&mut self, ssid: &[u8], now: u64) -> Result<(), Failure> {
        if !(1..=crate::element::SSID_MAX).contains(&ssid.len()) {
            return Err(Failure::NotFound);
        }
        self.leave();
        self.failure = None;
        self.wanted = Some(Wanted { ssid: ssid.to_vec(), pmk: [0; 32], password: Vec::new(), open: true });
        self.start_scan(now);
        Ok(())
    }

    /// Whether the network joined is open: nothing encrypted.
    pub fn is_open(&self) -> bool {
        self.joined.as_ref().is_some_and(|joined| joined.open)
    }

    /// Leaves the network (a Deauthentication, reason 3: leaving), or
    /// stops a join. The keys are dropped (and wiped).
    pub fn leave(&mut self) {
        if let Some(joined) = self.joined.take() {
            if !matches!(self.phase, Phase::Idle | Phase::Scanning { .. }) {
                let bssid = joined.network.bssid;
                let sequence = self.next_sequence();
                let mut frame = Header::management(subtype::DEAUTH, bssid, self.mac, bssid, sequence).to_bytes();
                frame.extend_from_slice(&3u16.to_le_bytes());
                // Under the pairwise key once protection is in use, or the
                // access point would not believe it (k218-wifi-2).
                let mut joined = joined;
                if let (true, Some(tx)) = (joined.pmf, joined.tx.as_mut()) {
                    if let Ok(sealed) = tx.seal(&frame) {
                        frame = sealed;
                    }
                }
                self.out.push_back(Out::Send(frame));
            }
        }
        self.wanted = None;
        self.delivered.clear();
        self.phase = Phase::Idle;
    }

    fn fail(&mut self, why: Failure) {
        self.joined = None;
        self.wanted = None;
        self.delivered.clear();
        self.failure = Some(why);
        self.phase = Phase::Idle;
    }

    fn next_sequence(&mut self) -> u16 {
        self.sequence = (self.sequence + 1) & 0x0fff;
        self.sequence
    }

    /// One turn: what the radio heard, the timers, and what is to be
    /// sent - done.
    pub fn run(&mut self, radio: &mut dyn Radio, now: u64) {
        radio.receive(&mut |frame, rx| self.receive(frame, rx, now));
        self.poll(now);
        while let Some(out) = self.out.pop_front() {
            match out {
                Out::Tune(channel) => radio.tune(channel),
                Out::Send(frame) => {
                    let _ = radio.send(&frame);
                }
            }
        }
    }

    /// What is to be done with the radio, taken (for a caller that does
    /// not use `run`).
    pub fn take_out(&mut self) -> Option<Out> {
        self.out.pop_front()
    }

    /// The next Ethernet frame for the network service.
    pub fn take_ethernet(&mut self) -> Option<Vec<u8>> {
        self.delivered.pop_front()
    }

    /// The timers: the next channel of a scan, a request sent again, a
    /// join given up on.
    pub fn poll(&mut self, now: u64) {
        self.clock_hint = now;
        match self.phase {
            Phase::Scanning { channel, until } if now >= until => {
                if channel < *CHANNELS.end() {
                    return self.visit(channel + 1, now);
                }
                self.scanned = true;
                self.phase = Phase::Idle;
                self.networks.sort_by(|a, b| b.signal.cmp(&a.signal));
                if let Some(wanted) = self.wanted.take() {
                    self.choose(wanted, now);
                }
            }
            Phase::Authenticating { tries, until } if now >= until => {
                if tries >= TRIES {
                    let committed = self.joined.as_ref().is_some_and(|joined| joined.committed);
                    return self.fail(if committed { Failure::Password } else { Failure::NoAnswer });
                }
                self.authenticate(tries + 1, now);
            }
            Phase::Associating { tries, until } if now >= until => {
                if tries >= TRIES {
                    return self.fail(Failure::NoAnswer);
                }
                self.associate(tries + 1, now);
            }
            Phase::Handshake { until } if now >= until => self.fail(Failure::Handshake),
            Phase::Connected => self.watch(now),
            _ => {}
        }
    }

    /// Connected: the SA Query under way, and beacon loss (k218-wifi-2).
    fn watch(&mut self, now: u64) {
        let Some(joined) = self.joined.as_mut() else { return };
        if let Some(query) = joined.sa_query {
            if now >= query.started + SA_QUERY_MAX {
                // Not answered under the keys: the access point did end
                // the connection (it has forgotten the keys: restarted).
                return self.fail(Failure::Deauthenticated(query.reason));
            }
            if now >= query.next {
                joined.sa_query = Some(SaQuery { next: now + SA_QUERY_RETRY, ..query });
                self.send_protected(bip::ACTION, &bip::sa_query(bip::SA_QUERY_REQUEST, query.id));
            }
        }
        let heard = self.joined.as_ref().map_or(now, |joined| joined.heard);
        if now.saturating_sub(heard) >= LINK_LOST_AFTER {
            self.fail(Failure::LinkLost);
        }
    }

    /// Whether robust management frames are protected now: agreed, and
    /// the keys installed.
    pub fn is_protected(&self) -> bool {
        self.phase == Phase::Connected && self.joined.as_ref().is_some_and(|joined| joined.pmf && joined.tx.is_some())
    }

    /// A robust management frame to the access point, under the pairwise
    /// key.
    fn send_protected(&mut self, subtype: u8, body: &[u8]) {
        let Some(bssid) = self.bssid() else { return };
        let sequence = self.next_sequence();
        let frame = [Header::management(subtype, bssid, self.mac, bssid, sequence).to_bytes(), body.to_vec()].concat();
        let Some(tx) = self.joined.as_mut().and_then(|joined| joined.tx.as_mut()) else { return };
        if let Ok(sealed) = tx.seal(&frame) {
            self.out.push_back(Out::Send(sealed));
        }
    }

    /// An unprotected Deauthentication or Disassociation on a protected
    /// connection: anyone could have sent it. The access point is asked,
    /// under the keys, whether it still has the connection (11.13).
    fn start_sa_query(&mut self, reason: u16, now: u64) {
        let random = (self.nonces)();
        let Some(joined) = self.joined.as_mut() else { return };
        if joined.sa_query.is_some() {
            return;
        }
        let id = u16::from_le_bytes([random[0], random[1]]);
        joined.sa_query = Some(SaQuery { id, started: now, next: now + SA_QUERY_RETRY, reason });
        self.counters.sa_queries += 1;
        self.send_protected(bip::ACTION, &bip::sa_query(bip::SA_QUERY_REQUEST, id));
    }

    fn heard(&mut self, now: u64) {
        if let Some(joined) = self.joined.as_mut() {
            joined.heard = now;
        }
    }

    /// The scan has ended: the strongest network of that name, if this
    /// station can join it.
    fn choose(&mut self, wanted: Wanted, now: u64) {
        let Some(network) = self.networks.iter().find(|network| network.ssid == wanted.ssid).cloned() else {
            return self.fail(Failure::NotFound);
        };
        // Open, or not: as asked (k218-wifi-2), never the other.
        let open = network.rsn.is_none() && !network.privacy;
        match (wanted.open, open) {
            (true, false) => return self.fail(Failure::Encrypted),
            (false, true) => return self.fail(Failure::Open),
            (true, true) => {
                self.out.push_back(Out::Tune(network.channel));
                self.joined = Some(Joined {
                    network,
                    akm: Akm::Psk,
                    ours: Vec::new(),
                    open: true,
                    pmk: [0; 32],
                    sae: None,
                    committed: false,
                    supplicant: None,
                    tx: None,
                    rx: None,
                    group: [None, None, None, None],
                    pmf: false,
                    igtk: [None, None],
                    sa_query: None,
                    heard: now,
                    comebacks: 0,
                });
                return self.authenticate(1, now);
            }
            (false, false) => {}
        }
        // (`choose` takes the strongest both have: SAE first.)
        let chosen = network.rsn.as_ref().and_then(|rsn| Rsn::parse(rsn.get(2..)?).ok()).and_then(|rsn| rsn.choose(&[AKM_SAE, AKM_PSK_SHA256, AKM_PSK]));
        let Some(chosen) = chosen else { return self.fail(Failure::NotSupported) };
        let Some(akm) = chosen.akm.first().and_then(|&suite| Akm::from_suite(suite).ok()) else {
            return self.fail(Failure::NotSupported);
        };
        let sae = if akm == Akm::Sae {
            let made = if network.h2e {
                Sae::new(&Pt::derive(&network.ssid, &wanted.password, None), self.mac, network.bssid, None, self.nonces)
            } else {
                Sae::hunting(&wanted.password, self.mac, network.bssid, None, self.nonces)
            };
            // (Only if no password element was found in hunting and
            // pecking's 40 rounds: about one password in 2^40.)
            let Ok(sae) = made else { return self.fail(Failure::NotSupported) };
            Some(sae)
        } else {
            None
        };
        self.out.push_back(Out::Tune(network.channel));
        let pmf = chosen.pmf();
        self.joined = Some(Joined {
            network,
            akm,
            ours: chosen.to_element(),
            open: false,
            pmk: wanted.pmk,
            sae,
            committed: false,
            supplicant: None,
            tx: None,
            rx: None,
            group: [None, None, None, None],
            pmf,
            igtk: [None, None],
            sa_query: None,
            heard: now,
            comebacks: 0,
        });
        self.authenticate(1, now);
    }

    /// The first authentication frame, or the last one again: open
    /// system's request, or SAE's commit (then its confirm, once both
    /// commits are made).
    fn authenticate(&mut self, tries: u8, now: u64) {
        let Some(joined) = self.joined.as_mut() else { return };
        let bssid = joined.network.bssid;
        let body = match joined.sae.as_mut() {
            None => None,
            Some(sae) if sae.state() == sae::State::Nothing => Some(sae.commit()),
            Some(sae) => Some(sae.timeout()),
        };
        let sequence = self.next_sequence();
        let frame = match body {
            None => frame::open_auth_request(self.mac, bssid, sequence),
            Some(Ok(body)) => [Header::management(subtype::AUTH, bssid, self.mac, bssid, sequence).to_bytes(), body].concat(),
            // SAE gave up (its retransmissions counted out), or the
            // random source gave nothing usable.
            Some(Err(_)) => {
                let committed = self.joined.as_ref().is_some_and(|joined| joined.committed);
                return self.fail(if committed { Failure::Password } else { Failure::NoAnswer });
            }
        };
        self.out.push_back(Out::Send(frame));
        self.phase = Phase::Authenticating { tries, until: now + ANSWER_WAIT };
    }

    /// An SAE authentication frame from the access point: the next of
    /// ours, or the PMK and association.
    fn sae_answer(&mut self, body: &[u8], now: u64) {
        let mac = self.mac;
        let Some(joined) = self.joined.as_mut() else { return };
        let Some(sae) = joined.sae.as_mut() else { return };
        let bssid = joined.network.bssid;
        match sae.receive(body) {
            Ok(sae::Step::Send(reply)) => {
                // Our confirm (or our commit with an anti-clogging
                // token): each step has TRIES of its own.
                joined.committed |= sae.state() == sae::State::Confirmed;
                let sequence = self.next_sequence();
                self.out.push_back(Out::Send([Header::management(subtype::AUTH, bssid, mac, bssid, sequence).to_bytes(), reply].concat()));
                self.phase = Phase::Authenticating { tries: 1, until: now + ANSWER_WAIT };
            }
            Ok(sae::Step::Accepted { mut pmk, .. }) => {
                joined.pmk = pmk;
                crypto::ct::wipe(&mut pmk);
                joined.sae = None;
                self.associate(1, now);
            }
            Err(Error::Refused(status)) => self.fail(Failure::AuthRefused(status)),
            Err(Error::Failed) => {
                let committed = joined.committed;
                self.fail(if committed { Failure::Password } else { Failure::NoAnswer });
            }
            // Dropped (a confirm that does not check is counted by SAE
            // itself): our timer sends ours again, or gives up.
            Err(_) => {}
        }
    }

    fn associate(&mut self, tries: u8, now: u64) {
        let Some((bssid, ssid, ours)) = self.joined.as_ref().map(|joined| (joined.network.bssid, joined.network.ssid.clone(), joined.ours.clone())) else { return };
        let sequence = self.next_sequence();
        if let Ok(request) = frame::assoc_request(self.mac, bssid, &ssid, &RATES, &ours, sequence) {
            self.out.push_back(Out::Send(request));
        }
        self.phase = Phase::Associating { tries, until: now + ANSWER_WAIT };
    }

    /// A frame the radio heard. Anything that is not right is dropped.
    pub fn receive(&mut self, frame: &[u8], rx: Rx, now: u64) {
        self.clock_hint = now;
        let Ok(header) = Header::parse(frame) else { return };
        match header.control.kind() {
            Kind::Management => self.management(&header, frame, rx, now),
            Kind::Data => self.data(&header, frame),
            _ => {}
        }
    }

    fn bssid(&self) -> Option<Mac> {
        self.joined.as_ref().map(|joined| joined.network.bssid)
    }

    fn management(&mut self, header: &Header, frame: &[u8], rx: Rx, now: u64) {
        let body = &frame[header.length..];
        let subtype = header.control.subtype();
        if matches!(subtype, subtype::BEACON | subtype::PROBE_RESPONSE) {
            if let Phase::Scanning { .. } = self.phase {
                self.found(header, body, rx);
            } else if self.phase == Phase::Connected && self.bssid() == Some(header.addr2) {
                self.heard(now);
            }
            return;
        }
        // The rest only from the network joined, to this station or (a
        // Deauthentication, k218-wifi-2) to every station.
        let group = header.addr1[0] & 1 != 0;
        if self.bssid() != Some(header.addr2) || !group && header.addr1 != self.mac {
            return;
        }
        // Management frame protection (802.11w, k218-wifi-2): once in
        // use, a robust frame is believed only sealed under the pairwise
        // key (to this station) or with BIP's MIC under the IGTK (to
        // everyone). An unprotected Deauthentication is anyone's: checked
        // with the access point by an SA Query, never obeyed.
        let protected = self.is_protected();
        let opened;
        let body = if header.control.has(flag::PROTECTED) {
            let plain = match (protected && !group, self.joined.as_mut().and_then(|joined| joined.rx.as_mut())) {
                (true, Some(rx)) => rx.open(frame).ok().map(|(plain, _)| plain),
                _ => None,
            };
            let Some(plain) = plain else {
                self.counters.forged += 1;
                return;
            };
            opened = plain;
            let Ok(header) = Header::parse(&opened) else { return };
            &opened[header.length..]
        } else if protected && bip::robust(subtype, body) {
            if !group {
                self.counters.forged += 1;
                if matches!(subtype, subtype::DEAUTH | subtype::DISASSOC) {
                    self.start_sa_query(frame::reason(body).unwrap_or(0), now);
                }
                return;
            }
            let checked = self.joined.as_mut().and_then(|joined| joined.igtk.iter_mut().flatten().find_map(|igtk| igtk.check(frame).ok()));
            let Some(checked) = checked else {
                self.counters.forged += 1;
                return;
            };
            checked
        } else {
            body
        };
        // A group frame that is not a Deauthentication or Disassociation
        // is not this station's business.
        if group && !matches!(subtype, subtype::DEAUTH | subtype::DISASSOC) {
            return;
        }
        if self.phase == Phase::Connected {
            self.heard(now);
        }
        match (subtype, self.phase) {
            (subtype::AUTH, Phase::Authenticating { .. }) => {
                let Ok(auth) = Auth::parse(body) else { return };
                let with_sae = self.joined.as_ref().is_some_and(|joined| joined.sae.is_some());
                if with_sae {
                    if auth.algorithm == frame::AUTH_SAE {
                        self.sae_answer(body, now);
                    }
                    return;
                }
                if auth.algorithm != frame::AUTH_OPEN || auth.sequence != 2 {
                    return;
                }
                if auth.status != 0 {
                    return self.fail(Failure::AuthRefused(auth.status));
                }
                self.associate(1, now);
            }
            (subtype::ASSOC_RESPONSE, Phase::Associating { .. }) => {
                let Ok(response) = AssocResponse::parse(body) else { return };
                // Not now (k218-wifi-2): the access point is checking an
                // old association of ours with an SA Query. Asked again
                // after the comeback time it gives (in time units),
                // within reason, a few times.
                let comebacks = self.joined.as_ref().map_or(COMEBACKS_MAX, |joined| joined.comebacks);
                if response.status == REFUSED_TEMPORARILY && comebacks < COMEBACKS_MAX {
                    let units = response.elements.get(crate::element::TIMEOUT_INTERVAL).filter(|t| t.len() == 5 && t[0] == COMEBACK).map_or(1000, |t| u32::from_le_bytes([t[1], t[2], t[3], t[4]]));
                    let wait = (u64::from(units) * 1024 / 1000).clamp(100, 5000);
                    if let Some(joined) = self.joined.as_mut() {
                        joined.comebacks += 1;
                    }
                    self.phase = Phase::Associating { tries: 0, until: now + wait };
                    return;
                }
                if response.status != 0 {
                    return self.fail(Failure::AssocRefused(response.status));
                }
                let (mac, nonces) = (self.mac, self.nonces);
                let Some(joined) = self.joined.as_mut() else { return };
                // Open: connected now, with no keys (k218-wifi-2).
                if joined.open {
                    joined.heard = now;
                    self.phase = Phase::Connected;
                    self.failure = None;
                    return;
                }
                let theirs = joined.network.rsn.clone().unwrap_or_default();
                joined.supplicant = Some(Supplicant::new(joined.akm, joined.pmk, mac, joined.network.bssid, &joined.ours, &theirs, nonces));
                // (The supplicant has its copy: this one is not needed.)
                crypto::ct::wipe(&mut joined.pmk);
                self.phase = Phase::Handshake { until: now + HANDSHAKE_WAIT };
            }
            (bip::ACTION, Phase::Connected) if protected => match bip::parse_sa_query(body) {
                // The access point checking that we are still here.
                Some((bip::SA_QUERY_REQUEST, id)) => self.send_protected(bip::ACTION, &bip::sa_query(bip::SA_QUERY_RESPONSE, id)),
                // It is there, with the keys: the deauthentication that
                // started the query was forged.
                Some((bip::SA_QUERY_RESPONSE, id)) => {
                    if let Some(joined) = self.joined.as_mut().filter(|joined| joined.sa_query.is_some_and(|query| query.id == id)) {
                        joined.sa_query = None;
                    }
                }
                _ => {}
            },
            (subtype::DEAUTH | subtype::DISASSOC, phase) if phase != Phase::Idle => {
                let reason = frame::reason(body).unwrap_or(0);
                // (A reason code, not a status: said as one.)
                let why = match phase {
                    Phase::Handshake { .. } => Failure::Handshake,
                    _ => Failure::Deauthenticated(reason),
                };
                self.fail(why);
            }
            _ => {}
        }
    }

    fn found(&mut self, header: &Header, body: &[u8], rx: Rx) {
        let Ok(beacon) = Beacon::parse(body) else { return };
        let Some(ssid) = beacon.elements.ssid() else { return };
        // A hidden network's beacon (no name) is not listed.
        if ssid.is_empty() || ssid.iter().all(|&b| b == 0) {
            return;
        }
        let network = Network {
            bssid: header.addr3,
            ssid: ssid.to_vec(),
            channel: beacon.elements.channel().unwrap_or(rx.channel),
            signal: rx.signal,
            rsn: beacon.elements.rsn_bytes().map(<[u8]>::to_vec),
            privacy: beacon.capability & frame::CAPABILITY_PRIVACY != 0,
            h2e: beacon.elements.sae_h2e(),
        };
        // (Heard on a neighbouring channel: listed with its own.)
        match self.networks.iter().position(|known| known.bssid == network.bssid) {
            Some(at) => self.networks[at] = network,
            None if self.networks.len() < NETWORKS_MAX => self.networks.push(network),
            None => {}
        }
    }

    fn data(&mut self, header: &Header, frame: &[u8]) {
        let Some(bssid) = self.bssid() else { return };
        let group = header.addr1[0] & 1 != 0;
        let control = header.control;
        if !control.has(flag::FROM_DS) || control.has(flag::TO_DS) || header.addr2 != bssid || (!group && header.addr1 != self.mac) {
            return;
        }
        let Some(joined) = self.joined.as_mut() else { return };
        if self.phase == Phase::Connected {
            joined.heard = self.clock_hint;
        }
        let plain = if control.has(flag::PROTECTED) {
            let receiver = if group {
                let key_id = ccmp::parse_header(&frame[header.length..]).map(|(_, id)| id as usize).unwrap_or(0);
                joined.group[key_id & 3].as_mut()
            } else {
                joined.rx.as_mut()
            };
            match receiver.map(|receiver| receiver.open(frame)) {
                Some(Ok((plain, _))) => {
                    self.counters.opened += 1;
                    plain
                }
                _ => {
                    self.counters.dropped += 1;
                    return;
                }
            }
        } else {
            frame.to_vec()
        };
        let Ok(header) = Header::parse(&plain) else { return };
        let Ok(ethernet) = llc::to_ethernet(&header, &plain[header.length..]) else { return };
        let kind = u16::from_be_bytes([ethernet[12], ethernet[13]]);
        // A group frame of this station's own, sent back by the access
        // point: not taken again.
        if ethernet[6..12] == self.mac {
            return;
        }
        if kind == eapol::ETHERTYPE {
            return self.eapol(&ethernet[llc::ETHERNET_HEADER..]);
        }
        // Data only under the keys: unprotected data is not taken from a
        // network that has them. An open network has none: its data comes
        // in the clear (k218-wifi-2).
        let open = self.joined.as_ref().is_some_and(|joined| joined.open);
        if control.has(flag::PROTECTED) == open || self.phase != Phase::Connected {
            self.counters.dropped += 1;
            return;
        }
        if self.delivered.len() < 256 {
            self.delivered.push_back(ethernet);
        } else {
            self.counters.dropped += 1;
        }
    }

    fn eapol(&mut self, body: &[u8]) {
        if !matches!(self.phase, Phase::Handshake { .. } | Phase::Connected) {
            return;
        }
        let Some(supplicant) = self.joined.as_mut().and_then(|joined| joined.supplicant.as_mut()) else { return };
        match supplicant.receive(body) {
            Ok(Step::Send(reply)) => self.send_eapol(&reply),
            Ok(Step::Install(reply, keys)) => {
                // Message 4 goes before the keys are installed: in the
                // clear the first time (the access point installs its
                // keys when it has it), under the old keys on a rekey.
                self.send_eapol(&reply);
                let Some(joined) = self.joined.as_mut() else { return };
                joined.tx = Some(Sender::new(&keys.tk, 0));
                joined.rx = Some(Receiver::new(&keys.tk));
                if let Ok(gtk) = <[u8; 16]>::try_from(&keys.group.key[..]) {
                    joined.group[usize::from(keys.group.id & 3)] = Some(Receiver::with_start(&gtk, keys.group.rsc));
                }
                if let Some(igtk) = keys.group.igtk.as_ref() {
                    joined.igtk[usize::from(igtk.id & 1)] = Some(bip::Receiver::new(igtk));
                }
                joined.heard = self.clock_hint;
                self.phase = Phase::Connected;
                self.failure = None;
            }
            Ok(Step::Group(reply, group)) => {
                self.send_eapol(&reply);
                let Some(joined) = self.joined.as_mut() else { return };
                if let Ok(gtk) = <[u8; 16]>::try_from(&group.key[..]) {
                    joined.group[usize::from(group.id & 3)] = Some(Receiver::with_start(&gtk, group.rsc));
                }
                if let Some(igtk) = group.igtk.as_ref() {
                    joined.igtk[usize::from(igtk.id & 1)] = Some(bip::Receiver::new(igtk));
                }
            }
            Err(Error::Downgrade) => {
                self.leave();
                self.fail(Failure::Downgrade);
            }
            // Dropped, as the standard says: the access point sends again
            // or gives up.
            Err(_) => self.counters.dropped += 1,
        }
    }

    fn send_eapol(&mut self, eapol: &[u8]) {
        let Some(bssid) = self.bssid() else { return };
        let mut ethernet = Vec::with_capacity(llc::ETHERNET_HEADER + eapol.len());
        ethernet.extend_from_slice(&bssid);
        ethernet.extend_from_slice(&self.mac);
        ethernet.extend_from_slice(&eapol::ETHERTYPE.to_be_bytes());
        ethernet.extend_from_slice(eapol);
        let _ = self.send_frame(&ethernet);
    }

    /// An Ethernet frame from the network service: sent to the access
    /// point under the pairwise key. `Unexpected` if not connected.
    pub fn send_ethernet(&mut self, ethernet: &[u8]) -> Result<(), Error> {
        if self.phase != Phase::Connected {
            return Err(Error::Unexpected);
        }
        self.send_frame(ethernet)
    }

    /// Sealed if the pairwise key is installed, in the clear if not (the
    /// handshake's own frames only).
    fn send_frame(&mut self, ethernet: &[u8]) -> Result<(), Error> {
        let bssid = self.bssid().ok_or(Error::Unexpected)?;
        let sequence = self.next_sequence();
        let plain = llc::from_ethernet(ethernet, self.mac, bssid, None, sequence)?;
        let joined = self.joined.as_mut().ok_or(Error::Unexpected)?;
        let frame = match joined.tx.as_mut() {
            Some(tx) => {
                let sealed = tx.seal(&plain)?;
                self.counters.sealed += 1;
                sealed
            }
            None => plain,
        };
        self.out.push_back(Out::Send(frame));
        Ok(())
    }
}
