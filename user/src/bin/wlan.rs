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
//!     "TheTaaJ-sim" on channel 6 with a router and DHCP server behind
//!     it. A real card replaces that alone; the Radio trait is four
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
//!      leave, status - for the `wifi` command
//!
//! A passphrase comes in a Join request, becomes the PSK in the station
//! (PBKDF2), and the request's bytes are wiped: it is never printed,
//! logged, answered or kept. Where a joined network's passphrase should
//! be kept across boots is the keyring's question (a follow-up).

#![no_std]
#![no_main]

extern crate alloc;

use abi::nic;
use alloc::format;
use alloc::string::String;
use protocols::wlan::{self as proto, Answer, Request};
use taaj::nic_service::{self, Address};
use taaj::{println, Handle};
use wifi::sim::{AccessPoint, SimRadio};
use wifi::station::{Failure, Network, Phase, Station};
use wifi::Mac;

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
/// The simulated network: its name, channel and passphrase. A test
/// network's, written here and in the boot test (wifi-test.sh): it
/// guards nothing.
const SIM_SSID: &[u8] = b"TheTaaJ-sim";
const SIM_CHANNEL: u8 = 6;
const SIM_PASSPHRASE: &[u8] = b"taaj-wifi-test";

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
}

fn answer(to: Handle, status: u8, text: &str) {
    let mut reply = [0u8; abi::MESSAGE_MAX as usize];
    // (A text too long for one message is cut: lines are short.)
    let text = &text[..text.len().min(reply.len() - 8)];
    if let Some(n) = (Answer { status, text }).encode(&mut reply) {
        let _ = taaj::send(to, &reply[..n], &[]);
    }
    let _ = taaj::close(to);
}

fn line(network: &Network) -> String {
    format!("{:<32} {}  channel {:>2}  {:>4} dBm  {}\n", network.name(), Address(network.bssid), network.channel, network.signal, network.security())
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
                    answer(reply, OK, "left\n");
                }
                Some(_) if self.waiting.is_some() || !self.station.is_settled() => answer(reply, BUSY, "a scan or a join is already running"),
                Some(Request::Scan(_)) => match self.station.scan(now()) {
                    Ok(()) => self.waiting = Some((Waiting::Scan, reply)),
                    Err(_) => answer(reply, BUSY, "connected: leave the network first to scan"),
                },
                Some(Request::Join(join)) => {
                    let ssid = String::from_utf8_lossy(join.ssid).into_owned();
                    let started = if join.ssid.is_empty() || join.ssid.len() > wifi::element::SSID_MAX {
                        Err(Failure::NotFound)
                    } else if taaj::random(&mut [0u8; 1]).is_err() {
                        // (No random numbers: no join; said, not guessed.)
                        Err(Failure::NotSupported)
                    } else {
                        self.station.join(join.ssid, join.passphrase, now())
                    };
                    match started {
                        Ok(()) => {
                            println!("[wlan] joining {ssid}");
                            self.joining = true;
                            self.waiting = Some((Waiting::Join, reply));
                        }
                        Err(Failure::Passphrase) => answer(reply, REFUSED, &Failure::Passphrase.describe()),
                        Err(Failure::NotSupported) => answer(reply, FAILED, "no random numbers from the kernel: nothing is joined"),
                        Err(_) => answer(reply, REFUSED, "a network's name is 1 to 32 bytes"),
                    }
                }
                None => answer(reply, REFUSED, "not a request of this protocol"),
            }
        }
        // The passphrase, if one came, is not left in this buffer.
        crypto::ct::wipe(&mut message);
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
                (Some(network), None) if self.station.is_connected() => answer(reply, OK, &format!("connected: {}", line(network))),
                (_, Some(Failure::NotFound)) => answer(reply, NOT_FOUND, &Failure::NotFound.describe()),
                (_, Some(Failure::Handshake)) => answer(reply, WRONG_KEY, &Failure::Handshake.describe()),
                (_, Some(why)) => answer(reply, FAILED, &why.describe()),
                _ => answer(reply, FAILED, "stopped"),
            },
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
        match (phase, self.station.network(), self.station.failure()) {
            (Phase::Connected, Some(network), _) => println!("[wlan] joined {} ({}) on channel {}, {}: the link is up", network.name(), Address(network.bssid), network.channel, network.security()),
            // (Not after a scan alone: the failure kept is an older one.)
            (Phase::Idle, _, Some(why)) if self.joining || was == Phase::Connected => println!("[wlan] {}", why.describe()),
            _ => {}
        }
        if matches!(phase, Phase::Idle | Phase::Connected) {
            self.joining = false;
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
        text.push_str(&format!("frames: {} sent and {} received under CCMP, {} dropped\n", counters.sealed, counters.opened, counters.dropped));
        text
    }
}

impl nic_service::Card for Wlan {
    fn address(&self) -> [u8; nic::ADDRESS] {
        self.station.address()
    }

    /// Up while joined: the network service asks DHCP when it comes up.
    fn link_up(&mut self) -> bool {
        self.station.is_connected()
    }

    /// Called each time round the card service's loop (each tick, with
    /// no interrupt): the requests on "wlan", the radio, the timers -
    /// then the Ethernet frames the network sent.
    fn receive(&mut self, pass: &mut dyn FnMut(Option<&[u8]>, bool)) {
        self.serve();
        self.station.run(&mut self.radio, now());
        self.answer_waiting();
        self.say_changes();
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
    let ap = match AccessPoint::new(SIM_SSID, SIM_PASSPHRASE, SIM_CHANNEL, AP, random) {
        Ok(ap) => ap,
        Err(error) => {
            println!("[wlan] the simulated access point: {error:?}");
            return 2;
        }
    };
    println!(
        "[wlan] a simulated Wi-Fi card {} (wifisim): its access point \"{}\" {} on channel {}, WPA2-Personal",
        Address(CARD),
        wifi::station::printable(SIM_SSID),
        Address(AP),
        SIM_CHANNEL
    );
    let mut card = Wlan { station: Station::new(CARD, random), radio: SimRadio::new(CARD, ap, now), requests, waiting: None, was: Phase::Idle, joining: false };
    nic_service::serve(&mut card, "wlan", card_requests, None)
}
