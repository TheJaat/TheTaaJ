//! The Settings app's Network page (settings-net-1), as text: what it
//! shows of the network service's and the Wi-Fi station's answers, and
//! what it reads back out of them. Here so that a host test runs it;
//! the page itself (`user/src/bin/settings.rs`) is the window around it.
//!
//! The page asks only what the shell's programs ask - `netinfo` and
//! `route` of "net" and "net.admin", `wifi` of "wlan", `netfilter` - and
//! wlan answers in text, a line each (idl/wlan.idl): its scan's lines
//! and its networks kept are read here, the same way `wifi` prints them.

use alloc::string::String;
use alloc::vec::Vec;

use crate::Ipv4;

/// What the page may do, by the names the Settings app was given: the
/// network service (to look), "net.admin" (to change - only an
/// administrator's session has it, K108), and "wlan" (the Wi-Fi station,
/// which no user's session has either).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rights {
    pub net: bool,
    pub admin: bool,
    pub wifi: bool,
}

impl Rights {
    /// Whether the addresses may be changed here. The service decides in
    /// the end (NOT_ALLOWED on "net"): this only says it first.
    pub fn changes(self) -> bool {
        self.net && self.admin
    }

    /// What the page says when it may not change anything, if so.
    pub fn read_only(self) -> Option<&'static str> {
        match (self.net, self.admin) {
            (false, _) => Some("No network service for this program"),
            (true, false) => Some("Read-only: only an administrator can change the network"),
            (true, true) => None,
        }
    }

    /// The Wi-Fi page's first words when there is no station to ask.
    pub fn no_wifi(self) -> Option<&'static str> {
        match (self.wifi, self.admin) {
            (true, _) => None,
            // wlan is started only with a Wi-Fi card (today: the kernel's
            // `wifisim`), and given only to an administrator's session.
            (false, true) => Some("No Wi-Fi on this machine"),
            (false, false) => Some("Wi-Fi is an administrator's to change"),
        }
    }
}

/// One network a scan found: its line as wlan wrote it, read back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub name: String,
    pub signal: i32,
    pub security: String,
    /// Nothing encrypted: joined only when asked for as open.
    pub open: bool,
}

impl Found {
    /// The list's row: "TheTaaJ-sim  -42 dBm  WPA2-Personal".
    pub fn row(&self) -> String {
        alloc::format!("{}  {} dBm  {}", self.name, self.signal, if self.open { "open, not encrypted" } else { &self.security })
    }

    /// Whether the page can join it: a personal network or an open one.
    /// An Enterprise one needs its CA and server name (`wifi
    /// enterprise`, `wifi password` in the terminal); a name with bytes
    /// wlan could not print ('?') cannot be typed back.
    pub fn joinable(&self) -> bool {
        (self.open || self.security.ends_with("-Personal")) && !self.name.contains('?')
    }
}

/// Whether `word` is a card's address, as wlan writes it: six pairs of
/// lower-case hex digits with colons.
fn is_mac(word: &str) -> bool {
    word.len() == 17 && word.bytes().enumerate().all(|(i, c)| if i % 3 == 2 { c == b':' } else { c.is_ascii_hexdigit() })
}

/// wlan's Scan answer: a line for each network, `NAME ADDRESS  channel
/// N  SIGNAL dBm  SECURITY[  NOT ENCRYPTED: ...]`, the name padded to
/// 32 (it may hold blanks). Lines that are not so are passed over.
/// The strongest first, as a phone or a laptop lists them (the order
/// wlan heard them in kept among equals).
pub fn scanned(text: &str) -> Vec<Found> {
    let mut found = Vec::new();
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        // From the right: "... ADDRESS channel N SIGNAL dBm SECURITY...".
        let Some(at) = words.iter().rposition(|word| is_mac(word)) else { continue };
        let [_, "channel", _, signal, "dBm", security, ..] = &words[at..] else { continue };
        let Ok(signal) = signal.parse::<i32>() else { continue };
        let Some(mac) = line.rfind(words[at]) else { continue };
        let name = line[..mac].trim_end();
        if name.is_empty() {
            continue;
        }
        let open = *security == "open";
        found.push(Found { name: String::from(name), signal, security: String::from(*security), open });
    }
    found.sort_by(|a, b| b.signal.cmp(&a.signal));
    found
}

/// wlan's Kept answer: its first line says how many and where they are
/// kept; then a name a line, an open one marked. The names, each with
/// whether it is open.
pub fn kept(text: &str) -> (String, Vec<(String, bool)>) {
    let mut lines = text.lines();
    let first = String::from(lines.next().unwrap_or(""));
    let names = lines
        .filter(|line| !line.is_empty())
        .map(|line| match line.strip_suffix(" (open: not encrypted)") {
            Some(name) => (String::from(name), true),
            None => (String::from(line), false),
        })
        .collect();
    (first, names)
}

/// A passphrase the page sends: WPA2's 8 to 63 printable characters -
/// wlan refuses others too, but the page says why before it asks.
pub fn passphrase_ok(passphrase: &str) -> bool {
    (8..=63).contains(&passphrase.len()) && passphrase.bytes().all(|c| (0x20..0x7f).contains(&c))
}

/// One filter rule, as `netfilter` shows it: "from 10.0.2.0/24 udp to
/// port 53".
pub fn rule(address: Ipv4, prefix: u8, protocol: u8, port: u16) -> String {
    let mut text = if prefix == 0 { String::from("from anywhere") } else { alloc::format!("from {address}/{prefix}") };
    match protocol {
        0 => {}
        1 => text.push_str(" icmp"),
        6 => text.push_str(" tcp"),
        17 => text.push_str(" udp"),
        other => text.push_str(&alloc::format!(" protocol {other}")),
    }
    if port != 0 {
        text.push_str(&alloc::format!(" to port {port}"));
    }
    text
}

/// What an interface's card is (the service's ADDRESSING answer).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Card {
    /// One found at start: a wired card.
    Wired,
    Usb,
    Wifi,
    /// The WireGuard tunnel (wireguard-1's "nic.wg").
    Tunnel,
}

impl Card {
    pub fn name(self) -> &'static str {
        match self {
            Card::Wired => "wired",
            Card::Usb => "USB",
            Card::Wifi => "Wi-Fi",
            Card::Tunnel => "WireGuard",
        }
    }
}

/// An interface as the page lists it: its number, what it is, its link,
/// its address and how it came.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
    pub number: usize,
    pub card: Card,
    pub up: bool,
    pub address: Ipv4,
    pub prefix: u8,
    pub router: Ipv4,
    pub manual: bool,
    pub name_server: Ipv4,
    /// The last lease's server and seconds, if DHCP's.
    pub lease: Option<(Ipv4, u32)>,
    /// Seconds left of a trial; 0 none.
    pub trial_left: u16,
}

impl Shown {
    /// The list's row: "0 wired, up: 10.0.2.15/24 (DHCP)" - numbered as
    /// `netinfo`, `route` and the network service's lines number them,
    /// so `route address 0 ...` is the interface the page shows as 0.
    pub fn row(&self) -> String {
        let what = self.card.name();
        let link = if self.up { "up" } else { "down" };
        let address = if self.address == Ipv4::NONE { String::from("no address") } else { alloc::format!("{}/{}", self.address, self.prefix) };
        alloc::format!("{} {what}, {link}: {address} ({})", self.number, if self.manual { "manual" } else { "DHCP" })
    }

    /// The lines under the list: the router, the name server, the lease
    /// or "set by hand", and a trial running.
    pub fn details(&self) -> [String; 3] {
        let none = |address: Ipv4, what: &str| if address == Ipv4::NONE { alloc::format!("{what}: none") } else { alloc::format!("{what}: {address}") };
        let how = match (self.manual, self.lease) {
            (true, _) => String::from("Set by hand"),
            (false, Some((server, seconds))) => alloc::format!("DHCP lease from {server}, for {}", duration(seconds)),
            (false, None) => String::from("DHCP: no lease (no server answered)"),
        };
        let how = if self.trial_left > 0 { alloc::format!("{how}; on trial, {}", trial_text(self.trial_left)) } else { how };
        [none(self.router, "Router"), none(self.name_server, "DNS"), how]
    }
}

/// "1 h", "30 min", "90 s": a lease's length.
pub fn duration(seconds: u32) -> String {
    match seconds {
        s if s >= 3600 && s % 3600 == 0 => alloc::format!("{} h", s / 3600),
        s if s >= 60 && s % 60 == 0 => alloc::format!("{} min", s / 60),
        s => alloc::format!("{s} s"),
    }
}

/// The trial's words: "going back in 12 s".
pub fn trial_text(left: u16) -> String {
    alloc::format!("going back in {left} s unless kept")
}

/// How long the page's changes are on trial, in seconds: as long as a
/// display's "keep these settings?" - long enough to look, short enough
/// that someone cut off is not cut off for long.
pub const TRIAL_SECONDS: u16 = 20;

#[cfg(test)]
mod tests;
