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
//!
//! Enterprise networks (k218-eap-1, `join_enterprise`): 802.1X (AKM 1)
//! or 802.1X-SHA256 (AKM 5), the latter first. Once associated the
//! station sends EAPOL-Start and `eap::Peer` answers the network's EAP:
//! EAP-TLS with TLS 1.3, the server's certificate checked against the
//! network's pinned CA and name (no join without both), the station's own
//! certificate signed for through the keyring. The MSK's first 32 bytes
//! are the PMK; the 4-way handshake follows as for a PSK. Not roamed
//! (that would be EAP again, or PMKSA caching: not done here). PEAP and
//! EAP-TTLS (k218-auth-1) the same way, the password asked for only once
//! the server's certificate has been checked.
//!
//! Fast BSS transition (802.11r, k218-auth-1): a network whose beacons
//! carry a Mobility Domain element and offer FT-PSK or FT-802.1X is
//! joined with FT - its first association names the mobility domain,
//! the PMK is PMK-R1 (`ft`), message 3 must carry the MDE and FTE of the
//! association's response. A roam to another access point of the same
//! mobility domain is then an FT authentication and reassociation, keys
//! in them, no 4-way handshake. Never a plain roam instead: an FT
//! connection that cannot roam with FT does not roam.

use crate::bip;
use crate::ccmp::{self, Receiver, Sender};
use crate::eap;
use crate::element::{Rsn, AKM_8021X, AKM_8021X_SHA256, AKM_FT_8021X, AKM_FT_PSK, AKM_PSK, AKM_PSK_SHA256, AKM_SAE};
use crate::ft::{self, Fte, Mde};
use crate::frame::{self, flag, subtype, Auth, AssocResponse, Beacon, Header, Kind};
use crate::bip::Igtk;
use crate::handshake::{FtExpected, GroupKey, Step, Supplicant};
use crate::keys::{self, Akm, Ptk};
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
/// Scanning while connected (k218-wifi-3): each other channel is visited
/// this long (ms; a probe's answer comes at once), with this long back
/// on the network's own channel between two - its beacons and frames
/// still heard. The access point is told the station dozes while away
/// (a Null frame with Power Management set) and keeps its frames.
pub const AWAY_DWELL: u64 = 50;
pub const HOME_BETWEEN: u64 = 100;
/// Ethernet frames from the network service kept while away, sent once
/// back; more are dropped.
pub const HELD_MAX: usize = 32;
/// PMKSA caching (k218-wifi-3): SAE's PMKs kept for this many access
/// points of the network joined, so that going back to one needs no new
/// SAE exchange.
pub const PMKSA_MAX: usize = 4;
/// Status 53: the PMKID is not one the access point has.
const INVALID_PMKID: u16 = 53;
/// Reason 8: leaving the BSS - said to the access point roamed away from.
const REASON_LEAVING: u16 = 8;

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
    /// Whether its Extended Capabilities say Beacon Protection Enabled
    /// (k218-wifi-3): its beacons come under a BIGTK.
    pub beacon_protection: bool,
    /// Its Mobility Domain element's body (k218-auth-1): MDID and FT
    /// capability - fast BSS transition among the access points with the
    /// same.
    pub mde: Option<[u8; 3]>,
}

impl Network {
    /// What it asks of a station, in words.
    pub fn security(&self) -> &'static str {
        let akm = self.rsn.as_ref().and_then(|rsn| Rsn::parse(rsn.get(2..)?).ok()).map(|rsn| rsn.akm);
        match akm {
            Some(akm) if akm.contains(&AKM_SAE) && (akm.contains(&AKM_PSK) || akm.contains(&AKM_PSK_SHA256) || akm.contains(&AKM_FT_PSK)) => "WPA2/WPA3-Personal",
            Some(akm) if akm.contains(&AKM_SAE) => "WPA3-Personal",
            Some(akm) if akm.contains(&AKM_PSK) || akm.contains(&AKM_PSK_SHA256) || akm.contains(&AKM_FT_PSK) => "WPA2-Personal",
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
    /// An Enterprise join without the network's CA, server name or an
    /// identity (k218-eap-1): refused before anything is sent - without
    /// them any server could say it is the network's.
    NotPinned,
    /// An Enterprise network's 802.1X/EAP-TLS ended so (k218-eap-1).
    Eap(eap::Why),
    /// Joined as Enterprise, and the network of that name is not; or
    /// with a passphrase, and it is Enterprise.
    NotEnterprise,
    Enterprise,
    /// Fast BSS transition (k218-auth-1) did not check: an access point
    /// of an FT network whose association response lacked the mobility
    /// domain or the key holders' IDs, or a roam's answer with another
    /// mobility domain, nonce, key holder or a MIC that does not check.
    /// Left - never joined or roamed without FT instead.
    FastTransition,
}

impl Failure {
    pub fn describe(self) -> String {
        match self {
            Failure::NotFound => String::from("no network of that name answered"),
            Failure::NotSupported => String::from("the network asks for security this station does not do (WPA2- and WPA3-Personal, and Enterprise with EAP-TLS, PEAP and EAP-TTLS, are done)"),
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
            Failure::NotPinned => String::from("an Enterprise network is joined only with its CA certificate, its server's name and an identity: refused"),
            Failure::Eap(why) => why.describe(),
            Failure::NotEnterprise => String::from("the network is not an Enterprise (802.1X) network"),
            Failure::Enterprise => String::from("the network is an Enterprise (802.1X) network: it needs an identity and certificates, not a passphrase"),
            Failure::FastTransition => String::from("the access point's fast transition (802.11r) did not check: left"),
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

/// What the station counted: of one connection (`Station::counters`, from
/// its join) or since it started (`Station::totals`) - k218-wifi-3.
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
    /// Roams within the network (k218-wifi-3): reassociations to another
    /// access point of it that ended connected.
    pub roams: u64,
    /// Beacon protection (k218-wifi-3): beacons in the access point's name
    /// that did not check under the BIGTK - no MME, a bad MIC, a replay -
    /// and were ignored (no beacon loss reset, no signal taken).
    pub beacons_forged: u64,
    /// Protected management frames from the access point while the
    /// station has no keys with it (k218-wifi-3): nothing to open them
    /// with - an access point's SA Query to an association the station
    /// had before a lost link, while it joins again. Not forged: not
    /// readable.
    pub unreadable: u64,
    /// 4-way handshakes that ended with keys installed (a rekey's message
    /// 3 again not counted), and roams by fast BSS transition - keys from
    /// the reassociation, no handshake (k218-auth-1).
    pub handshakes: u64,
    pub fast_roams: u64,
    /// The network's 802.1X reauthentications answered while connected
    /// (k218-auth-1): EAP again, then a 4-way handshake under the new
    /// PMK.
    pub reauthentications: u64,
}

impl Counters {
    /// What was counted since `base`: each counter less its value then.
    pub fn since(self, base: Counters) -> Counters {
        Counters {
            sealed: self.sealed.saturating_sub(base.sealed),
            opened: self.opened.saturating_sub(base.opened),
            dropped: self.dropped.saturating_sub(base.dropped),
            forged: self.forged.saturating_sub(base.forged),
            sa_queries: self.sa_queries.saturating_sub(base.sa_queries),
            roams: self.roams.saturating_sub(base.roams),
            beacons_forged: self.beacons_forged.saturating_sub(base.beacons_forged),
            unreadable: self.unreadable.saturating_sub(base.unreadable),
            handshakes: self.handshakes.saturating_sub(base.handshakes),
            fast_roams: self.fast_roams.saturating_sub(base.fast_roams),
            reauthentications: self.reauthentications.saturating_sub(base.reauthentications),
        }
    }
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
    /// An Enterprise network's settings (`join_enterprise`, k218-eap-1).
    enterprise: Option<eap::Enterprise>,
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
    /// The access point's signal, averaged over its beacons (dBm, k218-wifi-3):
    /// what roaming compares.
    signal: i16,
    /// SAE's password, kept while joined to make a new exchange with
    /// another access point of the network when roaming (wiped when
    /// dropped); empty for PSK, whose PMK is the same for all of them.
    password: Vec<u8>,
    /// Roaming (k218-wifi-3): the access point left, reassociated from;
    /// and whether the PMK came from the PMKSA cache (no SAE exchange),
    /// its PMKID in the reassociation's RSN element.
    roamed_from: Option<Mac>,
    pmkid: Option<[u8; 16]>,
    /// Beacon protection agreed (k218-wifi-3: the network's beacons said
    /// it, and management frame protection), and the BIGTKs by key ID (6
    /// and 7).
    beacons: bool,
    bigtk: [Option<bip::Receiver>; 2],
    /// Enterprise (k218-eap-1): the settings until associated, then the
    /// EAP peer; EAPOL-Starts sent, and when the next is due.
    enterprise: Option<eap::Enterprise>,
    eap: Option<eap::Peer>,
    starts: u8,
    start_next: u64,
    /// Fast BSS transition (k218-auth-1), when the AKM is FT's.
    ft: Option<FtState>,
}

/// An FT connection's state (k218-auth-1).
struct FtState {
    mde: Mde,
    /// From the first association's response: the R0KH's ID and the
    /// FTE whole (message 2 sends it, message 3 must carry it).
    r0kh_id: Vec<u8>,
    fte: Vec<u8>,
    /// PMK-R0 once made: at association with a PSK, after EAP for
    /// 802.1X. Kept for the mobility domain's other access points.
    r0: Option<ft::PmkR0>,
    /// A roam under way: our SNonce and the FT authentication sent; then
    /// the access point's ANonce and R1KH-ID, PMK-R1, the PTK and the
    /// reassociation request's elements.
    snonce: [u8; 32],
    auth: Vec<u8>,
    anonce: [u8; 32],
    r1kh_id: Mac,
    r1: Option<ft::PmkR1>,
    ptk: Option<Ptk>,
    request: Vec<u8>,
}

impl FtState {
    fn new(mde: Mde) -> FtState {
        FtState { mde, r0kh_id: Vec::new(), fte: Vec::new(), r0: None, snonce: [0; 32], auth: Vec::new(), anonce: [0; 32], r1kh_id: [0; 6], r1: None, ptk: None, request: Vec::new() }
    }

    /// A roam by FT under way (its authentication sent, or answered).
    fn roaming(&self) -> bool {
        !self.auth.is_empty()
    }
}

impl Joined {
    #[allow(clippy::too_many_arguments)] // (each a part of what was joined)
    fn new(network: Network, akm: Akm, ours: Vec<u8>, open: bool, pmk: [u8; 32], sae: Option<Sae>, pmf: bool, now: u64) -> Joined {
        let signal = i16::from(network.signal);
        let beacons = pmf && network.beacon_protection;
        Joined {
            network,
            akm,
            ours,
            open,
            pmk,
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
            signal,
            password: Vec::new(),
            roamed_from: None,
            pmkid: None,
            beacons,
            bigtk: [None, None],
            enterprise: None,
            eap: None,
            starts: 0,
            start_next: 0,
            ft: None,
        }
    }

    /// Whether its beacons are checked now: agreed, and a BIGTK installed.
    fn checks_beacons(&self) -> bool {
        self.beacons && self.bigtk.iter().any(Option::is_some)
    }
}

/// A PMK an SAE exchange gave with one access point, and its PMKID.
struct Pmksa {
    bssid: Mac,
    pmkid: [u8; 16],
    pmk: [u8; 32],
}

impl Drop for Pmksa {
    fn drop(&mut self) {
        crypto::ct::wipe(&mut self.pmk);
    }
}

/// A scan while connected (k218-wifi-3): the next channel to visit, the
/// channel the station is away on (and since when), and until when the
/// present step lasts.
#[derive(Clone, Copy)]
struct Background {
    next: u8,
    away: Option<u64>,
    until: u64,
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
        crypto::ct::wipe(&mut self.password);
    }
}

pub struct Station {
    mac: Mac,
    phase: Phase,
    networks: Vec<Network>,
    wanted: Option<Wanted>,
    joined: Option<Joined>,
    failure: Option<Failure>,
    /// The first EAPOL frame dropped for how it came (k218-auth-1): said
    /// once, so that an access point that sends one so is seen.
    notice: Option<&'static str>,
    noticed: bool,
    /// Whether a scan has ended since `scan` or `join` asked for one.
    scanned: bool,
    sequence: u16,
    nonces: fn() -> [u8; 32],
    out: VecDeque<Out>,
    delivered: VecDeque<Vec<u8>>,
    /// The counters since the start, and their values when the present
    /// connection's join was asked (k218-wifi-3).
    counters: Counters,
    connection: Counters,
    /// The time of the last call that gave one (ms): for the paths that
    /// are not given it (data, EAPOL), when the access point was heard.
    clock_hint: u64,
    /// A scan while connected, and the frames held while away from the
    /// network's channel (k218-wifi-3).
    background: Option<Background>,
    held: VecDeque<Vec<u8>>,
    /// Scans ended since the start: whoever looks at `networks` knows
    /// whether they are new.
    scans: u64,
    /// SAE's PMKs by access point, for roaming back without SAE.
    pmksa: Vec<Pmksa>,
}

impl Station {
    /// The station with the card's address `mac`; `nonces` gives 32
    /// random bytes a call (the system's random source).
    pub fn new(mac: Mac, nonces: fn() -> [u8; 32]) -> Station {
        Station {
            mac,
            phase: Phase::Idle,
            networks: Vec::new(),
            wanted: None,
            joined: None,
            failure: None,
            notice: None,
            noticed: false,
            scanned: false,
            sequence: 0,
            nonces,
            out: VecDeque::new(),
            delivered: VecDeque::new(),
            counters: Counters::default(),
            connection: Counters::default(),
            clock_hint: 0,
            background: None,
            held: VecDeque::new(),
            scans: 0,
            pmksa: Vec::new(),
        }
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

    /// Whether nothing is in progress: a scan or a join has ended (a
    /// scan while connected too, k218-wifi-3).
    pub fn is_settled(&self) -> bool {
        matches!(self.phase, Phase::Idle | Phase::Connected) && self.background.is_none()
    }

    /// Whether a roam is under way (k218-wifi-3): the network's
    /// connection left for another access point of it, not yet joined
    /// there. The network service's link stays up meanwhile.
    pub fn is_roaming(&self) -> bool {
        !matches!(self.phase, Phase::Idle | Phase::Connected | Phase::Scanning { .. }) && self.joined.as_ref().is_some_and(|joined| joined.roamed_from.is_some())
    }

    /// Whether the station is away from its network's channel, scanning.
    pub fn is_away(&self) -> bool {
        self.background.is_some_and(|background| background.away.is_some())
    }

    /// The last connection's roam, once connected: the access point left,
    /// and whether the PMKSA cache spared an SAE exchange.
    pub fn roamed(&self) -> Option<(Mac, bool)> {
        let joined = self.joined.as_ref()?;
        Some((joined.roamed_from?, joined.pmkid.is_some()))
    }

    /// The access point's signal averaged over its beacons (dBm), while
    /// connected.
    pub fn signal(&self) -> Option<i8> {
        let joined = self.joined.as_ref().filter(|_| self.phase == Phase::Connected)?;
        Some(joined.signal.clamp(-128, 127) as i8)
    }

    /// How many scans have ended since the station started.
    pub fn scans(&self) -> u64 {
        self.scans
    }

    /// What the station dropped that an access point should not have
    /// sent so, once (k218-auth-1): for the log. Taken.
    pub fn take_notice(&mut self) -> Option<&'static str> {
        self.notice.take()
    }

    fn notice_once(&mut self, what: &'static str) {
        if !self.noticed {
            self.noticed = true;
            self.notice = Some(what);
        }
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

    /// What was counted for the connection made (or being made, or ended
    /// last) since its join was asked (k218-wifi-3): a later connection
    /// does not show an earlier one's forged frames. A roam is the same
    /// connection.
    pub fn counters(&self) -> Counters {
        self.counters.since(self.connection)
    }

    /// What was counted since the station started.
    pub fn totals(&self) -> Counters {
        self.counters
    }

    /// Looks for networks on every channel. Only when nothing else is in
    /// progress. Connected, the connection stays (k218-wifi-3): each other
    /// channel is visited `AWAY_DWELL` ms, back home `HOME_BETWEEN` ms
    /// between two, the access point told to keep our frames meanwhile.
    pub fn scan(&mut self, now: u64) -> Result<(), Error> {
        match self.phase {
            Phase::Idle => self.start_scan(now),
            Phase::Connected if self.background.is_none() => {
                self.networks.clear();
                self.scanned = false;
                self.background = Some(Background { next: *CHANNELS.start(), away: None, until: now });
                self.scan_step(now);
            }
            _ => return Err(Error::Unexpected),
        }
        Ok(())
    }

    /// A scan while connected, one step: back home from a channel, on to
    /// the next, or done.
    fn scan_step(&mut self, now: u64) {
        let Some(background) = self.background else { return };
        if now < background.until {
            return;
        }
        let Some(home) = self.joined.as_ref().map(|joined| joined.network.channel) else {
            self.background = None;
            return;
        };
        if let Some(since) = background.away {
            self.come_home(home, since, now);
            self.background = Some(Background { away: None, until: now + HOME_BETWEEN, ..background });
            return;
        }
        if background.next > *CHANNELS.end() {
            self.background = None;
            self.scan_ended();
            return;
        }
        let channel = background.next;
        let sequence = self.next_sequence();
        let probe = frame::probe_request(self.mac, &[], &RATES, sequence);
        let away = if channel == home {
            None
        } else {
            // Dozing, as far as the access point knows: it keeps our frames.
            if let Some(bssid) = self.bssid() {
                let sequence = self.next_sequence();
                self.out.push_back(Out::Send(frame::null_data(self.mac, bssid, true, sequence)));
            }
            self.out.push_back(Out::Tune(channel));
            Some(now)
        };
        if let Ok(probe) = probe {
            self.out.push_back(Out::Send(probe));
        }
        self.background = Some(Background { next: channel + 1, away, until: now + AWAY_DWELL });
    }

    /// Back on the network's channel: awake again (the access point sends
    /// what it kept), the frames held sent, and the time away not counted
    /// as the access point unheard.
    fn come_home(&mut self, home: u8, since: u64, now: u64) {
        self.out.push_back(Out::Tune(home));
        if let Some(bssid) = self.bssid() {
            let sequence = self.next_sequence();
            self.out.push_back(Out::Send(frame::null_data(self.mac, bssid, false, sequence)));
        }
        if let Some(joined) = self.joined.as_mut() {
            joined.heard = joined.heard.saturating_add(now.saturating_sub(since));
        }
        while let Some(ethernet) = self.held.pop_front() {
            let _ = self.send_frame(&ethernet);
        }
    }

    /// A scan has ended: the networks strongest first, and counted.
    fn scan_ended(&mut self) {
        self.scanned = true;
        self.scans += 1;
        self.networks.sort_by(|a, b| b.signal.cmp(&a.signal));
    }

    /// A scan while connected stopped (the connection ended, or left):
    /// what it held is dropped.
    fn stop_background(&mut self) {
        if self.background.take().is_some() {
            self.counters.dropped += self.held.len() as u64;
        }
        self.held.clear();
    }

    /// Roams to `target`, another access point of the network joined
    /// (k218-wifi-3): the same SSID and RSN element. The access point left
    /// is told (Disassociation, reason 8; sealed under 802.11w), then the
    /// station authenticates with `target` - open system for PSK, whose
    /// PMK it keeps; for SAE a new exchange with the password kept, or
    /// none if the PMKSA cache has a PMK for it (its PMKID in the
    /// Reassociation Request) - reassociates and makes new keys with the
    /// 4-way handshake. An FT connection (k218-auth-1) roams by fast
    /// transition only, and only within its mobility domain: an FT
    /// authentication and reassociation, no handshake (`Unsupported` for
    /// an access point of another domain). If it fails, the connection
    /// has ended, as any other (`failure`).
    pub fn roam(&mut self, target: &Network, now: u64) -> Result<(), Error> {
        if self.phase != Phase::Connected || self.background.is_some() {
            return Err(Error::Unexpected);
        }
        let joined = self.joined.as_ref().ok_or(Error::Unexpected)?;
        // (Enterprise without FT: EAP again with the other access point,
        // or PMKSA caching - not done.)
        if matches!(joined.akm, Akm::Ieee8021x | Akm::Ieee8021xSha256) {
            return Err(Error::Unsupported);
        }
        let current = &joined.network;
        if target.bssid == current.bssid || target.ssid != current.ssid || target.rsn != current.rsn || target.privacy != current.privacy {
            return Err(Error::Unexpected);
        }
        // FT: within the mobility domain, with PMK-R0 made - never a plain
        // roam instead.
        if let Some(state) = joined.ft.as_ref() {
            if target.mde.map(|mde| mde[..2] == state.mde.mdid) != Some(true) || state.r0.is_none() {
                return Err(Error::Unsupported);
            }
        }
        let Some(mut old) = self.joined.take() else { return Err(Error::Unexpected) };
        let from = old.network.bssid;
        let sequence = self.next_sequence();
        let mut farewell = Header::management(subtype::DISASSOC, from, self.mac, from, sequence).to_bytes();
        farewell.extend_from_slice(&REASON_LEAVING.to_le_bytes());
        if let (true, Some(tx)) = (old.pmf, old.tx.as_mut()) {
            if let Ok(sealed) = tx.seal(&farewell) {
                farewell = sealed;
            }
        }
        self.out.push_back(Out::Send(farewell));
        self.delivered.clear();
        let mut next = Joined::new(target.clone(), old.akm, old.ours.clone(), old.open, old.pmk, None, old.pmf, now);
        next.password = core::mem::take(&mut old.password);
        next.roamed_from = Some(from);
        // FT-802.1X: the EAP peer goes along, for the network's
        // reauthentication at the next access point (k218-auth-1).
        next.eap = old.eap.take();
        if let Some(mut state) = old.ft.take() {
            let r0 = state.r0.take();
            // The target's own MDE (its beacon's): the same MDID, its
            // capability bits perhaps other - what its answers must carry.
            let mde = target.mde.map_or(state.mde, |mde| Mde { mdid: [mde[0], mde[1]], capability: mde[2] });
            let mut fresh = FtState::new(mde);
            fresh.r0kh_id = core::mem::take(&mut state.r0kh_id);
            fresh.snonce = (self.nonces)();
            let auth = r0.as_ref().map(|r0| self.ft_auth(&old.ours, &fresh, r0));
            fresh.r0 = r0;
            match auth {
                Some(Ok(auth)) => fresh.auth = auth,
                // (The old connection is already left: ended, said so -
                // the review's finding.)
                _ => {
                    self.fail(Failure::FastTransition);
                    return Err(Error::Failed);
                }
            }
            next.ft = Some(fresh);
        }
        if old.akm == Akm::Sae {
            match self.pmksa.iter().find(|cached| cached.bssid == target.bssid) {
                Some(cached) => {
                    next.pmk = cached.pmk;
                    next.pmkid = Some(cached.pmkid);
                    next.ours = with_pmkid(&old.ours, Some(cached.pmkid));
                }
                None => next.sae = Some(self.new_sae(&next.password, target).map_err(|_| Error::Failed)?),
            }
        }
        drop(old);
        self.out.push_back(Out::Tune(target.channel));
        self.joined = Some(next);
        self.authenticate(1, now);
        Ok(())
    }

    /// The body of FT's authentication request (13.8.2): the RSN element
    /// naming PMKR0Name, the MDE, an FTE with our SNonce and the R0KH-ID.
    fn ft_auth(&self, ours: &[u8], state: &FtState, r0: &ft::PmkR0) -> Result<Vec<u8>, Error> {
        let mut body = Vec::with_capacity(200);
        body.extend_from_slice(&ft::AUTH_FT.to_le_bytes());
        body.extend_from_slice(&1u16.to_le_bytes());
        body.extend_from_slice(&0u16.to_le_bytes());
        body.extend_from_slice(&with_pmkid(ours, Some(r0.name)));
        body.extend_from_slice(&state.mde.to_element());
        body.extend_from_slice(&Fte { snonce: state.snonce, r0kh_id: Some(state.r0kh_id.clone()), ..Fte::default() }.to_element()?);
        Ok(body)
    }

    /// The access point's FT authentication answer (13.8.3): the same
    /// mobility domain, our SNonce and R0KH-ID back, PMKR0Name named;
    /// PMK-R1 for its R1KH-ID and the PTK made, and the reassociation's
    /// elements under the MIC. Anything else is `FastTransition`.
    fn ft_answer(&mut self, rest: &[u8]) -> Result<(), Failure> {
        let mac = self.mac;
        let joined = self.joined.as_mut().ok_or(Failure::FastTransition)?;
        let bssid = joined.network.bssid;
        let state = joined.ft.as_mut().ok_or(Failure::FastTransition)?;
        let elements = crate::element::Elements::new(rest).map_err(|_| Failure::FastTransition)?;
        let r0 = state.r0.as_ref().ok_or(Failure::FastTransition)?;
        let rsn = elements.get(crate::element::RSN).and_then(|body| Rsn::parse(body).ok()).ok_or(Failure::FastTransition)?;
        let fte = elements.get(ft::FTE).and_then(|body| Fte::parse(body).ok()).ok_or(Failure::FastTransition)?;
        let same_domain = elements.get(ft::MDE) == Some(&state.mde.body()[..]);
        let r1kh_id = fte.r1kh_id.ok_or(Failure::FastTransition)?;
        if !same_domain || rsn.pmkids != [r0.name] || fte.snonce != state.snonce || fte.r0kh_id.as_deref() != Some(&state.r0kh_id[..]) {
            return Err(Failure::FastTransition);
        }
        let r1 = ft::pmk_r1(r0, r1kh_id, mac);
        let ptk = ft::ptk(&r1.key, &state.snonce, &fte.anonce, &bssid, &mac);
        let rsne = with_pmkid(&joined.ours, Some(r1.name));
        let mde = state.mde.to_element();
        let mut request = Fte { element_count: 3, anonce: fte.anonce, snonce: state.snonce, r1kh_id: Some(r1kh_id), r0kh_id: Some(state.r0kh_id.clone()), ..Fte::default() }.to_element().map_err(|_| Failure::FastTransition)?;
        let mic = ft::mic(&ptk.kck, &mac, &bssid, ft::SEQUENCE_REQUEST, &rsne, &mde, &request);
        request[4..20].copy_from_slice(&mic);
        state.request = [rsne, mde, request].concat();
        state.anonce = fte.anonce;
        state.r1kh_id = r1kh_id;
        state.r1 = Some(r1);
        state.ptk = Some(ptk);
        Ok(())
    }

    /// The reassociation response of an FT roam (13.8.5): the access
    /// point's RSN element (its beacon's, naming PMKR1Name), the MDE, and
    /// an FTE with the nonces and key holders sent, under the MIC with
    /// the KCK, carrying the group keys under the KEK. The keys installed:
    /// connected, no 4-way handshake.
    fn ft_reassociated(&mut self, elements: &crate::element::Elements<'_>, rsne: &[u8], now: u64) -> Result<(), Failure> {
        let (mac, nonces) = (self.mac, self.nonces);
        let joined = self.joined.as_mut().ok_or(Failure::FastTransition)?;
        let bssid = joined.network.bssid;
        let (akm, pmf, beacons) = (joined.akm, joined.pmf, joined.beacons);
        let theirs = joined.network.rsn.clone().unwrap_or_default();
        let state = joined.ft.as_mut().ok_or(Failure::FastTransition)?;
        let (Some(ptk), Some(r1)) = (state.ptk.as_ref(), state.r1.as_ref()) else { return Err(Failure::FastTransition) };
        let fte_body = elements.get(ft::FTE).ok_or(Failure::FastTransition)?;
        let fte = Fte::parse(fte_body).map_err(|_| Failure::FastTransition)?;
        let rsn = Rsn::parse(rsne.get(2..).unwrap_or_default()).map_err(|_| Failure::FastTransition)?;
        let beacon = crate::handshake::first_rsn(&theirs).ok_or(Failure::FastTransition)?;
        // The beacon's element with PMKR1Name: nothing else offered now.
        if rsn != (Rsn { pmkids: alloc::vec![r1.name], ..beacon }) {
            return Err(Failure::FastTransition);
        }
        let mde = state.mde.to_element();
        let same = elements.get(ft::MDE) == Some(&mde[2..]) && fte.element_count == 3 && fte.anonce == state.anonce && fte.snonce == state.snonce && fte.r1kh_id == Some(state.r1kh_id) && fte.r0kh_id.as_deref() == Some(&state.r0kh_id[..]);
        if !same {
            return Err(Failure::FastTransition);
        }
        // The MIC over the FTE as it came, its MIC zero.
        let mut zeroed = [&[ft::FTE, fte_body.len() as u8][..], fte_body].concat();
        zeroed[4..20].fill(0);
        let mic = ft::mic(&ptk.kck, &mac, &bssid, ft::SEQUENCE_RESPONSE, rsne, &mde, &zeroed);
        if !crypto::ct::equal(&mic, &fte.mic) {
            return Err(Failure::FastTransition);
        }
        let group = ft_group(&ptk.kek, &fte, pmf.then(|| crate::handshake::first_rsn(&theirs).and_then(|rsn| rsn.group_management).and_then(bip::Cipher::from_suite).unwrap_or(bip::Cipher::Cmac128)), beacons)?;
        // A 4-way handshake later (a PTK rekey, 12.7.6.4): message 2 sends
        // the RSN element with PMKR1Name, the MDE and this response's FTE,
        // and message 3 must carry them - else a downgrade.
        state.fte = [&[ft::FTE, fte_body.len() as u8][..], fte_body].concat();
        let ours = [with_pmkid(&joined.ours, Some(r1.name)), mde.clone(), state.fte.clone()].concat();
        let expected = FtExpected { rsn: rsn.clone(), mde, fte: state.fte.clone() };
        let supplicant = Supplicant::new(akm, r1.key, mac, bssid, &ours, &theirs, nonces).with_ft(expected).after_fast_transition(ptk.clone(), state.anonce, &group);
        joined.supplicant = Some(if beacons { supplicant.with_beacon_protection() } else { supplicant });
        joined.tx = Some(Sender::new(&ptk.tk, 0));
        joined.rx = Some(Receiver::new(&ptk.tk));
        // What is left of the roam: PMK-R0 stays, the rest goes.
        state.auth.clear();
        state.request.clear();
        state.ptk = None;
        state.r1 = None;
        install_group(joined, &group);
        joined.heard = now;
        self.counters.roams += 1;
        self.counters.fast_roams += 1;
        self.phase = Phase::Connected;
        self.failure = None;
        Ok(())
    }

    /// FT's first association (12.4.2): the response's MDE ours and an
    /// FTE naming the R0KH and R1KH; for FT-PSK, PMK-R0 and PMK-R1 made
    /// now and the 4-way handshake made ready (802.1X: after EAP).
    fn ft_associated(&mut self, elements: &crate::element::Elements<'_>) -> Result<(), Failure> {
        let joined = self.joined.as_mut().ok_or(Failure::FastTransition)?;
        let state = joined.ft.as_mut().ok_or(Failure::FastTransition)?;
        let fte_body = elements.get(ft::FTE).ok_or(Failure::FastTransition)?;
        let fte = Fte::parse(fte_body).map_err(|_| Failure::FastTransition)?;
        if elements.get(ft::MDE) != Some(&state.mde.body()[..]) {
            return Err(Failure::FastTransition);
        }
        let (Some(r0kh_id), Some(r1kh_id)) = (fte.r0kh_id, fte.r1kh_id) else { return Err(Failure::FastTransition) };
        state.r0kh_id = r0kh_id;
        state.r1kh_id = r1kh_id;
        state.fte = [&[ft::FTE, fte_body.len() as u8][..], fte_body].concat();
        if joined.akm == Akm::FtPsk {
            let mut xxkey = joined.pmk;
            crypto::ct::wipe(&mut joined.pmk);
            let made = self.ft_handshake(&xxkey);
            crypto::ct::wipe(&mut xxkey);
            return made;
        }
        Ok(())
    }

    /// FT's key hierarchy from XXKey (the PSK, or the MSK's second half),
    /// and the 4-way handshake that ends the first association: PMK-R1 its
    /// PMK, message 2 carrying the RSN element with PMKR1Name, the MDE and
    /// the association response's FTE, message 3 checked for the same.
    fn ft_handshake(&mut self, xxkey: &[u8; 32]) -> Result<(), Failure> {
        let (mac, nonces) = (self.mac, self.nonces);
        let joined = self.joined.as_mut().ok_or(Failure::FastTransition)?;
        let state = joined.ft.as_mut().ok_or(Failure::FastTransition)?;
        let r0 = ft::pmk_r0(xxkey, &joined.network.ssid, state.mde.mdid, &state.r0kh_id, mac).map_err(|_| Failure::FastTransition)?;
        let r1 = ft::pmk_r1(&r0, state.r1kh_id, mac);
        let theirs = joined.network.rsn.clone().unwrap_or_default();
        let beacon = crate::handshake::first_rsn(&theirs).ok_or(Failure::FastTransition)?;
        let mde = state.mde.to_element();
        let ours = [with_pmkid(&joined.ours, Some(r1.name)), mde.clone(), state.fte.clone()].concat();
        let expected = FtExpected { rsn: Rsn { pmkids: alloc::vec![r1.name], ..beacon }, mde, fte: state.fte.clone() };
        let mut supplicant = Supplicant::new(joined.akm, r1.key, mac, joined.network.bssid, &ours, &theirs, nonces).with_ft(expected);
        // (A reauthentication's: what the connection's handshake had.)
        if let Some(old) = joined.supplicant.as_ref() {
            supplicant = supplicant.carrying(old);
        }
        joined.supplicant = Some(if joined.beacons { supplicant.with_beacon_protection() } else { supplicant });
        state.r0 = Some(r0);
        Ok(())
    }

    /// An SAE exchange with `network`'s access point.
    fn new_sae(&self, password: &[u8], network: &Network) -> Result<Sae, Error> {
        if network.h2e {
            Sae::new(&Pt::derive(&network.ssid, password, None), self.mac, network.bssid, None, self.nonces)
        } else {
            Sae::hunting(password, self.mac, network.bssid, None, self.nonces)
        }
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
        self.pmksa.clear();
        self.connection = self.counters;
        self.failure = None;
        self.wanted = Some(Wanted { ssid: ssid.to_vec(), pmk, password: passphrase.to_vec(), open: false, enterprise: None });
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
        self.connection = self.counters;
        self.failure = None;
        self.wanted = Some(Wanted { ssid: ssid.to_vec(), pmk: [0; 32], password: Vec::new(), open: true, enterprise: None });
        self.start_scan(now);
        Ok(())
    }

    /// Joins the Enterprise network named `ssid` (k218-eap-1): 802.1X
    /// with EAP-TLS, as `enterprise` says. Refused (`NotPinned`) without
    /// the network's CA, server name and an identity.
    pub fn join_enterprise(&mut self, ssid: &[u8], enterprise: eap::Enterprise, now: u64) -> Result<(), Failure> {
        if !(1..=crate::element::SSID_MAX).contains(&ssid.len()) {
            return Err(Failure::NotFound);
        }
        if !enterprise.is_pinned() {
            return Err(Failure::NotPinned);
        }
        self.leave();
        self.pmksa.clear();
        self.connection = self.counters;
        self.failure = None;
        self.wanted = Some(Wanted { ssid: ssid.to_vec(), pmk: [0; 32], password: Vec::new(), open: false, enterprise: Some(enterprise) });
        self.start_scan(now);
        Ok(())
    }

    /// Whether the network joined, or being joined, is an Enterprise one.
    pub fn is_enterprise(&self) -> bool {
        self.joined.as_ref().is_some_and(|joined| matches!(joined.akm, Akm::Ieee8021x | Akm::Ieee8021xSha256 | Akm::Ft8021x))
    }

    /// The AKM of the network joined, or being joined (k218-auth-1: FT's
    /// shown).
    pub fn akm(&self) -> Option<Akm> {
        self.joined.as_ref().filter(|joined| !joined.open).map(|joined| joined.akm)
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
        self.stop_background();
        self.phase = Phase::Idle;
    }

    fn fail(&mut self, why: Failure) {
        self.stop_background();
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
                self.phase = Phase::Idle;
                self.scan_ended();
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
            Phase::Handshake { until } if now >= until => {
                // Enterprise's EAP not done: why not.
                let why = self.joined.as_ref().and_then(|joined| joined.eap.as_ref()).map(eap::Peer::unfinished);
                self.fail(why.map_or(Failure::Handshake, Failure::Eap));
            }
            Phase::Handshake { .. } => self.start_again(now),
            Phase::Connected => {
                self.scan_step(now);
                self.watch(now);
            }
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
        // (Away scanning, the access point cannot be heard: counted from
        // the return - `come_home`.)
        let heard = self.joined.as_ref().map_or(now, |joined| joined.heard);
        if !self.is_away() && now.saturating_sub(heard) >= LINK_LOST_AFTER {
            self.fail(Failure::LinkLost);
        }
    }

    /// Whether the access point's beacons are checked under a BIGTK now
    /// (k218-wifi-3: beacon protection).
    pub fn checks_beacons(&self) -> bool {
        self.phase == Phase::Connected && self.joined.as_ref().is_some_and(Joined::checks_beacons)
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
                self.joined = Some(Joined::new(network, Akm::Psk, Vec::new(), true, [0; 32], None, false, now));
                return self.authenticate(1, now);
            }
            (false, false) => {}
        }
        // (`choose` takes the strongest both have: SAE first; for
        // Enterprise, 802.1X-SHA256 first.)
        let rsn = network.rsn.as_ref().and_then(|rsn| Rsn::parse(rsn.get(2..)?).ok());
        let mut wanted = wanted;
        let enterprise = wanted.enterprise.take();
        // FT (k218-auth-1) only where the beacon names a mobility domain.
        let ours: &[_] = match (enterprise.is_some(), network.mde.is_some()) {
            (true, true) => &[AKM_FT_8021X, AKM_8021X_SHA256, AKM_8021X],
            (true, false) => &[AKM_8021X_SHA256, AKM_8021X],
            (false, true) => &[AKM_SAE, AKM_FT_PSK, AKM_PSK_SHA256, AKM_PSK],
            (false, false) => &[AKM_SAE, AKM_PSK_SHA256, AKM_PSK],
        };
        let chosen = rsn.as_ref().and_then(|rsn| rsn.choose(ours));
        let Some(chosen) = chosen else {
            // Asked for one kind, and the network is the other.
            let enterprise_network = rsn.as_ref().is_some_and(|rsn| rsn.akm.iter().any(|akm| [AKM_8021X, AKM_8021X_SHA256, AKM_FT_8021X].contains(akm)));
            return self.fail(match (enterprise.is_some(), enterprise_network) {
                (true, false) => Failure::NotEnterprise,
                (false, true) => Failure::Enterprise,
                _ => Failure::NotSupported,
            });
        };
        let Some(akm) = chosen.akm.first().and_then(|&suite| Akm::from_suite(suite).ok()) else {
            return self.fail(Failure::NotSupported);
        };
        let sae = if akm == Akm::Sae {
            // (Only if no password element was found in hunting and
            // pecking's 40 rounds: about one password in 2^40.)
            let Ok(sae) = self.new_sae(&wanted.password, &network) else { return self.fail(Failure::NotSupported) };
            Some(sae)
        } else {
            None
        };
        self.out.push_back(Out::Tune(network.channel));
        let pmf = chosen.pmf();
        let mde = network.mde;
        let mut joined = Joined::new(network, akm, chosen.to_element(), false, wanted.pmk, sae, pmf, now);
        if akm.is_ft() {
            joined.ft = mde.map(|mde| FtState::new(Mde { mdid: [mde[0], mde[1]], capability: mde[2] }));
        }
        // SAE's password, for another exchange when roaming (k218-wifi-3).
        if akm == Akm::Sae {
            joined.password = wanted.password.clone();
        }
        joined.enterprise = enterprise;
        self.joined = Some(joined);
        self.authenticate(1, now);
    }

    /// The first authentication frame, or the last one again: open
    /// system's request, or SAE's commit (then its confirm, once both
    /// commits are made).
    fn authenticate(&mut self, tries: u8, now: u64) {
        let Some(joined) = self.joined.as_mut() else { return };
        let bssid = joined.network.bssid;
        let ft_auth = joined.ft.as_ref().filter(|state| state.roaming()).map(|state| state.auth.clone());
        let body = match joined.sae.as_mut() {
            // FT's authentication (k218-auth-1), sent again as it was.
            None if ft_auth.is_some() => ft_auth.map(Ok),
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
            Ok(sae::Step::Accepted { mut pmk, pmkid }) => {
                joined.pmk = pmk;
                crypto::ct::wipe(&mut pmk);
                joined.sae = None;
                // Kept for going back to this access point (k218-wifi-3).
                let cached = Pmksa { bssid, pmkid, pmk: joined.pmk };
                self.pmksa.retain(|known| known.bssid != bssid);
                if self.pmksa.len() >= PMKSA_MAX {
                    self.pmksa.remove(0);
                }
                self.pmksa.push(cached);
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
        let Some((bssid, ssid, mut ours, from, beacons)) = self.joined.as_ref().map(|joined| (joined.network.bssid, joined.network.ssid.clone(), joined.ours.clone(), joined.roamed_from, joined.beacons)) else { return };
        // FT (k218-auth-1): the first association names the mobility
        // domain; a roam's reassociation carries its elements under the
        // MIC instead.
        if let Some(state) = self.joined.as_ref().and_then(|joined| joined.ft.as_ref()) {
            if state.roaming() {
                ours = state.request.clone();
            } else {
                ours.extend_from_slice(&state.mde.to_element());
            }
        }
        let sequence = self.next_sequence();
        // Roaming, a Reassociation Request naming the access point left.
        let request = match from {
            Some(from) => frame::reassoc_request(self.mac, bssid, from, &ssid, &RATES, &ours, sequence),
            None => frame::assoc_request(self.mac, bssid, &ssid, &RATES, &ours, sequence),
        };
        if let Ok(mut request) = request {
            // Beacon protection asked for (k218-wifi-3).
            if beacons {
                request.extend_from_slice(&crate::element::beacon_protection_element());
            }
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
            if self.phase == Phase::Connected && self.bssid() == Some(header.addr2) {
                // Beacon protection (k218-wifi-3): a beacon is the access
                // point's only if it checks under the BIGTK; a probe
                // response is not protected, so it does not count either.
                // Anything else in its name is counted and ignored.
                if let Some(joined) = self.joined.as_mut().filter(|joined| joined.checks_beacons()) {
                    let checked = subtype == subtype::BEACON && joined.bigtk.iter_mut().flatten().any(|bigtk| bigtk.check(frame).is_ok());
                    if !checked {
                        if subtype == subtype::BEACON {
                            self.counters.beacons_forged += 1;
                        }
                        return;
                    }
                }
                self.heard(now);
                // Its signal, averaged: a quarter of each new beacon's.
                if let Some(joined) = self.joined.as_mut() {
                    joined.signal = (3 * joined.signal + i16::from(rx.signal)) / 4;
                }
            }
            if matches!(self.phase, Phase::Scanning { .. }) || self.background.is_some() {
                self.found(header, body, rx);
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
                // No keys with the access point yet (k218-wifi-3): sealed
                // under keys of an association the station no longer has -
                // its SA Query, coming back after a lost link. Unreadable,
                // which is not forged.
                (false, _) if !group && !protected => {
                    self.counters.unreadable += 1;
                    return;
                }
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
                // FT's answer (k218-auth-1): only that, for an FT roam.
                if self.joined.as_ref().and_then(|joined| joined.ft.as_ref()).is_some_and(|state| state.roaming()) {
                    if auth.algorithm != ft::AUTH_FT || auth.sequence != 2 {
                        return;
                    }
                    if auth.status != 0 {
                        return self.fail(Failure::AuthRefused(auth.status));
                    }
                    return match self.ft_answer(auth.rest) {
                        Ok(()) => self.associate(1, now),
                        Err(why) => {
                            self.leave();
                            self.fail(why);
                        }
                    };
                }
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
            (subtype::ASSOC_RESPONSE | subtype::REASSOC_RESPONSE, Phase::Associating { .. }) => {
                // The answer to what was sent: a reassociation when roaming.
                let roaming = self.joined.as_ref().is_some_and(|joined| joined.roamed_from.is_some());
                if (subtype == subtype::REASSOC_RESPONSE) != roaming {
                    return;
                }
                let Ok(response) = AssocResponse::parse(body) else { return };
                // The PMKSA cached is no longer the access point's (it
                // restarted, or let it expire): SAE after all.
                if response.status == INVALID_PMKID && self.joined.as_ref().is_some_and(|joined| joined.pmkid.is_some()) {
                    return self.forget_pmksa(now);
                }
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
                // FT (k218-auth-1): a roam ends here, keys in the answer; a
                // first association takes the key holders' IDs.
                if self.joined.as_ref().is_some_and(|joined| joined.ft.is_some()) {
                    let roaming = self.joined.as_ref().and_then(|joined| joined.ft.as_ref()).is_some_and(FtState::roaming);
                    let rsne = response.elements.rsn_bytes().unwrap_or_default().to_vec();
                    let done = if roaming { self.ft_reassociated(&response.elements, &rsne, now) } else { self.ft_associated(&response.elements) };
                    if let Err(why) = done {
                        self.leave();
                        return self.fail(why);
                    }
                    if roaming {
                        return;
                    }
                }
                let (mac, nonces) = (self.mac, self.nonces);
                let Some(joined) = self.joined.as_mut() else { return };
                // Open: connected now, with no keys (k218-wifi-2).
                if joined.open {
                    joined.heard = now;
                    if joined.roamed_from.is_some() {
                        self.counters.roams += 1;
                    }
                    self.phase = Phase::Connected;
                    self.failure = None;
                    return;
                }
                // Enterprise (k218-eap-1): 802.1X's EAP first, asked for
                // with EAPOL-Start; the 4-way handshake once it gives the
                // PMK.
                if let Some(enterprise) = joined.enterprise.take() {
                    let peer = eap::Peer::new(enterprise, nonces);
                    let start = peer.start();
                    joined.eap = Some(peer);
                    joined.starts = 1;
                    joined.start_next = now + eap::START_AGAIN;
                    self.phase = Phase::Handshake { until: now + eap::EAP_WAIT };
                    self.send_eapol(&start);
                    return;
                }
                // (FT-PSK: made ready by `ft_associated`.)
                if joined.ft.is_none() {
                    let theirs = joined.network.rsn.clone().unwrap_or_default();
                    let supplicant = Supplicant::new(joined.akm, joined.pmk, mac, joined.network.bssid, &joined.ours, &theirs, nonces);
                    joined.supplicant = Some(if joined.beacons { supplicant.with_beacon_protection() } else { supplicant });
                }
                // (The supplicant has its copy; this one stays for PSK's
                // roaming - the same PMK at every access point - and is
                // wiped with the connection. SAE's goes: the PMKSA cache
                // has it.)
                if joined.akm == Akm::Sae {
                    crypto::ct::wipe(&mut joined.pmk);
                }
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
            beacon_protection: beacon.elements.beacon_protection(),
            mde: beacon.elements.get(ft::MDE).and_then(|body| body.try_into().ok()),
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
            // EAPOL only to this station (k218-auth-1): a group-addressed
            // one - under the GTK every station of the network has, or in
            // the clear - may be any of them in the access point's name
            // (an EAP-Failure for everyone, reauthentications forced).
            // And EAP once the pairwise key is in: under it only - a
            // reauthentication comes under the keys in use; one in the
            // clear is anyone's. (EAPOL-Key frames carry their own MIC: a
            // message 3 sent again in the clear, its message 4 lost, is
            // the handshake's to judge.)
            let body = &ethernet[llc::ETHERNET_HEADER..];
            if group {
                self.counters.dropped += 1;
                self.notice_once("an EAPOL frame to the group was dropped: EAPOL is taken only unicast to this station");
                return;
            }
            let keyed = self.joined.as_ref().is_some_and(|joined| joined.rx.is_some());
            if keyed && !control.has(flag::PROTECTED) && matches!(eap::parse_eapol(body), Ok((eap::EAPOL_PACKET, _))) {
                self.counters.dropped += 1;
                self.notice_once("an EAP packet in the clear after the keys were installed was dropped: taken only under the pairwise key");
                return;
            }
            return self.eapol(body);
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
        // An EAP packet (k218-eap-1): the Enterprise network's 802.1X.
        if matches!(eap::parse_eapol(body), Ok((eap::EAPOL_PACKET, _))) {
            return self.eap(body);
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
                // (Only group keys not already in use: a rekey's message 3
                // carries those, and their replay counters stay.)
                let mut group = keys.group.clone();
                if !keys.fresh[1] {
                    group.igtk = None;
                }
                if !keys.fresh[2] {
                    group.bigtk = None;
                }
                if keys.fresh[0] {
                    install_group(joined, &group);
                } else {
                    install_group_keys(joined, &group);
                }
                joined.heard = self.clock_hint;
                if self.phase != Phase::Connected {
                    self.counters.handshakes += 1;
                }
                // (Message 3 again on a rekey installs again: a roam is
                // counted once, when its handshake first ends.)
                if joined.roamed_from.is_some() && self.phase != Phase::Connected {
                    self.counters.roams += 1;
                }
                self.phase = Phase::Connected;
                self.failure = None;
            }
            Ok(Step::Group(reply, group)) => {
                self.send_eapol(&reply);
                let Some(joined) = self.joined.as_mut() else { return };
                install_group(joined, &group);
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

    /// An EAP packet from the network (k218-eap-1), to the peer: its
    /// answer sent; on success the 4-way handshake made ready with the
    /// MSK's PMK; on failure the network left, saying why.
    fn eap(&mut self, body: &[u8]) {
        let now = self.clock_hint;
        let Some(peer) = self.joined.as_mut().and_then(|joined| joined.eap.as_mut()) else {
            self.counters.dropped += 1;
            return;
        };
        match peer.receive(body) {
            Ok(eap::Step::Send(frame)) => self.send_eapol(&frame),
            Ok(eap::Step::Success(msk)) => {
                let (mac, nonces) = (self.mac, self.nonces);
                // A reauthentication (the network's EAP again while
                // connected, k218-auth-1): the new PMK's 4-way handshake
                // comes under the keys in use, which stay until it ends.
                let reauthenticated = self.phase == Phase::Connected;
                let next = if reauthenticated { Phase::Connected } else { Phase::Handshake { until: now + HANDSHAKE_WAIT } };
                if reauthenticated {
                    self.counters.reauthentications += 1;
                }
                let Some(joined) = self.joined.as_mut() else { return };
                // (The peer stays, its pinned CA, name and credentials
                // with it, for the next reauthentication; dropped with the
                // connection.)
                // FT-802.1X (k218-auth-1): XXKey is the MSK's second half.
                if joined.ft.is_some() {
                    let mut xxkey = msk.xxkey();
                    drop(msk);
                    let made = self.ft_handshake(&xxkey);
                    crypto::ct::wipe(&mut xxkey);
                    if let Err(why) = made {
                        self.leave();
                        return self.fail(why);
                    }
                    self.phase = next;
                    return;
                }
                let mut pmk = msk.pmk();
                drop(msk);
                let theirs = joined.network.rsn.clone().unwrap_or_default();
                let mut supplicant = Supplicant::new(joined.akm, pmk, mac, joined.network.bssid, &joined.ours, &theirs, nonces);
                crypto::ct::wipe(&mut pmk);
                // A reauthentication: the group keys in use, and the replay
                // counter, carried into the new handshake.
                if let (true, Some(old)) = (reauthenticated, joined.supplicant.as_ref()) {
                    supplicant = supplicant.carrying(old);
                }
                joined.supplicant = Some(if joined.beacons { supplicant.with_beacon_protection() } else { supplicant });
                self.phase = next;
            }
            Ok(eap::Step::Failed(why, frame)) => {
                if let Some(frame) = frame {
                    self.send_eapol(&frame);
                }
                self.leave();
                self.fail(Failure::Eap(why));
            }
            Err(_) => self.counters.dropped += 1,
        }
    }

    /// Enterprise, associated: EAPOL-Start again while the network has
    /// said nothing (802.1X's startWhen), up to `eap::STARTS` times.
    fn start_again(&mut self, now: u64) {
        let Some(joined) = self.joined.as_mut() else { return };
        let Some(peer) = joined.eap.as_ref() else { return };
        if peer.heard() || joined.starts >= eap::STARTS || now < joined.start_next {
            return;
        }
        joined.starts += 1;
        joined.start_next = now + eap::START_AGAIN;
        let start = peer.start();
        self.send_eapol(&start);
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
        // Away scanning (k218-wifi-3): held until back, within reason.
        if self.is_away() {
            if self.held.len() >= HELD_MAX {
                self.counters.dropped += 1;
                return Err(Error::Unexpected);
            }
            self.held.push_back(ethernet.to_vec());
            return Ok(());
        }
        self.send_frame(ethernet)
    }

    /// The PMKSA cached for the access point being reassociated with was
    /// refused (status 53): dropped, and SAE made with it instead.
    fn forget_pmksa(&mut self, now: u64) {
        let Some(bssid) = self.bssid() else { return };
        self.pmksa.retain(|cached| cached.bssid != bssid);
        let Some(joined) = self.joined.as_ref() else { return };
        let (password, network) = (joined.password.clone(), joined.network.clone());
        let made = self.new_sae(&password, &network);
        let mut password = password;
        crypto::ct::wipe(&mut password);
        let Ok(sae) = made else { return self.fail(Failure::NotSupported) };
        let Some(joined) = self.joined.as_mut() else { return };
        joined.pmkid = None;
        joined.ours = with_pmkid(&joined.ours, None);
        joined.sae = Some(sae);
        joined.committed = false;
        self.authenticate(1, now);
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

/// Group keys installed: the GTK by its key ID, the IGTK and BIGTK.
fn install_group(joined: &mut Joined, group: &GroupKey) {
    if let Ok(gtk) = <[u8; 16]>::try_from(&group.key[..]) {
        joined.group[usize::from(group.id & 3)] = Some(Receiver::with_start(&gtk, group.rsc));
    }
    install_group_keys(joined, group);
}

/// The IGTK and BIGTK of `group` (those it has), not its GTK.
fn install_group_keys(joined: &mut Joined, group: &GroupKey) {
    if let Some(igtk) = group.igtk.as_ref() {
        joined.igtk[usize::from(igtk.id & 1)] = bip::Receiver::new(igtk).ok();
    }
    if let Some(bigtk) = group.bigtk.as_ref() {
        joined.bigtk[usize::from(bigtk.id & 1)] = bip::Receiver::new(bigtk).ok();
    }
}

/// The group keys of an FT reassociation response's FTE (13.8.5),
/// unwrapped with the KEK: the GTK always; the IGTK (key ID 4 or 5) with
/// management frame protection, the BIGTK (6 or 7) with beacon
/// protection - each missing one a failure, as in message 3.
fn ft_group(kek: &[u8; 16], fte: &Fte, pmf: Option<bip::Cipher>, beacons: bool) -> Result<GroupKey, Failure> {
    let bad = |_| Failure::FastTransition;
    let (id, rsc, key) = ft::read_gtk(kek, fte.gtk.as_deref().ok_or(Failure::FastTransition)?).map_err(bad)?;
    if key.len() != 16 {
        return Err(Failure::FastTransition);
    }
    let igtk = |body: Option<&Vec<u8>>, ids: [u16; 2], cipher: bip::Cipher| -> Result<Igtk, Failure> {
        let (id, ipn, key) = ft::read_igtk(kek, body.ok_or(Failure::FastTransition)?).map_err(bad)?;
        if !ids.contains(&id) || key.len() != cipher.key_length() {
            return Err(Failure::FastTransition);
        }
        Ok(Igtk { key, id, ipn, cipher })
    };
    let (igtk, bigtk) = match pmf {
        Some(cipher) => (Some(igtk(fte.igtk.as_ref(), [4, 5], cipher)?), if beacons { Some(igtk(fte.bigtk.as_ref(), [6, 7], cipher)?) } else { None }),
        None => (None, None),
    };
    Ok(GroupKey { key, id, rsc, igtk, bigtk })
}

/// An RSN element with its PMKID list set to `pmkid` (or emptied): the
/// element a reassociation with a PMKSA cached sends (k218-wifi-3).
fn with_pmkid(element: &[u8], pmkid: Option<[u8; 16]>) -> Vec<u8> {
    match element.get(2..).and_then(|body| Rsn::parse(body).ok()) {
        Some(rsn) => Rsn { pmkids: pmkid.into_iter().collect(), ..rsn }.to_element(),
        None => element.to_vec(),
    }
}
