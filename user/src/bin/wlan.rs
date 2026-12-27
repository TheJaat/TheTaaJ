//! wlan - the Wi-Fi station (K218, k218-sim-1): a card's frames joined
//! to a network and handed to the network service as Ethernet frames,
//! as any card's are.
//!
//! What it is made of:
//!
//!   - `wifi::station::Station`: the scan, the join (open-system
//!     authentication, association, the 4-way handshake) and CCMP;
//!   - a `wifi::station::Radio`: the card. No card's driver exists yet
//!     (wifi-card-1's plan: the AR9271's, then Intel's), and QEMU has no
//!     Wi-Fi card, so the only radio is the simulated one
//!     (`wifi::sim::SimRadio`) - a WPA2-Personal access point named
//!     "TheTaaJ-sim" on channel 6 and a WPA3-Personal one (SAE)
//!     named "TheTaaJ-sim3" on channel 11 (k218-wifi-1), each with a
//!     router, a DHCP server and a TCP echo service behind it. A real
//!     card replaces that alone; the Radio trait is four
//!     calls wide (address, tune, send, receive), wifi-card-1's `wlan`
//!     protocol's Info, Tune, Tx and Rx, so that its driver can become a
//!     program of its own with the radio behind a channel;
//!   - `taaj::nic_service`: the card protocol (abi::nic), served as
//!     "nic.wlan" - the network service takes it as it takes a USB
//!     adapter (net::hotplug): there from the start, its link up only
//!     while joined, and DHCP asked when it comes up.
//!
//! Started by init only when the kernel's command line has the word
//! `wifisim` (wlan.service): every other boot is as it was.
//!
//! Startup handles, from init:
//!   0  the card protocol's requests ("nic.wlan")
//!   1  this service's requests ("wlan", idl/wlan.idl): scan, join,
//!      leave, status; join and keep, forget, kept - for the `wifi`
//!      command
//!   2  its names (k218-wifi-1): the files and keyring.wifi, for the
//!      networks kept
//!
//! A passphrase comes in a Join request, becomes the PSK in the station
//! (PBKDF2) or SAE's password element, and the request's bytes are
//! wiped: it is never printed, logged or answered. With JoinKeep it is
//! kept once the network is joined - handed to `taaj::wifi_kept`, which
//! seals the table of networks kept with keyring.wifi's key and writes
//! it to /var/wifi/networks. Each time that table is read (at the start,
//! or once the ring is unlocked) wlan scans and joins the strongest
//! network kept that it hears.
//!
//! A connection that ends by itself - beacon loss, a deauthentication
//! the access point really sent (believed only under 802.11w's
//! protection when the network has it), an SA Query unanswered - is
//! joined again (k218-wifi-2, `wifi::rejoin`): the same network after
//! 1, 2, 4 s, then the strongest heard of it and the networks kept,
//! the waits doubling up to 30 s, until one answers or a leave or
//! another join is asked. The network's link goes down meanwhile, so
//! the network service says so, and asks DHCP again when it is back.
//!
//! Roaming (k218-wifi-3, `wifi::roam`): connected, and the access point
//! heard weaker than -70 dBm, wlan scans while connected (each other
//! channel briefly, the access point keeping its frames meanwhile), at
//! most every 10 s; an access point of the same network - name and
//! security - heard 8 dB stronger is reassociated with, the PSK kept or
//! SAE made with it (none if its PMK is cached). The link stays up: the
//! same network, the same address. The simulated card has a second
//! access point of TheTaaJ-sim3 (channel 3, the same network behind
//! it), out of range until `wifi sim signal` brings it in.
//!
//! Enterprise networks (k218-eap-1, `wifi::eap`): 802.1X with EAP-TLS
//! (TLS 1.3, RFC 9190), asked with JoinEnterprise - the network's CA
//! certificates and its server's name pinned in the request, never "any
//! server"; the station's client certificate given there too, and its
//! key named: an Ed25519 key in the system ring, `wifi.eap.NAME`, which
//! wlan opens on keyring.wifi when the server asks for a certificate and
//! has sign TLS's CertificateVerify - the key itself stays in keyd. The
//! MSK EAP-TLS exports becomes the PMK; the 4-way handshake follows.
//! Enterprise networks are not kept, nor joined again by themselves.
//! The simulated card's fifth access point, "TheTaaJ-eap" on channel 9,
//! is one: its EAP-TLS server's certificates are tls/tests/certs' test
//! chain (server name taaj.test), its client CA their root.
//!
//! Enterprise networks with a password (k218-auth-1, JoinPassword):
//! PEAP (MS-CHAPv2 inside) or EAP-TTLS (PAP or MS-CHAPv2 inside), the
//! CA and server name pinned as for EAP-TLS. The password comes in the
//! request, is held for that connection alone (`PasswordCredentials`,
//! wiped when it ends) and handed to the EAP peer only once TLS has
//! checked the server's certificate - then sent inside the tunnel, the
//! peer's copy wiped once used; again at each of the network's
//! reauthentications, in a new tunnel to the same pinned server; never
//! printed, logged or answered. The simulated card has "TheTaaJ-peap" (two
//! access points, channels 4 and 8: PEAP and TTLS against a RADIUS-like
//! server whose log wlan prints as `[wlan] sim radius:` lines - never a
//! password - and FT-802.1X) and "TheTaaJ-ft" (FT-PSK, channels 2 and
//! 10), each out of range until `wifi sim signal`.
//!
//! Fast transition (802.11r, k218-auth-1): where a network's beacons
//! name a mobility domain and offer FT-PSK or FT-802.1X, the station
//! joins with FT and roams within the domain by FT authentication and
//! reassociation - no 4-way handshake, no EAP again - and never by a
//! plain roam instead (`wifi::station`).

#![no_std]
#![no_main]

extern crate alloc;

use abi::nic;
use alloc::format;
use alloc::string::String;
use protocols::wlan::{self as proto, Answer, Request};
use taaj::nic_service::{self, Address};
use taaj::wifi_kept::Keeping;
use taaj::{println, Handle};
use wifi::keep::Phase as KeptPhase;
use wifi::rejoin::{Credentials, Event, Rejoin, Secret};
use wifi::roam::{self, Roamer};
use wifi::sim::{AccessPoint, Lan, Security, SimRadio};
use wifi::station::{Failure, Network, Phase, Station};
use wifi::Mac;
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::vec::Vec;
use taaj::keyring::{self as keyring_api, Key, KeyError, Keyring, Kind};
use wifi::eap::{Credentials as EapCredentials, Enterprise};

taaj::program!(main);

/// Statuses (idl/wlan.idl).
const OK: u8 = 0;
const NOT_FOUND: u8 = 1;
const WRONG_KEY: u8 = 2;
const FAILED: u8 = 3;
const BUSY: u8 = 4;
const REFUSED: u8 = 5;

/// The simulated card's address, and its access point's: locally
/// administered (the 0x02 bit), "TaaJ" in the middle. Fixed, so that a
/// wlan started again is the same card to the network service.
const CARD: Mac = [0x02, 0x54, 0x61, 0x61, 0x4a, 0x01];
const AP: Mac = [0x02, 0x54, 0x61, 0x61, 0x4a, 0xa0];
/// The third, open (k218-wifi-2): no encryption, 192.168.52.0/24.
const AP_OPEN: Mac = [0x02, 0x54, 0x61, 0x61, 0x4a, 0xa1];
const OPEN_SSID: &[u8] = b"TheTaaJ-open";
const OPEN_CHANNEL: u8 = 1;
/// The second, WPA3's (k218-wifi-1), its network 192.168.51.0/24.
const AP3: Mac = [0x02, 0x54, 0x61, 0x61, 0x4a, 0xa3];
const SIM3_SSID: &[u8] = b"TheTaaJ-sim3";
const SIM3_CHANNEL: u8 = 11;
/// Its second access point (k218-wifi-3), for roaming: the same network
/// on channel 3, out of range until `wifi sim signal` says otherwise.
const AP3B: Mac = [0x02, 0x54, 0x61, 0x61, 0x4a, 0xa4];
const SIM3B_CHANNEL: u8 = 3;
const AP3B_INDEX: usize = 3;
/// The simulated network: its name, channel and passphrase. A test
/// network's, written here and in the boot test (wifi-test.sh): it
/// guards nothing.
const SIM_SSID: &[u8] = b"TheTaaJ-sim";
const SIM_CHANNEL: u8 = 6;
const SIM_PASSPHRASE: &[u8] = b"taaj-wifi-test";
/// The Enterprise one (k218-eap-1): EAP-TLS, its server's certificates
/// tls/tests/certs' (test certificates: they guard nothing).
const AP_EAP: Mac = [0x02, 0x54, 0x61, 0x61, 0x4a, 0xa5];
const EAP_SSID: &[u8] = b"TheTaaJ-eap";
const EAP_CHANNEL: u8 = 9;
/// The password Enterprise network (k218-auth-1): PEAP and TTLS, FT-802.1X,
/// two access points; and the FT-PSK one, two access points. 192.168.54
/// and .55; out of range until `wifi sim signal`. Test networks: their
/// password and passphrase (wifi::sim::eap_test's, and the one below)
/// are written in the boot test and guard nothing.
const AP_PEAP: Mac = [0x02, 0x54, 0x61, 0x61, 0x4a, 0xa6];
const AP_PEAP_B: Mac = [0x02, 0x54, 0x61, 0x61, 0x4a, 0xa7];
const PEAP_SSID: &[u8] = b"TheTaaJ-peap";
const PEAP_CHANNELS: [u8; 2] = [4, 8];
const AP_FT: Mac = [0x02, 0x54, 0x61, 0x61, 0x4a, 0xa8];
const AP_FT_B: Mac = [0x02, 0x54, 0x61, 0x61, 0x4a, 0xa9];
const FT_SSID: &[u8] = b"TheTaaJ-ft";
const FT_CHANNELS: [u8; 2] = [2, 10];
const FT_PASSPHRASE: &[u8] = b"taaj-ft-test-pass";

/// Seconds since 1970, for certificates' validity: the wall clock.
fn wall() -> i64 {
    (taaj::realtime_ns() / 1_000_000_000) as i64
}

/// An Enterprise network's client certificate: its chain, and its key
/// in keyd - opened on keyring.wifi when a TLS handshake signs with it,
/// closed after.
struct KeyCredentials {
    chain: Vec<Vec<u8>>,
    key: String,
    ring: Option<Rc<Keyring>>,
}

/// keyd's key as TLS's signer: Ed25519 or, since k218-eap-2, ECDSA
/// P-256 - whichever the certificate's key is - its signature made in
/// keyd. The key is opened only when TLS signs - after the server's
/// certificate and Finished checked, so a server that is not the one
/// pinned never has the key used for it - and closed after. keyd signs
/// nothing with it but a TLS 1.3 client CertificateVerify's content
/// (keyring's `is_client_certificate_verify`).
struct KeydSigner {
    ring: Option<Rc<Keyring>>,
    key: String,
    /// `tls::scheme::ED25519` or `ECDSA_P256_SHA256`, by the leaf.
    scheme: u16,
}

/// The scheme a client certificate's key signs with, by the leaf
/// certificate's key: Ed25519 or P-256; None for another (RSA: keyd
/// keeps no such key) or a leaf that does not read.
fn leaf_scheme(chain: &[Vec<u8>]) -> Option<u16> {
    let leaf = tls::x509::Certificate::parse(chain.first()?).ok()?;
    match leaf.key {
        tls::PublicKey::Ed25519(_) => Some(tls::scheme::ED25519),
        tls::PublicKey::P256(_) => Some(tls::scheme::ECDSA_P256_SHA256),
        _ => None,
    }
}

impl tls::Signer for KeydSigner {
    fn scheme(&self) -> u16 {
        self.scheme
    }

    fn sign(&mut self, content: &[u8]) -> Option<Vec<u8>> {
        let Some(ring) = self.ring.as_ref() else {
            println!("[wlan] no keyring.wifi: the client certificate's key {} cannot be used", self.key);
            return None;
        };
        let wanted = if self.scheme == tls::scheme::ECDSA_P256_SHA256 { Kind::SignP256 } else { Kind::Sign };
        let signed = ring.open(&self.key).and_then(|key: Key| {
            if key.kind() != wanted {
                return Err(KeyError::Refused(keyring_api::WRONG_KIND, format!("a {} key, and the certificate's is {}", key.kind().name(), wanted.name())));
            }
            key.sign(content)
        });
        match signed {
            // keyd's ECDSA signature is r || s; TLS's is DER (RFC 8446,
            // 4.2.3).
            Ok(signature) if wanted == Kind::SignP256 => Some(crypto::ecdsa::encode_der(&signature)),
            Ok(signature) => Some(signature.to_vec()),
            Err(error) => {
                println!("[wlan] the client certificate's key {} could not be used: {}", self.key, error.describe());
                None
            }
        }
    }
}

impl EapCredentials for KeyCredentials {
    fn identity(&mut self) -> Option<tls::ClientIdentity> {
        if self.key.is_empty() {
            return None;
        }
        let Some(scheme) = leaf_scheme(&self.chain) else {
            println!("[wlan] the client certificate's key is neither Ed25519 nor P-256: none is sent");
            return None;
        };
        let signer = Box::new(KeydSigner { ring: self.ring.clone(), key: self.key.clone(), scheme });
        Some(tls::ClientIdentity { chain: self.chain.clone(), signer })
    }

    fn now(&self) -> i64 {
        wall()
    }
}

/// A password Enterprise network's credentials (k218-auth-1): the
/// password of the JoinPassword request, a copy given to the EAP peer
/// each time a tunnel to the pinned server is up - the join's, and each
/// reauthentication's (the network's RADIUS server asks again every few
/// hours, and the user who typed it is long gone) - and wiped when the
/// connection ends. No client certificate.
struct PasswordCredentials {
    password: Vec<u8>,
}

impl Drop for PasswordCredentials {
    fn drop(&mut self) {
        crypto::ct::wipe(&mut self.password);
    }
}

impl EapCredentials for PasswordCredentials {
    fn identity(&mut self) -> Option<tls::ClientIdentity> {
        None
    }

    fn now(&self) -> i64 {
        wall()
    }

    fn password(&mut self) -> Option<wifi::eap::Password> {
        if self.password.is_empty() {
            return None;
        }
        // (A copy of its exact size: nothing grown, left behind; the
        // peer wipes it once used.)
        Some(wifi::eap::Password::new(self.password.clone()))
    }
}

/// The time in ms, as the station counts it.
fn now() -> u64 {
    taaj::ticks() * (1000 / abi::TICKS_PER_SECOND)
}

/// 32 random bytes: the kernel's random numbers. Without them nothing
/// is joined (a nonce anyone could guess breaks the handshake's keys):
/// zeros, and the join below refuses.
fn random() -> [u8; 32] {
    let mut out = [0u8; 32];
    if taaj::random(&mut out).is_err() {
        out = [0; 32];
    }
    out
}

/// A request waiting for the station: a scan's or a join's.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Waiting {
    Scan,
    Join,
}

/// A join to keep once it is joined (JoinKeep, JoinOpen's keep): the
/// name and passphrase - empty for an open network - wiped when dropped.
struct ToKeep {
    ssid: alloc::vec::Vec<u8>,
    passphrase: alloc::vec::Vec<u8>,
}

impl Drop for ToKeep {
    fn drop(&mut self) {
        crypto::ct::wipe(&mut self.passphrase);
    }
}

struct Wlan {
    station: Station,
    radio: SimRadio,
    requests: Option<Handle>,
    waiting: Option<(Waiting, Handle)>,
    /// What the station was doing at the last look: its changes are said
    /// in the log.
    was: Phase,
    /// A join was asked and has not ended yet.
    joining: bool,
    /// The networks kept (k218-wifi-1), and the keeper's loads seen.
    keeping: Keeping,
    loads_seen: u64,
    /// A scan of wlan's own, to join a network kept, under way.
    auto_scan: bool,
    to_keep: Option<ToKeep>,
    /// Joining again after the link drops (k218-wifi-2): the round's
    /// policy, and the credentials of a join wlan started itself (asked,
    /// or a network kept) - the network to join again once connected.
    rejoin: Rejoin,
    pending: Option<Credentials>,
    /// 802.11w's counters as last said (k218-wifi-2).
    forged_seen: u64,
    queries_seen: u64,
    /// Beacon protection's count, and the frames no keys could open, as
    /// last said (k218-wifi-3; the station's totals, not one connection's).
    beacons_seen: u64,
    unreadable_seen: u64,
    /// Roaming's policy, and whether a roam of its is under way
    /// (k218-wifi-3).
    roamer: Roamer,
    roaming: bool,
    /// keyring.wifi, for Enterprise networks' client certificates' keys
    /// (k218-eap-1): looked up at the start, apart from the keeper's.
    eap_ring: Option<Rc<Keyring>>,
}

/// The networks kept, as the rejoin round takes them.
fn credentials(known: &[wifi::keep::Known]) -> alloc::vec::Vec<Credentials> {
    known.iter().map(|known| Credentials { ssid: known.ssid.clone(), secret: secret(&known.passphrase) }).collect()
}

/// A passphrase kept, or none: an open network's.
fn secret(passphrase: &[u8]) -> Secret {
    if passphrase.is_empty() {
        Secret::Open
    } else {
        Secret::Passphrase(passphrase.to_vec())
    }
}

/// What an open network's lines say, so that no one takes it for one
/// that protects them (k218-wifi-2).
const UNENCRYPTED: &str = "  NOT ENCRYPTED: anyone nearby can read what is sent";

fn answer(to: Handle, status: u8, text: &str) {
    let mut reply = [0u8; abi::MESSAGE_MAX as usize];
    // (A text too long for one message is cut: lines are short.)
    let text = &text[..text.len().min(reply.len() - 8)];
    if let Some(n) = (Answer { status, text }).encode(&mut reply) {
        let _ = taaj::send(to, &reply[..n], &[]);
    }
    let _ = taaj::close(to);
}

/// An address as `wifi sim` takes it: six hex pairs with colons.
fn mac(text: &str) -> Option<Mac> {
    let mut out = [0u8; 6];
    let mut parts = text.split(':');
    for byte in out.iter_mut() {
        let part = parts.next()?;
        if part.len() != 2 {
            return None;
        }
        *byte = u8::from_str_radix(part, 16).ok()?;
    }
    parts.next().is_none().then_some(out)
}

fn line(network: &Network) -> String {
    let open = network.rsn.is_none() && !network.privacy;
    format!("{:<32} {}  channel {:>2}  {:>4} dBm  {}{}\n", network.name(), Address(network.bssid), network.channel, network.signal, network.security(), if open { UNENCRYPTED } else { "" })
}

impl Wlan {
    /// The requests on "wlan" waiting now, each answered or kept until
    /// the station has done what it asks.
    fn serve(&mut self) {
        let Some(requests) = self.requests else { return };
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        while let Ok(Some(_)) = taaj::poll(&[requests]) {
            let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
            let (n, count) = match taaj::receive(requests, &mut message, &mut handles) {
                Ok(received) => received,
                Err(_) => {
                    // No clients can come any more: served no longer.
                    self.requests = None;
                    return;
                }
            };
            let reply = handles[0];
            if count != 1 {
                for &handle in &handles[..count] {
                    let _ = taaj::close(handle);
                }
                continue;
            }
            match Request::decode(&message[..n]) {
                Some(Request::Version(_)) => {
                    let [a, b] = proto::VERSION.to_le_bytes();
                    let _ = taaj::send(reply, &[0, a, b], &[]);
                    let _ = taaj::close(reply);
                }
                Some(Request::Status(_)) => answer(reply, OK, &self.status()),
                Some(Request::Leave(_)) => {
                    if let Some((_, waiting)) = self.waiting.take() {
                        answer(waiting, FAILED, "stopped: asked to leave");
                    }
                    if self.station.network().is_some() {
                        println!("[wlan] leaving, as asked");
                    }
                    self.station.leave();
                    // (A join stopped: no failure of its to say.)
                    self.joining = false;
                    self.auto_scan = false;
                    self.to_keep = None;
                    // Left by asking: not joined again by itself.
                    self.rejoin.left();
                    self.pending = None;
                    answer(reply, OK, "left\n");
                }
                Some(Request::Kept(_)) => answer(reply, OK, &self.kept()),
                Some(Request::Simulate(protocols::wlan::Simulate { action })) => {
                    let (status, text) = self.simulate(action);
                    answer(reply, status, &text);
                }
                Some(Request::Forget(forget)) => {
                    let ssid = String::from_utf8_lossy(forget.ssid).into_owned();
                    if self.keeping.forget(forget.ssid) {
                        println!("[wlan] {} no longer kept, as asked", wifi::station::printable(forget.ssid));
                        answer(reply, OK, &format!("{ssid} no longer kept\n"));
                    } else {
                        answer(reply, NOT_FOUND, &format!("{ssid} is not kept"));
                    }
                }
                // A join asked while the rejoin round is at it: the round
                // gives way (k218-wifi-2).
                Some(Request::Join(_) | Request::JoinKeep(_) | Request::JoinOpen(_) | Request::JoinEnterprise(_) | Request::JoinPassword(_)) if self.waiting.is_none() && self.rejoin.is_active() => {
                    // (The network the round was joining is remembered: if
                    // this join fails, the round goes on - k218-wifi-3.)
                    self.rejoin.hand_join();
                    self.station.leave();
                    self.pending = None;
                    println!("[wlan] joining again stopped: another join was asked");
                    self.again_later(&message[..n], reply);
                }
                Some(_) if self.waiting.is_some() || !self.station.is_settled() => answer(reply, BUSY, "a scan or a join is already running"),
                // (Connected too, since k218-wifi-3: the connection stays.)
                Some(Request::Scan(_)) => match self.station.scan(now()) {
                    Ok(()) => self.waiting = Some((Waiting::Scan, reply)),
                    Err(_) => answer(reply, BUSY, "a scan or a join is already running"),
                },
                Some(Request::Join(protocols::wlan::Join { ssid, passphrase })) => self.start_join(ssid, passphrase, false, reply),
                Some(Request::JoinKeep(protocols::wlan::JoinKeep { ssid, passphrase })) => self.start_join(ssid, passphrase, true, reply),
                Some(Request::JoinOpen(protocols::wlan::JoinOpen { ssid, keep })) => self.start_join(ssid, b"", keep == 1, reply),
                Some(Request::JoinEnterprise(join)) => self.start_enterprise(&join, reply),
                Some(Request::JoinPassword(join)) => self.start_password(&join, reply),
                None => answer(reply, REFUSED, "not a request of this protocol"),
            }
        }
        // The passphrase, if one came, is not left in this buffer.
        crypto::ct::wipe(&mut message);
    }

    /// A join asked (Join, JoinKeep; JoinOpen with no passphrase):
    /// started, or refused at once.
    fn start_join(&mut self, ssid: &[u8], passphrase: &[u8], keep: bool, reply: Handle) {
        let name = String::from_utf8_lossy(ssid).into_owned();
        let started: Result<(), Failure> = if ssid.is_empty() || ssid.len() > wifi::element::SSID_MAX {
            Err(Failure::NotFound)
        } else if taaj::random(&mut [0u8; 1]).is_err() {
            // (No random numbers: no join; said, not guessed.)
            Err(Failure::NotSupported)
        } else if passphrase.is_empty() {
            self.station.join_open(ssid, now())
        } else {
            self.station.join(ssid, passphrase, now())
        };
        match started {
            Ok(()) => {
                println!("[wlan] joining {name}{}", if passphrase.is_empty() { ", an open network" } else { "" });
                self.joining = true;
                self.auto_scan = false;
                // The network left is remembered: joined again if this
                // join fails (k218-wifi-3).
                self.rejoin.hand_join();
                self.pending = Some(Credentials { ssid: ssid.to_vec(), secret: secret(passphrase) });
                self.to_keep = keep.then(|| ToKeep { ssid: ssid.to_vec(), passphrase: passphrase.to_vec() });
                self.waiting = Some((Waiting::Join, reply));
            }
            Err(Failure::Passphrase) => answer(reply, REFUSED, &Failure::Passphrase.describe()),
            Err(Failure::NotSupported) => answer(reply, FAILED, "no random numbers from the kernel: nothing is joined"),
            Err(_) => answer(reply, REFUSED, "a network's name is 1 to 32 bytes"),
        }
        if started.is_err() {
            self.back_to_the_network_left();
        }
    }

    /// An Enterprise network's join asked (JoinEnterprise, k218-eap-1):
    /// its settings read - the CA and server name pinned, the client
    /// certificate and its key's name together or neither - and started,
    /// or refused at once. Not kept; the rejoin round forgets the network
    /// joined before (an Enterprise network is not joined again by
    /// itself, nor the one it replaced).
    fn start_enterprise(&mut self, join: &protocols::wlan::JoinEnterprise, reply: Handle) {
        let split = usize::from(join.ca_length);
        let (Some(ca), Some(chain)) = (join.certificates.get(..split), join.certificates.get(split..)) else {
            return answer(reply, REFUSED, "the CA certificates' length is longer than the certificates");
        };
        let Some(ca) = wifi::eap::certificates(ca) else {
            return answer(reply, REFUSED, "refused: no CA certificate that reads - an Enterprise network is joined only with its CA pinned");
        };
        let chain = if chain.is_empty() { Some(Vec::new()) } else { wifi::eap::certificates(chain) };
        let Some(chain) = chain else {
            return answer(reply, REFUSED, "the client certificate chain does not read");
        };
        if chain.is_empty() != join.key.is_empty() {
            return answer(reply, REFUSED, "a client certificate and its key's name are given together, or neither");
        }
        if !join.key.is_empty() && !join.key.starts_with(keyring::WIFI_EAP_PREFIX) {
            return answer(reply, REFUSED, "the client certificate's key is named wifi.eap.NAME in the keyring");
        }
        if taaj::random(&mut [0u8; 1]).is_err() {
            return answer(reply, FAILED, "no random numbers from the kernel: nothing is joined");
        }
        let credentials = KeyCredentials { chain, key: String::from(join.key), ring: self.eap_ring.clone() };
        let enterprise = Enterprise {
            identity: join.identity.as_bytes().to_vec(),
            ca,
            server_name: String::from(join.server_name),
            credentials: Box::new(credentials),
            connect: wifi::eap::connect::<crypto::Chosen>,
            method: wifi::eap::Method::Tls,
        };
        let name = wifi::station::printable(join.ssid);
        match self.station.join_enterprise(join.ssid, enterprise, now()) {
            Ok(()) => {
                println!("[wlan] joining {name}, an Enterprise network (EAP-TLS) as {}, its server {} pinned", wifi::station::printable(join.identity.as_bytes()), join.server_name);
                self.joining = true;
                self.auto_scan = false;
                self.rejoin.left();
                self.pending = None;
                self.to_keep = None;
                self.waiting = Some((Waiting::Join, reply));
            }
            Err(why @ Failure::NotPinned) => answer(reply, REFUSED, &why.describe()),
            Err(_) => answer(reply, REFUSED, "a network's name is 1 to 32 bytes"),
        }
    }

    /// A password Enterprise network's join asked (JoinPassword,
    /// k218-auth-1): PEAP or TTLS, the CA and server name pinned, the
    /// password 1 to 256 bytes - held for this join alone, given to the
    /// EAP peer only inside the tunnel to the pinned server. Refused at
    /// once for settings that pin nothing. Not kept.
    fn start_password(&mut self, join: &protocols::wlan::JoinPassword, reply: Handle) {
        let method = match join.method {
            1 => wifi::eap::Method::Peap,
            2 => wifi::eap::Method::TtlsPap,
            3 => wifi::eap::Method::TtlsMschapv2,
            _ => return answer(reply, REFUSED, "the method is 1 (PEAP), 2 (TTLS with PAP) or 3 (TTLS with MS-CHAPv2)"),
        };
        let split = usize::from(join.ca_length);
        let (Some(ca), Some(password)) = (join.ca_and_password.get(..split), join.ca_and_password.get(split..)) else {
            return answer(reply, REFUSED, "the CA certificates' length is longer than what came");
        };
        if !(1..=wifi::tunnel::PASSWORD_MAX).contains(&password.len()) {
            return answer(reply, REFUSED, "a password is 1 to 256 bytes");
        }
        let Some(ca) = wifi::eap::certificates(ca) else {
            return answer(reply, REFUSED, "refused: no CA certificate that reads - an Enterprise network is joined only with its CA pinned, and a password is never sent to a server not checked");
        };
        if taaj::random(&mut [0u8; 1]).is_err() {
            return answer(reply, FAILED, "no random numbers from the kernel: nothing is joined");
        }
        let enterprise = Enterprise {
            identity: join.identity.as_bytes().to_vec(),
            ca,
            server_name: String::from(join.server_name),
            credentials: Box::new(PasswordCredentials { password: password.to_vec() }),
            connect: wifi::eap::connect::<crypto::Chosen>,
            method,
        };
        let name = wifi::station::printable(join.ssid);
        match self.station.join_enterprise(join.ssid, enterprise, now()) {
            Ok(()) => {
                println!("[wlan] joining {name}, an Enterprise network ({}) as {}, its server {} pinned; the password goes only inside TLS to it", method.name(), wifi::station::printable(join.identity.as_bytes()), join.server_name);
                self.joining = true;
                self.auto_scan = false;
                self.rejoin.left();
                self.pending = None;
                self.to_keep = None;
                self.waiting = Some((Waiting::Join, reply));
            }
            Err(why @ Failure::NotPinned) => answer(reply, REFUSED, &why.describe()),
            Err(_) => answer(reply, REFUSED, "a network's name is 1 to 32 bytes"),
        }
    }

    /// The simulated access points' EAP servers' logs (k218-auth-1), as
    /// they come: what a RADIUS server would log - never a password.
    fn say_radius(&mut self) {
        // (And what the station dropped for how it came, once - k218-auth-1.)
        if let Some(notice) = self.station.take_notice() {
            println!("[wlan] {notice}");
        }
        for at in 0..self.radio.access_points().len() {
            let name = wifi::station::printable(self.radio.access_points()[at].ssid());
            for line in self.radio.access_point_mut(at).take_eap_log() {
                println!("[wlan] sim radius ({name}): {line}");
            }
        }
    }

    /// A join asked by hand failed, or was refused before it started
    /// (k218-wifi-3): the network it left - connected, or being joined
    /// again - is joined again by the round, and said.
    fn back_to_the_network_left(&mut self) {
        if let Some(ssid) = self.rejoin.hand_join_failed(now()) {
            println!("[wlan] the join asked failed: {}, the network left, will be joined again", wifi::station::printable(&ssid));
        }
    }

    /// A request kept is answered once the station has done it.
    fn answer_waiting(&mut self) {
        let Some((what, reply)) = self.waiting else { return };
        if !self.station.is_settled() {
            return;
        }
        self.waiting = None;
        match what {
            Waiting::Scan => {
                let found = self.station.networks();
                let mut text = format!("{} network{} found\n", found.len(), if found.len() == 1 { "" } else { "s" });
                for network in found {
                    text.push_str(&line(network));
                }
                answer(reply, OK, &text);
            }
            Waiting::Join => match (self.station.network(), self.station.failure()) {
                (Some(network), None) if self.station.is_connected() => {
                    let mut text = format!("connected: {}", line(network));
                    if self.station.is_open() {
                        text.push_str("an open network: nothing is encrypted - use only what protects itself (ssh, https)\n");
                    }
                    if let Some(keep) = self.to_keep.take() {
                        self.keeping.add(&keep.ssid, &keep.passphrase);
                        println!("[wlan] {} kept, as asked", network.name());
                        // (Whether it is written yet is the keeper's to
                        // find - the ring may be locked: `wifi kept` says.)
                        text.push_str(match self.keeping.phase() {
                            Some(KeptPhase::Off) => "kept for this run alone: no keyring.wifi or files\n",
                            _ => "kept: sealed by the keyring and joined again at the next start (written once the ring is unlocked: wifi kept says)\n",
                        });
                    }
                    answer(reply, OK, &text);
                }
                (_, Some(Failure::NotFound)) => answer(reply, NOT_FOUND, &Failure::NotFound.describe()),
                (_, Some(why @ (Failure::Handshake | Failure::Password))) => answer(reply, WRONG_KEY, &why.describe()),
                (_, Some(why @ (Failure::Open | Failure::Encrypted | Failure::Enterprise | Failure::NotEnterprise))) => answer(reply, REFUSED, &why.describe()),
                (_, Some(why)) => answer(reply, FAILED, &why.describe()),
                _ => answer(reply, FAILED, "stopped"),
            },
        }
        // A join that failed keeps nothing (its passphrase wiped), and
        // the network it left is joined again (k218-wifi-3).
        if what == Waiting::Join {
            self.to_keep = None;
            if !self.station.is_connected() {
                self.back_to_the_network_left();
            }
        }
    }

    /// The station's changes, said once each: joined, or why a join or
    /// a connection ended. `was` follows every phase, the steps of a
    /// join included: a failure is a step to Idle from anything else.
    fn say_changes(&mut self) {
        let phase = self.station.phase();
        if phase == self.was {
            return;
        }
        let was = core::mem::replace(&mut self.was, phase);
        let roamed = self.station.roamed();
        match (phase, self.station.network(), self.station.failure()) {
            (Phase::Connected, Some(network), _) if self.roaming => {
                let fast = self.station.akm().is_some_and(wifi::keys::Akm::is_ft);
                let how = match roamed {
                    _ if fast => "fast transition (802.11r): keys in the reassociation, no 4-way handshake",
                    Some((_, true)) => "its PMK cached (PMKSA): no new SAE exchange",
                    _ if network.security().contains("WPA3") => "SAE made with it",
                    _ => "the same PSK",
                };
                println!("[wlan] roamed to {} ({}) on channel {}, {}: {how}; the link kept", network.name(), Address(network.bssid), network.channel, network.security());
            }
            (Phase::Connected, Some(network), _) => {
                let ft = if self.station.akm().is_some_and(wifi::keys::Akm::is_ft) { " with fast transition (802.11r)" } else { "" };
                println!("[wlan] joined {} ({}) on channel {}, {}{ft}: the link is up", network.name(), Address(network.bssid), network.channel, network.security());
            }
            (Phase::Idle, _, Some(why)) if self.roaming => println!("[wlan] roaming failed: {}", why.describe()),
            // (Not after a scan alone: the failure kept is an older one.)
            (Phase::Idle, _, Some(why)) if self.joining || was == Phase::Connected => println!("[wlan] {}", why.describe()),
            _ => {}
        }
        if matches!(phase, Phase::Idle | Phase::Connected) {
            self.roaming = false;
        }
        if matches!(phase, Phase::Idle | Phase::Connected) {
            self.joining = false;
        }
    }

    /// The networks kept, by name - never a passphrase.
    fn kept(&self) -> String {
        let networks = self.keeping.networks();
        let mut text = match self.keeping.phase() {
            Some(KeptPhase::Ready) => format!("{} network{} kept\n", networks.len(), if networks.len() == 1 { "" } else { "s" }),
            Some(KeptPhase::Off) => format!("{} network{} kept for this run alone (no keyring.wifi or files)\n", networks.len(), if networks.len() == 1 { "" } else { "s" }),
            _ => format!("{} network{} kept this run; the file waits for the keyring to be unlocked\n", networks.len(), if networks.len() == 1 { "" } else { "s" }),
        };
        for known in &networks {
            text.push_str(&wifi::station::printable(&known.ssid));
            if known.is_open() {
                text.push_str(" (open: not encrypted)");
            }
            text.push('\n');
        }
        text
    }

    /// Each new read of the networks kept (the start, or the ring
    /// unlocked): a scan of wlan's own, if nothing else is under way;
    /// when it ends, the strongest network kept that answered, joined.
    fn join_kept(&mut self) {
        // (The rejoin round, at work, takes the networks kept itself.)
        if self.rejoin.is_active() {
            return;
        }
        let loads = self.keeping.loads();
        if loads != self.loads_seen {
            // Connected already (joined by hand meanwhile): nothing to
            // do for this read. Busy otherwise: looked at again later.
            if self.station.is_connected() {
                self.loads_seen = loads;
            }
            if self.waiting.is_some() || self.station.phase() != Phase::Idle || self.auto_scan {
                return;
            }
            self.loads_seen = loads;
            if !self.keeping.networks().is_empty() && self.station.scan(now()).is_ok() {
                self.auto_scan = true;
            }
            return;
        }
        if !self.auto_scan || !self.station.is_settled() {
            return;
        }
        self.auto_scan = false;
        let kept = self.keeping.networks();
        // (Strongest first: the scan's order.)
        let chosen = self.station.networks().iter().find_map(|network| kept.iter().find(|known| known.ssid == network.ssid));
        match chosen {
            // (A network kept as open is joined only as open; one kept
            // with a passphrase never so - k218-wifi-2.)
            Some(known) => match if known.is_open() { self.station.join_open(&known.ssid, now()) } else { self.station.join(&known.ssid, &known.passphrase, now()) } {
                Ok(()) => {
                    println!("[wlan] joining {}, a network kept", wifi::station::printable(&known.ssid));
                    self.joining = true;
                    self.pending = Some(Credentials { ssid: known.ssid.clone(), secret: secret(&known.passphrase) });
                }
                Err(why) => println!("[wlan] {}, a network kept: {}", wifi::station::printable(&known.ssid), why.describe()),
            },
            None => println!("[wlan] none of the {} network{} kept answered the scan", kept.len(), if kept.len() == 1 { "" } else { "s" }),
        }
    }

    /// The joins wlan started itself, and the rejoin round (k218-wifi-2):
    /// a connection made becomes the one to join again; one that ended
    /// by itself starts the round, which then joins - each step said.
    fn keep_joined(&mut self) {
        if self.station.is_connected() {
            if let Some(credentials) = self.pending.take() {
                self.rejoin.connected(credentials);
            }
        } else if self.station.is_settled() && !self.joining {
            self.pending = None;
        }
        if self.waiting.is_some() || self.auto_scan || self.joining {
            return;
        }
        let kept = credentials(&self.keeping.networks());
        let Some(event) = self.rejoin.drive(&mut self.station, &kept, now()) else { return };
        let name = |ssid: &[u8]| wifi::station::printable(ssid);
        match event {
            Event::Lost(_) => {
                let lost = self.rejoin.current().map(|credentials| name(&credentials.ssid)).unwrap_or_default();
                println!("[wlan] {lost} will be joined again: the first try in {} s", wifi::rejoin::FIRST_WAIT / 1000);
            }
            Event::Joining(ssid) => println!("[wlan] joining {} again", name(&ssid)),
            Event::Scanning => println!("[wlan] scanning for the network lost and the networks kept"),
            Event::Joined(ssid) => println!("[wlan] {} joined again", name(&ssid)),
            Event::Failed(ssid, failure) => println!("[wlan] joining {} again failed: {}; trying again later", name(&ssid), failure.map_or(String::from("stopped"), |why| why.describe())),
        }
        // (The station's phases from here are said as any join's.)
        self.was = self.station.phase();
    }

    /// Roaming (k218-wifi-3): while connected and nothing else of wlan's
    /// own is under way, the policy looks - a scan while weak, a roam to a
    /// stronger access point of the network - each step said.
    fn roam(&mut self) {
        if self.waiting.is_some() || self.joining || self.auto_scan || self.rejoin.is_active() || self.roaming {
            return;
        }
        match self.roamer.drive(&mut self.station, now()) {
            Some(roam::Event::Scanning(signal)) => {
                let name = self.station.network().map(Network::name).unwrap_or_default();
                println!("[wlan] {name}'s access point is heard at {signal} dBm: scanning for a stronger one of it, connected");
            }
            Some(roam::Event::Roaming { from, signal, to, channel, heard }) => {
                println!("[wlan] roaming from {} ({signal} dBm) to {} on channel {channel} ({heard} dBm)", Address(from), Address(to));
                self.roaming = true;
                self.was = self.station.phase();
            }
            None => {}
        }
    }

    /// Management frames 802.11w kept from being believed, and the SA
    /// Queries that checked them, said as they come (k218-wifi-2).
    fn say_protection(&mut self) {
        // (The totals: a connection's own counters start again at its join.)
        let counters = self.station.totals();
        if counters.unreadable > self.unreadable_seen {
            let new = counters.unreadable - self.unreadable_seen;
            self.unreadable_seen = counters.unreadable;
            println!("[wlan] {new} protected management frame{} from the access point could not be read: no keys with it yet (its SA Query to the association before, which it then lets go)", if new == 1 { "" } else { "s" });
        }
        if counters.sa_queries > self.queries_seen {
            self.queries_seen = counters.sa_queries;
            println!("[wlan] an unprotected deauthentication: the access point asked under the keys (SA Query) whether the connection stands");
        }
        // Beacon protection (k218-wifi-3).
        if counters.beacons_forged > self.beacons_seen {
            let new = counters.beacons_forged - self.beacons_seen;
            self.beacons_seen = counters.beacons_forged;
            println!("[wlan] {new} beacon{} in the access point's name ignored: it did not check under the BIGTK (beacon protection)", if new == 1 { "" } else { "s" });
        }
        if counters.forged > self.forged_seen {
            let new = counters.forged - self.forged_seen;
            self.forged_seen = counters.forged;
            println!("[wlan] {new} management frame{} ignored: unprotected, replayed or forged on a connection with 802.11w", if new == 1 { "" } else { "s" });
        }
    }

    /// A request taken again once the station has left: what came, as if
    /// it came now.
    fn again_later(&mut self, message: &[u8], reply: Handle) {
        match Request::decode(message) {
            Some(Request::Join(protocols::wlan::Join { ssid, passphrase })) => self.start_join(ssid, passphrase, false, reply),
            Some(Request::JoinKeep(protocols::wlan::JoinKeep { ssid, passphrase })) => self.start_join(ssid, passphrase, true, reply),
            Some(Request::JoinOpen(protocols::wlan::JoinOpen { ssid, keep })) => self.start_join(ssid, b"", keep == 1, reply),
            Some(Request::JoinEnterprise(join)) => self.start_enterprise(&join, reply),
            Some(Request::JoinPassword(join)) => self.start_password(&join, reply),
            _ => answer(reply, REFUSED, "not a request of this protocol"),
        }
    }

    /// The simulated radio's tests (Simulate, k218-wifi-2): an attacker's
    /// forged deauthentication, an access point sending everyone away, or
    /// one out of the air a while.
    fn simulate(&mut self, action: &str) -> (u8, String) {
        let words: alloc::vec::Vec<&str> = action.split_whitespace().collect();
        // By name (the first of that name) or by address (k218-wifi-3: two
        // access points of one network).
        let find = |radio: &SimRadio, name: &str| radio.access_points().iter().position(|ap| ap.ssid() == name.as_bytes() || mac(name) == Some(ap.bssid()));
        let (what, name, seconds) = match words[..] {
            [what @ ("forge-deauth" | "deauth-all" | "forge-beacon"), name] => (what, name, 0),
            ["drop", name, seconds] => match seconds.parse::<u64>() {
                Ok(seconds) if (1..=600).contains(&seconds) => ("drop", name, seconds),
                _ => return (REFUSED, String::from("drop NAME SECONDS: 1 to 600 seconds")),
            },
            ["signal", name, dbm] => {
                let signal = match dbm {
                    "off" => None,
                    dbm => match dbm.parse::<i8>() {
                        Ok(dbm) if (-100..=-20).contains(&dbm) => Some(dbm),
                        _ => return (REFUSED, String::from("signal NAME|ADDRESS DBM: -100 to -20 dBm, or off")),
                    },
                };
                let Some(at) = find(&self.radio, name) else { return (NOT_FOUND, format!("no simulated access point {name}")) };
                self.radio.set_signal(at, signal);
                let address = Address(self.radio.access_points()[at].bssid());
                return match signal {
                    Some(dbm) => {
                        println!("[wlan] simulated: {address} heard at {dbm} dBm");
                        (OK, format!("{address} heard at {dbm} dBm\n"))
                    }
                    None => {
                        println!("[wlan] simulated: {address} out of range");
                        (OK, format!("{address} out of range\n"))
                    }
                };
            }
            _ => return (REFUSED, String::from("forge-deauth NAME | forge-beacon NAME | deauth-all NAME | drop NAME SECONDS | signal NAME|ADDRESS DBM|off")),
        };
        let Some(at) = find(&self.radio, name) else { return (NOT_FOUND, format!("no simulated access point {name}")) };
        match what {
            "forge-deauth" => {
                self.radio.access_point_mut(at).forge_deauth(CARD, 7);
                println!("[wlan] simulated: a deauthentication forged in {name}'s name");
                (OK, format!("a deauthentication forged in {name}'s name, unprotected\n"))
            }
            "forge-beacon" => {
                self.radio.access_point_mut(at).forge_beacon(now(), false);
                println!("[wlan] simulated: a beacon forged in {name}'s name, its MIC under a key the forger made up");
                (OK, format!("a beacon forged in {name}'s name\n"))
            }
            "deauth-all" => {
                self.radio.access_point_mut(at).deauthenticate_all(3);
                println!("[wlan] simulated: {name} sends every station away");
                (OK, format!("{name} sent every station away\n"))
            }
            _ => {
                self.radio.silence(at, now() + seconds * 1000);
                println!("[wlan] simulated: {name} out of the air for {seconds} s");
                (OK, format!("{name} out of the air for {seconds} s\n"))
            }
        }
    }

    fn status(&self) -> String {
        let counters = self.station.counters();
        let mut text = match (self.station.phase(), self.station.network()) {
            (Phase::Connected, Some(network)) => format!("connected: {}", line(network)),
            (Phase::Idle, _) => String::from("not connected\n"),
            (Phase::Scanning { .. }, _) if self.waiting.map(|(what, _)| what) != Some(Waiting::Join) => String::from("scanning\n"),
            _ => String::from("joining\n"),
        };
        if let Some(why) = self.station.failure() {
            text.push_str(&format!("the last join or connection ended: {}\n", why.describe()));
        }
        if let Some(round) = self.rejoin.describe(now()) {
            text.push_str(&round);
        }
        if let (Some(signal), true) = (self.station.signal(), self.station.is_connected()) {
            text.push_str(&format!("signal {signal} dBm (averaged); roamed {} time{} within the network\n", counters.roams, if counters.roams == 1 { "" } else { "s" }));
        }
        // Fast transition (k218-auth-1).
        if self.station.is_connected() && self.station.akm().is_some_and(wifi::keys::Akm::is_ft) {
            text.push_str(&format!("fast transition (802.11r): {} roam{} with no 4-way handshake; {} 4-way handshake{} this connection\n", counters.fast_roams, if counters.fast_roams == 1 { "" } else { "s" }, counters.handshakes, if counters.handshakes == 1 { "" } else { "s" }));
        }
        if self.station.is_open() && self.station.is_connected() {
            text.push_str("an open network: nothing is encrypted\n");
        } else if self.station.is_connected() {
            text.push_str(if self.station.is_protected() {
                "management frames protected (802.11w): deauthentications are believed only sealed or under BIP\n"
            } else {
                "management frames not protected: the network does not offer 802.11w\n"
            });
            if self.station.checks_beacons() {
                text.push_str("beacons protected (BIGTK): the access point's beacons are believed only under its key\n");
            }
        }
        // This connection's (k218-wifi-3: from its join), then the totals.
        text.push_str(&format!("frames: {} sent and {} received under CCMP, {} dropped\n", counters.sealed, counters.opened, counters.dropped));
        text.push_str(&format!("management frames: {} forged or replayed dropped, {} SA queries\n", counters.forged, counters.sa_queries));
        if counters.beacons_forged > 0 || self.station.checks_beacons() {
            text.push_str(&format!("beacons: {} forged or replayed dropped\n", counters.beacons_forged));
        }
        if counters.unreadable > 0 {
            text.push_str(&format!("management frames no keys could open: {} (the access point's SA Query to the association before)\n", counters.unreadable));
        }
        let totals = self.station.totals();
        text.push_str(&format!(
            "since wlan started: {} frames sent and {} received under CCMP, {} dropped; {} management frames and {} beacons forged or replayed dropped, {} SA queries, {} roams\n",
            totals.sealed, totals.opened, totals.dropped, totals.forged, totals.beacons_forged, totals.sa_queries, totals.roams
        ));
        text
    }
}

impl nic_service::Card for Wlan {
    fn address(&self) -> [u8; nic::ADDRESS] {
        self.station.address()
    }

    /// Up while joined: the network service asks DHCP when it comes up.
    /// Roaming within the network keeps it up (k218-wifi-3): the same
    /// network, the same address.
    fn link_up(&mut self) -> bool {
        self.station.is_connected() || self.station.is_roaming()
    }

    /// Called each time round the card service's loop (each tick, with
    /// no interrupt): the requests on "wlan", the radio, the timers -
    /// then the Ethernet frames the network sent.
    fn receive(&mut self, pass: &mut dyn FnMut(Option<&[u8]>, bool)) {
        self.serve();
        self.station.run(&mut self.radio, now());
        self.answer_waiting();
        self.say_changes();
        self.join_kept();
        self.keep_joined();
        self.roam();
        self.say_protection();
        self.say_radius();
        while let Some(frame) = self.station.take_ethernet() {
            pass(Some(&frame), false);
        }
    }

    /// Sealed to the access point; refused (counted by the card service)
    /// while not joined - the link is down.
    fn send(&mut self, frame: &[u8]) -> bool {
        self.station.send_ethernet(frame).is_ok()
    }

    fn take_sent(&mut self) {}

    fn transmit_full(&mut self) -> bool {
        false
    }

    fn interrupt_seen(&mut self) {}
}

fn main() -> i64 {
    let Some(card_requests) = taaj::startup_handle(0) else {
        println!("[wlan] started without its card's channel (nic.wlan)");
        return 1;
    };
    let requests = taaj::startup_handle(1);
    if requests.is_none() {
        println!("[wlan] started without \"wlan\": no scan or join can be asked");
    }
    let made = AccessPoint::new(SIM_SSID, SIM_PASSPHRASE, SIM_CHANNEL, AP, random).and_then(|ap| {
        Ok((
            ap,
            AccessPoint::with_security(SIM3_SSID, SIM_PASSPHRASE, Security::Wpa3, SIM3_CHANNEL, AP3, random)?.with_lan(Lan::on([192, 168, 51])),
            AccessPoint::open(OPEN_SSID, OPEN_CHANNEL, AP_OPEN, random)?.with_lan(Lan::on([192, 168, 52])),
        ))
    });
    // (Its certificates' validity is checked against the wall clock: the
    // test chain's years.)
    let eap = AccessPoint::enterprise(EAP_SSID, wifi::sim::eap_test::server(wall()), EAP_CHANNEL, AP_EAP, random).map(|ap| ap.with_lan(Lan::on([192, 168, 53])));
    let made = made.and_then(|(ap, ap3, open)| {
        let ap3b = AccessPoint::with_security(SIM3_SSID, SIM_PASSPHRASE, Security::Wpa3, SIM3B_CHANNEL, AP3B, random)?.sharing_lan_with(&ap3);
        Ok((ap, ap3, open, ap3b))
    });
    let (ap, ap3, open, ap3b) = match made {
        Ok(made) => made,
        Err(error) => {
            println!("[wlan] the simulated access points: {error:?}");
            return 2;
        }
    };
    println!(
        "[wlan] a simulated Wi-Fi card {} (wifisim): its access points \"{}\" {} on channel {}, {}, and \"{}\" {} on channel {}, {}, 802.11w required; and \"{}\" {} on channel {}, {}",
        Address(CARD),
        wifi::station::printable(SIM_SSID),
        Address(AP),
        SIM_CHANNEL,
        ap.security().name(),
        wifi::station::printable(SIM3_SSID),
        Address(AP3),
        SIM3_CHANNEL,
        ap3.security().name(),
        wifi::station::printable(OPEN_SSID),
        Address(AP_OPEN),
        OPEN_CHANNEL,
        open.security().name()
    );
    println!("[wlan] and a second access point of \"{}\" {} on channel {} (the same network behind it, for roaming): out of range until `wifi sim signal`", wifi::station::printable(SIM3_SSID), Address(AP3B), SIM3B_CHANNEL);
    let mut radio = SimRadio::new(CARD, ap, now);
    radio.add(ap3);
    radio.add(open);
    radio.add(ap3b);
    radio.set_signal(AP3B_INDEX, None);
    match eap {
        Ok(eap) => {
            println!("[wlan] and \"{}\" {} on channel {}, {}: its server taaj.test, the test certificates' (tls/tests/certs)", wifi::station::printable(EAP_SSID), Address(AP_EAP), EAP_CHANNEL, eap.security().name());
            radio.add(eap);
        }
        Err(error) => println!("[wlan] the simulated Enterprise access point: {error:?}"),
    }
    // k218-auth-1: the password Enterprise network and the FT-PSK one, two
    // access points each in one mobility domain, out of range.
    let more = (|| -> Result<[AccessPoint; 4], wifi::Error> {
        let server = || wifi::sim::eap_test::password_server(wall());
        let peap = AccessPoint::enterprise(PEAP_SSID, server(), PEAP_CHANNELS[0], AP_PEAP, random)?.with_lan(Lan::on([192, 168, 54])).with_ft([0x54, 0x62], b"radius.taaj.test");
        let peap_b = AccessPoint::enterprise(PEAP_SSID, server(), PEAP_CHANNELS[1], AP_PEAP_B, random)?.sharing_lan_with(&peap).in_mobility_domain_of(&peap);
        let ft = AccessPoint::new(FT_SSID, FT_PASSPHRASE, FT_CHANNELS[0], AP_FT, random)?.with_lan(Lan::on([192, 168, 55])).with_ft([0x54, 0x61], b"r0kh.taaj.test");
        let ft_b = AccessPoint::new(FT_SSID, FT_PASSPHRASE, FT_CHANNELS[1], AP_FT_B, random)?.sharing_lan_with(&ft).in_mobility_domain_of(&ft);
        Ok([peap, peap_b, ft, ft_b])
    })();
    match more {
        Ok(more) => {
            println!("[wlan] and \"{}\" {} and {} on channels {} and {}, WPA2/WPA3-Enterprise with FT-802.1X: PEAP and EAP-TTLS against its RADIUS-like server (taaj.test); and \"{}\" {} and {} on channels {} and {}, FT-PSK: each out of range until `wifi sim signal`", wifi::station::printable(PEAP_SSID), Address(AP_PEAP), Address(AP_PEAP_B), PEAP_CHANNELS[0], PEAP_CHANNELS[1], wifi::station::printable(FT_SSID), Address(AP_FT), Address(AP_FT_B), FT_CHANNELS[0], FT_CHANNELS[1]);
            for ap in more {
                radio.add(ap);
                let at = radio.access_points().len() - 1;
                radio.set_signal(at, None);
            }
        }
        Err(error) => println!("[wlan] the simulated FT and password access points: {error:?}"),
    }
    // keyring.wifi for Enterprise networks' client keys (k218-eap-1):
    // looked up before the keeper thread takes the names channel, so that
    // the two never ask the registry at once.
    let eap_ring = taaj::startup_handle(2).map(taaj::services::Services::new).and_then(|services| Keyring::wifi_in(&services)).map(Rc::new);
    // The networks kept (k218-wifi-1): its names, startup handle 2.
    let keeping = Keeping::new(taaj::startup_handle(2));
    let mut card = Wlan { station: Station::new(CARD, random), radio, requests, waiting: None, was: Phase::Idle, joining: false, keeping, loads_seen: 0, auto_scan: false, to_keep: None, rejoin: Rejoin::new(), pending: None, forged_seen: 0, queries_seen: 0, beacons_seen: 0, unreadable_seen: 0, roamer: Roamer::new(), roaming: false, eap_ring };
    nic_service::serve(&mut card, "wlan", card_requests, None)
}
