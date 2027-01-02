//! `/etc/network` (net-keep-1, K311; docs/design/net-keep.md): each
//! card's IPv4 set by hand, kept across the network service's restart
//! and a boot - its address and prefix, router, name server and the
//! routes set out of it - keyed by the card's MAC, never by the
//! interface's number (a USB adapter plugged in first, or cards found
//! in another order, never get another card's address).
//!
//! One line a card:
//!
//! ```text
//! interface 52:54:00:12:34:56 address 10.0.2.50/24 router 10.0.2.2 dns 10.0.2.3 route 192.168.9.0/24 via 10.0.2.9
//! ```
//!
//! Read in two steps, as the service does with what it finds:
//! - `parse`: the words, strictly. Anything that does not read - a word
//!   out of place or twice, a value that is not one, two lines for one
//!   card, too many of anything, a control character, past FILE_MOST -
//!   makes the whole file damaged (line number and why), and the last
//!   good copy is read instead (`/etc/network.good`, as
//!   `/etc/firewall.good`); neither reading, nothing is kept: DHCP.
//! - `Entry::check`: whether what a line says is a setting a machine can
//!   have - `Manual::check`'s rules, and its routes'. At boot one that
//!   is not is skipped (that card gets DHCP) and the rest used; at save
//!   it is refused (`Kept::check_all`, which also refuses one address for
//!   two cards).
//!
//! Nothing here touches a file or a card: the service and the programs
//! that keep a setting (`route ... --keep`, Settings' Network page) read
//! and write the text.

use alloc::string::String;
use alloc::vec::Vec;

use crate::addressing::{parse_address, usable, Field, Manual, Problem, PREFIX_MOST};
use crate::Ipv4;

/// The file, its last good copy, and the name each is written under
/// first (then renamed over it).
pub const FILE: &str = "/etc/network";
pub const FILE_GOOD: &str = "/etc/network.good";
/// Each writer's copy is FILE_NEW and its process id (`FILE_NEW.PID`),
/// renamed over FILE_GOOD and then FILE.
pub const FILE_NEW: &str = "/etc/network.new";

/// The longest file taken: far more than LINES_MOST lines of the longest
/// words (a line of ROUTES_MOST routes is under 400 bytes).
pub const FILE_MOST: usize = 8 * 1024;
/// The most cards kept - more than a machine has at once (four), so that
/// an adapter not plugged in keeps its line.
pub const LINES_MOST: usize = 16;
/// The most routes set out of one card.
pub const ROUTES_MOST: usize = 8;

/// The first line written.
pub const FILE_HEAD: &str = "# The interfaces set by hand (net-keep-1), kept by `route ... --keep` and Settings' Network page; read by the network service at its start and when a card comes. One line a card, by its MAC.";

/// A route set out of a card: to `network`/`prefix`, by way of `via`
/// (NONE: straight out of it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Route {
    pub network: Ipv4,
    pub prefix: u8,
    pub via: Ipv4,
}

/// One card's line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub mac: [u8; 6],
    pub manual: Manual,
    pub routes: Vec<Route>,
}

/// The WireGuard tunnel's card's MAC (wireguard-1's
/// `wireguard::card::OURS`: the same for every tunnel; a const assertion
/// in the network service holds the two together). Its address is its
/// configuration's, answered by the card itself to DHCP (`wg import`):
/// a line for it would set the interface by hand and shadow a changed
/// configuration, so none is kept or applied (mak-hand-1, where
/// net-keep-1 met wireguard-1).
pub const TUNNEL: [u8; 6] = [0x02, 0x77, 0x67, 0x00, 0x00, 0x01];

/// Why a line that reads is not a setting a machine can have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Invalid {
    /// What `Manual::check` says of the address, router and name server.
    Setting(Problem),
    /// The MAC is a group's (its first byte's lowest bit) or all zeros:
    /// no card has it.
    NotACard,
    /// The WireGuard tunnel's card ([`TUNNEL`]): its address is its
    /// configuration's.
    Tunnel,
    /// A route's network has bits past its prefix.
    RouteNetwork(Route),
    /// A route's router is not on the card's network, or is this machine,
    /// or its network's own address or broadcast.
    RouteRouter(Route),
    /// Two routes to the same network.
    RouteTwice(Route),
    /// More than ROUTES_MOST routes (at save: the service may hold 16).
    TooManyRoutes,
    /// (At save) another card is kept with the same address.
    AddressTwice([u8; 6]),
    /// (At save) another card is kept with a route to the same network:
    /// the machine's routes are keyed by network and prefix alone
    /// (`Stack::add_route`), so it would be whichever card came last's.
    RouteOtherCard(Route, [u8; 6]),
}

impl Invalid {
    /// Said to whoever kept it, or in the service's log.
    pub fn describe(&self) -> String {
        match self {
            Invalid::Setting(problem) => problem.describe(),
            Invalid::NotACard => String::from("the MAC is no card's (a group's, or all zeros)"),
            Invalid::Tunnel => String::from("the WireGuard tunnel's address is its configuration's (wg import): not kept here"),
            Invalid::RouteNetwork(route) => alloc::format!("the route to {}/{} has bits past its prefix", route.network, route.prefix),
            Invalid::RouteRouter(route) => alloc::format!("the route to {}/{}: {} is not a router on the card's network", route.network, route.prefix, route.via),
            Invalid::RouteTwice(route) => alloc::format!("two routes to {}/{}", route.network, route.prefix),
            Invalid::TooManyRoutes => alloc::format!("more than {ROUTES_MOST} routes out of one card"),
            Invalid::AddressTwice(mac) => alloc::format!("the address is kept for another card, {}", mac_text(mac)),
            Invalid::RouteOtherCard(route, mac) => alloc::format!("a route to {}/{} is kept for another card, {}", route.network, route.prefix, mac_text(mac)),
        }
    }
}

impl Entry {
    /// Whether the line is a setting a machine can have: the same check
    /// the service makes of AddressSet (`Manual::check`) and of a route
    /// (`Stack::add_route`: no bits past the prefix, the router a
    /// neighbour on the network) - so a file edited by hand sets nothing
    /// an administrator could not set by hand.
    pub fn check(&self) -> Result<(), Invalid> {
        if self.mac[0] & 1 != 0 || self.mac == [0; 6] {
            return Err(Invalid::NotACard);
        }
        if self.mac == TUNNEL {
            return Err(Invalid::Tunnel);
        }
        self.manual.check().map_err(Invalid::Setting)?;
        if self.routes.len() > ROUTES_MOST {
            return Err(Invalid::TooManyRoutes);
        }
        let (address, prefix) = (self.manual.address, self.manual.prefix);
        let network = Ipv4::from_u32(address.to_u32() & Ipv4::mask(prefix));
        let broadcast = address.network_broadcast(prefix);
        for (n, route) in self.routes.iter().enumerate() {
            if route.prefix == 0 || route.prefix > 32 || route.network.to_u32() & !Ipv4::mask(route.prefix) != 0 {
                return Err(Invalid::RouteNetwork(*route));
            }
            if route.via != Ipv4::NONE
                && (usable(route.via).is_err() || !address.same_network(route.via, prefix) || route.via == address || route.via == network || route.via == broadcast)
            {
                return Err(Invalid::RouteRouter(*route));
            }
            if self.routes[..n].iter().any(|before| before.network == route.network && before.prefix == route.prefix) {
                return Err(Invalid::RouteTwice(*route));
            }
        }
        Ok(())
    }

    /// Its line, as `parse` reads it.
    pub fn line(&self) -> String {
        let manual = &self.manual;
        let mut line = alloc::format!("interface {} address {}/{}", mac_text(&self.mac), manual.address, manual.prefix);
        if manual.router != Ipv4::NONE {
            line.push_str(&alloc::format!(" router {}", manual.router));
        }
        if manual.name_server != Ipv4::NONE {
            line.push_str(&alloc::format!(" dns {}", manual.name_server));
        }
        for route in &self.routes {
            line.push_str(&alloc::format!(" route {}/{}", route.network, route.prefix));
            if route.via != Ipv4::NONE {
                line.push_str(&alloc::format!(" via {}", route.via));
            }
        }
        line
    }
}

/// Every card kept, in the file's order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Kept {
    pub entries: Vec<Entry>,
}

impl Kept {
    /// Card `mac`'s line, if it has one.
    pub fn find(&self, mac: [u8; 6]) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.mac == mac)
    }

    /// `entry` kept: in place of its card's line, or added at the end.
    /// False, nothing changed, if that would be more than LINES_MOST.
    pub fn set(&mut self, entry: Entry) -> bool {
        if let Some(there) = self.entries.iter_mut().find(|there| there.mac == entry.mac) {
            *there = entry;
        } else if self.entries.len() < LINES_MOST {
            self.entries.push(entry);
        } else {
            return false;
        }
        true
    }

    /// Card `mac`'s line taken away: whether it had one.
    pub fn remove(&mut self, mac: [u8; 6]) -> bool {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.mac != mac);
        self.entries.len() != before
    }

    /// Whether everything kept may be written (at save): each line's
    /// `check`, no address kept for two cards, no route for two. The first problem, with its card's MAC.
    pub fn check_all(&self) -> Result<(), ([u8; 6], Invalid)> {
        for (n, entry) in self.entries.iter().enumerate() {
            entry.check().map_err(|invalid| (entry.mac, invalid))?;
            if let Some(other) = self.entries[..n].iter().find(|other| other.manual.address == entry.manual.address) {
                return Err((entry.mac, Invalid::AddressTwice(other.mac)));
            }
            for route in &entry.routes {
                if let Some(other) = self.entries[..n].iter().find(|other| other.routes.iter().any(|there| there.network == route.network && there.prefix == route.prefix)) {
                    return Err((entry.mac, Invalid::RouteOtherCard(*route, other.mac)));
                }
            }
        }
        Ok(())
    }

    /// The file's text: FILE_HEAD, then a line a card. Reads back equal
    /// (`parse`) if it is no longer than FILE_MOST - which LINES_MOST
    /// lines of ROUTES_MOST routes never are.
    pub fn text(&self) -> String {
        let mut text = String::from(FILE_HEAD);
        text.push('\n');
        for entry in &self.entries {
            text.push_str(&entry.line());
            text.push('\n');
        }
        text
    }
}

/// `mac` as the file writes it: six lower-case hex pairs, colons between.
pub fn mac_text(mac: &[u8; 6]) -> String {
    let [a, b, c, d, e, f] = *mac;
    alloc::format!("{a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{f:02x}")
}

/// A MAC as the file has it: exactly six pairs of hex digits (either
/// case), colons between.
pub fn parse_mac(text: &str) -> Option<[u8; 6]> {
    let mut mac = [0u8; 6];
    let mut parts = text.split(':');
    for byte in &mut mac {
        let part = parts.next()?;
        if part.len() != 2 || !part.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        *byte = u8::from_str_radix(part, 16).ok()?;
    }
    parts.next().is_none().then_some(mac)
}

/// "A/P": an address (`strict_address`) and a prefix of `low` to `high` bits,
/// as plain digits without a leading zero.
fn address_prefix(text: &str, field: Field, low: u8, high: u8) -> Option<(Ipv4, u8)> {
    let (address_text, prefix) = text.split_once('/')?;
    let address = strict_address(address_text, field)?;
    if prefix.is_empty() || prefix.len() > 2 || !prefix.bytes().all(|c| c.is_ascii_digit()) || (prefix.len() == 2 && prefix.starts_with('0')) {
        return None;
    }
    let prefix: u8 = prefix.parse().ok()?;
    (low..=high).contains(&prefix).then_some((address, prefix))
}

/// An address, strictly (`parse_address`) - and without the blanks it
/// lets be: a word is split on spaces and tabs only, so any other
/// (a no-break space) would be taken silently. Refused: the file reads
/// one way.
fn strict_address(text: &str, field: Field) -> Option<Ipv4> {
    if text.trim() != text {
        return None;
    }
    parse_address(text, field).ok()
}

/// One line's words after "interface": its entry, or why not.
fn parse_entry(words: &[&str]) -> Result<Entry, &'static str> {
    let [mac, "address", setting, rest @ ..] = words else {
        return Err("a line is: interface MAC address A/P [router R] [dns D] [route N/P [via G]]...");
    };
    let mac = parse_mac(mac).ok_or("not a MAC: six pairs of hex digits, colons between (52:54:00:12:34:56)")?;
    let (address, prefix) = address_prefix(setting, Field::Address, 1, PREFIX_MOST).ok_or("not an address and prefix (10.0.2.50/24, the prefix 1 to 30)")?;
    let mut manual = Manual { address, prefix, router: Ipv4::NONE, name_server: Ipv4::NONE };
    let (mut router, mut dns) = (false, false);
    let mut routes = Vec::new();
    let mut rest = rest;
    while let [word, value, after @ ..] = rest {
        rest = after;
        match *word {
            "router" if !router => {
                router = true;
                manual.router = strict_address(value, Field::Router).ok_or("the router is not an address")?;
            }
            "dns" if !dns => {
                dns = true;
                manual.name_server = strict_address(value, Field::NameServer).ok_or("the name server is not an address")?;
            }
            "router" | "dns" => return Err("router or dns given twice"),
            "route" => {
                if routes.len() == ROUTES_MOST {
                    return Err("more than 8 routes for one card");
                }
                let (network, prefix) = address_prefix(value, Field::Address, 1, 32).ok_or("a route is to N/P (the prefix 1 to 32)")?;
                let via = match rest {
                    ["via", via, after @ ..] => {
                        rest = after;
                        strict_address(via, Field::Router).ok_or("a route's via is not an address")?
                    }
                    _ => Ipv4::NONE,
                };
                routes.push(Route { network, prefix, via });
            }
            _ => return Err("a word out of place: after the address come router, dns and route"),
        }
    }
    if !rest.is_empty() {
        return Err("a word without its value");
    }
    Ok(Entry { mac, manual, routes })
}

/// The file's text read strictly: every line a card's, or a comment, or
/// blank. Err: the file is damaged - its line (from 1; 1 for the whole
/// file) and why.
pub fn parse(text: &str) -> Result<Kept, (usize, &'static str)> {
    if text.len() > FILE_MOST {
        return Err((1, "longer than 8 KiB"));
    }
    let mut kept = Kept::default();
    for (n, line) in text.split('\n').enumerate() {
        let number = n + 1;
        // (A tab is a blank; any other control character - a CR among
        // them - is damage, not something to guess at.)
        if line.chars().any(|c| c.is_control() && c != '\t') {
            return Err((number, "a control character"));
        }
        // A comment runs to the end of its line, after a setting too (as
        // /etc/firewall's since its seventh review).
        let line = line.split('#').next().unwrap_or("");
        let words: Vec<&str> = line.split([' ', '\t']).filter(|word| !word.is_empty()).collect();
        match words.as_slice() {
            [] => {}
            ["interface", rest @ ..] => {
                let entry = parse_entry(rest).map_err(|why| (number, why))?;
                if kept.find(entry.mac).is_some() {
                    return Err((number, "a second line for the same card"));
                }
                if kept.entries.len() == LINES_MOST {
                    return Err((number, "more than 16 cards"));
                }
                // A route named twice - on this line or another card's -
                // would be whichever card came last's: damage, not a guess.
                for (r, route) in entry.routes.iter().enumerate() {
                    let same = |there: &Route| there.network == route.network && there.prefix == route.prefix;
                    if entry.routes[..r].iter().any(same) || kept.entries.iter().any(|other| other.routes.iter().any(same)) {
                        return Err((number, "a route to a network named twice"));
                    }
                }
                kept.entries.push(entry);
            }
            _ => return Err((number, "a line is: interface MAC address A/P ...")),
        }
    }
    Ok(kept)
}

/// A fixed card's way, as the network service leaves it in its hold
/// over a restart (K59; `manual.N`, net-keep-1's review S3 and R2): by
/// hand (with its setting) or DHCP's, and the card's MAC - 20 bytes:
/// the mode (1 by hand, 0 DHCP's), the MAC, the address, prefix, router
/// and name server (zeros for DHCP's).
pub const HOLD_SIZE: usize = 20;

/// What a hold record says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Held {
    Manual(Manual),
    Dhcp,
}

pub fn hold_bytes(mac: [u8; 6], held: &Held) -> [u8; HOLD_SIZE] {
    let mut bytes = [0u8; HOLD_SIZE];
    bytes[1..7].copy_from_slice(&mac);
    if let Held::Manual(manual) = held {
        bytes[0] = 1;
        bytes[7..11].copy_from_slice(&manual.address.0);
        bytes[11] = manual.prefix;
        bytes[12..16].copy_from_slice(&manual.router.0);
        bytes[16..20].copy_from_slice(&manual.name_server.0);
    }
    bytes
}

/// A hold record read back: its card and way - None unless it is
/// HOLD_SIZE bytes, its mode 0 or 1, and (by hand) a setting a machine
/// can have (`Manual::check`: the hold is the service's own, but what it
/// takes back it checks as anything else); DHCP's with zeros after the
/// MAC.
pub fn from_hold(bytes: &[u8]) -> Option<([u8; 6], Held)> {
    let bytes: &[u8; HOLD_SIZE] = bytes.try_into().ok()?;
    let four = |at: usize| Ipv4([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    let mac: [u8; 6] = bytes[1..7].try_into().ok()?;
    match bytes[0] {
        0 if bytes[7..].iter().all(|&b| b == 0) => Some((mac, Held::Dhcp)),
        1 => {
            let manual = Manual { address: four(7), prefix: bytes[11], router: four(12), name_server: four(16) };
            manual.check().ok()?;
            Some((mac, Held::Manual(manual)))
        }
        _ => None,
    }
}

/// Where the service's reading of the file stands (net-keep-1): the file
/// service may not answer at the start, so the file is tried again
/// every AGAIN ms until it answers - and given up after GIVE_UP ms, so
/// that a machine whose file service never answers is not refused its
/// address and route changes for ever (review round 2, R5). Until it
/// is read (or given up), those changes are refused (`ready`: review
/// S4), as firewall-1 refuses rule changes while /etc/firewall is
/// waited for. Told the time in ms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
    /// Not read yet: tried again at `next`; given up at `until`.
    Waiting { next: u64, until: u64 },
    /// Read, or found absent.
    Read,
    /// Not read in GIVE_UP: nothing kept is applied in this run.
    GivenUp,
}

/// How long between tries, and before giving up.
pub const AGAIN: u64 = 10_000;
pub const GIVE_UP: u64 = 120_000;

/// What to do at a turn of the service's loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Due {
    /// Nothing now.
    Nothing,
    /// Read the file, and tell `Reading` how it went.
    Try,
    /// Said once: given up now.
    GiveUp,
}

impl Reading {
    /// At the service's start (`now`): the first try at once.
    pub fn start(now: u64) -> Reading {
        Reading::Waiting { next: now, until: now + GIVE_UP }
    }

    /// What is due at `now`.
    pub fn due(&mut self, now: u64) -> Due {
        match *self {
            Reading::Waiting { until, .. } if now >= until => {
                *self = Reading::GivenUp;
                Due::GiveUp
            }
            Reading::Waiting { next, .. } if now >= next => Due::Try,
            _ => Due::Nothing,
        }
    }

    /// A try answered (`true`: read, or absent) or not, at `now`.
    pub fn tried(&mut self, answered: bool, now: u64) {
        if let Reading::Waiting { until, .. } = *self {
            *self = if answered { Reading::Read } else { Reading::Waiting { next: now + AGAIN, until } };
        }
    }

    /// Made due at once: a change asked while waiting tries the file
    /// once more (briefly) before it is refused.
    pub fn now(&mut self, now: u64) {
        if let Reading::Waiting { until, .. } = *self {
            *self = Reading::Waiting { next: now, until };
        }
    }

    /// Whether address and route changes are taken: the file read, or
    /// given up on.
    pub fn ready(&self) -> bool {
        !matches!(self, Reading::Waiting { .. })
    }

    /// When the next try, or the giving up, is due.
    pub fn next(&self) -> Option<u64> {
        match *self {
            Reading::Waiting { next, until } => Some(next.min(until)),
            _ => None,
        }
    }
}

/// What keeping a card's line changed (`Kept::keep_card`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// The card had a line, now another (or none).
    pub had: bool,
    /// Routes moved from other cards' lines: the route, and whose.
    pub moved: Vec<(Route, [u8; 6])>,
}

/// Why `keep_card` changed nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The line is not a setting a machine can have, or another card is
    /// kept with its address.
    Invalid(Invalid),
    /// LINES_MOST cards are kept already.
    Full,
    /// The text to be written would not read (a rule of `parse`'s this
    /// merge did not foresee): nothing written, rather than a damaged
    /// file and its last good copy both (review round 2, R1).
    WouldNotRead(usize, &'static str),
}

impl Refusal {
    pub fn describe(&self) -> String {
        match self {
            Refusal::Invalid(why) => why.describe(),
            Refusal::Full => alloc::format!("{LINES_MOST} cards are kept already"),
            Refusal::WouldNotRead(line, why) => alloc::format!("what would be written does not read (line {line}: {why})"),
        }
    }
}

impl Kept {
    /// Card `mac`'s line from now on: `entry` (set by hand), or none
    /// (DHCP's) - as a writer keeps it. A route of `entry`'s that another
    /// card's line names moves here (it was moved live: the stack keys
    /// routes by network alone). Refused, nothing changed, if the line is
    /// not a setting a machine can have, its address is another card's,
    /// the file is full, or the text would not read back. Other cards'
    /// lines are kept as they are - one edited into an invalid setting
    /// too: skipped at boot either way.
    pub fn keep_card(&mut self, mac: [u8; 6], entry: Option<Entry>) -> Result<Change, Refusal> {
        let mut next = self.clone();
        // (In its place in the file, if it had one.)
        let place = next.entries.iter().position(|there| there.mac == mac);
        let had = next.remove(mac);
        let mut moved = Vec::new();
        if let Some(entry) = entry {
            entry.check().map_err(Refusal::Invalid)?;
            if let Some(other) = next.entries.iter().find(|other| other.manual.address == entry.manual.address) {
                return Err(Refusal::Invalid(Invalid::AddressTwice(other.mac)));
            }
            for other in &mut next.entries {
                other.routes.retain(|there| {
                    let taken = entry.routes.iter().any(|route| route.network == there.network && route.prefix == there.prefix);
                    if taken {
                        moved.push((*there, other.mac));
                    }
                    !taken
                });
            }
            if next.entries.len() >= LINES_MOST {
                return Err(Refusal::Full);
            }
            next.entries.insert(place.unwrap_or(next.entries.len()), entry);
        }
        // What would be written, read as the service will read it.
        let text = next.text();
        parse(&text).map_err(|(line, why)| Refusal::WouldNotRead(line, why))?;
        *self = next;
        Ok(Change { had, moved })
    }
}

/// What the service does with one card's line at boot: the entry to set,
/// or why it is skipped (the card then gets DHCP).
pub fn usable_entry(kept: &Kept, mac: [u8; 6]) -> Option<Result<&Entry, Invalid>> {
    let entry = kept.find(mac)?;
    Some(entry.check().map(|()| entry))
}

#[cfg(test)]
mod tests;
