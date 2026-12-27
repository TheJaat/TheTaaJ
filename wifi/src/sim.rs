//! A simulated access point, its little network, and a radio that hears
//! it (k218-sim-1) - TheTaaJ's mac80211_hwsim: QEMU has no Wi-Fi card,
//! so everything above the radio is proved against this.
//!
//! Only built with the `sim` feature (and in the crate's tests): the
//! `wlan` program, which uses it until a card's driver exists, starts
//! only when the kernel's command line says `wifisim`.
//!
//! - `AccessPoint`: a WPA2-Personal (PSK, CCMP) access point, or
//!   WPA3-Personal (SAE), or both (`Security`, k218-wifi-1) - beacons
//!   every ~100 ms, probe answers, open-system authentication or SAE's
//!   commit and confirm (`sae`, its own side of the same code: SAE is
//!   between equals; hash-to-element said in its RSN Extension element,
//!   hunting and pecking taken too), association (the station's RSN
//!   element checked against how it authenticated), the 4-way
//!   handshake as the authenticator (`ap::Authenticator`, message 1 and
//!   3 sent again on a timer, a deauthentication with reason 15 when
//!   it gives up - what a wrong passphrase looks like to a station),
//!   then CCMP both ways: the pairwise key to each station, the group
//!   key to everyone.
//! - Enterprise (k218-eap-1, `AccessPoint::enterprise`): 802.1X and
//!   802.1X-SHA256, management frame protection offered; once a station
//!   associates, the access point's own EAP server (`eap::server`, no
//!   RADIUS between) asks its identity and runs EAP-TLS with TLS 1.3, a
//!   client certificate required; on EAP-Success the MSK's PMK goes to
//!   the 4-way handshake, on EAP-Failure the station is sent away
//!   (reason 23).
//! - PEAP and EAP-TTLS (k218-auth-1, `eap_test::password_server`): the
//!   same server with a users table, as a RADIUS server would hold -
//!   its log (`AccessPoint::eap_log`) says what it saw, never a
//!   password.
//! - Fast BSS transition (k218-auth-1, `AccessPoint::with_ft`,
//!   `in_mobility_domain_of`): FT-PSK or FT-802.1X offered, a Mobility
//!   Domain element in its beacons; the access points of one domain
//!   share an R0 key holder (`R0kh`), so that a station that joined one
//!   moves to another by FT authentication and reassociation - keys in
//!   the reassociation response, no 4-way handshake.
//! - `Lan`: what is behind it - a router at 192.168.50.1 that answers
//!   ARP and pings, and gives addresses by DHCP (192.168.50.20 on).
//! - `SimRadio`: a `station::Radio` tuned to channels, with the access
//!   point on one of them.

use crate::ap::{self, Authenticator};
use crate::bip::{self, Igtk};
use crate::ccmp::{Receiver, Sender};
use crate::eap;
use crate::element::{self, Rsn};
use crate::ft::{self, Fte, Mde};
use crate::frame::{self, flag, subtype, Header, Kind};
use crate::handshake::GroupKey;
use crate::keys::{self, Akm, Ptk};
use crate::sae::{self, Pt, Sae};
use crate::station::{Radio, Rx};
use crate::{eapol, llc, Error, Mac};
use alloc::collections::VecDeque;
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::cell::{Ref, RefCell};

/// A beacon every 100 time units: 102.4 ms, said as 100 ms here.
pub const BEACON_EVERY: u64 = 100;
/// How long the access point waits for message 2 or 4 before sending
/// message 1 or 3 again, in ms, and how many times it sends each.
pub const RESEND_AFTER: u64 = 250;
pub const SENDS: u8 = 3;
/// Reason 15: 4-way handshake timeout.
pub const REASON_HANDSHAKE_TIMEOUT: u16 = 15;
/// The most stations at once.
pub const STATIONS_MAX: usize = 8;

/// Status codes (Table 9-50).
const REFUSED: u16 = 1;
const ALGORITHM_NOT_SUPPORTED: u16 = 13;
/// Association refused for now: the station's old association is being
/// checked with an SA Query; try again after the Timeout Interval's
/// comeback time (k218-wifi-2).
pub const REFUSED_TEMPORARILY: u16 = 30;
/// The station's element breaks the network's management frame
/// protection policy (it requires it; the station does not offer it).
pub const ROBUST_POLICY_VIOLATION: u16 = 31;
const INVALID_RSNE: u16 = 72;
/// Fast BSS transition (k218-auth-1): the MDE, or the FTE (its MIC, its
/// nonces, its key holders), not the access point's.
pub const INVALID_MDE: u16 = 54;
pub const INVALID_FTE: u16 = 55;
/// The PMKID of a reassociation (or association) is not in its PMKSA
/// cache (k218-wifi-3): SAE first.
pub const INVALID_PMKID: u16 = 53;
/// The most PMKSAs kept (SAE's PMKs by station), and the most frames
/// kept for a dozing station (k218-wifi-3).
pub const PMKSA_MAX: usize = 8;
pub const DOZING_MAX: usize = 64;

/// The SA Query procedure (802.11-2020 11.13, k218-wifi-2): how long the
/// access point waits for a station it still holds to answer before it
/// lets the association go (dot11AssociationSAQueryMaximumTimeout, short
/// here so that a station joining again is not kept waiting long), and
/// how often it asks again (dot11AssociationSAQueryRetryTimeout).
pub const SA_QUERY_MAX: u64 = 500;
pub const SA_QUERY_RETRY: u64 = 201;

/// Management frame protection, as the access point offers it (802.11w,
/// k218-wifi-2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pmf {
    /// Not offered: robust management frames go in the clear.
    Off,
    /// Offered (MFPC): agreed with a station that offers it too.
    Capable,
    /// Required (MFPC and MFPR): a station without it is refused (31).
    Required,
}

impl Pmf {
    fn capabilities(self) -> u16 {
        match self {
            Pmf::Off => 0,
            Pmf::Capable => element::MFP_CAPABLE,
            Pmf::Required => element::MFP_CAPABLE | element::MFP_REQUIRED,
        }
    }
}

/// What an access point asks of its stations (k218-wifi-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Security {
    /// WPA2-Personal: PSK.
    Wpa2,
    /// WPA3-Personal: SAE alone.
    Wpa3,
    /// Both, as most home access points offer while older stations
    /// remain: PSK or SAE, the station's choice.
    Transition,
    /// None (k218-wifi-2): an open network - no RSN element, no
    /// Privacy bit, open-system authentication, data in the clear.
    Open,
    /// WPA2/WPA3-Enterprise (k218-eap-1): 802.1X and 802.1X-SHA256, EAP-TLS
    /// with the access point's own EAP server.
    Enterprise,
}

impl Security {
    fn psk(self) -> bool {
        matches!(self, Security::Wpa2 | Security::Transition)
    }

    fn sae(self) -> bool {
        matches!(self, Security::Wpa3 | Security::Transition)
    }

    /// Its AKMs, in its RSN element.
    fn akms(self) -> Vec<element::Suite> {
        match self {
            Security::Wpa2 => alloc::vec![element::AKM_PSK],
            Security::Wpa3 => alloc::vec![element::AKM_SAE],
            Security::Transition => alloc::vec![element::AKM_PSK, element::AKM_SAE],
            Security::Open => Vec::new(),
            Security::Enterprise => alloc::vec![element::AKM_8021X, element::AKM_8021X_SHA256],
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Security::Wpa2 => "WPA2-Personal",
            Security::Wpa3 => "WPA3-Personal",
            Security::Transition => "WPA2/WPA3-Personal",
            Security::Open => "open (not encrypted)",
            Security::Enterprise => "WPA2/WPA3-Enterprise (EAP-TLS)",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// SAE's commits exchanged, its confirm awaited.
    Committing,
    Authenticated,
    /// Associated: the handshake running; sent so many times, the next
    /// at a time.
    Handshake { sends: u8, next: u64 },
    /// Associated with an Enterprise network: its EAP running (k218-eap-1).
    Eap,
    Connected,
}

struct Client {
    mac: Mac,
    phase: Phase,
    aid: u16,
    /// Management frame protection agreed with it (k218-wifi-2): robust
    /// management frames to and from it under its pairwise key.
    pmf: bool,
    /// An SA Query to it under way (it authenticated again while held
    /// with protection): the transaction ID, when it was started, and
    /// when to ask again.
    sa_query: Option<(u16, u64, u64)>,
    /// SAE's exchange while committing, then its PMK (a station that
    /// authenticated with SAE associates with SAE's AKM alone).
    sae: Option<Sae>,
    sae_pmk: Option<[u8; 32]>,
    authenticator: Option<Authenticator>,
    tx: Option<Sender>,
    rx: Option<Receiver>,
    /// Power save (k218-wifi-3): the station said it dozes (a frame with
    /// Power Management set - a station scanning away from the channel);
    /// its frames are kept, sealed, until it says it is awake.
    dozing: bool,
    kept: VecDeque<Vec<u8>>,
    /// Enterprise (k218-eap-1): its EAP server's exchange, and the AKM and
    /// RSN element it associated with, for the 4-way handshake after.
    eap: Option<eap::server::Server>,
    eap_akm: Option<(Akm, Vec<u8>)>,
    /// Fast BSS transition (k218-auth-1): the FTE of its first
    /// association's response (FT-802.1X: until EAP ends), or the roam
    /// its FT authentication started.
    ft_fte: Option<Vec<u8>>,
    ft_roam: Option<FtRoam>,
    /// The AKM and the RSN element it associated with, kept for a
    /// reauthentication's 4-way handshake; and a 4-way handshake under
    /// way while its keys are in use (a reauthentication's or a PTK
    /// rekey's, k218-auth-1).
    assoc: Option<(Akm, Vec<u8>)>,
    rekeying: bool,
}

/// A station's FT roam to this access point, from its FT authentication
/// to its reassociation: the nonces, PMK-R1 and the PTK made.
struct FtRoam {
    snonce: [u8; 32],
    anonce: [u8; 32],
    r1: ft::PmkR1,
    ptk: Ptk,
}

impl Client {
    fn new(mac: Mac, phase: Phase, sae: Option<Sae>) -> Client {
        Client { mac, phase, aid: 0, pmf: false, sa_query: None, sae, sae_pmk: None, authenticator: None, tx: None, rx: None, dozing: false, kept: VecDeque::new(), eap: None, eap_akm: None, ft_fte: None, ft_roam: None, assoc: None, rekeying: false }
    }
}

/// The R0 key holder of a mobility domain (k218-auth-1): its ID, and
/// PMK-R0 for each station that joined one of its access points - from
/// which each makes PMK-R1 for itself (as the R0KH would send it).
pub struct R0kh {
    id: Vec<u8>,
    keys: Vec<(Mac, ft::PmkR0)>,
}

/// An access point's part in a mobility domain.
struct MobilityDomain {
    mde: Mde,
    r0kh: Rc<RefCell<R0kh>>,
}

/// A PMK an SAE exchange with a station gave, and its PMKID: a station
/// coming back (roaming) with that PMKID needs no new exchange.
struct Pmksa {
    station: Mac,
    pmkid: [u8; 16],
    pmk: [u8; 32],
}

impl Drop for Pmksa {
    fn drop(&mut self) {
        crypto::ct::wipe(&mut self.pmk);
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if let Some(pmk) = self.sae_pmk.as_mut() {
            crypto::ct::wipe(pmk);
        }
    }
}

/// What the access point has counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    /// Messages 2 whose MIC was wrong: a station with another passphrase.
    pub bad_mic: u64,
    /// SAE: exchanges accepted, and confirms that did not check (a
    /// station with another password).
    pub sae_accepted: u64,
    pub bad_confirm: u64,
    /// Handshakes finished, and given up on.
    pub joined: u64,
    pub timed_out: u64,
    /// Data frames opened from stations, and sealed to them.
    pub opened: u64,
    pub sealed: u64,
    /// Management frame protection (k218-wifi-2): SA Queries answered
    /// (a station checking a deauthentication it was sent), SA Queries
    /// of its own that timed out (the station gone), associations
    /// refused for now while one ran, and robust management frames from
    /// a protected station dropped for coming unprotected.
    pub sa_answered: u64,
    pub sa_timed_out: u64,
    pub comebacks: u64,
    pub unprotected_dropped: u64,
    /// Roaming (k218-wifi-3): reassociations taken, those with a PMKSA
    /// cached (no SAE), those refused for a PMKID not cached, and frames
    /// kept for a dozing station, then sent.
    pub reassociations: u64,
    pub pmksa_used: u64,
    pub pmkid_refused: u64,
    pub kept_while_dozing: u64,
    /// Enterprise (k218-eap-1): EAP exchanges that succeeded, and failed;
    /// EAPOL-Starts heard.
    pub eap_succeeded: u64,
    pub eap_failed: u64,
    pub eap_starts: u64,
    /// Fast BSS transition (k218-auth-1): FT authentications answered,
    /// reassociations that ended connected by FT (no handshake), and FT
    /// requests refused (another domain, an unknown PMKR0Name, a nonce
    /// or MIC that does not check).
    pub ft_authentications: u64,
    pub fast_transitions: u64,
    pub ft_refused: u64,
    /// 802.1X reauthentications whose EAP succeeded (their 4-way
    /// handshake under way), and 4-way handshakes that ended while keys
    /// were in use - a reauthentication's or a PTK rekey's (k218-auth-1).
    pub reauthenticated: u64,
    pub ptk_rekeyed: u64,
}

pub struct AccessPoint {
    bssid: Mac,
    ssid: Vec<u8>,
    channel: u8,
    pmk: [u8; 32],
    security: Security,
    /// The password, for SAE's hunting and pecking (its PWE depends on
    /// both addresses), and hash-to-element's PT, made once.
    password: Vec<u8>,
    pt: Option<Pt>,
    /// Whether its beacon says SAE hash-to-element (an older access
    /// point does not: stations then hunt and peck).
    h2e: bool,
    /// Its RSN element, whole: CCMP, and its AKMs.
    rsn: Vec<u8>,
    group: GroupKey,
    group_tx: Sender,
    /// Management frame protection, and the IGTK's sender (k218-wifi-2).
    pmf: Pmf,
    bip_tx: bip::Sender,
    /// BIP's cipher (CMAC-128 unless `with_management_cipher`), and beacon
    /// protection: its beacons under the BIGTK, said in them (k218-wifi-3).
    cipher: bip::Cipher,
    beacon_protection: bool,
    bigtk_tx: bip::Sender,
    random: fn() -> [u8; 32],
    sequence: u16,
    next_beacon: u64,
    clients: Vec<Client>,
    air: VecDeque<Vec<u8>>,
    /// The network behind it: its own, or shared with other access points
    /// of the same network (k218-wifi-3), as one LAN behind several.
    lan: Rc<RefCell<Lan>>,
    pmksa: Vec<Pmksa>,
    counters: Counters,
    /// Enterprise (k218-eap-1): its EAP server's certificates and whom it
    /// trusts for stations'.
    eap: Option<eap::server::Config>,
    /// The identity and certificate of the last station EAP let in.
    last_eap: Option<(Vec<u8>, Vec<u8>)>,
    /// The AKM of the last station EAP let in (1 or 5).
    last_akm: Option<Akm>,
    /// What its EAP servers said, in order (k218-auth-1): the RADIUS-like
    /// server's log - methods, identities, TLS refused, passwords checked
    /// or wrong; never a password.
    eap_log: Vec<alloc::string::String>,
    /// Fast BSS transition (k218-auth-1), and the tests' lying access
    /// point that leaves the IGTK out of its reassociation response.
    ft: Option<MobilityDomain>,
    ft_without_igtk: bool,
    /// Message 3's FTE as hostapd writes it when it kept no copy of its
    /// (re)association response's: the R0KH-ID and R1KH-ID alone, no
    /// nonces, MIC or keys (k218-auth-1). Otherwise that copy (hostapd's
    /// usual way).
    ft_holders_only: bool,
}

impl Drop for AccessPoint {
    fn drop(&mut self) {
        crypto::ct::wipe(&mut self.pmk);
        crypto::ct::wipe(&mut self.password);
    }
}

impl AccessPoint {
    /// The network `ssid` with `passphrase` (WPA2-PSK) on `channel`, its
    /// address `bssid`; `random` for its nonces and group key.
    pub fn new(ssid: &[u8], passphrase: &[u8], channel: u8, bssid: Mac, random: fn() -> [u8; 32]) -> Result<AccessPoint, crate::Error> {
        AccessPoint::with_security(ssid, passphrase, Security::Wpa2, channel, bssid, random)
    }

    /// The same, asking for `security` (k218-wifi-1). The passphrase is
    /// one WPA2 allows (8 to 63 printable characters) whatever the
    /// security, as a transition network's must be.
    pub fn with_security(ssid: &[u8], passphrase: &[u8], security: Security, channel: u8, bssid: Mac, random: fn() -> [u8; 32]) -> Result<AccessPoint, crate::Error> {
        let pmk = keys::psk(passphrase, ssid)?;
        let pt = security.sae().then(|| Pt::derive(ssid, passphrase, None));
        let mut key = random();
        // The IGTK: the other half of the same random bytes, key ID 4.
        let igtk = Igtk { key: key[16..].to_vec(), id: 4, ipn: 0, cipher: bip::Cipher::Cmac128 };
        // The BIGTK (k218-wifi-3), key ID 6: random bytes of its own.
        let bigtk = management_key(random, bip::Cipher::Cmac128, 6);
        // WPA3 requires management frame protection, a transition network
        // offers it (WPA3 asks that of one); WPA2 does not
        // offer it unless asked (`with_pmf`).
        let pmf = match security {
            Security::Wpa3 => Pmf::Required,
            Security::Transition => Pmf::Capable,
            Security::Wpa2 | Security::Open => Pmf::Off,
            Security::Enterprise => Pmf::Capable,
        };
        // WPA3's access points protect their beacons too (k218-wifi-3).
        let beacon_protection = security == Security::Wpa3;
        let group = GroupKey { key: key[..16].to_vec(), id: 1, rsc: 0, igtk: (pmf != Pmf::Off).then(|| igtk.clone()), bigtk: (pmf != Pmf::Off).then(|| bigtk.clone()) };
        let group_tx = Sender::new(&key[..16].try_into().map_err(|_| crate::Error::Length)?, 1);
        crypto::ct::wipe(&mut key);
        Ok(AccessPoint {
            bssid,
            ssid: ssid.to_vec(),
            channel,
            pmk,
            security,
            password: passphrase.to_vec(),
            pt,
            h2e: security.sae(),
            rsn: AccessPoint::element(security, pmf),
            group,
            group_tx,
            pmf,
            bip_tx: bip::Sender::new(&igtk)?,
            cipher: bip::Cipher::Cmac128,
            beacon_protection,
            bigtk_tx: bip::Sender::new(&bigtk)?,
            random,
            sequence: 0,
            next_beacon: 0,
            clients: Vec::new(),
            air: VecDeque::new(),
            lan: Rc::new(RefCell::new(Lan::new())),
            pmksa: Vec::new(),
            counters: Counters::default(),
            eap: None,
            last_eap: None,
            last_akm: None,
            eap_log: Vec::new(),
            ft: None,
            ft_without_igtk: false,
            ft_holders_only: false,
        })
    }

    /// An Enterprise network `ssid` on `channel` (k218-eap-1): 802.1X and
    /// 802.1X-SHA256, management frame protection offered, its EAP server
    /// as `config` says.
    pub fn enterprise(ssid: &[u8], config: eap::server::Config, channel: u8, bssid: Mac, random: fn() -> [u8; 32]) -> Result<AccessPoint, crate::Error> {
        // (A passphrase only to make the unused PSK from.)
        let mut ap = AccessPoint::with_security(ssid, b"no passphrase: 802.1X", Security::Enterprise, channel, bssid, random)?;
        ap.eap = Some(config);
        Ok(ap)
    }

    /// Its EAP server gone (the tests' network that never starts EAP).
    pub fn without_eap(mut self) -> AccessPoint {
        self.eap = None;
        self
    }

    /// The identity and certificate (DER) of the last station its EAP
    /// server let in.
    pub fn last_eap(&self) -> Option<&(Vec<u8>, Vec<u8>)> {
        self.last_eap.as_ref()
    }

    /// The AKM the last station EAP let in associated with.
    pub fn last_akm(&self) -> Option<Akm> {
        self.last_akm
    }

    /// An open network `ssid` on `channel` (k218-wifi-2): no passphrase,
    /// nothing encrypted.
    pub fn open(ssid: &[u8], channel: u8, bssid: Mac, random: fn() -> [u8; 32]) -> Result<AccessPoint, crate::Error> {
        // (A passphrase only to make the unused keys from.)
        AccessPoint::with_security(ssid, b"no passphrase: open", Security::Open, channel, bssid, random)
    }

    /// Its RSN element: CCMP, its AKMs, and management frame protection.
    /// None for an open network.
    fn element(security: Security, pmf: Pmf) -> Vec<u8> {
        if security == Security::Open {
            return Vec::new();
        }
        AccessPoint::element_with(security, pmf, bip::Cipher::Cmac128)
    }

    fn element_with(security: Security, pmf: Pmf, cipher: bip::Cipher) -> Vec<u8> {
        if security == Security::Open {
            return Vec::new();
        }
        let group_management = (pmf != Pmf::Off).then_some(cipher.suite());
        Rsn { akm: security.akms(), capabilities: pmf.capabilities(), group_management, ..Rsn::wpa2_psk() }.to_element()
    }

    /// BIP with `cipher` (k218-wifi-3: CMAC-256, GMAC-128 or GMAC-256):
    /// named in its RSN element, new IGTK and BIGTK of its key length.
    /// Before any station has joined, and with management frame
    /// protection on.
    pub fn with_management_cipher(mut self, cipher: bip::Cipher) -> Result<AccessPoint, crate::Error> {
        self.cipher = cipher;
        self.rsn = AccessPoint::element_with(self.security, self.pmf, cipher);
        let igtk = management_key(self.random, cipher, 4);
        let bigtk = management_key(self.random, cipher, 6);
        self.bip_tx = bip::Sender::new(&igtk)?;
        self.bigtk_tx = bip::Sender::new(&bigtk)?;
        if self.pmf != Pmf::Off {
            self.group.igtk = Some(igtk);
            self.group.bigtk = Some(bigtk);
        }
        Ok(self)
    }

    /// Its beacons protected (under the BIGTK, said in them) or not
    /// (k218-wifi-3): only with management frame protection.
    pub fn with_beacon_protection(mut self, on: bool) -> AccessPoint {
        self.beacon_protection = on;
        self
    }

    /// Whether its beacons are protected.
    pub fn protects_beacons(&self) -> bool {
        self.beacon_protection && self.pmf != Pmf::Off
    }

    /// The tests' attacker (k218-wifi-3): a beacon in this access point's
    /// name with an MME whose MIC is made under a key the attacker chose -
    /// a beacon protection station must not believe it. `unprotected`:
    /// with no MME at all.
    pub fn forge_beacon(&mut self, now: u64, unprotected: bool) {
        let sequence = self.next_sequence();
        let beacon = self.advertisement(subtype::BEACON, [0xff; 6], sequence, now);
        if unprotected {
            self.air.push_back(beacon);
            return;
        }
        let made_up = Igtk { key: alloc::vec![0x66; self.cipher.key_length()], id: 6, ipn: self.bigtk_tx.ipn() + 1000, cipher: self.cipher };
        if let Ok(forged) = bip::Sender::new(&made_up).and_then(|mut sender| sender.protect(&beacon)) {
            self.air.push_back(forged);
        }
    }

    /// Management frame protection offered as `pmf` (k218-wifi-2): before
    /// any station has joined.
    pub fn with_pmf(mut self, pmf: Pmf) -> AccessPoint {
        self.pmf = pmf;
        self.rsn = AccessPoint::element_with(self.security, pmf, self.cipher);
        if pmf == Pmf::Off {
            self.group.igtk = None;
            self.group.bigtk = None;
        } else if self.group.igtk.is_none() {
            let igtk = management_key(self.random, self.cipher, 4);
            let bigtk = management_key(self.random, self.cipher, 6);
            if let (Ok(bip_tx), Ok(bigtk_tx)) = (bip::Sender::new(&igtk), bip::Sender::new(&bigtk)) {
                self.bip_tx = bip_tx;
                self.bigtk_tx = bigtk_tx;
                self.group.igtk = Some(igtk);
                self.group.bigtk = Some(bigtk);
            }
        }
        self
    }

    pub fn pmf(&self) -> Pmf {
        self.pmf
    }

    /// Whether `station` agreed to management frame protection.
    pub fn is_protected(&self, station: Mac) -> bool {
        self.clients.iter().any(|client| client.mac == station && client.pmf)
    }

    /// The tests' attacker (k218-wifi-2): a Deauthentication with this
    /// access point's address as its sender, unprotected, to `to` (or to
    /// everyone) - what anyone in range can send. A station with
    /// management frame protection must not believe it.
    pub fn forge_deauth(&mut self, to: Mac, reason: u16) {
        let mut frame = self.management(subtype::DEAUTH, to);
        frame.extend_from_slice(&reason.to_le_bytes());
        self.air.push_back(frame);
    }

    /// `station` forgotten without a word, as an access point that
    /// restarted has forgotten every station and its keys.
    pub fn forget(&mut self, station: Mac) {
        self.clients.retain(|client| client.mac != station);
        self.pmksa.retain(|cached| cached.station != station);
    }

    /// An Ethernet frame from the network to a station, unasked (the
    /// tests', k218-wifi-3): kept if the station dozes.
    pub fn send_to(&mut self, ethernet: &[u8]) {
        self.deliver(ethernet);
    }

    /// Every station sent away at once, as an access point that is
    /// stopping does: a broadcast Deauthentication - under BIP when it
    /// offers protection, so that protected stations believe it.
    pub fn deauthenticate_all(&mut self, reason: u16) {
        let mut frame = self.management(subtype::DEAUTH, [0xff; 6]);
        frame.extend_from_slice(&reason.to_le_bytes());
        let frame = if self.pmf != Pmf::Off {
            match self.bip_tx.protect(&frame) {
                Ok(frame) => frame,
                Err(_) => return,
            }
        } else {
            frame
        };
        self.clients.clear();
        self.air.push_back(frame);
    }

    pub fn channel(&self) -> u8 {
        self.channel
    }

    pub fn bssid(&self) -> Mac {
        self.bssid
    }

    pub fn ssid(&self) -> &[u8] {
        &self.ssid
    }

    pub fn security(&self) -> Security {
        self.security
    }

    /// Its network behind it another (a second access point's /24).
    pub fn with_lan(mut self, lan: Lan) -> AccessPoint {
        self.lan = Rc::new(RefCell::new(lan));
        self
    }

    /// Its network the one behind `other` (k218-wifi-3): two access points
    /// of one network, a station roaming between them keeps its address.
    pub fn sharing_lan_with(mut self, other: &AccessPoint) -> AccessPoint {
        self.lan = other.lan.clone();
        self
    }

    /// Its beacon no longer says hash-to-element, as an access point
    /// older than WPA3's H2E: stations make SAE's PWE by hunting and
    /// pecking (both are still taken).
    pub fn without_h2e(mut self) -> AccessPoint {
        self.h2e = false;
        self
    }

    pub fn counters(&self) -> Counters {
        self.counters
    }

    pub fn lan(&self) -> Ref<'_, Lan> {
        self.lan.borrow()
    }

    /// Whether `station` has finished the handshake.
    pub fn is_connected(&self, station: Mac) -> bool {
        self.clients.iter().any(|client| client.mac == station && client.phase == Phase::Connected)
    }

    /// The next frame it puts on the air.
    pub fn take_air(&mut self) -> Option<Vec<u8>> {
        self.air.pop_front()
    }

    fn next_sequence(&mut self) -> u16 {
        self.sequence = (self.sequence + 1) & 0x0fff;
        self.sequence
    }

    fn management(&mut self, kind: u8, to: Mac) -> Vec<u8> {
        let sequence = self.next_sequence();
        Header::management(kind, to, self.bssid, self.bssid, sequence).to_bytes()
    }

    /// A beacon's or probe response's body after the header.
    fn advertisement(&self, kind: u8, to: Mac, sequence: u16, now: u64) -> Vec<u8> {
        let mut frame = Header::management(kind, to, self.bssid, self.bssid, sequence).to_bytes();
        frame.extend_from_slice(&(now * 1000).to_le_bytes());
        frame.extend_from_slice(&100u16.to_le_bytes());
        let privacy = if self.security == Security::Open { 0 } else { frame::CAPABILITY_PRIVACY };
        frame.extend_from_slice(&(frame::CAPABILITY_ESS | privacy).to_le_bytes());
        // (An SSID of up to 32 bytes and 8 rates: pushing cannot fail.)
        let _ = element::push(&mut frame, element::SSID, &self.ssid);
        let _ = element::push(&mut frame, element::RATES, &crate::station::RATES);
        let _ = element::push(&mut frame, element::DS_PARAMETERS, &[self.channel]);
        frame.extend_from_slice(&self.rsn);
        // Its mobility domain (k218-auth-1).
        if let Some(domain) = self.ft.as_ref() {
            frame.extend_from_slice(&domain.mde.to_element());
        }
        // SAE's PWE by hash-to-element (what WPA3 asks of new devices).
        if self.h2e {
            let _ = element::push(&mut frame, element::RSNX, &[element::RSNX_SAE_H2E]);
        }
        // Beacon protection, said (k218-wifi-3).
        if self.protects_beacons() {
            frame.extend_from_slice(&element::beacon_protection_element());
        }
        frame
    }

    /// Its timers: the beacon, handshakes sent again or given up on.
    pub fn poll(&mut self, now: u64) {
        if now >= self.next_beacon {
            self.next_beacon = now + BEACON_EVERY;
            let sequence = self.next_sequence();
            let mut beacon = self.advertisement(subtype::BEACON, [0xff; 6], sequence, now);
            // Under the BIGTK, its MME last (k218-wifi-3).
            if self.protects_beacons() {
                match self.bigtk_tx.protect(&beacon) {
                    Ok(protected) => beacon = protected,
                    Err(_) => return,
                }
            }
            self.air.push_back(beacon);
        }
        self.sa_queries(now);
        let mut given_up = Vec::new();
        for at in 0..self.clients.len() {
            let Phase::Handshake { sends, next } = self.clients[at].phase else { continue };
            if now < next {
                continue;
            }
            if sends >= SENDS {
                given_up.push(self.clients[at].mac);
                continue;
            }
            let (ipn, bipn) = (self.bip_tx.ipn(), self.bigtk_tx.ipn());
            let Some(authenticator) = self.clients[at].authenticator.as_mut() else { continue };
            authenticator.igtk_ipn(ipn);
            authenticator.bigtk_ipn(bipn);
            let again = match authenticator.state() {
                ap::State::Sent1 => authenticator.message1(),
                ap::State::Sent3 => authenticator.message3(),
                _ => continue,
            };
            self.clients[at].phase = Phase::Handshake { sends: sends + 1, next: now + RESEND_AFTER };
            if let Ok(message) = again {
                let mac = self.clients[at].mac;
                self.send_eapol(mac, &message);
            }
        }
        for mac in given_up {
            self.counters.timed_out += 1;
            self.deauthenticate(mac, REASON_HANDSHAKE_TIMEOUT);
        }
    }

    fn deauthenticate(&mut self, mac: Mac, reason: u16) {
        let mut frame = self.management(subtype::DEAUTH, mac);
        frame.extend_from_slice(&reason.to_le_bytes());
        // Under its pairwise key, if protection was agreed and the keys
        // are in (k218-wifi-2).
        if let Some(client) = self.clients.iter_mut().find(|client| client.mac == mac && client.pmf) {
            if let Some(Ok(sealed)) = client.tx.as_mut().map(|tx| tx.seal(&frame)) {
                frame = sealed;
            }
        }
        self.clients.retain(|client| client.mac != mac);
        self.air.push_back(frame);
    }

    /// A robust management frame to a protected station: sealed under its
    /// pairwise key.
    fn send_protected(&mut self, to: Mac, subtype: u8, body: &[u8]) {
        let mut frame = self.management(subtype, to);
        frame.extend_from_slice(body);
        let Some(client) = self.clients.iter_mut().find(|client| client.mac == to) else { return };
        if let Some(Ok(sealed)) = client.tx.as_mut().map(|tx| tx.seal(&frame)) {
            self.air.push_back(sealed);
        }
    }

    /// The SA Queries of its own under way: asked again, or the
    /// association let go when the station has not answered in time -
    /// then it is a station that authenticated, and may associate.
    fn sa_queries(&mut self, now: u64) {
        let mut ask = Vec::new();
        for client in self.clients.iter_mut() {
            let Some((id, started, next)) = client.sa_query else { continue };
            if now >= started + SA_QUERY_MAX {
                client.sa_query = None;
                client.phase = Phase::Authenticated;
                client.pmf = false;
                client.authenticator = None;
                client.tx = None;
                client.rx = None;
                self.counters.sa_timed_out += 1;
            } else if now >= next {
                client.sa_query = Some((id, started, now + SA_QUERY_RETRY));
                ask.push((client.mac, id));
            }
        }
        for (mac, id) in ask {
            self.send_protected(mac, bip::ACTION, &bip::sa_query(bip::SA_QUERY_REQUEST, id));
        }
    }

    /// Whether `mac` is held with protection (connected, keys agreed):
    /// then a new authentication from it may be someone else's, and is
    /// checked with an SA Query before the association goes (11.13).
    fn held(&self, mac: Mac) -> bool {
        self.clients.iter().any(|client| client.mac == mac && client.pmf && client.phase == Phase::Connected)
    }

    /// An SA Query to `mac` started, if none is under way.
    fn start_sa_query(&mut self, mac: Mac, now: u64) {
        let id = u16::from_le_bytes([(self.random)()[0], (self.random)()[1]]);
        let Some(client) = self.clients.iter_mut().find(|client| client.mac == mac) else { return };
        if client.sa_query.is_some() {
            return;
        }
        client.sa_query = Some((id, now, now + SA_QUERY_RETRY));
        self.send_protected(mac, bip::ACTION, &bip::sa_query(bip::SA_QUERY_REQUEST, id));
    }

    /// A frame from the air.
    pub fn receive(&mut self, frame: &[u8], now: u64) {
        let Ok(header) = Header::parse(frame) else { return };
        let body = &frame[header.length..];
        match header.control.kind() {
            Kind::Management if header.control.has(flag::PROTECTED) => self.protected_in(&header, frame, now),
            Kind::Management => {
                // From a protected station, a robust frame must come
                // sealed: one in the clear is anyone's (k218-wifi-2).
                let protected = self.clients.iter().any(|client| client.mac == header.addr2 && client.pmf && client.rx.is_some());
                if protected && header.addr1 == self.bssid && bip::robust(header.control.subtype(), body) {
                    self.counters.unprotected_dropped += 1;
                    return;
                }
                self.management_in(&header, body, now)
            }
            Kind::Data => self.data_in(&header, frame, now),
            _ => {}
        }
    }

    /// A sealed management frame (k218-wifi-2): opened under the sender's
    /// pairwise key, if it is a station with protection agreed; then an
    /// SA Query is answered, or ends ours, and a Deauthentication or
    /// Disassociation is believed.
    fn protected_in(&mut self, header: &Header, frame: &[u8], now: u64) {
        if header.addr1 != self.bssid {
            return;
        }
        let from = header.addr2;
        let Some(client) = self.clients.iter_mut().find(|client| client.mac == from && client.pmf) else { return };
        let Some(Ok((plain, _))) = client.rx.as_mut().map(|rx| rx.open(frame)) else { return };
        let Ok(header) = Header::parse(&plain) else { return };
        let body = &plain[header.length..];
        match header.control.subtype() {
            bip::ACTION => match bip::parse_sa_query(body) {
                Some((bip::SA_QUERY_REQUEST, id)) => {
                    self.counters.sa_answered += 1;
                    self.send_protected(from, bip::ACTION, &bip::sa_query(bip::SA_QUERY_RESPONSE, id));
                }
                Some((bip::SA_QUERY_RESPONSE, id)) => {
                    // The station is there: the new authentication was not
                    // its own. The association stays.
                    if let Some(client) = self.clients.iter_mut().find(|client| client.mac == from && client.sa_query.is_some_and(|(ours, ..)| ours == id)) {
                        client.sa_query = None;
                    }
                }
                _ => {}
            },
            subtype::DEAUTH | subtype::DISASSOC => self.clients.retain(|client| client.mac != from),
            _ => {}
        }
        let _ = now;
    }

    fn management_in(&mut self, header: &Header, body: &[u8], now: u64) {
        let from = header.addr2;
        let subtype = header.control.subtype();
        if subtype == subtype::PROBE_REQUEST {
            let Ok(elements) = element::Elements::new(body) else { return };
            let ssid = elements.get(element::SSID).unwrap_or(&[]);
            if ssid.is_empty() || ssid == self.ssid.as_slice() {
                let sequence = self.next_sequence();
                let answer = self.advertisement(subtype::PROBE_RESPONSE, from, sequence, now);
                self.air.push_back(answer);
            }
            return;
        }
        if header.addr1 != self.bssid {
            return;
        }
        match subtype {
            subtype::AUTH => {
                let Ok(auth) = frame::Auth::parse(body) else { return };
                // FT (k218-auth-1): a station of the mobility domain moving
                // here.
                if auth.algorithm == ft::AUTH_FT && auth.sequence == 1 && self.ft.is_some() {
                    return self.ft_auth_in(from, auth.rest);
                }
                // Held with protection: an authentication in its name is
                // checked with the station first (11.13). Open system is
                // answered (association then waits: 30); SAE's commit is
                // dropped until the query ends - the station sends it again.
                if self.held(from) || self.clients.iter().any(|client| client.mac == from && client.sa_query.is_some()) {
                    self.start_sa_query(from, now);
                    if auth.algorithm == frame::AUTH_OPEN && auth.sequence == 1 && self.security.psk() {
                        let mut answer = self.management(subtype::AUTH, from);
                        answer.extend_from_slice(&[0, 0, 2, 0, 0, 0]);
                        self.air.push_back(answer);
                    }
                    return;
                }
                if auth.algorithm == frame::AUTH_SAE && self.security.sae() {
                    return self.sae_in(from, &auth, body);
                }
                if auth.sequence != 1 {
                    return;
                }
                // (Open system on a WPA3 network too: a station with a
                // PMKSA cached associates with its PMKID - k218-wifi-3.)
                let status = if auth.algorithm != frame::AUTH_OPEN {
                    ALGORITHM_NOT_SUPPORTED
                } else if !self.has_room(from) {
                    REFUSED
                } else {
                    // Authenticated again: whatever it had is dropped.
                    self.clients.retain(|client| client.mac != from);
                    self.clients.push(Client::new(from, Phase::Authenticated, None));
                    0
                };
                let mut answer = self.management(subtype::AUTH, from);
                answer.extend_from_slice(&auth.algorithm.to_le_bytes());
                answer.extend_from_slice(&2u16.to_le_bytes());
                answer.extend_from_slice(&status.to_le_bytes());
                self.air.push_back(answer);
            }
            subtype::ASSOC_REQUEST => self.associate(from, body, now, false),
            subtype::REASSOC_REQUEST => self.associate(from, body, now, true),
            subtype::DEAUTH | subtype::DISASSOC => self.clients.retain(|client| client.mac != from),
            _ => {}
        }
    }

    /// Whether `mac` may authenticate: there already, or room for it.
    fn has_room(&self, mac: Mac) -> bool {
        self.clients.iter().any(|client| client.mac == mac) || self.clients.len() < STATIONS_MAX
    }

    fn send_auth(&mut self, to: Mac, body: &[u8]) {
        let mut frame = self.management(subtype::AUTH, to);
        frame.extend_from_slice(body);
        self.air.push_back(frame);
    }

    /// An SAE authentication frame from `from` (k218-wifi-1): its commit,
    /// answered with ours and our confirm, or its confirm, which gives
    /// the PMK the 4-way handshake then uses. Hash-to-element if
    /// the station's commit says so (status 126), else hunting and
    /// pecking. A frame SAE refuses is dropped, as the standard says
    /// (12.4.8.6), but counted when it is a confirm that does not check.
    fn sae_in(&mut self, from: Mac, auth: &frame::Auth, body: &[u8]) {
        let mut at = self.clients.iter().position(|client| client.mac == from && client.phase == Phase::Committing);
        // A commit that is not the one this exchange had (not ours
        // lost, but a new join: another password tried) starts over.
        if let (1, Some(was)) = (auth.sequence, at) {
            let again = self.clients[was].sae.as_mut().map(|exchange| exchange.receive(body));
            match again {
                Some(Ok(sae::Step::Send(reply))) => return self.send_auth(from, &reply),
                _ => at = None,
            }
        }
        match (auth.sequence, at) {
            // A confirm, or a commit again (our confirm lost): its
            // exchange goes on.
            (_, Some(at)) => {
                let Some(exchange) = self.clients[at].sae.as_mut() else { return };
                match exchange.receive(body) {
                    Ok(sae::Step::Send(reply)) => self.send_auth(from, &reply),
                    Ok(sae::Step::Accepted { mut pmk, pmkid }) => {
                        let client = &mut self.clients[at];
                        client.sae = None;
                        client.sae_pmk = Some(pmk);
                        client.phase = Phase::Authenticated;
                        self.counters.sae_accepted += 1;
                        self.pmksa.retain(|cached| cached.station != from);
                        if self.pmksa.len() >= PMKSA_MAX {
                            self.pmksa.remove(0);
                        }
                        self.pmksa.push(Pmksa { station: from, pmkid, pmk });
                        crypto::ct::wipe(&mut pmk);
                    }
                    Err(Error::Mic) => self.counters.bad_confirm += 1,
                    // Given up (dot11RSNASAESync): the station is forgotten.
                    Err(Error::Failed) => {
                        self.counters.bad_confirm += 1;
                        self.clients.retain(|client| client.mac != from);
                    }
                    Err(_) => {}
                }
            }
            (1, None) => {
                if !self.has_room(from) {
                    let mut refusal = Vec::from(sae::ALGORITHM.to_le_bytes());
                    refusal.extend_from_slice(&1u16.to_le_bytes());
                    refusal.extend_from_slice(&REFUSED.to_le_bytes());
                    return self.send_auth(from, &refusal);
                }
                let made = match (auth.status, self.pt.as_ref()) {
                    (sae::status::HASH_TO_ELEMENT, Some(pt)) => Sae::new(pt, from, self.bssid, None, self.random),
                    (sae::status::SUCCESS, _) => Sae::hunting(&self.password, from, self.bssid, None, self.random),
                    _ => return,
                };
                let Ok(mut exchange) = made else { return };
                let Ok(commit) = exchange.commit() else { return };
                match exchange.receive(body) {
                    Ok(sae::Step::Send(confirm)) => {
                        // Authenticated again: whatever it had is dropped.
                        self.clients.retain(|client| client.mac != from);
                        self.clients.push(Client::new(from, Phase::Committing, Some(exchange)));
                        self.send_auth(from, &commit);
                        self.send_auth(from, &confirm);
                    }
                    Err(Error::Unsupported) => {
                        // Another group than 19: said so (77), with ours.
                        let mut refusal = Vec::from(sae::ALGORITHM.to_le_bytes());
                        refusal.extend_from_slice(&1u16.to_le_bytes());
                        refusal.extend_from_slice(&sae::status::UNSUPPORTED_GROUP.to_le_bytes());
                        refusal.extend_from_slice(&sae::GROUP.to_le_bytes());
                        self.send_auth(from, &refusal);
                    }
                    // A reflection, a scalar or element out of range, cut
                    // short: dropped. (Accepted cannot come of a commit.)
                    Err(_) | Ok(sae::Step::Accepted { .. }) => {}
                }
            }
            _ => {}
        }
    }

    /// An Association Request, or a Reassociation Request (`reassociation`,
    /// k218-wifi-3: a station roaming here from another access point of
    /// the network - answered with a Reassociation Response).
    fn associate(&mut self, from: Mac, body: &[u8], now: u64, reassociation: bool) {
        let answer_kind = if reassociation { subtype::REASSOC_RESPONSE } else { subtype::ASSOC_RESPONSE };
        // Its old association still being checked: not now, come back
        // when the query will have ended (a Timeout Interval element,
        // type 3: the association comeback time, in time units).
        if let Some((_, started, _)) = self.clients.iter().find(|client| client.mac == from).and_then(|client| client.sa_query) {
            let comeback = (started + SA_QUERY_MAX).saturating_sub(now).max(1) as u32;
            let mut answer = self.management(answer_kind, from);
            answer.extend_from_slice(&(frame::CAPABILITY_ESS | frame::CAPABILITY_PRIVACY).to_le_bytes());
            answer.extend_from_slice(&REFUSED_TEMPORARILY.to_le_bytes());
            answer.extend_from_slice(&0u16.to_le_bytes());
            let mut interval = alloc::vec![3u8];
            interval.extend_from_slice(&comeback.to_le_bytes());
            let _ = element::push(&mut answer, element::TIMEOUT_INTERVAL, &interval);
            self.counters.comebacks += 1;
            // (Its MIC under the pairwise key would need the old keys,
            // which the station no longer has: sent in the clear, as
            // hostapd does for a station that has just authenticated.)
            self.air.push_back(answer);
            return;
        }
        let Some(at) = self.clients.iter().position(|client| client.mac == from && client.phase != Phase::Committing) else {
            // Not authenticated: told so (reason 6, class 2 frame).
            return self.deauthenticate(from, 6);
        };
        // A roam by FT (k218-auth-1): its keys are in the answer.
        if reassociation && self.clients[at].ft_roam.is_some() {
            return self.ft_reassociate(at, body);
        }
        // An open network: no RSN element, connected at once, no keys.
        if self.security == Security::Open {
            let ours = frame::request_elements(body, reassociation).ok().is_some_and(|elements| elements.ssid() == Some(self.ssid.as_slice()) && elements.rsn_bytes().is_none());
            let aid = at as u16 + 1;
            let mut answer = self.management(answer_kind, from);
            answer.extend_from_slice(&frame::CAPABILITY_ESS.to_le_bytes());
            answer.extend_from_slice(&(if ours { 0 } else { INVALID_RSNE }).to_le_bytes());
            answer.extend_from_slice(&(aid | 0xc000).to_le_bytes());
            let _ = element::push(&mut answer, element::RATES, &crate::station::RATES);
            self.air.push_back(answer);
            if ours {
                let client = &mut self.clients[at];
                client.aid = aid;
                client.phase = Phase::Connected;
                self.counters.joined += 1;
                self.counters.reassociations += u64::from(reassociation);
            }
            return;
        }
        // Capability, listen interval (the current access point's address
        // when reassociating), then elements.
        let elements = frame::request_elements(body, reassociation).ok();
        let asked_beacons = elements.is_some_and(|elements| elements.beacon_protection());
        let parsed = elements.and_then(|elements| Some((elements.rsn_bytes()?.to_vec(), elements.ssid()? == self.ssid.as_slice())));
        let parsed = parsed.and_then(|(rsn, ours)| Some((Rsn::parse(rsn.get(2..)?).ok()?, rsn, ours)));
        // The AKM it may associate with, and its PMK: SAE's if it
        // authenticated with SAE; SAE's with a PMKSA cached if it
        // authenticated with open system naming the PMKID of one
        // (k218-wifi-3); PSK's if with open system.
        let cached = match (&parsed, self.clients[at].sae_pmk) {
            (Some((rsn, ..)), None) if rsn.akm == [element::AKM_SAE] => Some(self.pmksa.iter().find(|cached| cached.station == from && rsn.pmkids.contains(&cached.pmkid)).map(|cached| cached.pmk)),
            _ => None,
        };
        if cached == Some(None) || cached.is_none() && self.clients[at].sae_pmk.is_none() && !self.security.psk() && self.security != Security::Enterprise {
            // SAE's AKM with a PMKID not cached (or none), or open system on
            // a network without PSK: SAE first (53).
            self.counters.pmkid_refused += 1;
            let mut answer = self.management(answer_kind, from);
            answer.extend_from_slice(&(frame::CAPABILITY_ESS | frame::CAPABILITY_PRIVACY).to_le_bytes());
            answer.extend_from_slice(&INVALID_PMKID.to_le_bytes());
            answer.extend_from_slice(&0u16.to_le_bytes());
            self.air.push_back(answer);
            return;
        }
        // Enterprise (k218-eap-1): either of its AKMs, the PMK from EAP
        // after association.
        let ft_offered = self.ft.is_some();
        let enterprise_akm = parsed.as_ref().and_then(|(rsn, ..)| match rsn.akm[..] {
            [element::AKM_8021X] => Some((Akm::Ieee8021x, element::AKM_8021X)),
            [element::AKM_8021X_SHA256] => Some((Akm::Ieee8021xSha256, element::AKM_8021X_SHA256)),
            [element::AKM_FT_8021X] if ft_offered => Some((Akm::Ft8021x, element::AKM_FT_8021X)),
            _ => None,
        });
        // FT-PSK (k218-auth-1), with open system.
        let ft_psk = ft_offered && self.security.psk() && parsed.as_ref().is_some_and(|(rsn, ..)| rsn.akm == [element::AKM_FT_PSK]) && self.clients[at].sae_pmk.is_none();
        let (akm, suite, pmk) = match (self.security, enterprise_akm, self.clients[at].sae_pmk, cached.flatten()) {
            (Security::Enterprise, Some((akm, suite)), ..) => (akm, suite, [0; 32]),
            // (An AKM it does not offer: refused below.)
            (Security::Enterprise, None, ..) => (Akm::Ieee8021x, element::AKM_8021X, [0; 32]),
            (_, _, Some(pmk), _) | (_, _, None, Some(pmk)) => (Akm::Sae, element::AKM_SAE, pmk),
            (_, _, None, None) if ft_psk => (Akm::FtPsk, element::AKM_FT_PSK, self.pmk),
            (_, _, None, None) => (Akm::Psk, element::AKM_PSK, self.pmk),
        };
        // FT's first association names this mobility domain (else 54).
        let mde_named = elements.and_then(|elements| elements.get(ft::MDE)).and_then(|body| Mde::parse(body).ok());
        let mde_wrong = akm.is_ft() && mde_named != self.ft.as_ref().map(|domain| domain.mde);
        let from_cache = self.clients[at].sae_pmk.is_none() && akm == Akm::Sae;
        let theirs = parsed.and_then(|(parsed, rsn, ours)| (ours && parsed.pairwise == [element::CIPHER_CCMP] && parsed.akm == [suite] && (!parsed.pmf() || parsed.group_management == Some(self.cipher.suite()))).then_some((rsn, parsed.pmf())));
        // Management frame protection (k218-wifi-2): required here and
        // not offered, or asked for and not offered here - refused (31).
        // WPA3's SAE without it is refused the same way.
        let policy = match theirs.as_ref() {
            Some((_, pmf)) => (self.pmf == Pmf::Required || akm == Akm::Sae) && !pmf || self.pmf == Pmf::Off && *pmf,
            None => false,
        };
        let status = match (theirs.is_some(), policy) {
            (false, _) => INVALID_RSNE,
            (true, true) => ROBUST_POLICY_VIOLATION,
            (true, false) if mde_wrong => INVALID_MDE,
            (true, false) => 0,
        };
        let theirs = if status == 0 { theirs } else { None };
        let aid = at as u16 + 1;
        let mut answer = self.management(answer_kind, from);
        answer.extend_from_slice(&(frame::CAPABILITY_ESS | frame::CAPABILITY_PRIVACY).to_le_bytes());
        answer.extend_from_slice(&status.to_le_bytes());
        answer.extend_from_slice(&(aid | 0xc000).to_le_bytes());
        let _ = element::push(&mut answer, element::RATES, &crate::station::RATES);
        // FT: the mobility domain, and the key holders' IDs (12.4.2).
        let ft_fte = match (theirs.is_some() && akm.is_ft(), self.ft.as_ref()) {
            (true, Some(domain)) => {
                let fte = Fte { r1kh_id: Some(self.bssid), r0kh_id: Some(domain.r0kh.borrow().id.clone()), ..Fte::default() }.to_element().ok();
                answer.extend_from_slice(&domain.mde.to_element());
                answer.extend_from_slice(fte.as_deref().unwrap_or_default());
                fte
            }
            _ => None,
        };
        self.air.push_back(answer);
        let Some((theirs, pmf)) = theirs else { return };
        self.counters.reassociations += u64::from(reassociation);
        self.clients[at].ft_fte = ft_fte.clone();
        // Enterprise: its EAP first - Request/Identity at once (k218-eap-1).
        // (With no EAP server - the tests' silent network - nothing.)
        if self.security == Security::Enterprise {
            let server = self.eap.clone().map(|config| eap::server::Server::new(config, self.random));
            let client = &mut self.clients[at];
            client.aid = aid;
            client.pmf = pmf;
            client.tx = None;
            client.rx = None;
            client.authenticator = None;
            client.eap = server;
            client.assoc = Some((akm, theirs.clone()));
            client.eap_akm = Some((akm, theirs));
            client.rekeying = false;
            client.ft_roam = None;
            client.phase = Phase::Eap;
            if let Some(eap::server::Step::Send(frame)) = client.eap.as_mut().map(eap::server::Server::start) {
                self.send_eapol(from, &frame);
            }
            return;
        }
        self.counters.pmksa_used += u64::from(from_cache);
        let anonce = (self.random)();
        if let Some(igtk) = self.group.igtk.as_mut() {
            igtk.ipn = self.bip_tx.ipn();
        }
        if let Some(bigtk) = self.group.bigtk.as_mut() {
            bigtk.ipn = self.bigtk_tx.ipn();
        }
        // FT-PSK: PMK-R1 the PMK, the elements of FT's message 2 and 3.
        let made = match ft_fte.as_ref() {
            Some(fte) => self.ft_first(from, &pmk, &theirs, fte),
            None => Some((pmk, self.rsn.clone(), theirs.clone())),
        };
        let Some((mut pmk, ours, theirs)) = made else { return };
        let mut authenticator = Authenticator::new(akm, pmk, self.bssid, from, &ours, &theirs, anonce, &self.group);
        crypto::ct::wipe(&mut pmk);
        // The BIGTK to a station that asked for beacon protection.
        if asked_beacons && self.protects_beacons() {
            authenticator = authenticator.with_beacon_protection();
        }
        let message1 = authenticator.message1();
        let client = &mut self.clients[at];
        client.aid = aid;
        client.pmf = pmf;
        client.tx = None;
        client.rx = None;
        client.authenticator = Some(authenticator);
        client.phase = Phase::Handshake { sends: 1, next: now + RESEND_AFTER };
        if let Ok(message1) = message1 {
            self.send_eapol(from, &message1);
        }
    }

    fn data_in(&mut self, header: &Header, frame: &[u8], now: u64) {
        let control = header.control;
        if !control.has(flag::TO_DS) || control.has(flag::FROM_DS) || header.addr1 != self.bssid {
            return;
        }
        let from = header.addr2;
        let Some(at) = self.clients.iter().position(|client| client.mac == from) else { return };
        // Power save (k218-wifi-3): dozing as its frame says; awake, what
        // was kept for it goes now. A Null frame says only that.
        let dozing = control.has(flag::POWER_MANAGEMENT);
        if self.clients[at].dozing != dozing {
            self.clients[at].dozing = dozing;
            if !dozing {
                let kept: Vec<Vec<u8>> = self.clients[at].kept.drain(..).collect();
                self.counters.kept_while_dozing += kept.len() as u64;
                self.air.extend(kept);
            }
        }
        if control.subtype() == subtype::NULL {
            return;
        }
        let plain = if control.has(flag::PROTECTED) {
            let Some(Ok((plain, _))) = self.clients[at].rx.as_mut().map(|rx| rx.open(frame)) else { return };
            self.counters.opened += 1;
            plain
        } else {
            frame.to_vec()
        };
        let Ok(header) = Header::parse(&plain) else { return };
        let Ok(ethernet) = llc::to_ethernet(&header, &plain[header.length..]) else { return };
        if u16::from_be_bytes([ethernet[12], ethernet[13]]) == eapol::ETHERTYPE {
            return self.eapol_in(at, &ethernet[llc::ETHERNET_HEADER..], now);
        }
        // Data only from a connected station, and only sealed - in the
        // clear on an open network.
        if self.clients[at].phase != Phase::Connected || control.has(flag::PROTECTED) == (self.security == Security::Open) {
            return;
        }
        let answers = self.lan.borrow_mut().receive(&ethernet);
        for answer in answers {
            self.deliver(&answer);
        }
    }

    fn eapol_in(&mut self, at: usize, body: &[u8], now: u64) {
        let mac = self.clients[at].mac;
        // (EAP again while connected: a reauthentication.)
        if self.clients[at].phase == Phase::Eap || self.clients[at].eap.is_some() {
            return self.eap_in(at, body, now);
        }
        let (ipn, bipn) = (self.bip_tx.ipn(), self.bigtk_tx.ipn());
        let Some(authenticator) = self.clients[at].authenticator.as_mut() else { return };
        authenticator.igtk_ipn(ipn);
        authenticator.bigtk_ipn(bipn);
        match authenticator.receive(body) {
            Ok(ap::Step::Send(message3)) => {
                // Its receive key from now on: a message 4 sent again
                // by a station that installed its keys comes sealed.
                // (Message 3 itself, and any again, go in the clear.)
                let pending = authenticator.pending_tk();
                let client = &mut self.clients[at];
                // (A rekey's message 4 comes under the keys in use.)
                if let (Some(tk), None, false) = (pending, client.rx.as_ref(), client.rekeying) {
                    client.rx = Some(Receiver::new(&tk));
                }
                // Sent again if message 4 does not come in time. (A
                // rekey's: connected throughout, its data going on under
                // the keys in use - not sent again here.)
                if !client.rekeying {
                    client.phase = Phase::Handshake { sends: 1, next: now + RESEND_AFTER };
                }
                self.send_eapol(mac, &message3);
            }
            Ok(ap::Step::Install(tk)) if self.clients[at].rekeying => {
                let client = &mut self.clients[at];
                client.tx = Some(Sender::new(&tk, 0));
                client.rx = Some(Receiver::new(&tk));
                client.rekeying = false;
                self.counters.ptk_rekeyed += 1;
            }
            Ok(ap::Step::Install(tk)) => {
                let client = &mut self.clients[at];
                client.tx = Some(Sender::new(&tk, 0));
                // (Kept if message 3 made it: its replay counter stays.)
                if client.rx.is_none() {
                    client.rx = Some(Receiver::new(&tk));
                }
                client.phase = Phase::Connected;
                self.counters.joined += 1;
            }
            Ok(ap::Step::GroupDone) => {}
            Err(crate::Error::Mic) => self.counters.bad_mic += 1,
            // Another RSN element than it associated with: someone in
            // between (12.7.6.3: deauthenticate).
            Err(crate::Error::Downgrade) => self.deauthenticate(mac, 17),
            Err(_) => {}
        }
    }

    /// An EAPOL frame from a station whose EAP is running (k218-eap-1): its
    /// EAP server's answer; on success the 4-way handshake with the MSK's
    /// PMK, on failure the station sent away.
    fn eap_in(&mut self, at: usize, body: &[u8], now: u64) {
        let mac = self.clients[at].mac;
        if matches!(eap::parse_eapol(body), Ok((eap::EAPOL_START, _))) {
            self.counters.eap_starts += 1;
        }
        let Some(server) = self.clients[at].eap.as_mut() else { return };
        match server.receive(body) {
            Ok(eap::server::Step::Send(frame)) => self.send_eapol(mac, &frame),
            Ok(eap::server::Step::Success(msk, frame)) => {
                self.counters.eap_succeeded += 1;
                let identity = server.identity.clone();
                let certificate = server.client_certificate.clone().unwrap_or_default();
                let log = core::mem::take(&mut server.log);
                self.last_eap = Some((identity, certificate));
                self.eap_log.extend(log);
                self.send_eapol(mac, &frame);
                // A reauthentication (connected): the RSN element it
                // associated with, and its keys in use until the new
                // PMK's handshake ends.
                let reauthentication = self.clients[at].phase == Phase::Connected;
                let kept = if reauthentication { self.clients[at].assoc.clone() } else { self.clients[at].eap_akm.take() };
                let Some((akm, theirs)) = kept else { return };
                self.last_akm = Some(akm);
                // FT-802.1X (k218-auth-1): XXKey the MSK's second half.
                let ft_fte = self.clients[at].ft_fte.clone().filter(|_| akm.is_ft());
                let (mut pmk, ours, theirs) = match ft_fte {
                    Some(fte) => {
                        let mut xxkey = msk.xxkey();
                        drop(msk);
                        let made = self.ft_first(mac, &xxkey, &theirs, &fte);
                        crypto::ct::wipe(&mut xxkey);
                        let Some(made) = made else { return };
                        made
                    }
                    None => {
                        let pmk = msk.pmk();
                        drop(msk);
                        (pmk, self.rsn.clone(), theirs)
                    }
                };
                if let Some(igtk) = self.group.igtk.as_mut() {
                    igtk.ipn = self.bip_tx.ipn();
                }
                if let Some(bigtk) = self.group.bigtk.as_mut() {
                    bigtk.ipn = self.bigtk_tx.ipn();
                }
                let anonce = (self.random)();
                let mut authenticator = Authenticator::new(akm, pmk, self.bssid, mac, &ours, &theirs, anonce, &self.group);
                crypto::ct::wipe(&mut pmk);
                // A reauthentication: one state machine, its replay counter
                // going on (hostapd's).
                if let (true, Some(old)) = (reauthentication, self.clients[at].authenticator.as_ref()) {
                    authenticator = authenticator.continuing(old);
                }
                let message1 = {
                    let client = &mut self.clients[at];
                    client.eap = None;
                    client.authenticator = Some(authenticator);
                    if reauthentication {
                        client.rekeying = true;
                        self.counters.reauthenticated += 1;
                    } else {
                        client.phase = Phase::Handshake { sends: 1, next: now + RESEND_AFTER };
                    }
                    client.authenticator.as_mut().map(Authenticator::message1)
                };
                if let Some(Ok(message1)) = message1 {
                    self.send_eapol(mac, &message1);
                }
            }
            Ok(eap::server::Step::Failure(frame)) => {
                self.counters.eap_failed += 1;
                self.eap_log.append(&mut server.log);
                self.send_eapol(mac, &frame);
                // Reason 23: IEEE 802.1X authentication failed.
                self.deauthenticate(mac, 23);
            }
            Err(_) => {}
        }
    }

    /// An EAPOL frame to `to`: in the clear before its keys, sealed after.
    fn send_eapol(&mut self, to: Mac, eapol: &[u8]) {
        let mut ethernet = Vec::with_capacity(llc::ETHERNET_HEADER + eapol.len());
        ethernet.extend_from_slice(&to);
        ethernet.extend_from_slice(&self.bssid);
        ethernet.extend_from_slice(&eapol::ETHERTYPE.to_be_bytes());
        ethernet.extend_from_slice(eapol);
        self.deliver(&ethernet);
    }

    /// An Ethernet frame from the network to a station, or to everyone:
    /// under that station's pairwise key, or the group key. A station
    /// with no keys yet gets EAPOL only, in the clear.
    fn deliver(&mut self, ethernet: &[u8]) {
        let Some(to) = ethernet.get(..6) else { return };
        let sequence = self.next_sequence();
        let Ok(plain) = llc::to_station(ethernet, self.bssid, None, sequence) else { return };
        let mut dozing = None;
        let sealed = if to[0] & 1 != 0 {
            if !self.clients.iter().any(|client| client.phase == Phase::Connected) {
                return;
            }
            if self.security == Security::Open {
                Ok(plain)
            } else {
                self.group_tx.seal(&plain)
            }
        } else {
            let open = self.security == Security::Open;
            let Some(at) = self.clients.iter().position(|client| client.mac == to) else { return };
            let client = &mut self.clients[at];
            if client.dozing {
                dozing = Some(at);
            }
            match client.tx.as_mut() {
                None if open && client.phase == Phase::Connected => Ok(plain),
                Some(tx) => tx.seal(&plain),
                None if u16::from_be_bytes([ethernet[12], ethernet[13]]) == eapol::ETHERTYPE => Ok(plain),
                None => return,
            }
        };
        if let Ok(frame) = sealed {
            if frame[1] & flag::PROTECTED != 0 {
                self.counters.sealed += 1;
            }
            // A dozing station's: kept until it is awake (the oldest
            // dropped past DOZING_MAX). Group frames are not kept.
            if let Some(at) = dozing {
                let kept = &mut self.clients[at].kept;
                if kept.len() >= DOZING_MAX {
                    kept.pop_front();
                }
                kept.push_back(frame);
                return;
            }
            self.air.push_back(frame);
        }
    }
}

/// Fast BSS transition (k218-auth-1): the access point's side.
impl AccessPoint {
    /// FT offered in the mobility domain `mdid`, its R0 key holder
    /// `r0kh_id`: FT-PSK beside PSK, or FT-802.1X beside 802.1X - in its
    /// RSN element, a Mobility Domain element in its beacons. After any
    /// `with_pmf` or `with_management_cipher` (they write the element
    /// again).
    pub fn with_ft(mut self, mdid: [u8; 2], r0kh_id: &[u8]) -> AccessPoint {
        let suite = if self.security == Security::Enterprise { element::AKM_FT_8021X } else { element::AKM_FT_PSK };
        if let Some(mut rsn) = self.rsn.get(2..).and_then(|body| Rsn::parse(body).ok()) {
            rsn.akm.push(suite);
            self.rsn = rsn.to_element();
        }
        let r0kh = R0kh { id: r0kh_id.to_vec(), keys: Vec::new() };
        self.ft = Some(MobilityDomain { mde: Mde { mdid, capability: 0 }, r0kh: Rc::new(RefCell::new(r0kh)) });
        self
    }

    /// FT offered in `other`'s mobility domain, its R0 key holder shared:
    /// a station that joined `other` moves here by FT.
    pub fn in_mobility_domain_of(self, other: &AccessPoint) -> AccessPoint {
        let Some(domain) = other.ft.as_ref() else { return self };
        let (mdid, r0kh) = (domain.mde.mdid, domain.r0kh.clone());
        let mut ap = self.with_ft(mdid, b"-");
        if let Some(own) = ap.ft.as_mut() {
            own.r0kh = r0kh;
        }
        ap
    }

    /// The tests' frame to the group under the GTK (k218-auth-1): what
    /// any station of the network can make in the access point's name.
    pub fn group_frame(&mut self, ethernet: &[u8]) -> Option<Vec<u8>> {
        let sequence = self.next_sequence();
        let plain = llc::to_station(ethernet, self.bssid, None, sequence).ok()?;
        self.group_tx.seal(&plain).ok()
    }

    /// Its message 3 FTE with the key holders alone (hostapd's other way,
    /// k218-auth-1).
    pub fn with_ft_holders_only(mut self) -> AccessPoint {
        self.ft_holders_only = true;
        self
    }

    /// Message 3's FTE: the (re)association response's `fte`, or the
    /// key holders alone.
    fn message3_fte(&self, fte: &[u8], r1kh_id: Mac) -> Vec<u8> {
        if !self.ft_holders_only {
            return fte.to_vec();
        }
        let r0kh_id = self.ft.as_ref().map(|domain| domain.r0kh.borrow().id.clone());
        Fte { r1kh_id: Some(r1kh_id), r0kh_id, ..Fte::default() }.to_element().unwrap_or_default()
    }

    /// Its MDE's capability bits (bit 0: FT over the DS) - access points
    /// of one domain may say other ones (k218-auth-1).
    pub fn with_mde_capability(mut self, capability: u8) -> AccessPoint {
        if let Some(domain) = self.ft.as_mut() {
            domain.mde.capability = capability;
        }
        self
    }

    /// The tests' access point that leaves the IGTK out of an FT
    /// reassociation response, its MIC right: a station with 802.11w
    /// agreed must not take the roam (k218-auth-1).
    pub fn without_ft_igtk(mut self) -> AccessPoint {
        self.ft_without_igtk = true;
        self
    }

    /// Its RSN element, whole.
    pub fn rsn_element(&self) -> Vec<u8> {
        self.rsn.clone()
    }

    /// A new group key (the other key ID) sent to every connected station
    /// with the group key handshake, under each one's PTK - one that came
    /// by FT included (k218-auth-1).
    pub fn rekey_group(&mut self) {
        let mut key = (self.random)();
        let id = if self.group.id == 1 { 2 } else { 1 };
        if let Ok(gtk) = <[u8; 16]>::try_from(&key[..16]) {
            self.group_tx = Sender::new(&gtk, id);
            self.group.key = gtk.to_vec();
            self.group.id = id;
            self.group.rsc = 0;
        }
        crypto::ct::wipe(&mut key);
        let mut sends = Vec::new();
        for client in self.clients.iter_mut().filter(|client| client.phase == Phase::Connected) {
            if let Some(Ok(message)) = client.authenticator.as_mut().map(|authenticator| authenticator.group_message(&self.group)) {
                sends.push((client.mac, message));
            }
        }
        for (mac, message) in sends {
            self.send_eapol(mac, &message);
        }
    }

    /// The RADIUS server's Session-Timeout (k218-auth-1): EAP again with
    /// the connected station `sta` - Request/Identity under its keys -
    /// and then a 4-way handshake under the new PMK. False if it is not
    /// connected to an Enterprise network here.
    pub fn reauthenticate(&mut self, sta: Mac) -> bool {
        let Some(config) = self.eap.clone() else { return false };
        let Some(at) = self.clients.iter().position(|client| client.mac == sta && client.phase == Phase::Connected && client.assoc.is_some()) else { return false };
        let mut server = eap::server::Server::new(config, self.random);
        let start = server.start();
        self.clients[at].eap = Some(server);
        if let eap::server::Step::Send(frame) = start {
            self.send_eapol(sta, &frame);
        }
        true
    }

    /// A PTK rekey with the connected station `sta` (k218-auth-1): a new
    /// 4-way handshake under the same PMK, its keys in use until it ends.
    pub fn rekey_pairwise(&mut self, sta: Mac) -> bool {
        let anonce = (self.random)();
        let Some(client) = self.clients.iter_mut().find(|client| client.mac == sta && client.phase == Phase::Connected) else { return false };
        let Some(Ok(message1)) = client.authenticator.as_mut().map(|authenticator| authenticator.rekey(anonce)) else { return false };
        client.rekeying = true;
        self.send_eapol(sta, &message1);
        true
    }

    /// What its EAP servers said, in order (k218-auth-1): the RADIUS-like
    /// server's log. Taken.
    pub fn take_eap_log(&mut self) -> Vec<alloc::string::String> {
        core::mem::take(&mut self.eap_log)
    }

    /// FT's first association with `sta` (12.7.1.7): PMK-R0 from XXKey
    /// (the PSK, or the MSK's second half) kept by the R0KH, PMK-R1 for
    /// this access point; the 4-way handshake's elements - ours, the RSN
    /// element with PMKR1Name, the MDE and the association response's
    /// FTE; the station's the same with its RSN element.
    fn ft_first(&mut self, sta: Mac, xxkey: &[u8; 32], theirs: &[u8], fte: &[u8]) -> Option<([u8; 32], Vec<u8>, Vec<u8>)> {
        let domain = self.ft.as_ref()?;
        let mut r0kh = domain.r0kh.borrow_mut();
        let r0 = ft::pmk_r0(xxkey, &self.ssid, domain.mde.mdid, &r0kh.id, sta).ok()?;
        let r1 = ft::pmk_r1(&r0, self.bssid, sta);
        r0kh.keys.retain(|(station, _)| *station != sta);
        if r0kh.keys.len() >= STATIONS_MAX * 4 {
            r0kh.keys.remove(0);
        }
        r0kh.keys.push((sta, r0));
        let mde = domain.mde.to_element();
        drop(r0kh);
        let ours = [named(&self.rsn, r1.name), mde.clone(), self.message3_fte(fte, self.bssid)].concat();
        let theirs = [named(theirs, r1.name), mde, fte.to_vec()].concat();
        Some((r1.key, ours, theirs))
    }

    /// A station's FT authentication (13.8.2): its PMKR0Name one the
    /// R0KH has for it (else 53), this mobility domain (else 54), its
    /// R0KH-ID the domain's (else 55). Answered with our ANonce and
    /// R1KH-ID; PMK-R1 and the PTK made for its reassociation.
    fn ft_auth_in(&mut self, from: Mac, rest: &[u8]) {
        let Some(domain) = self.ft.as_ref() else { return };
        let (mde, r0kh) = (domain.mde, domain.r0kh.clone());
        let elements = element::Elements::new(rest).ok();
        let rsn = elements.and_then(|elements| elements.get(element::RSN)).and_then(|body| Rsn::parse(body).ok());
        let fte = elements.and_then(|elements| elements.get(ft::FTE)).and_then(|body| Fte::parse(body).ok());
        let mde_ok = elements.and_then(|elements| elements.get(ft::MDE)) == Some(&mde.body()[..]);
        let r0kh = r0kh.borrow();
        let r0 = rsn.as_ref().and_then(|rsn| r0kh.keys.iter().find(|(station, r0)| *station == from && rsn.pmkids == [r0.name]).map(|(_, r0)| r0));
        let status = match (&rsn, &fte, r0) {
            (Some(rsn), _, _) if !rsn.akm.iter().all(|suite| [element::AKM_FT_PSK, element::AKM_FT_8021X].contains(suite)) || rsn.akm.len() != 1 => INVALID_RSNE,
            _ if !mde_ok => INVALID_MDE,
            (Some(_), Some(fte), Some(_)) if fte.r0kh_id.as_deref() == Some(&r0kh.id[..]) => 0,
            (Some(_), Some(_), None) => INVALID_PMKID,
            _ => INVALID_FTE,
        };
        let mut answer = Vec::from(ft::AUTH_FT.to_le_bytes());
        answer.extend_from_slice(&2u16.to_le_bytes());
        answer.extend_from_slice(&status.to_le_bytes());
        let (Some(rsn), Some(fte), Some(r0), 0) = (rsn, fte, r0, status) else {
            drop(r0kh);
            self.counters.ft_refused += 1;
            return self.send_auth(from, &answer);
        };
        let anonce = (self.random)();
        let r1 = ft::pmk_r1(r0, self.bssid, from);
        let ptk = ft::ptk(&r1.key, &fte.snonce, &anonce, &self.bssid, &from);
        answer.extend_from_slice(&named(&self.rsn, rsn.pmkids[0]));
        answer.extend_from_slice(&mde.to_element());
        let reply = Fte { anonce, snonce: fte.snonce, r1kh_id: Some(self.bssid), r0kh_id: Some(r0kh.id.clone()), ..Fte::default() };
        answer.extend_from_slice(&reply.to_element().unwrap_or_default());
        drop(r0kh);
        // Authenticated again: whatever it had here is dropped.
        self.clients.retain(|client| client.mac != from);
        let mut client = Client::new(from, Phase::Authenticated, None);
        client.ft_roam = Some(FtRoam { snonce: fte.snonce, anonce, r1, ptk });
        self.clients.push(client);
        self.counters.ft_authentications += 1;
        self.send_auth(from, &answer);
    }

    /// The reassociation of an FT roam (13.8.4): the RSN element naming
    /// PMKR1Name, this domain's MDE, an FTE with the nonces and key
    /// holders of the authentication under the MIC (sequence 5). Answered
    /// (13.8.5) with the RSN element with PMKR1Name, the MDE and an FTE
    /// under the MIC (sequence 6) carrying the GTK, IGTK and BIGTK wrapped
    /// with the KEK - connected, no 4-way handshake. Anything that does
    /// not check is refused (55) and the station forgotten.
    fn ft_reassociate(&mut self, at: usize, body: &[u8]) {
        let Some(domain) = self.ft.as_ref() else { return };
        let (mde, r0kh_id) = (domain.mde, domain.r0kh.borrow().id.clone());
        let Some(roam) = self.clients[at].ft_roam.take() else { return };
        let from = self.clients[at].mac;
        let elements = frame::request_elements(body, true).ok();
        let rsne = elements.and_then(|elements| elements.rsn_bytes()).map(<[u8]>::to_vec).unwrap_or_default();
        let rsn = rsne.get(2..).and_then(|body| Rsn::parse(body).ok());
        let fte_body = elements.and_then(|elements| elements.get(ft::FTE)).unwrap_or_default();
        let fte = Fte::parse(fte_body).ok();
        let mde_element = mde.to_element();
        let checked = match (&rsn, &fte) {
            (Some(rsn), Some(fte)) => {
                let mut zeroed = [&[ft::FTE, fte_body.len() as u8][..], fte_body].concat();
                zeroed[4..20].fill(0);
                let mic = ft::mic(&roam.ptk.kck, &from, &self.bssid, ft::SEQUENCE_REQUEST, &rsne, &mde_element, &zeroed);
                let suite_ok = rsn.akm.len() == 1 && self.rsn.get(2..).and_then(|body| Rsn::parse(body).ok()).is_some_and(|ours| ours.akm.contains(&rsn.akm[0])) && [element::AKM_FT_PSK, element::AKM_FT_8021X].contains(&rsn.akm[0]);
                suite_ok
                    && rsn.pmkids == [roam.r1.name]
                    && elements.and_then(|elements| elements.get(ft::MDE)) == Some(&mde.body()[..])
                    && fte.element_count == 3
                    && fte.anonce == roam.anonce
                    && fte.snonce == roam.snonce
                    && fte.r1kh_id == Some(self.bssid)
                    && fte.r0kh_id.as_deref() == Some(&r0kh_id[..])
                    && crypto::ct::equal(&mic, &fte.mic)
            }
            _ => false,
        };
        let aid = at as u16 + 1;
        let mut answer = self.management(subtype::REASSOC_RESPONSE, from);
        answer.extend_from_slice(&(frame::CAPABILITY_ESS | frame::CAPABILITY_PRIVACY).to_le_bytes());
        let (Some(rsn), true) = (rsn, checked) else {
            answer.extend_from_slice(&INVALID_FTE.to_le_bytes());
            answer.extend_from_slice(&0u16.to_le_bytes());
            self.air.push_back(answer);
            self.counters.ft_refused += 1;
            self.clients.retain(|client| client.mac != from);
            return;
        };
        let akm = if rsn.akm[0] == element::AKM_FT_PSK { Akm::FtPsk } else { Akm::Ft8021x };
        let pmf = rsn.pmf() && self.pmf != Pmf::Off;
        let beacons = elements.is_some_and(|elements| elements.beacon_protection()) && self.protects_beacons();
        if let Some(igtk) = self.group.igtk.as_mut() {
            igtk.ipn = self.bip_tx.ipn();
        }
        if let Some(bigtk) = self.group.bigtk.as_mut() {
            bigtk.ipn = self.bigtk_tx.ipn();
        }
        let kek = roam.ptk.kek;
        let gtk = ft::gtk_subelement(&kek, self.group.id, self.group.rsc, &self.group.key).ok();
        let igtk = self.group.igtk.as_ref().filter(|_| pmf && !self.ft_without_igtk).and_then(|igtk| ft::igtk_subelement(&kek, igtk.id, igtk.ipn, &igtk.key).ok());
        let bigtk = self.group.bigtk.as_ref().filter(|_| pmf && beacons).and_then(|bigtk| ft::igtk_subelement(&kek, bigtk.id, bigtk.ipn, &bigtk.key).ok());
        let ours_rsne = named(&self.rsn, roam.r1.name);
        let mut reply = Fte { element_count: 3, anonce: roam.anonce, snonce: roam.snonce, r1kh_id: Some(self.bssid), r0kh_id: Some(r0kh_id), gtk, igtk, bigtk, ..Fte::default() }.to_element().unwrap_or_default();
        let mic = ft::mic(&roam.ptk.kck, &from, &self.bssid, ft::SEQUENCE_RESPONSE, &ours_rsne, &mde_element, &reply);
        if let Some(field) = reply.get_mut(4..20) {
            field.copy_from_slice(&mic);
        }
        answer.extend_from_slice(&0u16.to_le_bytes());
        answer.extend_from_slice(&(aid | 0xc000).to_le_bytes());
        let _ = element::push(&mut answer, element::RATES, &crate::station::RATES);
        answer.extend_from_slice(&ours_rsne);
        answer.extend_from_slice(&mde_element);
        answer.extend_from_slice(&reply);
        self.air.push_back(answer);
        // A later 4-way handshake (a PTK rekey, a reauthentication):
        // message 2 and 3 carry this response's FTE (12.7.6.4).
        let theirs = [rsne.clone(), mde_element.clone(), reply.clone()].concat();
        let ours = [ours_rsne, mde_element, self.message3_fte(&reply, self.bssid)].concat();
        let mut authenticator = Authenticator::after_fast_transition(akm, roam.r1.key, self.bssid, from, &ours, &theirs, roam.ptk.clone(), &self.group);
        if beacons {
            authenticator = authenticator.with_beacon_protection();
        }
        let client = &mut self.clients[at];
        client.aid = aid;
        client.pmf = pmf;
        client.tx = Some(Sender::new(&roam.ptk.tk, 0));
        client.rx = Some(Receiver::new(&roam.ptk.tk));
        client.authenticator = Some(authenticator);
        client.phase = Phase::Connected;
        client.ft_fte = Some(reply);
        client.assoc = Some((akm, rsne));
        client.rekeying = false;
        self.counters.reassociations += 1;
        self.counters.fast_transitions += 1;
    }
}

/// An RSN element with its PMKID list `name` alone (FT's PMKR0Name or
/// PMKR1Name).
fn named(element: &[u8], name: [u8; 16]) -> Vec<u8> {
    match element.get(2..).and_then(|body| Rsn::parse(body).ok()) {
        Some(rsn) => Rsn { pmkids: alloc::vec![name], ..rsn }.to_element(),
        None => element.to_vec(),
    }
}

/// The simulated Enterprise network's certificates (k218-eap-1): the
/// `tls` crate's test certificates (tls/tests/certs, made by its
/// make-certs.sh) - test keys, guarding nothing. The server is
/// `taaj.test` under the Ed25519 intermediate and root; a station's
/// certificate must chain to the same root.
pub mod eap_test {
    use super::*;

    pub const CA: &[u8] = include_bytes!("../../tls/tests/certs/root.der");
    pub const INTERMEDIATE: &[u8] = include_bytes!("../../tls/tests/certs/intermediate.der");
    pub const SERVER: &[u8] = include_bytes!("../../tls/tests/certs/leaf.der");
    /// The server's Ed25519 seed: a test key's.
    pub const SERVER_SEED: &[u8; 32] = include_bytes!("../../tls/tests/certs/leaf.seed");
    pub const SERVER_NAME: &str = "taaj.test";
    /// Another CA, which did not sign the server: a station that pins it
    /// must refuse the network.
    pub const OTHER_CA: &[u8] = include_bytes!("../../tls/tests/certs/ec-root.der");

    /// The CA of the P-256 client certificates (k218-eap-2): the test
    /// ECDSA root, which the server trusts for clients - never for itself.
    pub const CLIENT_EC_CA: &[u8] = OTHER_CA;

    /// The EAP server's settings at `now` (seconds since 1970), a client
    /// certificate required: Ed25519 ones under `CA`, or P-256 ones under
    /// `CLIENT_EC_CA` (k218-eap-2).
    /// The RADIUS-like server's user for PEAP and TTLS (k218-auth-1): a
    /// test account, written here and in the boot test - it guards
    /// nothing.
    pub const USER: &[u8] = b"bob@taaj.test";
    pub const PASSWORD: &[u8] = b"taaj-radius-test";

    /// The settings of the server for password networks (k218-auth-1):
    /// PEAP first, TTLS on a Nak; its one user `USER`. No client
    /// certificate asked for.
    pub fn password_server(now: i64) -> eap::server::Config {
        let mut config = server(now);
        config.methods = alloc::vec![crate::tunnel::PEAP, crate::tunnel::TTLS];
        config.users = alloc::vec![crate::tunnel::User { identity: USER.to_vec(), password: PASSWORD.to_vec() }];
        config.required = false;
        config
    }

    pub fn server(now: i64) -> eap::server::Config {
        eap::server::Config { chain: alloc::vec![SERVER.to_vec(), INTERMEDIATE.to_vec()], key: tls::ServerKey::Ed25519(*SERVER_SEED), client_ca: alloc::vec![CA.to_vec(), CLIENT_EC_CA.to_vec()], now, required: true, methods: alloc::vec![eap::TLS], users: Vec::new(), name: SERVER_NAME.as_bytes().to_vec() }
    }
}

/// The network behind the access point: a router at 192.168.50.1 (or
/// another /24's .1) that answers ARP and pings, a DHCP server giving
/// .20 on, and a TCP echo service on port 7 (k218-wifi-1).
pub struct Lan {
    /// The network's first three bytes.
    subnet: [u8; 3],
    leases: Vec<Mac>,
    connections: Vec<Connection>,
    /// The next initial sequence number (each connection's differs).
    isn: u32,
    counters: LanCounters,
}

/// A TCP connection to the echo service (RFC 793, as little of it as
/// echoing needs: no window of its own, no retransmission - the air
/// here loses nothing unless a test says so, and then the station's TCP
/// sends again and is answered from what was taken).
struct Connection {
    peer: ([u8; 4], u16),
    /// Our next sequence number, and the next of theirs we expect.
    ours: u32,
    theirs: u32,
    /// Our FIN sent (it answered theirs).
    closing: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LanCounters {
    pub arp_answered: u64,
    pub offers: u64,
    pub acks: u64,
    pub pings_answered: u64,
    /// TCP: connections accepted, ended in order, bytes echoed, resets.
    pub tcp_accepted: u64,
    pub tcp_closed: u64,
    pub tcp_echoed: u64,
    pub tcp_resets: u64,
}

/// The router's addresses.
pub const ROUTER: [u8; 4] = [192, 168, 50, 1];
pub const ROUTER_MAC: Mac = [0x02, 0x00, 0x00, 0x00, 0x50, 0x01];
/// The first address leased; the network's prefix.
pub const FIRST_LEASE: u8 = 20;
pub const PREFIX: u8 = 24;
/// How long a lease is, in seconds.
pub const LEASE_SECONDS: u32 = 3600;

const ARP: u16 = 0x0806;
const IPV4: u16 = 0x0800;
const UDP: u8 = 17;
const ICMP: u8 = 1;
const TCP: u8 = 6;
/// The echo service's port (RFC 862).
pub const ECHO_PORT: u16 = 7;
/// TCP's flags.
mod tcp {
    pub const FIN: u8 = 0x01;
    pub const SYN: u8 = 0x02;
    pub const RST: u8 = 0x04;
    pub const PSH: u8 = 0x08;
    pub const ACK: u8 = 0x10;
}
/// The most connections at once, and the window offered.
const CONNECTIONS_MAX: usize = 16;
const WINDOW: u16 = 8192;

impl Lan {
    /// 192.168.50.0/24.
    pub fn new() -> Lan {
        Lan::on([192, 168, 50])
    }

    /// The /24 network `subnet`.0, its router at .1.
    pub fn on(subnet: [u8; 3]) -> Lan {
        Lan { subnet, leases: Vec::new(), connections: Vec::new(), isn: 0x5441_0000, counters: LanCounters::default() }
    }

    /// The router's address.
    pub fn router(&self) -> [u8; 4] {
        [self.subnet[0], self.subnet[1], self.subnet[2], 1]
    }

    pub fn counters(&self) -> LanCounters {
        self.counters
    }

    /// The address leased to `mac`, if any.
    pub fn leased(&self, mac: Mac) -> Option<[u8; 4]> {
        self.leases.iter().position(|&m| m == mac).map(|at| [self.subnet[0], self.subnet[1], self.subnet[2], FIRST_LEASE + at as u8])
    }

    fn lease(&mut self, mac: Mac) -> [u8; 4] {
        if self.leased(mac).is_none() && self.leases.len() < 200 {
            self.leases.push(mac);
        }
        self.leased(mac).unwrap_or([0; 4])
    }

    /// A frame from a station: the answers, if it asked something.
    pub fn receive(&mut self, frame: &[u8]) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        if frame.len() < 14 {
            return out;
        }
        let router = self.router();
        let source: Mac = frame[6..12].try_into().unwrap_or([0; 6]);
        let payload = &frame[14..];
        match u16::from_be_bytes([frame[12], frame[13]]) {
            ARP => {
                // A request (1) for the router's address.
                if payload.len() >= 28 && payload[6..8] == [0, 1] && payload[24..28] == router {
                    let mut answer = Vec::with_capacity(28);
                    answer.extend_from_slice(&[0, 1, 8, 0, 6, 4, 0, 2]);
                    answer.extend_from_slice(&ROUTER_MAC);
                    answer.extend_from_slice(&router);
                    answer.extend_from_slice(&payload[8..18]);
                    self.counters.arp_answered += 1;
                    out.push(ethernet(source, ARP, &answer));
                }
            }
            IPV4 => {
                let Some(ihl) = payload.first().map(|b| usize::from(b & 0x0f) * 4) else { return out };
                if payload.len() < 20 || ihl < 20 || payload.len() < ihl || payload[0] >> 4 != 4 {
                    return out;
                }
                let total = usize::from(u16::from_be_bytes([payload[2], payload[3]])).min(payload.len());
                let (protocol, from, to) = (payload[9], &payload[12..16], &payload[16..20]);
                let data = &payload[ihl..total.max(ihl)];
                match protocol {
                    ICMP if to == router && data.len() >= 8 && data[0] == 8 => {
                        let mut reply = data.to_vec();
                        reply[0] = 0;
                        reply[2..4].copy_from_slice(&[0, 0]);
                        let sum = checksum(&reply, 0);
                        reply[2..4].copy_from_slice(&sum.to_be_bytes());
                        let to: [u8; 4] = from.try_into().unwrap_or([0; 4]);
                        self.counters.pings_answered += 1;
                        out.push(ethernet(source, IPV4, &ipv4(ICMP, router, to, &reply)));
                    }
                    UDP if data.len() >= 8 && data[2..4] == 67u16.to_be_bytes() => {
                        if let Some(answer) = self.dhcp(source, &data[8..]) {
                            let udp = udp(67, 68, router, [255; 4], &answer);
                            out.push(ethernet([0xff; 6], IPV4, &ipv4(UDP, router, [255; 4], &udp)));
                        }
                    }
                    TCP if to == router && data.len() >= 20 => {
                        let from: [u8; 4] = from.try_into().unwrap_or([0; 4]);
                        if let Some(segment) = self.tcp(from, data) {
                            out.push(ethernet(source, IPV4, &ipv4(TCP, router, from, &segment)));
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        out
    }

    /// A DHCP DISCOVER or REQUEST from `mac`: an OFFER or ACK, as RFC
    /// 2131 says, with the network's mask, router and lease time.
    fn dhcp(&mut self, mac: Mac, message: &[u8]) -> Option<Vec<u8>> {
        if message.len() < 240 || message[0] != 1 || message[236..240] != [99, 130, 83, 99] {
            return None;
        }
        let mut kind = 0;
        let mut at = 240;
        while at + 1 < message.len() && message[at] != 255 {
            if message[at] == 0 {
                at += 1;
                continue;
            }
            let length = usize::from(message[at + 1]);
            if message[at] == 53 && length == 1 {
                kind = *message.get(at + 2)?;
            }
            at += 2 + length;
        }
        let answer = match kind {
            1 => 2, // DISCOVER: OFFER
            3 => 5, // REQUEST: ACK
            _ => return None,
        };
        let address = self.lease(mac);
        if answer == 2 {
            self.counters.offers += 1;
        } else {
            self.counters.acks += 1;
        }
        let mut out = alloc::vec![0u8; 240];
        out[0] = 2;
        out[1] = 1;
        out[2] = 6;
        out[4..8].copy_from_slice(&message[4..8]);
        out[10..12].copy_from_slice(&0x8000u16.to_be_bytes());
        out[16..20].copy_from_slice(&address);
        out[20..24].copy_from_slice(&self.router());
        out[28..44].copy_from_slice(&message[28..44]);
        out[236..240].copy_from_slice(&[99, 130, 83, 99]);
        let router = self.router();
        for (option, value) in [(53u8, &[answer][..]), (54, &router[..]), (51, &LEASE_SECONDS.to_be_bytes()[..]), (1, &[255, 255, 255, 0][..]), (3, &router[..])] {
            out.push(option);
            out.push(value.len() as u8);
            out.extend_from_slice(value);
        }
        out.push(255);
        Some(out)
    }
}

impl Lan {
    /// A TCP segment from `from` to the router: the segment
    /// to answer with, if any. Port 7 echoes; any other port, or a
    /// segment of no connection, is reset (RFC 793 3.4).
    fn tcp(&mut self, from: [u8; 4], segment: &[u8]) -> Option<Vec<u8>> {
        let port = |at: usize| u16::from_be_bytes([segment[at], segment[at + 1]]);
        let word = |at: usize| u32::from_be_bytes([segment[at], segment[at + 1], segment[at + 2], segment[at + 3]]);
        let (their_port, our_port, seq, ack) = (port(0), port(2), word(4), word(8));
        let offset = usize::from(segment[12] >> 4) * 4;
        let flags = segment[13];
        if offset < 20 || offset > segment.len() || flags & tcp::RST != 0 {
            // (A reset is never answered.)
            if flags & tcp::RST != 0 {
                self.connections.retain(|c| c.peer != (from, their_port));
            }
            return None;
        }
        let data = &segment[offset..];
        let router = self.router();
        let reply = |ours: u32, theirs: u32, flags: u8, data: &[u8]| tcp_segment(router, from, our_port, their_port, ours, theirs, flags, data);
        let at = self.connections.iter().position(|c| c.peer == (from, their_port));
        if flags & tcp::SYN != 0 && flags & tcp::ACK == 0 {
            if our_port != ECHO_PORT || (at.is_none() && self.connections.len() >= CONNECTIONS_MAX) {
                self.counters.tcp_resets += 1;
                return Some(reply(0, seq.wrapping_add(1), tcp::RST | tcp::ACK, &[]));
            }
            // A SYN again (our SYN-ACK lost, or a new connection from
            // the same port): it starts over.
            if let Some(at) = at {
                self.connections.remove(at);
            }
            let isn = self.isn;
            self.isn = self.isn.wrapping_add(0x0001_0000);
            self.connections.push(Connection { peer: (from, their_port), ours: isn.wrapping_add(1), theirs: seq.wrapping_add(1), closing: false });
            self.counters.tcp_accepted += 1;
            return Some(reply(isn, seq.wrapping_add(1), tcp::SYN | tcp::ACK, &[]));
        }
        let Some(at) = at else {
            self.counters.tcp_resets += 1;
            return Some(reply(ack, 0, tcp::RST, &[]));
        };
        let connection = &mut self.connections[at];
        if seq != connection.theirs {
            // Sent again, or out of order: what we have, acknowledged.
            return Some(reply(connection.ours, connection.theirs, tcp::ACK, &[]));
        }
        let fin = flags & tcp::FIN != 0;
        if data.is_empty() && !fin {
            // An acknowledgement alone: of our FIN, it is the end.
            if connection.closing && ack == connection.ours {
                self.connections.remove(at);
                self.counters.tcp_closed += 1;
            }
            return None;
        }
        connection.theirs = connection.theirs.wrapping_add(data.len() as u32 + u32::from(fin));
        // What came, sent back; their FIN answered with ours.
        let mut flags = tcp::ACK;
        if !data.is_empty() {
            flags |= tcp::PSH;
        }
        if fin && !connection.closing {
            flags |= tcp::FIN;
            connection.closing = true;
        }
        let ours = connection.ours;
        connection.ours = ours.wrapping_add(data.len() as u32 + u32::from(flags & tcp::FIN != 0));
        let theirs = connection.theirs;
        self.counters.tcp_echoed += data.len() as u64;
        Some(reply(ours, theirs, flags, data))
    }
}

/// A TCP segment from `from`:`from_port`, its checksum over the
/// pseudo-header (RFC 793 3.1).
#[allow(clippy::too_many_arguments)]
pub(crate) fn tcp_segment(from: [u8; 4], to: [u8; 4], from_port: u16, to_port: u16, seq: u32, ack: u32, flags: u8, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(20 + data.len());
    out.extend_from_slice(&from_port.to_be_bytes());
    out.extend_from_slice(&to_port.to_be_bytes());
    out.extend_from_slice(&seq.to_be_bytes());
    out.extend_from_slice(&ack.to_be_bytes());
    out.extend_from_slice(&[5 << 4, flags]);
    out.extend_from_slice(&WINDOW.to_be_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(data);
    let mut pseudo = 0u32;
    for pair in [from, to].concat().chunks(2) {
        pseudo += u32::from(u16::from_be_bytes([pair[0], pair[1]]));
    }
    pseudo += u32::from(TCP) + out.len() as u32;
    let sum = checksum(&out, pseudo);
    out[16..18].copy_from_slice(&sum.to_be_bytes());
    out
}

impl Default for Lan {
    fn default() -> Lan {
        Lan::new()
    }
}

/// An Ethernet frame from the router, at least 60 bytes long (padded,
/// as a wire's are).
fn ethernet(to: Mac, kind: u16, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(14 + payload.len().max(46));
    out.extend_from_slice(&to);
    out.extend_from_slice(&ROUTER_MAC);
    out.extend_from_slice(&kind.to_be_bytes());
    out.extend_from_slice(payload);
    out.resize(out.len().max(60), 0);
    out
}

/// The Internet checksum of `data`, starting from `sum`.
pub(crate) fn checksum(data: &[u8], mut sum: u32) -> u16 {
    for pair in data.chunks(2) {
        sum += u32::from(u16::from_be_bytes([pair[0], *pair.get(1).unwrap_or(&0)]));
    }
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

pub(crate) fn ipv4(protocol: u8, from: [u8; 4], to: [u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(20 + data.len());
    out.extend_from_slice(&[0x45, 0]);
    out.extend_from_slice(&((20 + data.len()) as u16).to_be_bytes());
    out.extend_from_slice(&[0, 0, 0x40, 0, 64, protocol, 0, 0]);
    out.extend_from_slice(&from);
    out.extend_from_slice(&to);
    let sum = checksum(&out, 0);
    out[10..12].copy_from_slice(&sum.to_be_bytes());
    out.extend_from_slice(data);
    out
}

pub(crate) fn udp(from_port: u16, to_port: u16, from: [u8; 4], to: [u8; 4], data: &[u8]) -> Vec<u8> {
    let length = (8 + data.len()) as u16;
    let mut out = Vec::with_capacity(usize::from(length));
    out.extend_from_slice(&from_port.to_be_bytes());
    out.extend_from_slice(&to_port.to_be_bytes());
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(data);
    // The pseudo-header: both addresses, the protocol, the length.
    let mut pseudo = 0u32;
    for pair in [from, to].concat().chunks(2) {
        pseudo += u32::from(u16::from_be_bytes([pair[0], pair[1]]));
    }
    pseudo += u32::from(UDP) + u32::from(length);
    let sum = match checksum(&out, pseudo) {
        0 => 0xffff,
        sum => sum,
    };
    out[6..8].copy_from_slice(&sum.to_be_bytes());
    out
}

/// A radio that hears the simulated access points (k218-sim-1; more
/// than one since k218-wifi-1): on an access point's channel, every
/// frame it sends; anything sent on that channel, given to it (each
/// takes what is addressed to it). `clock` is the time in ms.
pub struct SimRadio {
    mac: Mac,
    channel: u8,
    aps: Vec<AccessPoint>,
    clock: fn() -> u64,
    /// The signal the access point is heard with, in dBm.
    pub signal: i8,
    /// Data frames the station sent that the air loses: their numbers,
    /// counting from 1 (the tests' lost message 2 or 4).
    pub lose: Vec<u64>,
    data_sent: u64,
    /// Access points out of the air until a time (ms), by index: off, or
    /// out of range - nothing heard from them, nothing reaches them
    /// (k218-wifi-2: the link dropped).
    silent: Vec<(usize, u64)>,
    /// Frames put on the air by someone else (the tests' attacker, a
    /// replay), heard at the next receive on any channel.
    injected: VecDeque<Vec<u8>>,
    /// Every frame the station heard, kept while `record` is set.
    pub record: bool,
    pub recorded: Vec<Vec<u8>>,
    /// The signal each access point is heard with, by index, where set
    /// (k218-wifi-3: a station moving between two of one network); else
    /// `signal`, 6 dB weaker for each further one.
    signals: Vec<Option<i8>>,
    /// The tests' attacker in between (k218-auth-1): each access point's
    /// frame changed by it before the station hears it.
    pub tamper: Option<fn(&mut Vec<u8>)>,
    /// And each of the station's frames before the access points hear it.
    pub tamper_sent: Option<fn(&mut Vec<u8>)>,
}

impl SimRadio {
    pub fn new(mac: Mac, ap: AccessPoint, clock: fn() -> u64) -> SimRadio {
        SimRadio { mac, channel: 0, aps: alloc::vec![ap], clock, signal: -42, lose: Vec::new(), data_sent: 0, silent: Vec::new(), injected: VecDeque::new(), record: false, recorded: Vec::new(), signals: Vec::new(), tamper: None, tamper_sent: None }
    }

    /// The access point at `index` heard with `signal` dBm from now on, or
    /// out of range (None) until set again (k218-wifi-3).
    pub fn set_signal(&mut self, index: usize, signal: Option<i8>) {
        if self.signals.len() <= index {
            self.signals.resize(index + 1, None);
        }
        self.signals[index] = signal;
        self.silent.retain(|(at, _)| *at != index);
        if signal.is_none() {
            self.silent.push((index, u64::MAX));
        }
    }

    /// The signal the access point at `index` is heard with.
    pub fn signal_of(&self, index: usize) -> i8 {
        self.signals.get(index).copied().flatten().unwrap_or(self.signal.saturating_sub(6 * index as i8))
    }

    /// The access point at `index` out of the air until `until` (ms):
    /// switched off, or out of range. Its stations are kept, as an access
    /// point that only lost its radio a while keeps them.
    pub fn silence(&mut self, index: usize, until: u64) {
        self.silent.retain(|(at, _)| *at != index);
        self.silent.push((index, until));
    }

    fn is_silent(&self, index: usize, now: u64) -> bool {
        self.silent.iter().any(|&(at, until)| at == index && now < until)
    }

    /// A frame put on the air by someone else: heard next.
    pub fn inject(&mut self, frame: Vec<u8>) {
        self.injected.push_back(frame);
    }

    /// The access point at `index`, to change (the tests' attacker, a
    /// deauthentication of everyone).
    pub fn access_point_mut(&mut self, index: usize) -> &mut AccessPoint {
        &mut self.aps[index]
    }

    /// Another access point in range.
    pub fn add(&mut self, ap: AccessPoint) {
        self.aps.push(ap);
    }

    /// The first access point.
    pub fn access_point(&self) -> &AccessPoint {
        &self.aps[0]
    }

    pub fn access_points(&self) -> &[AccessPoint] {
        &self.aps
    }
}

impl Radio for SimRadio {
    fn address(&self) -> Mac {
        self.mac
    }

    fn tune(&mut self, channel: u8) {
        self.channel = channel;
    }

    fn send(&mut self, frame: &[u8]) -> bool {
        let mut changed;
        let frame = match self.tamper_sent {
            Some(tamper) => {
                changed = frame.to_vec();
                tamper(&mut changed);
                &changed[..]
            }
            None => frame,
        };
        if Header::parse(frame).is_ok_and(|header| header.control.kind() == Kind::Data) {
            self.data_sent += 1;
            if self.lose.contains(&self.data_sent) {
                return true;
            }
        }
        let now = (self.clock)();
        let channel = self.channel;
        for (index, ap) in self.aps.iter_mut().enumerate() {
            if ap.channel() == channel && !self.silent.iter().any(|&(at, until)| at == index && now < until) {
                ap.receive(frame, now);
            }
        }
        true
    }

    fn receive(&mut self, pass: &mut dyn FnMut(&[u8], Rx)) {
        let now = (self.clock)();
        let silent: Vec<bool> = (0..self.aps.len()).map(|n| self.is_silent(n, now)).collect();
        let signals: Vec<i8> = (0..self.aps.len()).map(|n| self.signal_of(n)).collect();
        let (record, recorded) = (self.record, &mut self.recorded);
        for (n, ap) in self.aps.iter_mut().enumerate() {
            ap.poll(now);
            // Off its channel, or silenced, an access point is not heard.
            let heard = self.channel == ap.channel() && !silent[n];
            let rx = Rx { channel: self.channel, signal: signals[n] };
            while let Some(mut frame) = ap.take_air() {
                if let Some(tamper) = self.tamper {
                    tamper(&mut frame);
                }
                if heard {
                    if record {
                        recorded.push(frame.clone());
                    }
                    pass(&frame, rx);
                }
            }
        }
        let rx = Rx { channel: self.channel, signal: self.signal };
        while let Some(frame) = self.injected.pop_front() {
            pass(&frame, rx);
        }
    }
}

/// A BIP key of `cipher`'s length from `random`, key ID `id`, IPN 0.
fn management_key(random: fn() -> [u8; 32], cipher: bip::Cipher, id: u16) -> Igtk {
    let mut bytes = random();
    let key = bytes[..cipher.key_length()].to_vec();
    crypto::ct::wipe(&mut bytes);
    Igtk { key, id, ipn: 0, cipher }
}
