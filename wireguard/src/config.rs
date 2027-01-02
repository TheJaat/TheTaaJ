//! wg-quick's configuration format (wg-quick(8), wg(8)'s CONFIGURATION
//! FILE FORMAT), read strictly.
//!
//! ```text
//! [Interface]
//! PrivateKey = yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk=
//! ListenPort = 51820
//! Address = 10.99.0.2/24
//! DNS = 10.99.0.1
//!
//! [Peer]
//! PublicKey = xTIBA5rboUvnH4htodjb6e697QjLERt1NAB4mZqp8Dg=
//! PresharedKey = ...
//! AllowedIPs = 10.99.0.0/24, 0.0.0.0/0
//! Endpoint = 192.0.2.1:51820
//! PersistentKeepalive = 25
//! ```
//!
//! Keys are taken in any case (as `wg setconf` takes them). `#` starts a
//! comment, on a line of its own or after a value. Refused, with the
//! reason: PreUp, PostUp, PreDown and PostDown (wg-quick runs them as
//! shell commands: never here), Table, FwMark and SaveConfig; any other
//! key; a key given twice where once is allowed; a line outside a
//! section; a key that is not canonical base64 of 32 bytes; a number out
//! of range; a network whose prefix is longer than its family's. An
//! error names the line and the key, never the value - it may be a key.
//!
//! A stored configuration (`Mode::Stored`, /var/wireguard/NAME.conf) has
//! no PrivateKey and `PresharedKey = (sealed)`: the secrets are sealed
//! apart, and come back through `Config::put_secrets`.

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt::Write;

use crate::allowedips::{Address, Network};
use crate::device::Endpoint;
use crate::KEY;

pub const PEERS_MAX: usize = 64;
pub const ALLOWED_MAX: usize = 1024;
pub const ADDRESSES_MAX: usize = 16;
pub const DNS_MAX: usize = 16;
pub const TEXT_MAX: usize = 64 * 1024;
const LINE_MAX: usize = 4096;
/// MTUs taken (a value over 1420 is warned about).
const MTU_RANGE: core::ops::RangeInclusive<u16> = 576..=65535;
const SEALED: &str = "(sealed)";

/// Where a peer is: an address, or a name for `wg` to look up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Where {
    At(Endpoint),
    Name(String, u16),
}

#[derive(Clone, PartialEq, Eq)]
pub struct Peer {
    pub public: [u8; KEY],
    pub preshared: Option<[u8; KEY]>,
    pub allowed: Vec<Network>,
    pub endpoint: Option<Where>,
    pub keepalive: u16,
}

#[derive(Clone, PartialEq, Eq, Default)]
pub struct Config {
    /// None only in a stored configuration.
    pub private: Option<[u8; KEY]>,
    pub listen_port: Option<u16>,
    pub addresses: Vec<Network>,
    /// Name servers and search domains, as written.
    pub dns: Vec<String>,
    pub mtu: Option<u16>,
    pub peers: Vec<Peer>,
    /// What was taken but is not done (said to the user).
    pub warnings: Vec<&'static str>,
}

/// Shown without its keys (a `{:?}` in a panic or a log line must not
/// print a private or preshared key; review 2, finding 10).
impl core::fmt::Debug for Peer {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Peer")
            .field("public", &key_to_base64(&self.public))
            .field("preshared", &self.preshared.map(|_| "(hidden)"))
            .field("allowed", &self.allowed)
            .field("endpoint", &self.endpoint)
            .field("keepalive", &self.keepalive)
            .finish()
    }
}

impl core::fmt::Debug for Config {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Config")
            .field("private", &self.private.map(|_| "(hidden)"))
            .field("listen_port", &self.listen_port)
            .field("addresses", &self.addresses)
            .field("dns", &self.dns)
            .field("mtu", &self.mtu)
            .field("peers", &self.peers)
            .field("warnings", &self.warnings)
            .finish()
    }
}

impl Drop for Config {
    fn drop(&mut self) {
        if let Some(key) = self.private.as_mut() {
            crypto::ct::wipe(key);
        }
        for peer in &mut self.peers {
            if let Some(psk) = peer.preshared.as_mut() {
                crypto::ct::wipe(psk);
            }
        }
    }
}

/// Why a configuration is refused: on which line, of which key, and
/// what is wrong - never the value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub line: usize,
    pub key: Option<String>,
    pub what: &'static str,
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match &self.key {
            Some(key) => write!(f, "line {}, {}: {}", self.line, key, self.what),
            None if self.line == 0 => write!(f, "{}", self.what),
            None => write!(f, "line {}: {}", self.line, self.what),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// A file from a user: PrivateKey required, secrets in it.
    Import,
    /// Our own stored copy: no PrivateKey, preshared keys `(sealed)`.
    Stored,
}

/// One base64 character's value, or -1: arithmetic alone, no branch and
/// no table on the character - keys are secrets (wg's encoding.c does the
/// same; code review, finding 4).
fn base64_value(c: u8) -> i32 {
    let c = i32::from(c);
    let mut value = -1;
    value += (((0x40 - c) & (c - 0x5b)) >> 8) & (c - 64); // A-Z: 0-25, + 1
    value += (((0x60 - c) & (c - 0x7b)) >> 8) & (c - 70); // a-z: 26-51, + 1
    value += (((0x2f - c) & (c - 0x3a)) >> 8) & (c + 5); // 0-9: 52-61, + 1
    value += (((0x2a - c) & (c - 0x2c)) >> 8) & 63; // '+': 62, + 1
    value += (((0x2e - c) & (c - 0x30)) >> 8) & 64; // '/': 63, + 1
    value
}

/// The base64 character of a 6-bit value, by arithmetic alone.
fn base64_character(value: u32) -> char {
    let c = (value & 63) as i32;
    let ascii = c + 0x41 + (((25 - c) >> 8) & 6) - (((51 - c) >> 8) & 75) - (((61 - c) >> 8) & 15) + (((62 - c) >> 8) & 3);
    char::from(ascii as u8)
}

/// Canonical base64 of 32 bytes: 43 characters and `=`, the last
/// character's two unused bits zero (as wg's `key_from_base64` wants).
/// Whether the text is one is decided once, at the end: nothing on the
/// way branches on a character (the text is a key).
pub fn key_from_base64(text: &str) -> Option<[u8; KEY]> {
    let bytes = text.as_bytes();
    if bytes.len() != 44 || bytes[43] != b'=' {
        return None;
    }
    let mut out = [0u8; KEY];
    let mut bad = 0i32;
    let mut bits: u32 = 0;
    let mut have = 0;
    let mut at = 0;
    for (n, &c) in bytes[..43].iter().enumerate() {
        let v = base64_value(c);
        // A -1 sets every bit (a value 0-63 none above its sixth); the
        // last character's two spare bits must be zero too.
        bad |= (v >> 8) | if n == 42 { v & 3 } else { 0 };
        bits = (bits << 6) | (v as u32 & 63);
        have += 6;
        if have >= 8 {
            have -= 8;
            out[at] = (bits >> have) as u8;
            at += 1;
            bits &= (1 << have) - 1;
        }
    }
    if bad != 0 {
        crypto::ct::wipe(&mut out);
        return None;
    }
    Some(out)
}

pub fn key_to_base64(key: &[u8; KEY]) -> String {
    let mut out = String::with_capacity(44);
    for chunk in key.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..=chunk.len() {
            out.push(base64_character(n >> (18 - 6 * i)));
        }
    }
    out.push('=');
    out
}

fn ipv4(text: &str) -> Option<[u8; 4]> {
    let mut out = [0u8; 4];
    let mut parts = text.split('.');
    for byte in &mut out {
        let part = parts.next()?;
        if part.is_empty() || part.len() > 3 || !part.bytes().all(|b| b.is_ascii_digit()) || (part.len() > 1 && part.starts_with('0')) {
            return None;
        }
        *byte = part.parse().ok()?;
    }
    parts.next().is_none().then_some(out)
}

/// An IPv6 address in RFC 4291's text forms (with one `::`, and an
/// IPv4 tail allowed).
fn ipv6(text: &str) -> Option<[u8; 16]> {
    if text.is_empty() || text.len() > 45 {
        return None;
    }
    let (head, tail) = match text.find("::") {
        Some(at) => {
            if text[at + 2..].contains("::") {
                return None;
            }
            (&text[..at], Some(&text[at + 2..]))
        }
        None => (text, None),
    };
    let words = |part: &str, out: &mut Vec<u16>, last: bool| -> Option<()> {
        if part.is_empty() {
            return Some(());
        }
        let pieces: Vec<&str> = part.split(':').collect();
        for (n, piece) in pieces.iter().enumerate() {
            if last && n == pieces.len() - 1 && piece.contains('.') {
                let v4 = ipv4(piece)?;
                out.push(u16::from_be_bytes([v4[0], v4[1]]));
                out.push(u16::from_be_bytes([v4[2], v4[3]]));
            } else {
                if piece.is_empty() || piece.len() > 4 || !piece.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return None;
                }
                out.push(u16::from_str_radix(piece, 16).ok()?);
            }
        }
        Some(())
    };
    let mut front = Vec::new();
    let mut back = Vec::new();
    match tail {
        None => words(head, &mut front, true)?,
        Some(tail) => {
            words(head, &mut front, false)?;
            words(tail, &mut back, true)?;
        }
    }
    let total = front.len() + back.len();
    if (tail.is_none() && total != 8) || (tail.is_some() && total > 7) {
        return None;
    }
    let mut all = front;
    all.resize(8 - back.len(), 0);
    all.extend(back);
    let mut out = [0u8; 16];
    for (n, word) in all.iter().enumerate() {
        out[n * 2..n * 2 + 2].copy_from_slice(&word.to_be_bytes());
    }
    Some(out)
}

fn address(text: &str) -> Option<Address> {
    ipv4(text).map(Address::V4).or_else(|| ipv6(text).map(Address::V6))
}

/// `a.b.c.d/n` or `v6/n`; a bare address is its family's full length.
fn network(text: &str) -> Option<Network> {
    let (address_text, prefix) = match text.split_once('/') {
        Some((a, p)) => {
            if p.is_empty() || p.len() > 3 || !p.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            (a, Some(p.parse::<u8>().ok()?))
        }
        None => (text, None),
    };
    let address = address(address_text)?;
    Network::new(address, prefix.unwrap_or(address.bits()))
}

fn port(text: &str) -> Option<u16> {
    if text.is_empty() || text.len() > 5 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn endpoint(text: &str) -> Option<Where> {
    if let Some(rest) = text.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        let port = port(after.strip_prefix(':')?)?;
        return Some(Where::At(Endpoint { address: Address::V6(ipv6(host)?), port }));
    }
    let (host, port_text) = text.rsplit_once(':')?;
    let port = port(port_text)?;
    if let Some(v4) = ipv4(host) {
        return Some(Where::At(Endpoint { address: Address::V4(v4), port }));
    }
    // A name: letters, digits, '-' and '.', labels of 1 to 63.
    let name_ok = !host.is_empty() && host.len() <= 253 && host.split('.').all(|label| (1..=63).contains(&label.len()) && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')) && !host.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    name_ok.then(|| Where::Name(host.to_ascii_lowercase(), port))
}

fn list(value: &str) -> impl Iterator<Item = &str> {
    value.split(',').map(str::trim)
}

impl Config {
    /// `text` read; an error for the first thing wrong.
    pub fn parse(text: &str, mode: Mode) -> Result<Config, Error> {
        let fail = |line: usize, key: Option<&str>, what: &'static str| Error { line, key: key.map(|k| k.to_string()), what };
        if text.len() > TEXT_MAX {
            return Err(fail(0, None, "the file is longer than 64 KiB"));
        }
        #[derive(PartialEq, Clone, Copy)]
        enum Section {
            None,
            Interface,
            Peer,
        }
        let mut config = Config::default();
        let mut section = Section::None;
        let mut seen_interface = false;
        // Keys seen once in the current section.
        let mut once: Vec<&'static str> = Vec::new();
        let mut allowed_total = 0;
        for (n, raw) in text.split('\n').enumerate() {
            let line = n + 1;
            if raw.len() > LINE_MAX {
                return Err(fail(line, None, "a line longer than 4096 characters"));
            }
            let raw = raw.strip_suffix('\r').unwrap_or(raw);
            let content = raw.split('#').next().unwrap_or("").trim();
            if content.is_empty() {
                continue;
            }
            if content.starts_with('[') {
                let name = content.strip_prefix('[').and_then(|c| c.strip_suffix(']')).map(str::trim).ok_or_else(|| fail(line, None, "a section name not closed by ]"))?;
                if section == Section::Peer && !once.contains(&"publickey") {
                    return Err(fail(line, None, "the [Peer] before this line has no PublicKey"));
                }
                section = if name.eq_ignore_ascii_case("interface") {
                    if seen_interface {
                        return Err(fail(line, None, "a second [Interface]"));
                    }
                    seen_interface = true;
                    Section::Interface
                } else if name.eq_ignore_ascii_case("peer") {
                    if config.peers.len() == PEERS_MAX {
                        return Err(fail(line, None, "more than 64 peers"));
                    }
                    // A placeholder key until PublicKey: checked at the end
                    // of the section.
                    if config.peers.capacity() == 0 {
                        // All of it at once: a Vec that grew would leave
                        // copies of earlier peers' preshared keys behind.
                        config.peers.reserve_exact(PEERS_MAX);
                    }
                    config.peers.push(Peer { public: [0; KEY], preshared: None, allowed: Vec::new(), endpoint: None, keepalive: 0 });
                    Section::Peer
                } else {
                    return Err(fail(line, None, "an unknown section (only [Interface] and [Peer])"));
                };
                once.clear();
                continue;
            }
            let (key, value) = content.split_once('=').ok_or_else(|| fail(line, None, "not a Key = Value line"))?;
            let key = key.trim();
            let value = value.trim();
            let lower = key.to_ascii_lowercase();
            let shown = Some(key);
            if key.is_empty() || key.len() > 32 || !key.bytes().all(|b| b.is_ascii_alphanumeric()) {
                return Err(fail(line, None, "not a key"));
            }
            if section == Section::None {
                return Err(fail(line, shown, "outside a section"));
            }
            let single = |once: &mut Vec<&'static str>, name: &'static str| -> Result<(), Error> {
                if once.contains(&name) {
                    return Err(fail(line, shown, "given twice"));
                }
                once.push(name);
                Ok(())
            };
            match (section, lower.as_str()) {
                (_, "preup" | "postup" | "predown" | "postdown") => return Err(fail(line, shown, "refused: wg-quick runs it as a shell command, which is never done here")),
                (_, "table" | "fwmark" | "saveconfig") => return Err(fail(line, shown, "not supported here")),
                (Section::Interface, "privatekey") => {
                    single(&mut once, "privatekey")?;
                    if mode == Mode::Stored {
                        return Err(fail(line, shown, "a stored configuration holds no private key"));
                    }
                    config.private = Some(crate::primitives::clamp(key_from_base64(value).ok_or_else(|| fail(line, shown, "not a key (44 characters of base64)"))?));
                }
                (Section::Interface, "listenport") => {
                    single(&mut once, "listenport")?;
                    config.listen_port = Some(port(value).ok_or_else(|| fail(line, shown, "not a port (0 to 65535)"))?);
                }
                (Section::Interface, "address") => {
                    for item in list(value) {
                        let network = network(item).ok_or_else(|| fail(line, shown, "not an address with a prefix"))?;
                        if config.addresses.len() == ADDRESSES_MAX {
                            return Err(fail(line, shown, "more than 16 addresses"));
                        }
                        if matches!(network.address, Address::V6(_)) && !config.warnings.contains(&WARN_V6_ADDRESS) {
                            config.warnings.push(WARN_V6_ADDRESS);
                        }
                        // The address itself, not its network: keep it
                        // as written (masked only for the route).
                        let written = address(item.split('/').next().unwrap_or("")).expect("parsed above");
                        config.addresses.push(Network { address: written, prefix: network.prefix });
                    }
                }
                (Section::Interface, "dns") => {
                    for item in list(value) {
                        if item.is_empty() || item.len() > 253 || !item.bytes().all(|b| b.is_ascii_alphanumeric() || b".-:".contains(&b)) {
                            return Err(fail(line, shown, "not an address or a domain"));
                        }
                        if config.dns.len() == DNS_MAX {
                            return Err(fail(line, shown, "more than 16 entries"));
                        }
                        config.dns.push(item.to_string());
                    }
                    if !config.warnings.contains(&WARN_DNS) {
                        config.warnings.push(WARN_DNS);
                    }
                }
                (Section::Interface, "mtu") => {
                    single(&mut once, "mtu")?;
                    let mtu = port(value).filter(|m| MTU_RANGE.contains(m)).ok_or_else(|| fail(line, shown, "not an MTU (576 to 65535)"))?;
                    if mtu > 1420 {
                        config.warnings.push(WARN_MTU);
                    }
                    config.mtu = Some(mtu);
                }
                (Section::Peer, "publickey") => {
                    single(&mut once, "publickey")?;
                    let public = key_from_base64(value).ok_or_else(|| fail(line, shown, "not a key (44 characters of base64)"))?;
                    config.peers.last_mut().expect("in a peer").public = public;
                }
                (Section::Peer, "presharedkey") => {
                    single(&mut once, "presharedkey")?;
                    let psk = match mode {
                        Mode::Stored if value == SEALED => [0; KEY],
                        _ => key_from_base64(value).ok_or_else(|| fail(line, shown, "not a key (44 characters of base64)"))?,
                    };
                    config.peers.last_mut().expect("in a peer").preshared = Some(psk);
                }
                (Section::Peer, "allowedips") => {
                    for item in list(value) {
                        if item.is_empty() && value.is_empty() {
                            continue;
                        }
                        let network = network(item).ok_or_else(|| fail(line, shown, "not a network (address/prefix)"))?;
                        allowed_total += 1;
                        if allowed_total > ALLOWED_MAX {
                            return Err(fail(line, shown, "more than 1024 AllowedIPs"));
                        }
                        let peer = config.peers.last_mut().expect("in a peer");
                        if !peer.allowed.contains(&network) {
                            peer.allowed.push(network);
                        }
                    }
                }
                (Section::Peer, "endpoint") => {
                    single(&mut once, "endpoint")?;
                    config.peers.last_mut().expect("in a peer").endpoint = Some(endpoint(value).ok_or_else(|| fail(line, shown, "not HOST:PORT"))?);
                }
                (Section::Peer, "persistentkeepalive") => {
                    single(&mut once, "persistentkeepalive")?;
                    let seconds = if value.eq_ignore_ascii_case("off") { Some(0) } else { port(value) };
                    config.peers.last_mut().expect("in a peer").keepalive = seconds.ok_or_else(|| fail(line, shown, "not a number of seconds (0 to 65535) or off"))?;
                }
                _ => return Err(fail(line, shown, "not a key of this section")),
            }
        }
        if section == Section::Peer && !once.contains(&"publickey") {
            return Err(fail(0, None, "the last [Peer] has no PublicKey"));
        }
        if !seen_interface {
            return Err(fail(0, None, "no [Interface] section"));
        }
        if mode == Mode::Import && config.private.is_none() {
            return Err(fail(0, None, "no PrivateKey in [Interface]"));
        }
        // Each peer once; none with our own key.
        for (n, peer) in config.peers.iter().enumerate() {
            if config.peers[..n].iter().any(|other| other.public == peer.public) {
                return Err(fail(0, None, "two peers with one PublicKey"));
            }
            if let Some(private) = &config.private {
                if crypto::ct::equal(&crate::primitives::public(private), &peer.public) {
                    return Err(fail(0, None, "a peer with the interface's own public key"));
                }
            }
        }
        Ok(config)
    }

    /// The secrets (the private key, then each peer's preshared key, in
    /// order, for those that have one): sealed apart from the stored
    /// text.
    pub fn secrets(&self) -> Vec<u8> {
        // Its whole size at once: a Vec that grew would leave copies of
        // the keys behind in the memory it gave back.
        let mut out = Vec::with_capacity(KEY * (1 + self.peers.len()));
        out.extend_from_slice(self.private.as_ref().expect("an imported configuration"));
        for peer in &self.peers {
            if let Some(psk) = &peer.preshared {
                out.extend_from_slice(psk);
            }
        }
        out
    }

    /// A stored configuration's secrets put back; false if `secrets` is
    /// not the length it needs.
    pub fn put_secrets(&mut self, secrets: &[u8]) -> bool {
        let wanted = KEY * (1 + self.peers.iter().filter(|p| p.preshared.is_some()).count());
        if secrets.len() != wanted {
            return false;
        }
        self.private = Some(secrets[..KEY].try_into().expect("32 bytes"));
        let mut at = KEY;
        for peer in &mut self.peers {
            if let Some(psk) = peer.preshared.as_mut() {
                psk.copy_from_slice(&secrets[at..at + KEY]);
                at += KEY;
            }
        }
        true
    }

    /// The text to store: wg-quick's format, no secrets.
    pub fn stored_text(&self) -> String {
        let mut out = String::from("[Interface]\n");
        if let Some(port) = self.listen_port {
            let _ = writeln!(out, "ListenPort = {port}");
        }
        for address in &self.addresses {
            let _ = writeln!(out, "Address = {}", network_text(address));
        }
        if !self.dns.is_empty() {
            let _ = writeln!(out, "DNS = {}", self.dns.join(", "));
        }
        if let Some(mtu) = self.mtu {
            let _ = writeln!(out, "MTU = {mtu}");
        }
        for peer in &self.peers {
            let _ = writeln!(out, "\n[Peer]\nPublicKey = {}", key_to_base64(&peer.public));
            if peer.preshared.is_some() {
                let _ = writeln!(out, "PresharedKey = {SEALED}");
            }
            if !peer.allowed.is_empty() {
                let list: Vec<String> = peer.allowed.iter().map(network_text).collect();
                let _ = writeln!(out, "AllowedIPs = {}", list.join(", "));
            }
            match &peer.endpoint {
                Some(Where::At(endpoint)) => {
                    let _ = writeln!(out, "Endpoint = {}", endpoint_text(endpoint));
                }
                Some(Where::Name(name, port)) => {
                    let _ = writeln!(out, "Endpoint = {name}:{port}");
                }
                None => {}
            }
            if peer.keepalive > 0 {
                let _ = writeln!(out, "PersistentKeepalive = {}", peer.keepalive);
            }
        }
        out
    }
}

pub const WARN_V6_ADDRESS: &str = "IPv6 addresses are kept but not used: the tunnel carries IPv4 only for now";
pub const WARN_DNS: &str = "DNS is kept but not applied: names are still asked of the network's own name server";
pub const WARN_MTU: &str = "an MTU over 1420 leaves little room for the tunnel's own headers: TCP is clamped to it, other big packets are cut in pieces";

pub fn address_text(address: &Address) -> String {
    match address {
        Address::V4(a) => alloc::format!("{}.{}.{}.{}", a[0], a[1], a[2], a[3]),
        Address::V6(a) => {
            // RFC 5952: the longest run of zero words (two or more) as ::.
            let words: Vec<u16> = (0..8).map(|i| u16::from_be_bytes([a[i * 2], a[i * 2 + 1]])).collect();
            let mut best = (0, 0);
            let mut i = 0;
            while i < 8 {
                if words[i] == 0 {
                    let start = i;
                    while i < 8 && words[i] == 0 {
                        i += 1;
                    }
                    if i - start > best.1 - best.0 {
                        best = (start, i);
                    }
                } else {
                    i += 1;
                }
            }
            let part = |ws: &[u16]| ws.iter().map(|w| alloc::format!("{w:x}")).collect::<Vec<_>>().join(":");
            if best.1 - best.0 >= 2 {
                alloc::format!("{}::{}", part(&words[..best.0]), part(&words[best.1..]))
            } else {
                part(&words)
            }
        }
    }
}

pub fn network_text(network: &Network) -> String {
    alloc::format!("{}/{}", address_text(&network.address), network.prefix)
}

pub fn endpoint_text(endpoint: &Endpoint) -> String {
    match endpoint.address {
        Address::V4(_) => alloc::format!("{}:{}", address_text(&endpoint.address), endpoint.port),
        Address::V6(_) => alloc::format!("[{}]:{}", address_text(&endpoint.address), endpoint.port),
    }
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
