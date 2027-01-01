//! wireguard - WireGuard tunnels (wireguard-1): the protocol of the
//! `wireguard` crate (the handshake, sessions, timers, cryptokey
//! routing), a UDP socket of the network service's, and the tunnel
//! handed to the network service as a card, "nic.wg" - as wlan's Wi-Fi
//! station is "nic.wlan". The network service takes it as it takes a USB
//! adapter (net::hotplug): there while this service runs, its link up
//! while a tunnel is, its address asked by DHCP - which the card answers
//! itself with the tunnel's (`wireguard::card`).
//!
//! Why a service of its own, not inside net: the tunnel's keys and its
//! parsing of every datagram that arrives from anywhere are in a process
//! that holds nothing else - no card, no other socket, no filter, no
//! route. net holds no WireGuard key; this service holds no other
//! right. The price is a copy more of each packet (net -> card -> socket
//! -> net), measured in the journal.
//!
//! Startup handles, from init (wireguard.service):
//!   0  the card protocol's requests ("nic.wg")
//!   1  this service's requests ("wireguard", idl/wireguard.idl), for
//!      the `wg` command
//!   2  its names: "net" (its one UDP socket), "files" (/var/wireguard)
//!      and "keyring.wireguard" (the one key that seals the tunnels'
//!      keys, `wireguard.keys`)
//!
//! Keys: a configuration's private and preshared keys come in an Import
//! request, are sealed by keyd at once into /var/wireguard/NAME.key (the
//! tunnel's name the AAD: a file copied to another name does not open),
//! and the request's bytes wiped; the configuration is kept without them
//! (NAME.conf, `PresharedKey = (sealed)`). Up unseals them into the
//! device's memory alone - never written, printed or answered. The heap
//! is never swapped (`swap no`).
//!
//! The routes are not this service's: `wg up` sets them (it holds
//! net.admin), from what Up answers.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use abi::nic;
use protocols::wireguard::{self as proto, Answer, Request};
use taaj::files::{FileError, Files, Status};
use taaj::keyring::{Key, KeyError, Keyring, LOCKED};
use taaj::net::{Arrival, Ip, Ipv4, Net, UdpSocket};
use taaj::nic_service;
use taaj::services::Services;
use taaj::{println, Handle};
use wireguard::allowedips::Address;
use wireguard::card::{self, FromNet, Lease};
use wireguard::config::{self, Config, Mode, Where};
use wireguard::device::{Device, Endpoint, Event, Output, PeerConfig, Time};
use wireguard::{Dropped, KEY};

taaj::program!(main);

const OK: u8 = 0;
const NOT_FOUND: u8 = 1;
const BAD_CONFIG: u8 = 2;
const FAILED: u8 = 3;
const BUSY: u8 = 4;
const REFUSED: u8 = 5;
const LOCKED_STATUS: u8 = 6;

/// Where the tunnels are kept.
const DIRECTORY: &str = "/var/wireguard";
/// The keyring's key that seals them (keyring.wireguard's prefix).
const SEALING_KEY: &str = "wireguard.keys";
/// The most a wg-quick file may be, as Import takes it (it comes in one
/// message).
const IMPORT_MAX: usize = 12 << 10;
/// A name: as Linux's interfaces' (IFNAMSIZ - 1).
const NAME_MAX: usize = 15;
/// The most datagrams taken in one turn of the card's loop.
const DATAGRAMS_A_TURN: usize = 64;

fn now_ms() -> u64 {
    taaj::ticks() * (1000 / abi::TICKS_PER_SECOND)
}

fn time() -> Time {
    Time { ms: now_ms(), wall_ns: taaj::realtime_ns() }
}

/// The kernel's random bytes. Without them no handshake may be made (an
/// ephemeral key anyone could guess gives the session away): the
/// service ends, and `wg up` says it failed. Up checks first.
fn random(out: &mut [u8]) {
    if taaj::random(out).is_err() {
        println!("[wireguard] no random numbers: ending rather than make a guessable key");
        taaj::exit(7);
    }
}

fn valid_name(name: &str) -> bool {
    (1..=NAME_MAX).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"_=+.-".contains(&b)) && name != "." && name != ".."
}

fn answer(to: Handle, status: u8, text: &str) {
    let mut reply = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    // (A text too long for one message is cut: lines are short.)
    let mut end = text.len().min(reply.len() - 8);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    if let Some(n) = (Answer { status, text: &text[..end] }).encode(&mut reply) {
        let _ = taaj::send(to, &reply[..n], &[]);
    }
    let _ = taaj::close(to);
}

/// What the sealed keys are bound to: the tunnel's name and its stored
/// configuration's hash (review 2, finding 7) - a key file copied to
/// another name, or a configuration changed beside it (another peer's
/// public key, the peers reordered so that a preshared key goes to
/// another), does not open.
fn associated(name: &str, stored: &[u8]) -> Vec<u8> {
    let mut aad = format!("wireguard-1 {name} ").into_bytes();
    aad.extend_from_slice(&wireguard::primitives::hash(&[stored]));
    aad
}

fn ipv4(address: &Address) -> Option<[u8; 4]> {
    match address {
        Address::V4(a) => Some(*a),
        Address::V6(_) => None,
    }
}

/// The tunnel up.
struct Tunnel {
    name: String,
    device: Device,
    socket: UdpSocket,
    lease: Lease,
    /// TCP's largest segment through it: the MTU less 40.
    most_segment: u16,
    /// What Up answered: for `wg down`.
    lines: String,
}

struct Wg {
    requests: Option<Handle>,
    services: Option<Services>,
    files: Option<Files>,
    ring: Option<Keyring>,
    key: Option<Key>,
    tunnel: Option<Tunnel>,
    /// Frames for net: ARP and DHCP answers, packets out of the tunnel.
    to_net: VecDeque<Vec<u8>>,
    out: Output,
    /// The kinds of drop said once each, the first time in the service's
    /// life (a flood of them is not a flood of log lines); counted in
    /// Show.
    said: Vec<Dropped>,
    /// Frames from net that are not IPv4, ARP or DHCP, and IPv6 packets
    /// out of the tunnel: dropped, counted in Show.
    not_ipv4: u64,
}

impl Wg {
    fn net(&self) -> Option<Net> {
        self.services.as_ref()?.lookup("net").ok().map(Net::new)
    }

    /// The sealing key, opened or made; LOCKED while the ring is.
    fn sealing_key(&mut self) -> Result<&Key, (u8, String)> {
        if self.ring.is_none() {
            self.ring = self.services.as_ref().and_then(Keyring::wireguard_in);
        }
        let Some(ring) = self.ring.as_ref() else {
            return Err((FAILED, String::from("no keyring.wireguard: this service was started without it")));
        };
        if self.key.is_none() {
            match ring.wireguard_key(SEALING_KEY) {
                Ok(key) => self.key = Some(key),
                Err(KeyError::Refused(LOCKED, _)) => return Err((LOCKED_STATUS, String::from("the keyring is locked: `keyring unlock` first"))),
                Err(error) => return Err((FAILED, format!("keyd: {}", describe(&error)))),
            }
        }
        Ok(self.key.as_ref().expect("opened above"))
    }

    /// Sealed (or unsealed) with the sealing key - opened again once if
    /// keyd closed it meanwhile (the ring locked, keyd restarted).
    fn with_key(&mut self, what: &dyn Fn(&Key) -> Result<Vec<u8>, KeyError>) -> Result<Vec<u8>, (u8, String)> {
        for _ in 0..2 {
            let key = self.sealing_key()?;
            match what(key) {
                Ok(bytes) => return Ok(bytes),
                Err(KeyError::Unreachable(_)) => self.key = None,
                Err(KeyError::Refused(LOCKED, _)) => return Err((LOCKED_STATUS, String::from("the keyring is locked: `keyring unlock` first"))),
                Err(error) => return Err((FAILED, format!("keyd: {}", describe(&error)))),
            }
        }
        Err((FAILED, String::from("keyd closed the key twice")))
    }

    fn files(&mut self) -> Result<&Files, (u8, String)> {
        if self.files.is_none() {
            self.files = self.services.as_ref().and_then(|services| services.lookup("files").ok()).map(Files::new);
        }
        self.files.as_ref().ok_or((FAILED, String::from("no file service")))
    }

    fn read(&mut self, path: &str) -> Result<Option<Vec<u8>>, (u8, String)> {
        let files = self.files()?;
        let mut bytes = Vec::new();
        match files.read(path, |piece| bytes.extend_from_slice(piece)) {
            Ok(_) => Ok(Some(bytes)),
            Err(FileError::Refused(Status::NotFound)) => Ok(None),
            Err(_) => Err((FAILED, format!("{path} cannot be read"))),
        }
    }

    /// `bytes` written to `path` whole or not at all: a new file, then
    /// renamed over the old.
    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), (u8, String)> {
        let files = self.files()?;
        let _ = files.make_directory(DIRECTORY);
        let new = format!("{path}.new");
        let written = files.write(&new, bytes).is_ok_and(|n| n == bytes.len() as u64) && files.sync(&new).is_ok() && files.rename(&new, path).is_ok();
        if written { Ok(()) } else { Err((FAILED, format!("{path} cannot be written"))) }
    }

    // ---- the requests on "wireguard" ----

    fn serve(&mut self) {
        let Some(requests) = self.requests else { return };
        let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
        while let Ok(Some(_)) = taaj::poll(&[requests]) {
            let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
            let (n, count) = match taaj::receive(requests, &mut message, &mut handles) {
                Ok(received) => received,
                Err(_) => {
                    self.requests = None;
                    return;
                }
            };
            if count != 1 {
                for &handle in &handles[..count] {
                    let _ = taaj::close(handle);
                }
                crypto::ct::wipe(&mut message[..n]);
                continue;
            }
            let reply = handles[0];
            let (status, text) = match Request::decode(&message[..n]) {
                Some(Request::Version(_)) => {
                    let [a, b] = proto::VERSION.to_le_bytes();
                    let _ = taaj::send(reply, &[0, a, b], &[]);
                    let _ = taaj::close(reply);
                    continue;
                }
                Some(Request::Import(proto::Import { name, config })) => self.import(name, config),
                Some(Request::Up(proto::Up { name })) => self.up(name),
                Some(Request::Down(proto::Down { name })) => self.down(name),
                Some(Request::Show(_)) => (OK, self.show()),
                Some(Request::Set(proto::Set { words })) => self.set(words),
                None => (REFUSED, String::from("not a request of this protocol")),
            };
            // An imported file's keys are not left in the buffer.
            crypto::ct::wipe(&mut message[..n]);
            answer(reply, status, &text);
        }
    }

    fn import(&mut self, name: &str, text: &[u8]) -> (u8, String) {
        if !valid_name(name) {
            return (BAD_CONFIG, String::from("a tunnel's name is 1 to 15 letters, digits, _ = + . -"));
        }
        if text.len() > IMPORT_MAX {
            return (BAD_CONFIG, String::from("the file is longer than 12 KiB"));
        }
        if self.tunnel.as_ref().is_some_and(|tunnel| tunnel.name == name) {
            return (BUSY, format!("{name} is up: `wg down {name}` first"));
        }
        let Ok(text) = core::str::from_utf8(text) else {
            return (BAD_CONFIG, String::from("the file is not UTF-8 text"));
        };
        let config = match Config::parse(text, Mode::Import) {
            Ok(config) => config,
            Err(error) => return (BAD_CONFIG, format!("{error}")),
        };
        if !config.addresses.iter().any(|a| matches!(a.address, Address::V4(_))) {
            return (BAD_CONFIG, String::from("no IPv4 Address in [Interface]: the tunnel carries IPv4 only for now"));
        }
        let mut secrets = config.secrets();
        let stored = config.stored_text();
        let aad = associated(name, stored.as_bytes());
        let sealed = self.with_key(&|key| key.seal(&aad, &secrets));
        crypto::ct::wipe(&mut secrets);
        let sealed = match sealed {
            Ok(sealed) => sealed,
            Err(failed) => return failed,
        };
        // The keys first: a configuration is never there without them.
        if let Err(failed) = self.write(&format!("{DIRECTORY}/{name}.key"), &sealed) {
            return failed;
        }
        if let Err(failed) = self.write(&format!("{DIRECTORY}/{name}.conf"), stored.as_bytes()) {
            return failed;
        }
        let public = wireguard::primitives::public(config.private.as_ref().expect("an import has one"));
        let mut text = format!("{name} kept: public key {}, {} peer{}\n", config::key_to_base64(&public), config.peers.len(), if config.peers.len() == 1 { "" } else { "s" });
        for warning in &config.warnings {
            text += &format!("warning: {warning}\n");
        }
        println!("[wireguard] {name} imported ({} peers); its keys sealed in {DIRECTORY}/{name}.key", config.peers.len());
        (OK, text)
    }

    /// NAME's configuration with its secrets.
    fn load(&mut self, name: &str) -> Result<Config, (u8, String)> {
        if !valid_name(name) {
            return Err((NOT_FOUND, String::from("not a tunnel's name")));
        }
        let Some(text) = self.read(&format!("{DIRECTORY}/{name}.conf"))? else {
            return Err((NOT_FOUND, format!("no tunnel {name}: `wg import {name} FILE` first")));
        };
        let aad = associated(name, &text);
        let text = String::from_utf8(text).map_err(|_| (FAILED, format!("{name}.conf is not text")))?;
        let mut config = Config::parse(&text, Mode::Stored).map_err(|error| (FAILED, format!("{name}.conf: {error}")))?;
        let Some(sealed) = self.read(&format!("{DIRECTORY}/{name}.key"))? else {
            return Err((FAILED, format!("{name}.key is missing: import it again")));
        };
        // (A .conf changed since the import - a peer's key, endpoint,
        // AllowedIPs or order - does not open: its hash is in the AAD.)
        let mut secrets = self.with_key(&|key| key.unseal(&aad, &sealed)).map_err(|(status, text)| {
            if status == FAILED { (FAILED, format!("{name}.key does not open with {name}.conf as it is ({text}): changed since the import? import it again")) } else { (status, text) }
        })?;
        let put = config.put_secrets(&secrets);
        crypto::ct::wipe(&mut secrets);
        if !put {
            return Err((FAILED, format!("{name}.key does not match {name}.conf: import it again")));
        }
        Ok(config)
    }

    /// What Up and Down answer: the lease, and the routes `wg` sets.
    fn lines(lease: &Lease, config: &Config, endpoints: &[Endpoint]) -> String {
        let a = lease.address;
        let g = lease.gateway;
        let mut text = format!("lease {}.{}.{}.{}/{} {}.{}.{}.{}\n", a[0], a[1], a[2], a[3], lease.prefix, g[0], g[1], g[2], g[3]);
        let mut all = false;
        for peer in &config.peers {
            for network in &peer.allowed {
                match network.address {
                    Address::V4(_) if network.prefix == 0 => all = true,
                    Address::V4(_) => text += &format!("route {}\n", config::network_text(network)),
                    Address::V6(_) => {}
                }
            }
        }
        if all {
            text += "all\n";
        }
        // An endpoint inside what the tunnel takes - everything, or an
        // AllowedIP that holds it - is routed the way it was reached
        // before, or the tunnel's own datagrams would go into it (review
        // 2, finding 9).
        for endpoint in endpoints {
            let inside = all || config.peers.iter().any(|peer| peer.allowed.iter().any(|network| network.contains(&endpoint.address)));
            if let (true, Some(e)) = (inside, ipv4(&endpoint.address)) {
                text += &format!("endpoint {}.{}.{}.{}\n", e[0], e[1], e[2], e[3]);
            }
        }
        text
    }

    fn up(&mut self, name: &str) -> (u8, String) {
        if let Some(tunnel) = &self.tunnel {
            return if tunnel.name == name { (OK, tunnel.lines.clone()) } else { (BUSY, format!("{} is up: one tunnel at a time", tunnel.name)) };
        }
        if taaj::random(&mut [0u8; 32]).is_err() {
            return (FAILED, String::from("no random numbers: no handshake can be made safely"));
        }
        let config = match self.load(name) {
            Ok(config) => config,
            Err(failed) => return failed,
        };
        let Some(lease) = config.addresses.iter().find_map(|a| ipv4(&a.address).and_then(|v4| Lease::new(v4, a.prefix))) else {
            return (FAILED, String::from("no IPv4 Address that can be given (not a network's number or broadcast)"));
        };
        let Some(net) = self.net() else {
            return (FAILED, String::from("no network service"));
        };
        let socket = match net.udp_bind(config.listen_port.unwrap_or(0)) {
            Ok(socket) => socket,
            Err(error) => return (FAILED, format!("port {}: {}", config.listen_port.unwrap_or(0), error.describe())),
        };
        // A copy: the configuration keeps its own, wiped when it is dropped
        // below (a `take` would leave its bytes behind unwiped - code
        // review, finding 3).
        let mut private = config.private.expect("loaded with its secrets");
        let mut device = Device::new(private, socket.port());
        crypto::ct::wipe(&mut private);
        let mut endpoints = Vec::new();
        let mut warnings = String::new();
        for peer in &config.peers {
            let endpoint = match &peer.endpoint {
                Some(Where::At(endpoint)) if matches!(endpoint.address, Address::V4(_)) => Some(*endpoint),
                Some(Where::At(_)) => {
                    warnings += "warning: an IPv6 endpoint is not reached yet: that peer must reach this machine first\n";
                    None
                }
                Some(Where::Name(host, port)) => match net.resolve(host, None) {
                    Ok(found) if !found.is_empty() => Some(Endpoint { address: Address::V4(found[0].0), port: *port }),
                    _ => {
                        warnings += &format!("warning: {host} could not be looked up: that peer must reach this machine first\n");
                        None
                    }
                },
                None => None,
            };
            if let Some(endpoint) = endpoint {
                endpoints.push(endpoint);
            }
            let added = device.add_peer(PeerConfig { public: peer.public, preshared: peer.preshared, endpoint, allowed: peer.allowed.clone(), keepalive: peer.keepalive });
            if added.is_err() {
                return (FAILED, String::from("a peer is refused (its key twice, or the interface's own)"));
            }
        }
        // What is not done, said at every `wg up` - not only at the
        // import (review 2, finding 1): IPv6 is not carried, so with ::/0
        // it is not blocked either; and the file's DNS is not used.
        let v6 = config.peers.iter().flat_map(|peer| peer.allowed.iter()).filter(|network| matches!(network.address, Address::V6(_)));
        let (mut v6_any, mut v6_all) = (false, false);
        for network in v6 {
            v6_any = true;
            v6_all |= network.prefix == 0;
        }
        if v6_all {
            warnings += "warning: ::/0 - IPv6 is NOT carried by this tunnel and NOT blocked: IPv6 on the other cards still goes out in the clear\n";
        } else if v6_any {
            warnings += "warning: IPv6 AllowedIPs are not carried yet: only IPv4 goes through the tunnel\n";
        }
        if !config.dns.is_empty() {
            warnings += "warning: the file's DNS is not used yet: names are still looked up by the machine's own name server, outside the tunnel\n";
        }
        // (The configuration's preshared keys are wiped as it goes.)
        let mtu = config.mtu.unwrap_or(card::MTU);
        device.set_mtu(mtu);
        let lines = Self::lines(&lease, &config, &endpoints);
        drop(config);
        let public = device.public();
        let port = socket.port();
        let mut out = core::mem::take(&mut self.out);
        device.up(time(), &mut random, &mut out);
        self.out = out;
        self.tunnel = Some(Tunnel { name: name.to_string(), device, socket, lease, most_segment: mtu.saturating_sub(40), lines: lines.clone() });
        self.flush();
        println!("[wireguard] {name} up: public key {}, port {port}, {} peers", config::key_to_base64(&public), self.tunnel.as_ref().map_or(0, |t| t.device.peers()));
        (OK, format!("{lines}{warnings}"))
    }

    fn down(&mut self, name: &str) -> (u8, String) {
        match self.tunnel.take() {
            Some(mut tunnel) if tunnel.name == name => {
                tunnel.device.clear();
                let lines = core::mem::take(&mut tunnel.lines);
                drop(tunnel);
                self.to_net.clear();
                println!("[wireguard] {name} down: its keys wiped, its socket closed");
                (OK, lines)
            }
            Some(tunnel) => {
                let say = format!("{} is the tunnel up, not {name}", tunnel.name);
                self.tunnel = Some(tunnel);
                (NOT_FOUND, say)
            }
            // Down already (this service started again since?): the lines
            // from the configuration, for `wg down` to take its routes
            // away by.
            None => {
                let text = match self.read(&format!("{DIRECTORY}/{name}.conf")) {
                    Ok(Some(text)) => text,
                    Ok(None) => return (NOT_FOUND, format!("no tunnel {name}")),
                    Err(failed) => return failed,
                };
                let Some(config) = core::str::from_utf8(&text).ok().and_then(|text| Config::parse(text, Mode::Stored).ok()) else {
                    return (FAILED, format!("{name}.conf cannot be read back"));
                };
                let Some(lease) = config.addresses.iter().find_map(|a| ipv4(&a.address).and_then(|v4| Lease::new(v4, a.prefix))) else {
                    return (FAILED, format!("{name}.conf has no IPv4 address"));
                };
                let endpoints: Vec<Endpoint> = config.peers.iter().filter_map(|peer| match &peer.endpoint {
                    Some(Where::At(endpoint)) => Some(*endpoint),
                    _ => None,
                }).collect();
                (OK, Self::lines(&lease, &config, &endpoints))
            }
        }
    }

    fn show(&mut self) -> String {
        let mut text = String::new();
        match &self.tunnel {
            Some(tunnel) => {
                let device = &tunnel.device;
                text += &format!("interface: {}\n  public key: {}\n  listening port: {}\n", tunnel.name, config::key_to_base64(&device.public()), device.listen_port());
                if device.rekey_after() != wireguard::limits::REKEY_AFTER_TIME {
                    text += &format!("  rekey after: {} s (shortened)\n", device.rekey_after() / 1000);
                }
                let wall = taaj::realtime_ns();
                for n in 0..device.peers() {
                    let Some(peer) = device.peer(n) else { continue };
                    text += &format!("\npeer: {}\n", config::key_to_base64(&peer.public));
                    if peer.has_preshared {
                        text += "  preshared key: (hidden)\n";
                    }
                    if let Some(endpoint) = &peer.endpoint {
                        text += &format!("  endpoint: {}\n", config::endpoint_text(endpoint));
                    }
                    let allowed: Vec<String> = peer.allowed.iter().map(config::network_text).collect();
                    text += &format!("  allowed ips: {}\n", if allowed.is_empty() { String::from("(none)") } else { allowed.join(", ") });
                    if peer.handshake_wall != 0 {
                        text += &format!("  latest handshake: {} seconds ago\n", wall.saturating_sub(peer.handshake_wall) / 1_000_000_000);
                    }
                    text += &format!("  transfer: {} B received, {} B sent\n", peer.rx, peer.tx);
                    if peer.keepalive > 0 {
                        text += &format!("  persistent keepalive: every {} seconds\n", peer.keepalive);
                    }
                }
                let counted = device.counters();
                if !counted.is_empty() || self.not_ipv4 > 0 {
                    text += "\ndropped:";
                    for (why, count) in counted {
                        text += &format!(" {} {count},", why.describe());
                    }
                    text += &format!(" not IPv4 (either way) {}\n", self.not_ipv4);
                }
            }
            None => text += "no tunnel up\n",
        }
        let mut kept = Vec::new();
        if let Ok(files) = self.files() {
            let _ = files.list(DIRECTORY, |name, _, _| {
                if let Some(tunnel) = name.strip_suffix(".conf") {
                    kept.push(tunnel.to_string());
                }
            });
        }
        kept.sort();
        text += &format!("tunnels kept: {}\n", if kept.is_empty() { String::from("none") } else { kept.join(" ") });
        text
    }

    fn set(&mut self, words: &str) -> (u8, String) {
        let Some(tunnel) = self.tunnel.as_mut() else {
            return (NOT_FOUND, String::from("no tunnel up"));
        };
        match words.split_whitespace().collect::<Vec<_>>()[..] {
            ["rekey-after", seconds] => match seconds.parse::<u64>() {
                Ok(seconds) if (1..=120).contains(&seconds) => {
                    tunnel.device.set_rekey_after(seconds * 1000);
                    println!("[wireguard] {}: rekeying after {seconds} s (asked)", tunnel.name);
                    (OK, format!("rekey after {seconds} s\n"))
                }
                _ => (REFUSED, String::from("rekey-after takes 1 to 120 seconds: it is only ever shortened")),
            },
            _ => (REFUSED, String::from("set takes: rekey-after SECONDS")),
        }
    }

    // ---- the tunnel ----

    /// What the device said to do: datagrams sent, packets queued for
    /// net, events said.
    fn flush(&mut self) {
        let Some(tunnel) = self.tunnel.as_mut() else {
            self.out.clear();
            return;
        };
        for (to, datagram) in self.out.datagrams.drain(..) {
            if let Some(a) = ipv4(&to.address) {
                // (A full queue at net's: the datagram is lost, as any
                // may be; the protocol's timers try again.)
                let _ = tunnel.socket.send_to(Ip::V4(Ipv4(a)), to.port, &datagram);
            }
        }
        for mut packet in self.out.packets.drain(..) {
            // IPv4 alone to net: the card frames what it hands on as IPv4
            // (review 2, finding 5) - an IPv6 packet from an IPv6
            // AllowedIP is dropped and counted until the card carries it.
            if packet.first().is_some_and(|b| b >> 4 == 4) {
                self.to_net.push_back(card::to_net(&mut packet, tunnel.most_segment));
            } else {
                self.not_ipv4 += 1;
            }
            crypto::ct::wipe(&mut packet);
        }
        for event in self.out.events.drain(..) {
            match event {
                Event::Dropped(why) => {
                    if !self.said.contains(&why) {
                        self.said.push(why);
                        println!("[wireguard] {}: dropped: {} (said at the first; `wg show` counts them)", tunnel.name, why.describe());
                    }
                }
                Event::Session(n, initiator) => println!("[wireguard] {}: a session with peer {n} made ({})", tunnel.name, if initiator { "we initiated" } else { "it initiated" }),
                Event::Initiated(n, retry) => {
                    if retry {
                        println!("[wireguard] {}: no answer from peer {n}: a handshake again", tunnel.name);
                    }
                }
                Event::Confirmed(_) | Event::CookieTaken(_) => {}
                Event::CookieSent => {}
                Event::GaveUp(n) => println!("[wireguard] {}: peer {n} did not answer for 90 s: given up until there is something to send", tunnel.name),
                Event::Zeroed(n) => println!("[wireguard] {}: peer {n}'s keys wiped (no session for 9 minutes)", tunnel.name),
                Event::Roamed(n, endpoint) => println!("[wireguard] {}: peer {n} now at {}", tunnel.name, config::endpoint_text(&endpoint)),
            }
        }
    }

    /// The datagrams that came, each given to the device - at most
    /// DATAGRAMS_A_TURN, then back to the loop: a flood from anywhere must
    /// not keep the card's INFO and `wg`'s requests waiting until init
    /// takes the service for hung (review 2, finding 3).
    fn take_datagrams(&mut self) {
        let mut data = [0u8; abi::net::DATAGRAM_MAX];
        for _ in 0..DATAGRAMS_A_TURN {
            let Some(tunnel) = self.tunnel.as_mut() else { return };
            if !tunnel.socket.readable() {
                return;
            }
            match tunnel.socket.arrival_until(&mut data, 0) {
                Ok(Some(Arrival::Datagram { from: Ip::V4(from), port, length })) => {
                    let mut out = core::mem::take(&mut self.out);
                    tunnel.device.receive(&data[..length], Endpoint { address: Address::V4(from.0), port }, time(), &mut random, &mut out);
                    self.out = out;
                    self.flush();
                }
                Ok(Some(_)) => {}
                Ok(None) => return,
                Err(_) => {
                    println!("[wireguard] {}: the network service closed the socket: the tunnel is down", tunnel.name);
                    self.tunnel = None;
                    return;
                }
            }
        }
    }
}

impl nic_service::Card for Wg {
    fn address(&self) -> [u8; nic::ADDRESS] {
        card::OURS
    }

    fn link_up(&mut self) -> bool {
        self.tunnel.is_some()
    }

    /// Each time round the card service's loop: the requests on
    /// "wireguard", the datagrams, the timers - then the frames for net.
    fn receive(&mut self, pass: &mut dyn FnMut(Option<&[u8]>, bool)) {
        self.serve();
        self.take_datagrams();
        if let Some(tunnel) = self.tunnel.as_mut() {
            if tunnel.device.next_deadline().is_some_and(|at| at <= now_ms()) {
                let mut out = core::mem::take(&mut self.out);
                tunnel.device.tick(time(), &mut random, &mut out);
                self.out = out;
                self.flush();
            }
        }
        while let Some(mut frame) = self.to_net.pop_front() {
            pass(Some(&frame), false);
            crypto::ct::wipe(&mut frame);
        }
    }

    /// A frame from net: an ARP or DHCP question answered, a packet into
    /// the tunnel. Refused while no tunnel is up (the link is down).
    fn send(&mut self, frame: &[u8]) -> bool {
        let Some(tunnel) = self.tunnel.as_mut() else { return false };
        let mut frame = frame.to_vec();
        match card::from_net(&mut frame, Some(&tunnel.lease), tunnel.most_segment) {
            FromNet::Packet(packet) => {
                let mut out = core::mem::take(&mut self.out);
                tunnel.device.send(packet, time(), &mut random, &mut out);
                self.out = out;
                self.flush();
            }
            FromNet::Answer(answer) => self.to_net.push_back(answer),
            FromNet::Dropped => self.not_ipv4 += 1,
        }
        crypto::ct::wipe(&mut frame);
        true
    }

    fn take_sent(&mut self) {}

    fn transmit_full(&mut self) -> bool {
        false
    }

    fn interrupt_seen(&mut self) {}

    /// Woken by a datagram, or a request of `wg`'s - not each tick.
    fn wakes(&self) -> [Option<Handle>; nic_service::WAKES] {
        [self.tunnel.as_ref().map(|tunnel| tunnel.socket.channel()), self.requests]
    }

    /// The device's next timer, in ticks (rounded up); or at once if
    /// frames wait for net.
    fn wake_by(&self) -> Option<u64> {
        if !self.to_net.is_empty() {
            return Some(taaj::ticks());
        }
        let ms_per_tick = 1000 / abi::TICKS_PER_SECOND;
        self.tunnel.as_ref()?.device.next_deadline().map(|at| at.div_ceil(ms_per_tick))
    }
}

fn describe(error: &KeyError) -> String {
    match error {
        KeyError::Refused(status, text) if !text.is_empty() => format!("refused ({status}): {text}"),
        KeyError::Refused(status, _) => format!("refused ({status})"),
        KeyError::Unreachable(error) => format!("unreachable ({error:?})"),
    }
}

fn main() -> i64 {
    let Some(card_requests) = taaj::startup_handle(0) else {
        println!("[wireguard] started without its card's channel (nic.wg)");
        return 1;
    };
    let requests = taaj::startup_handle(1);
    let services = taaj::startup_handle(2).map(Services::new);
    if requests.is_none() || services.is_none() {
        println!("[wireguard] started without \"wireguard\" or its names: no tunnel can be brought up");
    }
    println!("[wireguard] ready: no tunnel up (`wg import NAME FILE`, then `wg up NAME`)");
    let _ = KEY;
    let mut card = Wg { requests, services, files: None, ring: None, key: None, tunnel: None, to_net: VecDeque::new(), out: Output::default(), said: Vec::new(), not_ipv4: 0 };
    nic_service::serve(&mut card, "wireguard", card_requests, None)
}
