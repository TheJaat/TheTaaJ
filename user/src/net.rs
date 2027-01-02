//! The network: the client side of the network service's protocol
//! (`abi::net`).
//!
//! `Net::find()` asks for the service by its name, "net". From there:
//! `ping` (is that machine there?); `udp_bind`, which gives a
//! `UdpSocket` - a port of this machine, on which datagrams are sent
//! and arrive; and TCP: `tcp_connect` gives a `TcpStream` - a
//! connection, bytes in order in both directions - and `tcp_listen` a
//! `TcpListener`, which hands out the connections others make to a
//! port here.

use abi::net::{self, Info, Ping};

use crate::{Error, Handle};
use core::sync::atomic::{AtomicU64, Ordering};

pub use ::net::{Ip, Ipv4, Ipv6};

/// Why the service did not do what it was asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetError {
    /// The service answered with this status (`abi::net`).
    Refused(u8),
    Unreachable(Error),
}

impl NetError {
    pub fn describe(self) -> &'static str {
        match self {
            NetError::Refused(status) => net::describe(status),
            NetError::Unreachable(Error::PeerClosed) => "no network (no card, or its service stopped)",
            NetError::Unreachable(Error::TimedOut) => "the network service is not answering",
            NetError::Unreachable(_) => "the network service cannot be reached",
        }
    }
}

/// Why `set_address` or `confirm_address` was refused, in their words
/// (settings-net-1): their statuses mean other things than a socket's.
pub fn address_refusal(error: NetError) -> &'static str {
    match error {
        NetError::Refused(net::NOT_ALLOWED) => "only an administrator can change the network (net.admin)",
        NetError::Refused(net::BAD_REQUEST) => "the network service refused the setting (no such interface, or not an address a machine can have)",
        NetError::Refused(net::IN_USE) => "a change is on trial there: keep it or go back first",
        NetError::Refused(net::TIMED_OUT) => "the trial had ended: what was there before is back",
        other => other.describe(),
    }
}

/// The words for a change refused (AddressSet, a route, a router): as
/// `address_refusal`, but TIMED_OUT is the service still waiting to
/// read `/etc/network` (net-keep-1), not a trial's end.
pub fn change_refusal(error: NetError) -> &'static str {
    match error {
        NetError::Refused(net::TIMED_OUT) => "the network service has not read /etc/network yet: try again in a moment",
        other => address_refusal(other),
    }
}

/// Why a name has no address (`Net::resolve`, K31). In the order of how
/// much each says: of two lookups' failures, the first in it is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Lookup {
    /// The name server says there is no such name (or it is not a name).
    NoSuchName,
    /// The name has no address of the family asked for (or the address
    /// no name).
    NoAddress,
    /// No answer came.
    NoAnswer,
    /// The server failed, or the network service could not be asked.
    Failed,
}

/// Which addresses a lookup wants (`Net::resolve_family`, dns6-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    V4,
    V6,
    Both,
}

/// All of `out` from `stream` by tick `deadline`: NoAnswer if it ends or
/// the time runs out first.
fn read_exactly(stream: &mut TcpStream, out: &mut [u8], deadline: u64) -> Result<(), Lookup> {
    let mut got = 0;
    while got < out.len() {
        match stream.read_until(&mut out[got..], deadline) {
            Ok(Some(0)) | Ok(None) | Err(_) => return Err(Lookup::NoAnswer),
            Ok(Some(count)) => got += count,
        }
    }
    Ok(())
}

/// A ping's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pong {
    pub from: Ip,
    /// How many more routers the answer could have passed: it starts
    /// at a number the sender chose (often 64 or 255) and each router
    /// takes one off.
    pub ttl: u8,
}

pub struct Net {
    requests: Handle,
    /// A shard's thread's connector (net-fast-4: TCP_CONNECTOR), once
    /// asked for: CONNECTOR_UNKNOWN until then, CONNECTOR_NONE from a
    /// service before it.
    connector: AtomicU64,
}

const CONNECTOR_UNKNOWN: u64 = u64::MAX;
const CONNECTOR_NONE: u64 = u64::MAX - 1;

/// How many connections a listener asks a service for at once
/// (net-fast-4: TCP_LISTEN_RINGED's LISTENER_ACCEPT count). One: a
/// connection handed over is one the stack has taken off its queue of
/// those waiting, so asking ahead would make more connections than the
/// listener's backlog lets wait (libc's tests count on a full queue
/// leaving the next connection unmade). The protocol takes more, for a
/// program that asks for them itself.
const ACCEPT_AHEAD: u8 = 1;
const _: () = assert!(ACCEPT_AHEAD >= 1 && ACCEPT_AHEAD <= net::ACCEPT_AHEAD_MAX);

impl Drop for Net {
    fn drop(&mut self) {
        if let Some(connector) = self.connector_known() {
            let _ = crate::close(connector);
        }
    }
}

const REPLY_MAX: usize = 1 + max(
    max(max(Info::SIZE + SHARDS_INFO, FILTER_MAX), INFO6_MAX),
    max(max(net::HOSTS_ADDRESSES_MAX * 16, ::net::dns::NAME_MAX + 2), max(max(net::INTERFACES_MAX * net::Interface::SIZE, net::ROUTES_LINES_MAX * net::Route::SIZE), net::INTERFACES_MAX * net::Addressing::SIZE)),
);
const INFO6_MAX: usize = 32 + net::INFO6_ADDRESSES_MAX * net::INFO6_ADDRESS;
/// The most shards INFO's answer tells of (K203 step 3), after the Info:
/// a byte, how many, and each one's connections in two.
pub const SHARDS_INFO_MAX: usize = 16;
pub const SHARDS_INFO: usize = 1 + 2 * SHARDS_INFO_MAX;

/// INFO's shards (K203 step 3), from the bytes after its Info.
fn shards_of(tail: &[u8]) -> alloc::vec::Vec<usize> {
    let Some((&count, loads)) = tail.split_first() else { return alloc::vec::Vec::new() };
    loads.chunks_exact(2).take(usize::from(count)).map(|load| usize::from(u16::from_le_bytes([load[0], load[1]]))).collect()
}

const fn max(a: usize, b: usize) -> usize {
    if a > b { a } else { b }
}
const FILTER_MAX: usize = net::FILTER_RULES_MAX * net::FilterRule::SIZE;

/// `/etc/hosts`, read through a file service and kept: at each lookup
/// one STAT, and the file read again only if its change stamp or size
/// moved. The network service keeps one (for programs given the network
/// and not the files); a program with no network service, its own.
pub struct HostsFile {
    files: Option<crate::files::Files>,
    stamp: u64,
    size: u64,
    text: Option<alloc::string::String>,
}

impl HostsFile {
    pub fn new(files: Option<crate::files::Files>) -> HostsFile {
        HostsFile { files, stamp: 0, size: 0, text: None }
    }

    /// What the file gives `name`, as it is now: empty if it does not
    /// name it, or there is no file (`localhost` is not added here).
    pub fn lookup(&mut self, name: &str) -> alloc::vec::Vec<Ip> {
        self.text().map(|text| ::net::hosts::lookup(text, name)).unwrap_or_default()
    }

    /// The name the file gives `address`, as it is now (dns6-1): the
    /// first name on the first line with it.
    pub fn name_of(&mut self, address: Ip) -> Option<alloc::string::String> {
        self.text().and_then(|text| ::net::hosts::name_of(text, address)).map(alloc::string::String::from)
    }

    /// The file's text as it is now: looked at (one STAT), and read again
    /// if it changed. None if there is no file.
    fn text(&mut self) -> Option<&str> {
        let now = self.files.as_ref().and_then(|files| files.stat_stamped(::net::hosts::PATH).ok());
        match now {
            Some((crate::files::Kind::File, size, stamp)) => {
                if self.text.is_none() || (stamp, size) != (self.stamp, self.size) {
                    let mut bytes = alloc::vec::Vec::new();
                    let read = self.files.as_ref().map(|files| files.read(::net::hosts::PATH, |piece| bytes.extend_from_slice(piece)));
                    self.text = matches!(read, Some(Ok(_))).then(|| alloc::string::String::from_utf8_lossy(&bytes).into_owned());
                    (self.stamp, self.size) = (stamp, size);
                }
            }
            // Gone, or never there: forgotten.
            _ => self.text = None,
        }
        self.text.as_deref()
    }
}

const _: () = assert!(net::HOSTS_ADDRESSES_MAX == ::net::hosts::ANSWER_MAX);

/// This program's own `/etc/hosts`, through its file service if it was
/// given one.
static HOSTS: crate::sync::Mutex<Option<HostsFile>> = crate::sync::Mutex::new(None);

fn hosts_here(name: &str) -> alloc::vec::Vec<Ip> {
    let mut held = HOSTS.lock();
    held.get_or_insert_with(|| HostsFile::new(crate::file_service())).lookup(name)
}

fn name_here(address: Ip) -> Option<alloc::string::String> {
    let mut held = HOSTS.lock();
    held.get_or_insert_with(|| HostsFile::new(crate::file_service())).name_of(address)
}

/// What this machine knows of `name` without asking a name server
/// (`::net::hosts`, hosts-1): `/etc/hosts`'s addresses for it, in the
/// file's order - asked of the network service if there is one
/// (`Net::known`), else read here - or, if the file does not name it,
/// both loopbacks for `localhost`. Empty: not known here.
/// `address`'s name (dns6-1): `Net::name_of` with the network service
/// if there is one; else `/etc/hosts`'s, read here, or `localhost` for a
/// loopback address.
pub fn address_name(address: Ip) -> Result<alloc::string::String, Lookup> {
    match Net::find() {
        Some(net) => net.name_of(address, None),
        None => ::net::hosts::name_or_localhost(name_here(address), address).ok_or(Lookup::NoAddress),
    }
}

pub fn hosts(name: &str) -> alloc::vec::Vec<Ip> {
    match Net::find() {
        Some(net) => net.known(name),
        None => ::net::hosts::or_localhost(hosts_here(name), name),
    }
}

/// How long a `.local` name is waited for (mdns-1): RFC 6762 5.1's
/// one-shot querier asks at once and again at 1 and 3 s; 4 s gives the
/// third question's answer a second to come (review 1, finding 24: at 3 s
/// the wait ended as the third went out).
const MDNS_WAIT_MS: u16 = 4000;

/// Whether `name` is Multicast DNS's: it ends in `.local` (any case, a
/// final dot or not) - RFC 6762 3.
pub fn is_local(name: &str) -> bool {
    let name = name.strip_suffix('.').unwrap_or(name);
    name.len() > 6 && name.is_char_boundary(name.len() - 6) && name[name.len() - 6..].eq_ignore_ascii_case(".local")
}

impl Net {
    pub fn new(requests: Handle) -> Net {
        Net { requests, connector: AtomicU64::new(CONNECTOR_UNKNOWN) }
    }

    /// The connector, if it has been asked for and given.
    fn connector_known(&self) -> Option<Handle> {
        match self.connector.load(Ordering::Acquire) {
            CONNECTOR_UNKNOWN | CONNECTOR_NONE => None,
            connector => Some(connector),
        }
    }

    /// A shard's thread's connector (net-fast-4), asked for the first
    /// time: None from a service before it (BAD_REQUEST, remembered), or
    /// if it could not be had now (asked again next time).
    fn connector(&self) -> Option<Handle> {
        match self.connector.load(Ordering::Acquire) {
            CONNECTOR_NONE => return None,
            CONNECTOR_UNKNOWN => {}
            connector => return Some(connector),
        }
        let (answer, theirs) = crate::channel_create().ok()?;
        if crate::send(self.requests, &[net::TCP_CONNECTOR], &[theirs]).is_err() {
            let _ = (crate::close(answer), crate::close(theirs));
            return None;
        }
        let mut reply = [0u8; 1];
        let mut handles = [0 as Handle; 1];
        let received = crate::receive_until(answer, &mut reply, &mut handles, crate::ticks() + crate::ANSWER_WAIT);
        let _ = crate::close(answer);
        let got = match received {
            Ok((1, 1)) if reply[0] == net::OK => handles[0],
            Ok((_, count)) => {
                if count == 1 {
                    let _ = crate::close(handles[0]);
                }
                if count == 0 && reply[0] == net::BAD_REQUEST {
                    // (Kept by the first to know, as below.)
                    let _ = self.connector.compare_exchange(CONNECTOR_UNKNOWN, CONNECTOR_NONE, Ordering::AcqRel, Ordering::Acquire);
                }
                return None;
            }
            Err(_) => return None,
        };
        // Another thread may have asked at the same time: the first one
        // kept, the other closed.
        match self.connector.compare_exchange(CONNECTOR_UNKNOWN, got, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => Some(got),
            Err(kept) => {
                let _ = crate::close(got);
                (kept != CONNECTOR_UNKNOWN && kept != CONNECTOR_NONE).then_some(kept)
            }
        }
    }

    /// The connector `connector` no longer takes requests (the service
    /// started again, say): let go, to be asked for again.
    fn connector_gone(&self, connector: Handle) {
        if self.connector.compare_exchange(connector, CONNECTOR_UNKNOWN, Ordering::AcqRel, Ordering::Acquire).is_ok() {
            let _ = crate::close(connector);
        }
    }

    /// The network service, if this program was given it.
    pub fn find() -> Option<Net> {
        crate::services()?.lookup("net").ok().map(Net::new)
    }

    /// One exchange; the payload's length (after the status). `also`
    /// goes with the request - and is the service's from then on, or
    /// closed here if the request could not be sent. `wait` is how
    /// long the service may take by its own account, on top of the
    /// usual.
    /// (`reply` of any size: most answers fit in REPLY_MAX on the stack;
    /// the firewall's, up to 14 KiB, are read into the heap.)
    fn call(&self, request: &[u8], also: Option<Handle>, wait: u64, reply: &mut [u8]) -> Result<usize, NetError> {
        let (answer, theirs) = crate::channel_create().map_err(NetError::Unreachable)?;
        let sent = match also {
            Some(also) => crate::send(self.requests, request, &[theirs, also]),
            None => crate::send(self.requests, request, &[theirs]),
        };
        if sent.is_err() {
            // Not sent: both are still ours, and nobody else's to close.
            let _ = crate::close(theirs);
            if let Some(also) = also {
                let _ = crate::close(also);
            }
        }
        let deadline = crate::ticks() + wait + crate::ANSWER_WAIT;
        let received = sent.and_then(|()| crate::receive_until(answer, reply, &mut [], deadline));
        let _ = crate::close(answer);
        match received.map_err(NetError::Unreachable)? {
            (0, _) => Err(NetError::Refused(net::BAD_REQUEST)),
            (n, _) if reply[0] == net::OK => Ok(n - 1),
            _ => Err(NetError::Refused(reply[0])),
        }
    }

    /// Who this machine is on its network, and what has been counted.
    pub fn info(&self) -> Result<Info, NetError> {
        let mut reply = [0u8; REPLY_MAX];
        let length = self.call(&[net::INFO], None, 0, &mut reply)?;
        // (The shards after it: `shards`.)
        Info::from_bytes(&reply[1..1 + length.min(Info::SIZE)]).ok_or(NetError::Refused(net::BAD_REQUEST))
    }

    /// The network service's shards (K203 step 3): each one's connections
    /// now, one per thread that serves connections. Empty from a service
    /// that does not say.
    pub fn shards(&self) -> Result<alloc::vec::Vec<usize>, NetError> {
        let mut reply = [0u8; REPLY_MAX];
        let length = self.call(&[net::INFO], None, 0, &mut reply)?;
        Ok(shards_of(&reply[1 + Info::SIZE.min(length)..1 + length]))
    }

    /// Asks the time server at `port` on `to`, and sets the clock (K156):
    /// what the clock now says, how far it moved (nanoseconds), and the
    /// server's stratum. Only for a program given "net.admin".
    pub fn time_sync(&self, to: Ipv4, port: u16) -> Result<(u64, i64, u8), NetError> {
        let mut request = [0u8; 7];
        request[0] = net::TIME_SYNC;
        request[1..5].copy_from_slice(&to.0);
        request[5..7].copy_from_slice(&port.to_le_bytes());
        let mut reply = [0u8; REPLY_MAX];
        // Two tries of a second each, and the service's own wait.
        match self.call(&request, None, 3 * abi::TICKS_PER_SECOND, &mut reply)? {
            17 => {
                let word = |at: usize| u64::from_le_bytes(reply[at..at + 8].try_into().unwrap_or([0; 8]));
                Ok((word(1), word(9) as i64, reply[17]))
            }
            _ => Err(NetError::Refused(net::BAD_REQUEST)),
        }
    }

    /// Each interface (K209): its card, addresses, link and frames.
    pub fn interfaces(&self) -> Result<alloc::vec::Vec<net::Interface>, NetError> {
        let mut reply = [0u8; REPLY_MAX];
        let length = self.call(&[net::INTERFACES], None, 0, &mut reply)?;
        reply[1..1 + length].chunks(net::Interface::SIZE).map(|bytes| net::Interface::from_bytes(bytes).ok_or(NetError::Refused(net::BAD_REQUEST))).collect()
    }

    /// The routing table (K209), in the order a lookup prefers its lines.
    pub fn routes(&self) -> Result<alloc::vec::Vec<net::Route>, NetError> {
        let mut reply = [0u8; REPLY_MAX];
        let length = self.call(&[net::ROUTES], None, 0, &mut reply)?;
        reply[1..1 + length].chunks(net::Route::SIZE).map(|bytes| net::Route::from_bytes(bytes).ok_or(NetError::Refused(net::BAD_REQUEST))).collect()
    }

    /// A route set (K209): packets for `network`/`prefix` out of
    /// interface `interface`, by way of `via` (Ipv4::NONE: straight to
    /// the machine). Only for a program given "net.admin".
    pub fn route_add(&self, network: Ipv4, prefix: u8, via: Ipv4, interface: u8) -> Result<(), NetError> {
        let mut request = [net::ROUTE_ADD, 0, 0, 0, 0, prefix, 0, 0, 0, 0, interface];
        request[1..5].copy_from_slice(&network.0);
        request[6..10].copy_from_slice(&via.0);
        let mut reply = [0u8; REPLY_MAX];
        self.call(&request, None, 0, &mut reply).map(|_| ())
    }

    /// The route set for `network`/`prefix` taken away (K209). Only for a
    /// program given "net.admin".
    pub fn route_remove(&self, network: Ipv4, prefix: u8) -> Result<(), NetError> {
        let mut request = [net::ROUTE_REMOVE, 0, 0, 0, 0, prefix];
        request[1..5].copy_from_slice(&network.0);
        let mut reply = [0u8; REPLY_MAX];
        self.call(&request, None, 0, &mut reply).map(|_| ())
    }

    /// Interface `interface`'s router from now on (K209), Ipv4::NONE for
    /// none: kept over each new lease's, until `Ipv4(GATEWAY_FROM_DHCP)`
    /// lets it go. Only for a program given "net.admin".
    pub fn set_gateway(&self, interface: u8, gateway: Ipv4) -> Result<(), NetError> {
        let mut request = [net::GATEWAY_SET, interface, 0, 0, 0, 0];
        request[2..6].copy_from_slice(&gateway.0);
        let mut reply = [0u8; REPLY_MAX];
        self.call(&request, None, 0, &mut reply).map(|_| ())
    }

    /// How each interface has its address (settings-net-1), in
    /// `interfaces`' order: by hand or DHCP's, a trial's seconds left,
    /// its name server and its last lease.
    pub fn addressing(&self) -> Result<alloc::vec::Vec<net::Addressing>, NetError> {
        let mut reply = [0u8; REPLY_MAX];
        let length = self.call(&[net::ADDRESSING], None, 0, &mut reply)?;
        reply[1..1 + length].chunks(net::Addressing::SIZE).map(|bytes| net::Addressing::from_bytes(bytes).ok_or(NetError::Refused(net::BAD_REQUEST))).collect()
    }

    /// Interface `interface`'s address set by hand (`Some(manual)`) or
    /// DHCP's again (None), on trial for `trial` seconds (0: for good).
    /// Only for a program given "net.admin"; `address_refusal` says why
    /// not. The service checks the setting again itself.
    pub fn set_address(&self, interface: u8, manual: Option<::net::addressing::Manual>, trial: u16) -> Result<(), NetError> {
        let mut request = [0u8; net::ADDRESS_SET_SIZE];
        request[0] = net::ADDRESS_SET;
        request[1] = interface;
        request[2] = if manual.is_some() { net::ADDRESSING_MANUAL } else { net::ADDRESSING_DHCP };
        if let Some(manual) = manual {
            request[3..7].copy_from_slice(&manual.address.0);
            request[7] = manual.prefix;
            request[8..12].copy_from_slice(&manual.router.0);
            request[12..16].copy_from_slice(&manual.name_server.0);
        }
        request[16..18].copy_from_slice(&trial.to_le_bytes());
        let mut reply = [0u8; REPLY_MAX];
        self.call(&request, None, 0, &mut reply).map(|_| ())
    }

    /// The trial on interface `interface` kept, or undone now. Only for
    /// a program given "net.admin".
    pub fn confirm_address(&self, interface: u8, keep: bool) -> Result<(), NetError> {
        let mut reply = [0u8; REPLY_MAX];
        self.call(&[net::ADDRESS_CONFIRM, interface, u8::from(keep)], None, 0, &mut reply).map(|_| ())
    }

    /// Whether the service has read `/etc/network` (net-keep-1): asked
    /// before keeping an interface's setting. Only for a program given
    /// "net.admin"; TIMED_OUT while it is not read (it tries once more
    /// then, so a second ask may find it read).
    pub fn keep_ready(&self) -> Result<(), NetError> {
        let mut reply = [0u8; REPLY_MAX];
        self.call(&[net::KEEP_READY], None, 0, &mut reply).map(|_| ())
    }

    /// The packet filter's rules (K56).
    pub fn filter(&self) -> Result<alloc::vec::Vec<net::FilterRule>, NetError> {
        let mut reply = [0u8; REPLY_MAX];
        let length = self.call(&[net::FILTER_GET], None, 0, &mut reply)?;
        reply[1..1 + length].chunks(net::FilterRule::SIZE).map(|bytes| net::FilterRule::from_bytes(bytes).ok_or(NetError::Refused(net::BAD_REQUEST))).collect()
    }

    /// The packet filter's rules from now on (K56): only for a program
    /// given "net.admin" (NOT_ALLOWED otherwise), FILTER_RULES_MAX at
    /// most (NO_ROOM).
    pub fn set_filter(&self, rules: &[net::FilterRule]) -> Result<(), NetError> {
        if rules.len() > net::FILTER_RULES_MAX {
            return Err(NetError::Refused(net::NO_ROOM));
        }
        let mut request = [0u8; 1 + FILTER_MAX];
        request[0] = net::FILTER_SET;
        for (n, rule) in rules.iter().enumerate() {
            request[1 + n * net::FilterRule::SIZE..][..net::FilterRule::SIZE].copy_from_slice(&rule.to_bytes());
        }
        let mut reply = [0u8; REPLY_MAX];
        self.call(&request[..1 + rules.len() * net::FilterRule::SIZE], None, 0, &mut reply).map(|_| ())
    }

    /// The firewall's rules in force (K305): its policy byte (`Policy::
    /// from_byte`), its rules, and each rule's count.
    pub fn firewall(&self) -> Result<(u8, alloc::vec::Vec<::net::firewall::Rule>, alloc::vec::Vec<u64>), NetError> {
        let bad = NetError::Refused(net::BAD_REQUEST);
        let mut reply = alloc::vec![0u8; 3 + net::FIREWALL_RULES_MAX * (net::FIREWALL_RULE_SIZE + 8)];
        let length = self.call(&[net::FIREWALL_GET], None, 0, &mut reply)?;
        let body = &reply[1..1 + length];
        let (head, rest) = body.split_first_chunk::<2>().ok_or(bad)?;
        let [policy, count] = *head;
        let count = usize::from(count);
        if rest.len() != count * (net::FIREWALL_RULE_SIZE + 8) {
            return Err(bad);
        }
        let (rules, hits) = rest.split_at(count * net::FIREWALL_RULE_SIZE);
        let rules = rules.as_chunks::<{ net::FIREWALL_RULE_SIZE }>().0.iter().map(|bytes| ::net::firewall::Rule::from_bytes(bytes).ok_or(bad)).collect::<Result<_, _>>()?;
        let hits = hits.as_chunks::<8>().0.iter().map(|bytes| u64::from_le_bytes(*bytes)).collect();
        Ok((policy, rules, hits))
    }

    /// The firewall's rules and policy from now on (K305): only for a
    /// program given "net.admin" (NOT_ALLOWED otherwise), at most
    /// FIREWALL_RULES_MAX (NO_ROOM); BAD_REQUEST if one does not check.
    pub fn set_firewall(&self, policy: u8, rules: &[::net::firewall::Rule]) -> Result<(), NetError> {
        if rules.len() > net::FIREWALL_RULES_MAX {
            return Err(NetError::Refused(net::NO_ROOM));
        }
        let mut request = alloc::vec![net::FIREWALL_SET, policy];
        for rule in rules {
            request.extend_from_slice(&rule.to_bytes());
        }
        let mut reply = [0u8; 8];
        self.call(&request, None, 0, &mut reply).map(|_| ())
    }

    /// The firewall's counts (K305; `::net::firewall::Counts`).
    pub fn firewall_status(&self) -> Result<::net::firewall::Counts, NetError> {
        let mut reply = [0u8; 1 + net::FIREWALL_COUNTS * 8];
        let length = self.call(&[net::FIREWALL_STATUS], None, 0, &mut reply)?;
        if length != net::FIREWALL_COUNTS * 8 {
            return Err(NetError::Refused(net::BAD_REQUEST));
        }
        let mut counts = [0u64; ::net::firewall::COUNTS];
        for (count, bytes) in counts.iter_mut().zip(reply[1..].as_chunks::<8>().0) {
            *count = u64::from_le_bytes(*bytes);
        }
        Ok(::net::firewall::Counts::from_array(counts))
    }

    /// The firewall's flows from place `from` of its table (K305), for a
    /// program given "net.admin": the flows, and where to ask from next
    /// (None: no more).
    pub fn firewall_flows(&self, from: u32) -> Result<(alloc::vec::Vec<::net::firewall::FlowView>, Option<u32>), NetError> {
        let bad = NetError::Refused(net::BAD_REQUEST);
        let mut reply = alloc::vec![0u8; 5 + net::FIREWALL_FLOWS_AT_ONCE * net::FIREWALL_FLOW_SIZE];
        let [a, b, c, d] = from.to_le_bytes();
        let length = self.call(&[net::FIREWALL_FLOWS, a, b, c, d], None, 0, &mut reply)?;
        let body = &reply[1..1 + length];
        let (next, flows) = body.split_first_chunk::<4>().ok_or(bad)?;
        if flows.len() % net::FIREWALL_FLOW_SIZE != 0 {
            return Err(bad);
        }
        let flows = flows.as_chunks::<{ net::FIREWALL_FLOW_SIZE }>().0.iter().map(|bytes| ::net::firewall::FlowView::from_bytes(bytes).ok_or(bad)).collect::<Result<_, _>>()?;
        let next = u32::from_le_bytes(*next);
        Ok((flows, (next != 0).then_some(next)))
    }

    /// K59's test, for a program given "net.admin": the network service
    /// ends once it has answered, as if it had crashed, and init starts
    /// it again. Its sockets and listeners are taken back; its
    /// connections end.
    pub fn restart(&self) -> Result<(), NetError> {
        let mut reply = [0u8; REPLY_MAX];
        self.call(&[net::RESTART], None, 0, &mut reply).map(|_| ())
    }

    /// K148's test, for a program given "net.admin": the network service
    /// dies serving this - PeerClosed - and once it has twice, refuses
    /// it.
    pub fn crash(&self) -> Result<(), NetError> {
        let mut reply = [0u8; REPLY_MAX];
        self.call(&[net::CRASH], None, 0, &mut reply).map(|_| ())
    }

    /// Frames dropped on purpose from now on (K35's test): `percent` in
    /// a hundred, each way; only for a program given "net.admin".
    pub fn set_loss(&self, percent: u8) -> Result<(), NetError> {
        let mut reply = [0u8; REPLY_MAX];
        self.call(&[net::LOSS_SET, percent], None, 0, &mut reply).map(|_| ())
    }

    /// Asks `to` to answer, with `length` bytes of data sent and
    /// expected back, and waits up to `wait` ticks for it.
    /// (An IPv6 address, K36: an echo over IPv6, and `Pong::ttl` is
    /// the hop limit its answer came with.)
    pub fn ping(&self, to: impl Into<Ip>, sequence: u16, length: u16, wait: u32) -> Result<Pong, NetError> {
        let mut reply = [0u8; REPLY_MAX];
        let answered = match to.into() {
            Ip::V4(to) => self.call(&Ping { to: to.0, sequence, length, wait }.to_bytes(), None, u64::from(wait), &mut reply)?,
            Ip::V6(to) => self.call(&net::Ping6 { to: to.0, sequence, length, wait }.to_bytes(), None, u64::from(wait), &mut reply)?,
        };
        match answered {
            net::PING_REPLY_SIZE => Ok(Pong { from: Ip::V4(Ipv4([reply[1], reply[2], reply[3], reply[4]])), ttl: reply[5] }),
            net::PING6_REPLY_SIZE => {
                let mut from = [0u8; 16];
                from.copy_from_slice(&reply[1..17]);
                Ok(Pong { from: Ip::V6(Ipv6(from)), ttl: reply[17] })
            }
            _ => Err(NetError::Refused(net::BAD_REQUEST)),
        }
    }

    /// A ping to `to` sent, its answer not waited for (settings-net-1:
    /// a window waits on it with its events): the channel it comes on,
    /// read with `pong`. 56 bytes of data, as `ping`'s.
    pub fn ping_start(&self, to: Ipv4, sequence: u16, wait: u32) -> Result<Handle, NetError> {
        let (answer, theirs) = crate::channel_create().map_err(NetError::Unreachable)?;
        if let Err(error) = crate::send(self.requests, &Ping { to: to.0, sequence, length: 56, wait }.to_bytes(), &[theirs]) {
            let _ = (crate::close(answer), crate::close(theirs));
            return Err(NetError::Unreachable(error));
        }
        Ok(answer)
    }

    /// `ping_start`'s answer, as it came: who answered, or why not.
    pub fn pong(reply: &[u8]) -> Result<Pong, NetError> {
        match reply {
            [net::OK, a, b, c, d, ttl] => Ok(Pong { from: Ip::V4(Ipv4([*a, *b, *c, *d])), ttl: *ttl }),
            [status, ..] if *status != net::OK => Err(NetError::Refused(*status)),
            _ => Err(NetError::Refused(net::BAD_REQUEST)),
        }
    }

    /// IPv6's side of `info` (K36): this machine's addresses, its
    /// router, the name server a router named.
    pub fn info6(&self) -> Result<net::Info6, NetError> {
        let mut reply = [0u8; REPLY_MAX];
        let length = self.call(&[net::INFO6], None, 0, &mut reply)?;
        net::Info6::read(&reply[1..1 + length]).ok_or(NetError::Refused(net::BAD_REQUEST))
    }

    /// Makes a connection to `port` on `to`, and waits until it is
    /// made or known not to be - half a minute at the longest, if
    /// nothing answers at all.
    pub fn tcp_connect(&self, to: impl Into<Ip>, port: u16) -> Result<TcpStream, NetError> {
        // Asked as `tcp_connect_start` asks (net-fast-4: straight to a
        // shard's thread where the service can), and waited for.
        let connecting = self.tcp_connect_start(to, port)?;
        match connecting.finish_by(crate::ticks() + net::CONNECT_WAIT + crate::ANSWER_WAIT) {
            Ok((outcome, _answered)) => outcome,
            Err(_still) => Err(NetError::Unreachable(Error::TimedOut)),
        }
    }

    /// As `tcp_connect`, without waiting (k203-threads-2): the request
    /// sent, and the connection's making followed by the returned
    /// `Connecting` - on its `answer_channel`, which has a message once
    /// the connection is made or known not to be (the service answers
    /// TCP_CONNECT then; nothing new is asked of it). What a
    /// non-blocking connect is made of (EINPROGRESS), and a connect that
    /// a signal ends (EINTR) while the connection goes on being made, as
    /// POSIX has it. Dropped before it is answered: both channels
    /// closed, and the service closes the connection once made (its
    /// channel gone), or gives it up.
    pub fn tcp_connect_start(&self, to: impl Into<Ip>, port: u16) -> Result<Connecting, NetError> {
        let to = to.into();
        let (ours, theirs) = crate::channel_create().map_err(NetError::Unreachable)?;
        let (answer, answer_theirs) = match crate::channel_create() {
            Ok(pair) => pair,
            Err(error) => {
                let _ = (crate::close(ours), crate::close(theirs));
                return Err(NetError::Unreachable(error));
            }
        };
        // Straight to a shard's thread, the rings in the answer
        // (net-fast-4); refused there (the service started again), or
        // from a service before that, as before.
        if let Some(connector) = self.connector() {
            let address: &[u8] = match &to {
                Ip::V4(v4) => &v4.0,
                Ip::V6(v6) => &v6.0,
            };
            if let Some((request, length)) = net::connect_ringed_encode(address, port) {
                match crate::send(connector, &request[..length], &[answer_theirs, theirs]) {
                    Ok(()) => return Ok(Connecting { answer, ours, to, port }),
                    // The service started again: let go, and asked for
                    // anew next time. (Another thread of this program may
                    // be about to send on it: closed, its number could
                    // name a handle made next. Its send then goes to the
                    // dead service's channel at worst, or fails: the
                    // service's restart ends the program's connections
                    // anyway.)
                    Err(Error::PeerClosed) => self.connector_gone(connector),
                    // Full (a burst of connects from many programs): this
                    // one asked as before, the connector kept.
                    Err(_) => {}
                }
                // Not sent: all four still ours.
            }
        }
        let request = match to {
            Ip::V4(v4) => net::connect_encode(v4.0, port).to_vec(),
            Ip::V6(v6) => net::connect6_encode(v6.0, port).to_vec(),
        };
        if let Err(error) = crate::send(self.requests, &request, &[answer_theirs, theirs]) {
            // Not sent: all four still ours.
            let _ = (crate::close(ours), crate::close(theirs), crate::close(answer), crate::close(answer_theirs));
            return Err(NetError::Unreachable(error));
        }
        Ok(Connecting { answer, ours, to, port })
    }

    /// Listens on `port` of this machine - or, for port 0, on a free
    /// one of the service's choosing (`TcpListener::port`).
    pub fn tcp_listen(&self, port: u16) -> Result<TcpListener, NetError> {
        self.listen_as(net::TCP_LISTEN, port)
    }

    /// As `tcp_listen`, for connections from machines of either kind
    /// (K36).
    pub fn tcp_listen6(&self, port: u16) -> Result<TcpListener, NetError> {
        self.listen_as(net::TCP_LISTEN6, port)
    }

    fn listen_as(&self, op: u8, port: u16) -> Result<TcpListener, NetError> {
        // Ringed (net-fast-4): each connection with its rings, several
        // asked for at once; a service before that refuses the request,
        // and is asked as before.
        let ringed_op = if op == net::TCP_LISTEN6 { net::TCP_LISTEN6_RINGED } else { net::TCP_LISTEN_RINGED };
        let six = op == net::TCP_LISTEN6;
        for (op, ringed) in [(ringed_op, true), (op, false)] {
            let (ours, theirs) = crate::channel_create().map_err(NetError::Unreachable)?;
            let [low, high] = port.to_le_bytes();
            let mut reply = [0u8; REPLY_MAX];
            match self.call(&[op, low, high], Some(theirs), 0, &mut reply) {
                Ok(2) => return Ok(TcpListener { channel: ours, port: u16::from_le_bytes([reply[1], reply[2]]), asked: 0, six, ringed }),
                Err(NetError::Refused(net::BAD_REQUEST)) if ringed => {
                    let _ = crate::close(ours);
                }
                outcome => {
                    let _ = crate::close(ours);
                    return Err(outcome.err().unwrap_or(NetError::Refused(net::BAD_REQUEST)));
                }
            }
        }
        Err(NetError::Refused(net::BAD_REQUEST))
    }

    /// A socket on `port` of this machine - or, for port 0, on a free
    /// one of the service's choosing (`UdpSocket::port` says which).
    pub fn udp_bind(&self, port: u16) -> Result<UdpSocket, NetError> {
        self.bind_as(net::UDP_BIND, port)
    }

    /// As `udp_bind`, for datagrams to and from machines of either kind
    /// (K36).
    pub fn udp_bind6(&self, port: u16) -> Result<UdpSocket, NetError> {
        self.bind_as(net::UDP_BIND6, port)
    }

    /// The Multicast DNS socket (mdns-1, abi::net::MDNS_BIND): its
    /// channel, whose messages are MdnsDatagram both ways. On "net.mdns"
    /// only - mdnsd's.
    pub fn mdns_bind(&self) -> Result<Handle, NetError> {
        let (ours, theirs) = crate::channel_create().map_err(NetError::Unreachable)?;
        let mut reply = [0u8; REPLY_MAX];
        match self.call(&[net::MDNS_BIND], Some(theirs), 0, &mut reply) {
            Ok(_) => Ok(ours),
            Err(error) => {
                let _ = crate::close(ours);
                Err(error)
            }
        }
    }

    fn bind_as(&self, op: u8, port: u16) -> Result<UdpSocket, NetError> {
        let (ours, theirs) = crate::channel_create().map_err(NetError::Unreachable)?;
        let mut request = [op, 0, 0];
        request[1..].copy_from_slice(&port.to_le_bytes());
        let mut reply = [0u8; REPLY_MAX];
        match self.call(&request, Some(theirs), 0, &mut reply) {
            Ok(2) => Ok(UdpSocket { channel: ours, port: u16::from_le_bytes([reply[1], reply[2]]), six: op == net::UDP_BIND6 }),
            outcome => {
                let _ = crate::close(ours);
                Err(outcome.err().unwrap_or(NetError::Refused(net::BAD_REQUEST)))
            }
        }
    }

    /// What this machine knows of `name` without a name server (hosts-1):
    /// the addresses `/etc/hosts` gives it - as the network service reads
    /// the file, so that a program given the network and not the files
    /// has it too; read here if the service does not answer HOSTS - or,
    /// for `localhost` the file does not name, both loopbacks.
    pub fn known(&self, name: &str) -> alloc::vec::Vec<Ip> {
        let found = if name.is_empty() || name.len() > net::HOSTS_NAME_MAX {
            alloc::vec::Vec::new()
        } else {
            let mut request = alloc::vec![net::HOSTS];
            request.extend_from_slice(name.as_bytes());
            let mut reply = [0u8; REPLY_MAX];
            match self.call(&request, None, 0, &mut reply) {
                Ok(length) => ::net::hosts::decode(&reply[1..1 + length]).unwrap_or_default(),
                // A service from before HOSTS, or none answering.
                Err(_) => hosts_here(name),
            }
        };
        ::net::hosts::or_localhost(found, name)
    }

    /// `name`'s IPv4 addresses (K31): an address written as one is
    /// itself; then what `known` knows (`/etc/hosts`, and `localhost`);
    /// and anything else is asked of a name server - `server` if given,
    /// else the one DHCP named (K30), else QEMU's (10.0.2.3) - over UDP,
    /// twice at most, two seconds each, and over TCP if the answer is cut
    /// short.
    pub fn resolve(&self, name: &str, server: Option<(Ipv4, u16)>) -> Result<alloc::vec::Vec<Ipv4>, Lookup> {
        let found = self.resolve_family(name, server, Family::V4)?;
        Ok(found.into_iter().filter_map(|ip| if let Ip::V4(v4) = ip { Some(v4) } else { None }).collect())
    }

    /// `name`'s addresses of the family asked for (dns6-1): as `resolve`,
    /// with IPv6's too - an address written as one, `/etc/hosts`'s in the
    /// file's order, or a name server's: A records for V4, AAAA for V6,
    /// both for Both. Both's are in the order `prefers_ipv6` says (RFC
    /// 6724's simplest rule: IPv6 first only if this machine has a route
    /// for it); a name with addresses of one family only has those.
    pub fn resolve_family(&self, name: &str, server: Option<(Ipv4, u16)>, family: Family) -> Result<alloc::vec::Vec<Ip>, Lookup> {
        use ::net::dns;
        let wanted = |ip: &Ip| match family {
            Family::V4 => matches!(ip, Ip::V4(_)),
            Family::V6 => matches!(ip, Ip::V6(_)),
            Family::Both => true,
        };
        if let Some(address) = Ip::parse(name) {
            return if wanted(&address) { Ok(alloc::vec![address]) } else { Err(Lookup::NoAddress) };
        }
        // The file first, as glibc's own order is (files, then dns). A
        // name it gives addresses of the other family alone is asked of
        // DNS for this one's.
        let known: alloc::vec::Vec<Ip> = self.known(name).into_iter().filter(wanted).collect();
        if !known.is_empty() {
            return Ok(known);
        }
        // A `.local` name is Multicast DNS's (mdns-1, RFC 6762 3): asked
        // of mdnsd, and never of the unicast name server - which would
        // tell it what this machine looks for on its own link (22.1).
        if is_local(name) {
            let Some(mdns) = crate::mdns::Mdns::find() else { return Err(Lookup::NoAnswer) };
            let asked = match family {
                Family::V4 => crate::mdns::FAMILY_V4,
                Family::V6 => crate::mdns::FAMILY_V6,
                Family::Both => crate::mdns::FAMILY_BOTH,
            };
            return match mdns.resolve(name.trim_end_matches('.'), asked, MDNS_WAIT_MS) {
                Ok(found) if found.is_empty() => Err(Lookup::NoAddress),
                Ok(found) => Ok(found.into_iter().filter(wanted).collect()),
                Err(crate::mdns::MdnsError::Refused(mdns::client::NO_SUCH)) => Err(Lookup::NoSuchName),
                Err(crate::mdns::MdnsError::Refused(_)) => Err(Lookup::Failed),
                Err(crate::mdns::MdnsError::Unreachable(_)) => Err(Lookup::NoAnswer),
            };
        }
        let server = self.name_server(server);
        let kinds: &[u16] = match family {
            Family::V4 => &[dns::TYPE_A],
            Family::V6 => &[dns::TYPE_AAAA],
            Family::Both if self.prefers_ipv6() => &[dns::TYPE_AAAA, dns::TYPE_A],
            Family::Both => &[dns::TYPE_A, dns::TYPE_AAAA],
        };
        let mut found = alloc::vec::Vec::new();
        let mut why = None;
        for &kind in kinds {
            match self.ask(server, name, kind, |reply, id| dns::addresses(reply, id, name, kind)) {
                Ok(addresses) => found.extend(addresses),
                // No such name: the other type will not have it either.
                Err(Lookup::NoSuchName) => return Err(Lookup::NoSuchName),
                // Of two failures, the one that says most: no address
                // over no answer over a failure.
                Err(failure) => why = Some(why.map_or(failure, |before: Lookup| before.min(failure))),
            }
        }
        if found.is_empty() {
            return Err(why.unwrap_or(Lookup::NoAddress));
        }
        Ok(found)
    }

    /// `address`'s name (dns6-1): `/etc/hosts`'s, as the network service
    /// reads it (the first name on the first line with the address);
    /// `localhost` for a loopback address the file does not name; else a
    /// name server's (PTR, in-addr.arpa or ip6.arpa), through the same
    /// server `resolve` asks.
    pub fn name_of(&self, address: Ip, server: Option<(Ipv4, u16)>) -> Result<alloc::string::String, Lookup> {
        use ::net::dns;
        if let Some(name) = ::net::hosts::name_or_localhost(self.name_known(address), address) {
            return Ok(name);
        }
        let name = dns::reverse_name(address);
        self.ask(self.name_server(server), &name, dns::TYPE_PTR, |reply, id| dns::pointer(reply, id, &name))
    }

    /// The name `/etc/hosts` gives `address`, as the network service
    /// reads it - or this program, if the service does not answer
    /// HOSTS_NAME.
    fn name_known(&self, address: Ip) -> Option<alloc::string::String> {
        let mut request = alloc::vec![net::HOSTS_NAME];
        request.extend_from_slice(&address.to_ipv6().0);
        let mut reply = [0u8; REPLY_MAX];
        match self.call(&request, None, 0, &mut reply) {
            Ok(0) => None,
            Ok(length) => core::str::from_utf8(&reply[1..1 + length]).ok().map(alloc::string::String::from),
            Err(_) => name_here(address),
        }
    }

    /// Whether IPv6 addresses go first (RFC 6724's simplest rule, as
    /// glibc's AI_ADDRCONFIG has it): only if this machine has an IPv6
    /// address beyond its own wire (not link-local) that is ready, and a
    /// router to send through.
    pub fn prefers_ipv6(&self) -> bool {
        let Ok(info) = self.info6() else { return false };
        let routed = info.router != [0; 16];
        let global = info.addresses[..info.count.min(net::INFO6_ADDRESSES_MAX)]
            .iter()
            .any(|(address, _, state)| *state == net::ADDRESS_PREFERRED && !Ipv6(*address).is_link_local() && !Ipv6(*address).is_loopback());
        routed && global
    }

    /// The name server: `server` if given, else the one DHCP named (K30),
    /// else QEMU's (10.0.2.3).
    fn name_server(&self, server: Option<(Ipv4, u16)>) -> (Ipv4, u16) {
        server.unwrap_or_else(|| {
            let named = self.info().map_or(Ipv4::NONE, |info| Ipv4(info.dns));
            (if named == Ipv4::NONE { Ipv4([10, 0, 2, 3]) } else { named }, ::net::dns::PORT)
        })
    }

    /// One question - `name`, of type `kind` - asked of `server`, and its
    /// answer read by `read` (given the reply and the question's id): over
    /// UDP, twice at most, two seconds each; and once more over TCP if the
    /// answer was cut short (TC).
    fn ask<T>(&self, (to, port): (Ipv4, u16), name: &str, kind: u16, read: impl Fn(&[u8], u16) -> Result<T, ::net::dns::Failure>) -> Result<T, Lookup> {
        use ::net::dns::{self, Failure};
        let failed = |failure: Failure| match failure {
            Failure::NoSuchName => Lookup::NoSuchName,
            Failure::NoAddress => Lookup::NoAddress,
            _ => Lookup::Failed,
        };
        // Random (K29): an answer with the wrong id is not taken, so one
        // forged by someone who cannot see the question must guess it.
        let mut random = [0u8; 2];
        let id = match crate::random(&mut random) {
            Ok(()) => u16::from_le_bytes(random),
            Err(_) => (crate::ticks() as u16) ^ (crate::process_id() as u16).rotate_left(8),
        };
        // Room for TCP's two bytes of length before it.
        let mut question = [0u8; 2 + dns::MESSAGE_MAX];
        let length = dns::query_for(&mut question[2..], id, name, kind).ok_or(Lookup::NoSuchName)?;
        question[..2].copy_from_slice(&(length as u16).to_be_bytes());
        let socket = self.udp_bind(0).map_err(|_| Lookup::Failed)?;
        let mut data = [0u8; net::DATAGRAM_MAX];
        let mut cut_short = false;
        'tries: for _ in 0..2 {
            socket.send_to(to, port, &question[2..2 + length]).map_err(|_| Lookup::Failed)?;
            let deadline = crate::ticks() + 2 * abi::TICKS_PER_SECOND;
            loop {
                match socket.arrival_until(&mut data, deadline) {
                    // Nobody there has the port, or the server cannot be
                    // reached (K34): no use waiting for its answer.
                    Ok(Some(Arrival::Undelivered { to: there, port: their_port, .. })) if there == Ip::V4(to) && their_port == port => return Err(Lookup::NoAnswer),
                    Ok(Some(Arrival::Datagram { from, port: from_port, length: count })) if from == Ip::V4(to) && from_port == port => match read(&data[..count], id) {
                        Ok(answer) => return Ok(answer),
                        // Not the answer to this question: another may come.
                        Err(Failure::Malformed) => {}
                        Err(Failure::Truncated) => {
                            cut_short = true;
                            break 'tries;
                        }
                        Err(failure) => return Err(failed(failure)),
                    },
                    Ok(Some(_)) => {}
                    Ok(None) => break,
                    Err(_) => return Err(Lookup::Failed),
                }
            }
        }
        if !cut_short {
            return Err(Lookup::NoAnswer);
        }
        drop(socket);
        // Over TCP (RFC 1035 4.2.2, RFC 7766): the message after its
        // length, both ways; at most TCP_MESSAGE_MAX of the answer read.
        let mut stream = self.tcp_connect(to, port).map_err(|_| Lookup::NoAnswer)?;
        stream.write(&question[..2 + length]).map_err(|_| Lookup::Failed)?;
        let deadline = crate::ticks() + 4 * abi::TICKS_PER_SECOND;
        let mut head = [0u8; 2];
        read_exactly(&mut stream, &mut head, deadline)?;
        let size = usize::from(u16::from_be_bytes(head));
        if size > dns::TCP_MESSAGE_MAX {
            return Err(Lookup::Failed);
        }
        let mut reply = alloc::vec![0u8; size];
        read_exactly(&mut stream, &mut reply, deadline)?;
        read(&reply, id).map_err(failed)
    }
}

/// A port of this machine: datagrams out, and datagrams in.
pub struct UdpSocket {
    channel: Handle,
    port: u16,
    /// Bound with `udp_bind6`: datagrams to and from either kind.
    six: bool,
}

/// What came to a UDP socket (`UdpSocket::arrival_until`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrival {
    /// A datagram: who from, from which port, and how many bytes.
    Datagram { from: Ip, port: u16, length: usize },
    /// A datagram sent from here to `port` on `to` could not be
    /// delivered (K34): `status` is abi::net's REFUSED (nothing there
    /// has the port) or UNREACHABLE.
    Undelivered { to: Ip, port: u16, status: u8 },
}

impl UdpSocket {
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The channel datagrams arrive on, to wait on together with other
    /// things (`object_wait`).
    pub fn channel(&self) -> Handle {
        self.channel
    }

    /// Whether a datagram waits: a receive would not wait (K49).
    pub fn readable(&self) -> bool {
        matches!(crate::poll(&[self.channel]), Ok(Some(_)))
    }

    /// Whether a send would not find the service's queue full (K49).
    pub fn writable(&self) -> bool {
        crate::wait_writable(self.channel, Some(0)).unwrap_or(true)
    }

    /// Sends `data` to `port` on `to`. No answer comes, and none means
    /// nothing: a datagram may be lost anywhere on the way. An error
    /// is only what was noticed here - too much data (InvalidArgument),
    /// or the service not keeping up (QueueFull).
    /// (To an IPv6 address only from a socket of `udp_bind6`'s:
    /// InvalidArgument.)
    pub fn send_to(&self, to: impl Into<Ip>, port: u16, data: &[u8]) -> Result<(), Error> {
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let length = match (self.six, to.into()) {
            (true, to) => net::datagram6_encode(&mut message, to.to_ipv6().0, port, data),
            (false, Ip::V4(to)) => net::datagram_encode(&mut message, to.0, port, data),
            (false, Ip::V6(_)) => None,
        }
        .ok_or(Error::InvalidArgument)?;
        crate::send(self.channel, &message[..length], &[])
    }

    /// The next datagram: its data copied to the start of `data`, and
    /// who sent it, from which port, and how many bytes. None if none
    /// has come by tick `deadline`. PeerClosed: the service stopped.
    /// Errors about datagrams sent from here (K34) are passed over:
    /// `arrival_until` has them.
    pub fn receive_until(&self, data: &mut [u8; net::DATAGRAM_MAX], deadline: u64) -> Result<Option<(Ip, u16, usize)>, Error> {
        loop {
            match self.arrival_until(data, deadline)? {
                Some(Arrival::Datagram { from, port, length }) => return Ok(Some((from, port, length))),
                Some(Arrival::Undelivered { .. }) => continue,
                None => return Ok(None),
            }
        }
    }

    /// The next datagram, as `receive_until` - or the next error about
    /// one sent from here (K34): an ICMP error came back.
    pub fn arrival_until(&self, data: &mut [u8; net::DATAGRAM_MAX], deadline: u64) -> Result<Option<Arrival>, Error> {
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        loop {
            let n = match crate::receive_until(self.channel, &mut message, &mut [], deadline) {
                Ok((n, _)) => n,
                Err(Error::TimedOut) => return Ok(None),
                Err(error) => return Err(error),
            };
            if self.six {
                if let Some((status, to, port)) = net::datagram6_error_decode(&message[..n]) {
                    return Ok(Some(Arrival::Undelivered { to: Ip::from_ipv6(Ipv6(to)), port, status }));
                }
                if let Some((from, port, payload)) = net::datagram6_decode(&message[..n]) {
                    // (DATAGRAM6_MAX is less than `data` holds.)
                    data[..payload.len()].copy_from_slice(payload);
                    return Ok(Some(Arrival::Datagram { from: Ip::from_ipv6(Ipv6(from)), port, length: payload.len() }));
                }
                continue;
            }
            if let Some((status, to, port)) = net::datagram_error_decode(&message[..n]) {
                return Ok(Some(Arrival::Undelivered { to: Ip::V4(Ipv4(to)), port, status }));
            }
            if let Some((from, port, payload)) = net::datagram_decode(&message[..n]) {
                data[..payload.len()].copy_from_slice(payload);
                return Ok(Some(Arrival::Datagram { from: Ip::V4(Ipv4(from)), port, length: payload.len() }));
            }
        }
    }
}

impl Drop for UdpSocket {
    fn drop(&mut self) {
        let _ = crate::close(self.channel);
    }
}

/// A port of this machine that others can connect to.
pub struct TcpListener {
    channel: Handle,
    port: u16,
    /// How many connections the service has been told will be taken,
    /// and has not handed over yet.
    asked: u8,
    /// From `tcp_listen6`: connections come with IPv6's addresses.
    six: bool,
    /// TCP_LISTEN_RINGED's (net-fast-4): connections come with their
    /// rings.
    ringed: bool,
}

impl TcpListener {
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The channel connections arrive on, to wait on together with
    /// other things - after `accept_until` has returned None once
    /// (which is what asks for one).
    pub fn channel(&self) -> Handle {
        self.channel
    }

    /// Whether a connection waits to be taken (K49): asks the service
    /// for one if that has not been asked yet, and looks whether it has
    /// come.
    pub fn acceptable(&mut self) -> Result<bool, NetError> {
        self.ask()?;
        Ok(matches!(crate::poll(&[self.channel]), Ok(Some(_))))
    }

    /// The service told more connections will be taken, if none are
    /// asked for now: one, or ACCEPT_AHEAD on a ringed listener.
    fn ask(&mut self) -> Result<(), NetError> {
        if self.asked == 0 {
            let (message, count): (&[u8], u8) = if self.ringed { (&[net::LISTENER_ACCEPT, ACCEPT_AHEAD], ACCEPT_AHEAD) } else { (&[net::LISTENER_ACCEPT], 1) };
            crate::send(self.channel, message, &[]).map_err(NetError::Unreachable)?;
            self.asked = count;
        }
        Ok(())
    }

    /// The next connection made to the port. None if none has been by
    /// tick `deadline`. (Connections made while nobody is accepting
    /// wait - a few of them; more than that are not answered, and
    /// their makers try again.)
    pub fn accept_until(&mut self, deadline: u64) -> Result<Option<TcpStream>, NetError> {
        self.ask()?;
        let mut message = [0u8; net::DATAGRAM6_HEADER];
        let mut handles = [0u64; 2];
        match crate::receive_until(self.channel, &mut message, &mut handles, deadline) {
            Ok((length, count @ (1 | 2))) => {
                self.asked = self.asked.saturating_sub(1);
                // Its rings with it, from a ringed listener (net-fast-4).
                let rings = (count == 2).then_some(handles[1]);
                let from = if self.six {
                    net::datagram6_decode(&message[..length]).map(|(from, port, _)| (Ip::from_ipv6(Ipv6(from)), port))
                } else {
                    net::datagram_decode(&message[..length]).map(|(from, port, _)| (Ip::V4(Ipv4(from)), port))
                };
                match from {
                    Some((from, from_port)) if rings.is_none() || self.ringed => Ok(Some(TcpStream::with_rings(handles[0], self.port, from, from_port, rings))),
                    _ => {
                        let _ = crate::close(handles[0]);
                        if let Some(rings) = rings {
                            let _ = crate::close(rings);
                        }
                        Err(NetError::Refused(net::BAD_REQUEST))
                    }
                }
            }
            Ok((_, count)) => {
                for &handle in &handles[..count.min(2)] {
                    let _ = crate::close(handle);
                }
                Err(NetError::Refused(net::BAD_REQUEST))
            }
            Err(Error::TimedOut) => Ok(None),
            Err(error) => Err(NetError::Unreachable(error)),
        }
    }
}

impl Drop for TcpListener {
    fn drop(&mut self) {
        let _ = crate::close(self.channel);
    }
}

/// A connection being made (`Net::tcp_connect_start`): asked for, and
/// not yet known to be made or not.
pub struct Connecting {
    /// Where the service answers TCP_CONNECT.
    answer: Handle,
    /// The connection's channel, once it is made.
    ours: Handle,
    to: Ip,
    port: u16,
}

impl Connecting {
    /// The channel that has a message (or its end) once the connection
    /// is made or known not to be: to wait on, with others (READY).
    pub fn answer_channel(&self) -> Handle {
        self.answer
    }

    /// Whether the service has answered: then `finish` does not wait.
    pub fn answered(&self) -> bool {
        matches!(crate::poll(&[self.answer]), Ok(Some(_)))
    }

    /// The connection, or why there is none, once the service has
    /// answered - Err(self), still being made, if it has not.
    pub fn finish(self) -> Result<Result<TcpStream, NetError>, Connecting> {
        self.finish_keeping_answer().map(|(outcome, _answered)| outcome)
    }

    /// As `finish`, but the answer's channel is not closed here: it is
    /// handed back, closed when that is dropped (k203-threads-2's
    /// review). A program whose other thread may be waiting on
    /// `answer_channel` now (poll, say) keeps it until that thread can
    /// no longer be: closed at once, its number could name the next
    /// handle made, and the wait would be on that.
    pub fn finish_keeping_answer(self) -> Result<(Result<TcpStream, NetError>, Answered), Connecting> {
        self.finish_by(0)
    }

    /// As `finish_keeping_answer`, waiting for the answer until tick
    /// `deadline`.
    fn finish_by(self, deadline: u64) -> Result<(Result<TcpStream, NetError>, Answered), Connecting> {
        let mut reply = [0u8; REPLY_MAX];
        let mut handles = [0 as Handle; 1];
        let received = match crate::receive_until(self.answer, &mut reply, &mut handles, deadline) {
            Err(Error::TimedOut) => return Err(self),
            received => received,
        };
        // The handles are taken from here on: no drop to close them.
        let this = core::mem::ManuallyDrop::new(self);
        let answered = Answered(this.answer);
        // The rings, with the answer to TCP_CONNECT_RINGED (net-fast-4).
        let rings = match received {
            Ok((_, 1)) => Some(handles[0]),
            _ => None,
        };
        let outcome = match received {
            Ok((3, _)) if reply[0] == net::OK => return Ok((Ok(TcpStream::with_rings(this.ours, u16::from_le_bytes([reply[1], reply[2]]), this.to, this.port, rings)), answered)),
            Ok((n, _)) if n > 0 && reply[0] != net::OK => NetError::Refused(reply[0]),
            Ok(_) => NetError::Refused(net::BAD_REQUEST),
            Err(error) => NetError::Unreachable(error),
        };
        if let Some(rings) = rings {
            let _ = crate::close(rings);
        }
        let _ = crate::close(this.ours);
        Ok((Err(outcome), answered))
    }
}

/// A connect's answer channel once its answer is taken
/// (`Connecting::finish_keeping_answer`): closed when dropped.
pub struct Answered(Handle);

impl Drop for Answered {
    fn drop(&mut self) {
        let _ = crate::close(self.0);
    }
}

impl Drop for Connecting {
    fn drop(&mut self) {
        let _ = (crate::close(self.answer), crate::close(self.ours));
    }
}

/// A TCP connection: what is written at one end can be read at the
/// other, in order, all of it - or the connection fails, and says so.
///
/// Its bytes go both ways through rings the service shares with this
/// program (K210), or, if it offered none, as messages.
///
/// Dropping it closes the connection: what was written is still sent.
pub struct TcpStream {
    channel: Handle,
    local_port: u16,
    peer: (Ip, u16),
    /// Bytes that arrived in one message or record and were not all
    /// asked for yet: `held[start..end]`. Made at its first use
    /// (net-fast-3): a connection whose records are read whole into
    /// room enough (or that carries none) never makes it.
    held: alloc::vec::Vec<u8>,
    start: usize,
    end: usize,
    /// The other side has said it has no more to send.
    ended: bool,
    failed: Option<u8>,
    rings: Option<StreamRings>,
    /// Grown rings the service sent (net-fast-2), until both ways have
    /// moved to them. Each way moves on its own: what is to be sent as
    /// soon as they are here (this program's MOVED written in the first
    /// ring), what arrived at the service's MOVED. A way that moved
    /// trades its ring here for the first one in `rings`; when both
    /// have, the memories trade too, and the first is let go.
    grown: Option<StreamRings>,
    /// The ring of what is to be sent, then that of what arrived, moved.
    out_moved: bool,
    in_moved: bool,
    /// Grown rings came: no second ones.
    grew: bool,
    /// Within one write (net-fast-3, `write_pieces`): the service's
    /// doorbell is rung after every few records, and the write's last,
    /// not after each - fewer wakes of the service, which then sends
    /// several records as one segment - and before any wait for room.
    /// `bell_owed`: a record went in while it slept.
    hold_bell: bool,
    bell_owed: bool,
}

/// The longest a message or a record brings.
const HELD_MAX: usize = max(net::STREAM_DATA_MAX, net::STREAM_RECORD_MAX);

/// `held`, made HELD_MAX long if it is not yet.
fn held_room(held: &mut alloc::vec::Vec<u8>) -> &mut [u8] {
    if held.len() < HELD_MAX {
        held.resize(HELD_MAX, 0);
    }
    held
}

const _: () = assert!(net::STREAM_RING_HEADER == ring::HEADER);
const _: () = assert!(net::STREAM_RING_OUT + ring::size(net::STREAM_RING_CAPACITY) == net::STREAM_RING_MEMORY);
const _: () = assert!(ring::record_max(net::STREAM_RING_CAPACITY) >= net::STREAM_RECORD_MAX);
const _: () = assert!(net::STREAM_GROWN_OUT + ring::size(net::STREAM_GROWN_OUT_CAPACITY) == net::STREAM_GROWN_MEMORY);
const _: () = assert!(net::STREAM_GROWN_OUT % 64 == 0);
const _: () = assert!(ring::record_max(net::STREAM_GROWN_OUT_CAPACITY) >= net::STREAM_RECORD_MAX);
const _: () = assert!(ring::record_max(net::STREAM_GROWN_IN_CAPACITY) >= net::STREAM_RECORD_MAX);

/// A connection's rings (K210), in the memory the service made and
/// this program has mapped: what arrived, and what is to be sent.
struct StreamRings {
    base: *mut u8,
    arrived: ring::Consumer,
    to_send: ring::Producer,
}

// SAFETY: the mapping is this value's alone (its address only unmapped
// by its drop), and the ring's ends are Send: a stream may move to
// another thread.
unsafe impl Send for StreamRings {}

impl StreamRings {
    /// The rings in `memory` (closed here: the mapping keeps it) - the
    /// first, or the grown (net-fast-2) - or None if it is not
    /// STREAM_RING_MEMORY bytes (STREAM_GROWN_MEMORY) that map.
    fn take(memory: Handle, grown: bool) -> Option<StreamRings> {
        let (whole, arrived_at, arrived_capacity, to_send_at, to_send_capacity) = if grown {
            (net::STREAM_GROWN_MEMORY, net::STREAM_GROWN_IN, net::STREAM_GROWN_IN_CAPACITY, net::STREAM_GROWN_OUT, net::STREAM_GROWN_OUT_CAPACITY)
        } else {
            (net::STREAM_RING_MEMORY, net::STREAM_RING_IN, net::STREAM_RING_CAPACITY, net::STREAM_RING_OUT, net::STREAM_RING_CAPACITY)
        };
        let big_enough = crate::memory_size(memory).is_ok_and(|size| size >= whole as u64);
        let base = if big_enough { crate::memory_map(memory, true).ok() } else { None };
        let _ = crate::close(memory);
        let base = base?;
        // SAFETY: the mapping is `whole` bytes or more (its size,
        // above), page-aligned, and kept until this is dropped. Both
        // rings' places are 64-aligned, and each ring lies inside it
        // (abi::net's sums, checked above). This program is the one
        // consumer of the one and the one producer of the other: the
        // memory came on this connection's channel alone.
        let rings = unsafe {
            ring::Consumer::new(base.add(arrived_at), arrived_capacity).zip(ring::Producer::new(base.add(to_send_at), to_send_capacity))
        };
        match rings {
            Some((arrived, to_send)) => Some(StreamRings { base, arrived, to_send }),
            None => {
                let _ = crate::memory_unmap(base);
                None
            }
        }
    }
}

impl Drop for StreamRings {
    fn drop(&mut self) {
        let _ = crate::memory_unmap(self.base);
    }
}

impl TcpStream {
    /// The connection on `channel`. Without `rings`: its rings taken, if the service
    /// sent them - first, before anything else (abi::net's
    /// STREAM_RINGS) - and answered. With `rings`, the memory that came
    /// with it (net-fast-4: TCP_CONNECT_RINGED's answer, a ringed
    /// listener's connection), taken as given - grown rings followed, as
    /// answering 2 says, and no answer sent; memory that cannot be taken
    /// cuts the connection off, as grown rings that cannot be do.
    fn with_rings(channel: Handle, local_port: u16, to: Ip, port: u16, rings: Option<Handle>) -> TcpStream {
        let mut stream = TcpStream {
            channel,
            local_port,
            peer: (to, port),
            held: alloc::vec::Vec::new(),
            start: 0,
            end: 0,
            ended: false,
            failed: None,
            rings: None,
            grown: None,
            out_moved: false,
            in_moved: false,
            grew: false,
            hold_bell: false,
            bell_owed: false,
        };
        match rings {
            Some(memory) => {
                stream.rings = StreamRings::take(memory, false);
                if stream.rings.is_none() {
                    stream.failed = Some(net::RESET);
                    // Grown rings, if the service sends them, are not
                    // taken for first ones.
                    stream.grew = true;
                }
            }
            // Already there, if at all: no wait.
            None => {
                let _ = stream.receive_one(0);
            }
        }
        stream
    }

    /// The port of this machine the connection uses.
    pub fn local_port(&self) -> u16 {
        self.local_port
    }

    /// The other end: its address and its port.
    pub fn peer(&self) -> (Ip, u16) {
        self.peer
    }

    /// The channel what arrives comes on, to wait on together with
    /// other things. (Bytes may also be waiting here already: read
    /// with a deadline of 0 first.)
    pub fn channel(&self) -> Handle {
        self.channel
    }

    /// Whether the bytes go through rings (K210), not messages.
    pub fn ringed(&self) -> bool {
        self.rings.is_some()
    }

    /// Reads into `out`: how many bytes - at least one, and no more
    /// than there are, which may be fewer than `out` holds. `Some(0)`
    /// is the end: the other side has no more to send. None if nothing
    /// has come by tick `deadline`.
    pub fn read_until(&mut self, out: &mut [u8], deadline: u64) -> Result<Option<usize>, NetError> {
        loop {
            if self.start < self.end {
                let count = out.len().min(self.end - self.start);
                out[..count].copy_from_slice(&self.held[self.start..self.start + count]);
                self.start += count;
                return Ok(Some(count));
            }
            if out.is_empty() || self.ended {
                return Ok(Some(0));
            }
            // Room for any record: straight from the ring, not through
            // `held`.
            if out.len() >= net::STREAM_RECORD_MAX {
                if let Some(count) = self.from_ring(Some(out)) {
                    return Ok(Some(count));
                }
                if self.ended {
                    return Ok(Some(0));
                }
            }
            if self.start < self.end {
                continue;
            }
            if let Some(status) = self.failed {
                return Err(NetError::Refused(status));
            }
            if !self.take(deadline)? {
                return Ok(None);
            }
        }
    }

    /// The next record from the ring of what arrived: its bytes copied
    /// to `out` if given (their count returned), else held; or the end
    /// noted. None if it brought no bytes to `out`.
    fn from_ring(&mut self, out: Option<&mut [u8]>) -> Option<usize> {
        let rings = self.rings.as_mut()?;
        let direct = out.is_some();
        let into: &mut [u8] = match out {
            Some(out) => out,
            None => held_room(&mut self.held),
        };
        let taken = rings.arrived.next(into);
        if rings.arrived.room_needed_half() {
            let _ = crate::send(self.channel, &[net::STREAM_ROOM], &[]);
        }
        match taken {
            Ok(Some((net::STREAM_RECORD_DATA, count))) if count > 0 => {
                if direct {
                    return Some(count);
                }
                (self.start, self.end) = (0, count);
            }
            Ok(Some((net::STREAM_RECORD_END, _))) => self.ended = true,
            Ok(Some((net::STREAM_RECORD_MOVED, _))) => self.move_rings(),
            // Nothing, or nothing known: as nothing.
            Ok(_) => {}
            // The service wrote what cannot be: the connection is cut
            // off, as by a reset.
            Err(_) => {
                self.failed.get_or_insert(net::RESET);
                self.rings = None;
                self.grown = None;
            }
        }
        None
    }

    /// The service's MOVED read (net-fast-2): what arrives next is in
    /// the grown rings it sent before it - on the channel already, if
    /// not taken yet. What is to be sent moves too, if it has not.
    /// Without grown rings, or a second time, the service is wrong: cut
    /// off.
    fn move_rings(&mut self) {
        while self.grown.is_none() && !self.grew && self.failed.is_none() {
            if !matches!(self.receive_one(0), Ok(true)) {
                break;
            }
        }
        match (self.rings.as_mut(), self.grown.as_mut()) {
            (Some(rings), Some(grown)) if !self.in_moved => {
                core::mem::swap(&mut rings.arrived, &mut grown.arrived);
                self.in_moved = true;
                let _ = self.leave(false);
                self.moved_both();
            }
            _ => {
                self.failed.get_or_insert(net::RESET);
                self.rings = None;
                self.grown = None;
            }
        }
    }

    /// Both ways moved: the first memory let go, the grown kept.
    fn moved_both(&mut self) {
        if !(self.in_moved && self.out_moved) {
            return;
        }
        if let (Some(rings), Some(mut first)) = (self.rings.as_mut(), self.grown.take()) {
            core::mem::swap(&mut rings.base, &mut first.base);
        }
    }

    /// The ring of what is to be sent moved to the grown rings, once
    /// they are here (net-fast-2): this program's MOVED as the last
    /// record of the first ring, before anything in the grown one.
    /// Waits for room if `wait`; Ok(false) if not, and none. Ok(true)
    /// when there is nothing (more) to do.
    fn leave(&mut self, wait: bool) -> Result<bool, NetError> {
        loop {
            if self.out_moved {
                return Ok(true);
            }
            let (Some(rings), Some(grown)) = (self.rings.as_mut(), self.grown.as_mut()) else { return Ok(true) };
            match rings.to_send.push(net::STREAM_RECORD_MOVED, &[]) {
                Ok(()) => {
                    let ring = rings.to_send.wake_needed();
                    core::mem::swap(&mut rings.to_send, &mut grown.to_send);
                    self.out_moved = true;
                    self.moved_both();
                    if ring {
                        match crate::send(self.channel, &[net::STREAM_READY], &[]) {
                            Ok(()) | Err(Error::QueueFull) => {}
                            Err(Error::PeerClosed) => return Err(self.closed()),
                            Err(error) => return Err(NetError::Unreachable(error)),
                        }
                    }
                    return Ok(true);
                }
                Err(ring::Error::Full) if !wait => return Ok(false),
                Err(ring::Error::Full) => {
                    if rings.to_send.wait_room() && self.receive_one(u64::MAX).is_err() {
                        return Err(self.closed());
                    }
                }
                Err(_) => {
                    self.failed.get_or_insert(net::RESET);
                    self.rings = None;
                    self.grown = None;
                    return Err(NetError::Refused(net::RESET));
                }
            }
        }
    }

    /// Something from the service, if it comes by tick `deadline`: a
    /// record from the ring, or a message - its bytes held, the end or
    /// the failure noted, or only a doorbell. False if nothing came.
    fn take(&mut self, deadline: u64) -> Result<bool, NetError> {
        if let Some(rings) = self.rings.as_ref() {
            if rings.arrived.pending() {
                self.from_ring(None);
                return Ok(true);
            }
            // Said before looking a last time: from now on a record
            // rings the doorbell. Left said when nothing comes, so that
            // whoever waits on the channel next (poll) is woken by one.
            if !rings.arrived.sleep() {
                return Ok(true);
            }
        }
        self.receive_one(deadline)
    }

    /// One message from the service, if one comes by tick `deadline`:
    /// its bytes held, the end or the failure noted, the rings taken,
    /// or only a doorbell. False if none came.
    fn receive_one(&mut self, deadline: u64) -> Result<bool, NetError> {
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0 as Handle; 1];
        match crate::receive_until(self.channel, &mut message, &mut handles, deadline) {
            Ok((length, count)) => {
                match (&message[..length], count) {
                    ([net::STREAM_RINGS], 1) if self.rings.is_none() && !self.grew => {
                        self.rings = StreamRings::take(handles[0], false);
                        // 2: taken, and grown rings followed (net-fast-2).
                        let taken = if self.rings.is_some() { 2 } else { 0 };
                        // Gone meanwhile: the next read or write finds out.
                        let _ = crate::send(self.channel, &[net::STREAM_RINGS, taken], &[]);
                    }
                    // The grown rings (net-fast-2): what is to be sent
                    // moves at the next write, what arrived at the
                    // service's MOVED. Memory too small cuts the
                    // connection off.
                    ([net::STREAM_RINGS], 1) if self.rings.is_some() && !self.grew => {
                        self.grew = true;
                        match StreamRings::take(handles[0], true) {
                            Some(grown) => self.grown = Some(grown),
                            None => {
                                self.failed.get_or_insert(net::RESET);
                                self.rings = None;
                            }
                        }
                    }
                    ([net::STREAM_DATA, data @ ..], 0) => {
                        held_room(&mut self.held)[..data.len()].copy_from_slice(data);
                        (self.start, self.end) = (0, data.len());
                    }
                    ([net::STREAM_END], 0) => self.ended = true,
                    ([net::STREAM_FAILED, status], 0) => self.failed = Some(*status),
                    // A doorbell, or nothing known.
                    _ => {
                        for &handle in &handles[..count] {
                            let _ = crate::close(handle);
                        }
                    }
                }
                Ok(true)
            }
            Err(Error::TimedOut) => Ok(false),
            // Closed without a word: the service itself is gone.
            Err(error) => Err(NetError::Unreachable(error)),
        }
    }

    /// Why the connection's channel closed under a write: the failure the
    /// service said - in a message perhaps not read yet - or, after the
    /// other side said it was done, "cut off" (RESET), as ever. If the
    /// service said nothing at all, it went away (K59): the connection
    /// with it - Unreachable(PeerClosed), "the network is down". With
    /// bytes still to be read, whatever followed them is not looked at
    /// (they would be lost): "cut off" then too.
    fn closed(&mut self) -> NetError {
        while self.failed.is_none() && !self.ended && self.start >= self.end {
            if !matches!(self.take(0), Ok(true)) {
                break;
            }
        }
        match self.failed {
            Some(status) => NetError::Refused(status),
            None if self.ended || self.start < self.end => NetError::Refused(net::RESET),
            None => NetError::Unreachable(Error::PeerClosed),
        }
    }

    /// Whether a read would not wait (K49): bytes held or come, the end,
    /// or a failure to report. Takes in a message or record that has
    /// come. False leaves the service to ring when one does.
    pub fn readable(&mut self) -> bool {
        while self.start >= self.end && !self.ended && self.failed.is_none() {
            match self.take(0) {
                Ok(true) => {}
                Ok(false) => return false,
                Err(_) => return true,
            }
        }
        true
    }

    /// Whether a write of one message or record would not wait (K49).
    /// False leaves the service to say when there is room.
    pub fn writable(&mut self) -> bool {
        if self.rings.is_none() {
            return crate::wait_writable(self.channel, Some(0)).unwrap_or(true);
        }
        // The first ring's MOVED first, if it is to go.
        loop {
            match self.leave(false) {
                Ok(true) => break,
                // Full: wait, unless room came meanwhile.
                Ok(false) if self.rings.as_ref().is_some_and(|rings| rings.to_send.wait_room()) => return false,
                Ok(false) => {}
                Err(_) => return true,
            }
        }
        let Some(rings) = self.rings.as_mut() else { return true };
        loop {
            match rings.to_send.fits(net::STREAM_RECORD_MAX) {
                Ok(true) | Err(_) => return true,
                Ok(false) if rings.to_send.wait_room() => return false,
                Ok(false) => {}
            }
        }
    }

    /// What to wait for on `channel` until `writable` may be true: with
    /// rings, the service's doorbell (abi::wait::READY); with messages,
    /// room on the channel (WRITABLE).
    pub fn write_wait(&self) -> u64 {
        if self.rings.is_some() { abi::wait::READY } else { abi::wait::WRITABLE }
    }

    /// Writes what can be written without waiting (K33's non-blocking
    /// sockets): whole messages or records while there is room for
    /// them. How many bytes; 0 if none could be.
    pub fn try_write(&mut self, data: &[u8]) -> Result<usize, NetError> {
        let (written, sent) = self.write_pieces(data, false);
        sent.map(|()| written).map_err(|(_, error)| error)
    }

    /// `data` to the service in pieces, waiting for room if `wait`
    /// (else up to the first that finds none): how many bytes went in
    /// whole pieces, and the failure if one came. The service's
    /// doorbell is held (net-fast-3, `hold_bell`): a bell owed is rung
    /// after every BELL_AFTER records, and after the last -
    /// so a write of several records wakes it once or twice, not once
    /// a record, and a long one still starts it early.
    fn write_pieces(&mut self, data: &[u8], wait: bool) -> (usize, Result<(), (usize, NetError)>) {
        const BELL_AFTER: usize = 2;
        let piece_max = if self.rings.is_some() { net::STREAM_RECORD_MAX } else { net::STREAM_DATA_MAX };
        let mut went = 0;
        let mut sent = Ok(());
        self.hold_bell = true;
        for (n, piece) in data.chunks(piece_max).enumerate() {
            match self.send(net::STREAM_RECORD_DATA, piece, wait) {
                Ok(true) => went += piece.len(),
                Ok(false) => break,
                Err(error) => {
                    sent = Err((went, error));
                    break;
                }
            }
            if (n + 1) % BELL_AFTER == 0 {
                if let Err(error) = self.ring_owed() {
                    sent = Err((went, error));
                    break;
                }
            }
        }
        self.hold_bell = false;
        let rung = self.ring_owed();
        match (sent, rung) {
            (Err(failed), _) => (went, Err(failed)),
            (Ok(()), Err(error)) => (went, Err((went, error))),
            (Ok(()), Ok(())) => (went, Ok(())),
        }
    }

    /// As `read_until`, for as long as it takes. 0 is the end.
    pub fn read(&mut self, out: &mut [u8]) -> Result<usize, NetError> {
        Ok(self.read_until(out, u64::MAX)?.unwrap_or(0))
    }

    /// The next bytes (tag STREAM_RECORD_DATA), or the end (STREAM_
    /// RECORD_END), to the service - waiting while it has no room for
    /// them if `wait`, which is how a program is held back to the speed
    /// of the network and of whoever is reading at the other end. False
    /// if not `wait` and there was no room.
    fn send(&mut self, tag: u32, piece: &[u8], wait: bool) -> Result<bool, NetError> {
        if self.rings.is_some() {
            return self.send_to_ring(tag, piece, wait);
        }
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let length = match tag {
            net::STREAM_RECORD_END => {
                message[0] = net::STREAM_END;
                1
            }
            _ => {
                message[0] = net::STREAM_DATA;
                message[1..1 + piece.len()].copy_from_slice(piece);
                1 + piece.len()
            }
        };
        loop {
            match crate::send(self.channel, &message[..length], &[]) {
                Ok(()) => return Ok(true),
                Err(Error::QueueFull) if !wait => return Ok(false),
                // Until there is room (K64), not a tick at a time.
                Err(Error::QueueFull) => {
                    let _ = crate::wait_writable(self.channel, None);
                }
                // The service closed the connection's channel: the
                // connection is over. Why is in a message this side
                // may not have read yet; "cut off" is true in any case.
                Err(Error::PeerClosed) => return Err(self.closed()),
                Err(error) => return Err(NetError::Unreachable(error)),
            }
        }
    }

    /// The doorbell a held write owes the service (`hold_bell`), rung.
    fn ring_owed(&mut self) -> Result<(), NetError> {
        if !core::mem::take(&mut self.bell_owed) {
            return Ok(());
        }
        match crate::send(self.channel, &[net::STREAM_READY], &[]) {
            Ok(()) | Err(Error::QueueFull) => Ok(()),
            Err(Error::PeerClosed) => Err(self.closed()),
            Err(error) => Err(NetError::Unreachable(error)),
        }
    }

    /// As `send`, through the ring of what is to be sent.
    fn send_to_ring(&mut self, tag: u32, piece: &[u8], wait: bool) -> Result<bool, NetError> {
        loop {
            if let Some(status) = self.failed {
                return Err(NetError::Refused(status));
            }
            // Before anything that may wait for the service: what it
            // owes it is rung.
            if !self.out_moved && self.grown.is_some() {
                self.ring_owed()?;
            }
            // The first ring's MOVED before anything in the grown one.
            if !self.leave(wait)? {
                return Ok(false);
            }
            let Some(rings) = self.rings.as_mut() else { return Err(NetError::Refused(net::RESET)) };
            match rings.to_send.push(tag, &[piece]) {
                Ok(()) => {
                    if rings.to_send.wake_needed() {
                        if self.hold_bell && tag == net::STREAM_RECORD_DATA {
                            self.bell_owed = true;
                            return Ok(true);
                        }
                        match crate::send(self.channel, &[net::STREAM_READY], &[]) {
                            // Full of messages: the service has some to
                            // read, and will look at the ring.
                            Ok(()) | Err(Error::QueueFull) => {}
                            // The end is in the ring, and the service took
                            // it without the doorbell (it looks at every
                            // ring each time round) and closed the
                            // connection, both sides done, before this
                            // rang (K52: on a busy host, now and then).
                            // That is a clean end unless it said a
                            // failure first.
                            Err(Error::PeerClosed) if tag == net::STREAM_RECORD_END => {
                                while self.failed.is_none() && matches!(self.receive_one(0), Ok(true)) {}
                                return match self.failed {
                                    Some(status) => Err(NetError::Refused(status)),
                                    None => Ok(true),
                                };
                            }
                            Err(Error::PeerClosed) => return Err(self.closed()),
                            Err(error) => return Err(NetError::Unreachable(error)),
                        }
                    }
                    return Ok(true);
                }
                Err(ring::Error::Full) if !wait => return Ok(false),
                Err(ring::Error::Full) => {
                    // The service told of what fills the ring, or it
                    // would never make room.
                    self.ring_owed()?;
                    let Some(rings) = self.rings.as_mut() else { return Err(NetError::Refused(net::RESET)) };
                    // Woken by the service's doorbell for room - or by
                    // any message, after which the ring is tried again.
                    if rings.to_send.wait_room() && self.receive_one(u64::MAX).is_err() {
                        return Err(self.closed());
                    }
                }
                // Too long cannot be (pieces are at most a record); the
                // service moved its position where it cannot be.
                Err(_) => {
                    self.failed.get_or_insert(net::RESET);
                    self.rings = None;
                    self.grown = None;
                    // (No ring for a doorbell to be about.)
                    self.bell_owed = false;
                }
            }
        }
    }

    /// Writes all of `data`. That it returned says the bytes are on
    /// their way - not that they arrived: a failure of the connection
    /// shows at a later write, or at a read.
    pub fn write(&mut self, data: &[u8]) -> Result<(), NetError> {
        self.write_counted(data).map_err(|(_, error)| error)
    }

    /// `write`, saying how many bytes were handed to the service before a
    /// failure, if it ended early: the pieces taken whole before it
    /// (k264-3). C's blocking send that met a reset part way returns
    /// that count, as Linux's does; the next one says the reset (the
    /// failure is kept). It said EPIPE, as if nothing had gone. As for
    /// `write`, handed over is not arrived.
    pub fn write_counted(&mut self, data: &[u8]) -> Result<(), (usize, NetError)> {
        self.write_pieces(data, true).1
    }

    /// No more will be written: the other side reads to the end and
    /// is told it is the end. Reading goes on.
    pub fn shutdown(&mut self) -> Result<(), NetError> {
        self.send(net::STREAM_RECORD_END, &[], true).map(|_| ())
    }
}

impl Drop for TcpStream {
    fn drop(&mut self) {
        // The channel first: the service, seeing it closed, sends what
        // the ring still holds, then lets the memory go.
        let _ = crate::close(self.channel);
    }
}

/// What `keep_interface` did (net-keep-1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
    /// The card's MAC.
    pub mac: [u8; 6],
    /// Set by hand, with so many routes: its line written; None: DHCP's,
    /// its line taken away (or it had none).
    pub routes: Option<usize>,
    /// It had a line before.
    pub had: bool,
    /// Routes moved to its line from other cards' (set live on this one
    /// since): the route and whose line it left.
    pub moved: alloc::vec::Vec<(::net::kept::Route, [u8; 6])>,
    /// `/etc/network` was damaged - its line and why: the last good copy
    /// was changed instead, and written back as both.
    pub damaged: Option<alloc::string::String>,
}

/// Why `keep_interface` kept nothing: said after "not kept: ".
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotKept {
    /// The network service could not be asked, or has no such
    /// interface, or has not read `/etc/network` yet.
    Net(alloc::string::String),
    /// A trial runs on the interface: confirmed or undone first.
    OnTrial,
    /// The Wi-Fi station: one address for every network it joins.
    Wifi,
    /// The WireGuard tunnel: its address is its configuration's
    /// (mak-hand-1, where net-keep-1 met wireguard-1).
    Tunnel,
    /// What would be kept is no setting a machine can start with.
    Refused(::net::kept::Refusal),
    /// `/etc/network` and its last good copy are both damaged.
    Damaged(alloc::string::String),
    /// No files for this program, or `/etc` cannot be written.
    Files(alloc::string::String),
    /// The interface's card changed while it was being read, or another
    /// program changed the file while it was written: keep again.
    Changed(&'static str),
}

impl NotKept {
    pub fn describe(&self) -> alloc::string::String {
        use ::net::kept::{FILE, FILE_GOOD};
        use alloc::string::String;
        match self {
            NotKept::Net(why) => alloc::format!("the network service: {why}"),
            NotKept::OnTrial => String::from("a change is on trial there: keep it or go back first"),
            NotKept::Wifi => String::from("a Wi-Fi interface's address is not kept: one address would be taken on every network it joins"),
            NotKept::Tunnel => String::from("a WireGuard tunnel's address is not kept here: it is its configuration's (wg import)"),
            NotKept::Refused(why) => why.describe(),
            NotKept::Damaged(why) => alloc::format!("{why}; to start again: rm {FILE} {FILE_GOOD}"),
            NotKept::Files(why) => alloc::format!("{FILE} cannot be written: {why}"),
            NotKept::Changed(why) => alloc::format!("{why}: keep it again"),
        }
    }
}

/// One of /etc/network's copies read by a writer: None if absent.
fn kept_read(files: &crate::files::Files, name: &str) -> Result<Option<Result<::net::kept::Kept, (usize, &'static str)>>, NotKept> {
    use crate::files::{FileError, Status};
    let mut text = alloc::vec::Vec::new();
    let mut long = false;
    match files.read(name, |piece| {
        if text.len() + piece.len() <= ::net::kept::FILE_MOST {
            text.extend_from_slice(piece);
        } else {
            long = true;
        }
    }) {
        Ok(_) if long => Ok(Some(Err((1, "longer than 8 KiB")))),
        Ok(_) => Ok(Some(core::str::from_utf8(&text).map_err(|_| (1, "not text")).and_then(::net::kept::parse))),
        Err(FileError::Refused(Status::NotFound)) => Ok(None),
        Err(error) => Err(NotKept::Files(alloc::string::String::from(error.describe()))),
    }
}

/// `/etc/network` as a writer finds it: the file; if it is damaged, its
/// last good copy (and what was wrong, to say); absent, nothing kept.
/// Both damaged: refused - the other cards' lines are never dropped
/// without a word.
fn kept_now(files: &crate::files::Files) -> Result<(::net::kept::Kept, Option<alloc::string::String>), NotKept> {
    use ::net::kept::{FILE, FILE_GOOD};
    match kept_read(files, FILE)? {
        None => Ok((::net::kept::Kept::default(), None)),
        Some(Ok(kept)) => Ok((kept, None)),
        Some(Err((line, why))) => {
            let damaged = alloc::format!("{FILE}, line {line}: {why}");
            match kept_read(files, FILE_GOOD)? {
                Some(Ok(kept)) => Ok((kept, Some(damaged))),
                _ => Err(NotKept::Damaged(alloc::format!("{damaged}, and {FILE_GOOD} does not read either"))),
            }
        }
    }
}

/// Interface `on`'s setting as the network service has it now, kept in
/// `/etc/network` (net-keep-1, docs/design/net-keep.md): set by hand -
/// its address, prefix, router, name server and the routes set out of
/// it - as its card's line; DHCP's, the card's line taken away. `net`
/// must be "net.admin" (KeepReady is its); `files` must write `/etc`.
///
/// Refused, nothing written: before the service has read the file (it
/// would not yet have the file's setting); while a trial runs on the
/// interface (a setting that may yet be undone); for the Wi-Fi station;
/// when the line is no setting a machine can have, or what would be
/// written would not read (`Kept::keep_card`); when the card changed
/// while it was read. Written as netfilter writes /etc/firewall - the
/// last good copy first, each by /etc/network.new and a rename - then
/// read back: the card's line must be what was written.
pub fn keep_interface(net: &Net, files: &crate::files::Files, on: u8) -> Result<Kept, NotKept> {
    use ::net::kept::{Entry, Route, FILE, FILE_GOOD, FILE_NEW};
    let asked = |error: NetError| NotKept::Net(alloc::string::String::from(error.describe()));
    // Read, or not yet: asked twice, as the first ask tries the file once
    // more itself.
    match net.keep_ready().or_else(|error| if matches!(error, NetError::Refused(net::TIMED_OUT)) { net.keep_ready() } else { Err(error) }) {
        Ok(()) => {}
        Err(NetError::Refused(net::TIMED_OUT)) => return Err(NotKept::Net(alloc::string::String::from("it has not read /etc/network yet (try again in a moment)"))),
        Err(NetError::Refused(net::UNREACHABLE)) => return Err(NotKept::Net(alloc::string::String::from("it gave up reading /etc/network (the file service did not answer): start the network service again"))),
        Err(error) => return Err(NotKept::Net(alloc::string::String::from(address_refusal(error)))),
    }
    let interfaces = net.interfaces().map_err(asked)?;
    let addressing = net.addressing().map_err(asked)?;
    let (Some(card), Some(how)) = (interfaces.get(usize::from(on)), addressing.get(usize::from(on))) else {
        return Err(NotKept::Net(alloc::format!("it has no interface {on}")));
    };
    if how.trial_left > 0 {
        return Err(NotKept::OnTrial);
    }
    if how.card == net::CARD_WIFI {
        return Err(NotKept::Wifi);
    }
    if how.card == net::CARD_TUNNEL {
        return Err(NotKept::Tunnel);
    }
    let mac = card.mac;
    let entry = if how.mode == net::ADDRESSING_MANUAL {
        let routes = net.routes().map_err(asked)?;
        let routes = routes
            .iter()
            .filter(|line| line.interface == on && line.kind == net::ROUTE_SET && line.origin == net::ORIGIN_ADMIN)
            .map(|line| Route { network: Ipv4(line.network), prefix: line.prefix, via: Ipv4(line.via) })
            .collect();
        let manual = ::net::addressing::Manual { address: Ipv4(card.address), prefix: card.prefix, router: Ipv4(card.gateway), name_server: Ipv4(how.name_server) };
        Some(Entry { mac, manual, routes })
    } else {
        None
    };
    // The same card still (a card that comes and goes replaced between
    // the asks would mix two: the design's first review, N4).
    if net.interfaces().map_err(asked)?.get(usize::from(on)).map(|again| again.mac) != Some(mac) {
        return Err(NotKept::Changed("the interface's card changed while it was read"));
    }
    let (mut kept, damaged) = kept_now(files)?;
    let routes = entry.as_ref().map(|entry| entry.routes.len());
    let line = entry.as_ref().map(Entry::line);
    let change = kept.keep_card(mac, entry).map_err(NotKept::Refused)?;
    let done = Kept { mac, routes, had: change.had, moved: change.moved, damaged };
    // DHCP's with no line, the file as it was: nothing to write.
    if !done.had && done.routes.is_none() && done.damaged.is_none() {
        return Ok(done);
    }
    let text = kept.text();
    // A name of this writer's own for the copy being written (the code
    // review, should-fix 5): two programs keeping at once never rename
    // each other's half-written copy. (The read-back below narrows the
    // race between two such writers, it does not close it: the design's
    // "Not in this step".)
    let new = alloc::format!("{FILE_NEW}.{}", crate::process_id());
    let write = |name: &str| -> Result<(), NotKept> {
        let failed = |error: crate::files::FileError| NotKept::Files(alloc::string::String::from(error.describe()));
        files.write(&new, text.as_bytes()).map_err(failed)?;
        files.rename(&new, name).map_err(|error| {
            // (Not left behind in /etc: the second code review.)
            let _ = files.remove(&new);
            failed(error)
        })
    };
    // The good one first: while the file is being replaced, whichever the
    // service finds is one a writer wrote whole.
    write(FILE_GOOD)?;
    write(FILE)?;
    // Read back (the design's first review, N1): two programs keeping two
    // cards at once would lose one's line without a word.
    let back = match kept_read(files, FILE)? {
        Some(Ok(back)) => back,
        _ => return Err(NotKept::Changed("another program changed /etc/network meanwhile")),
    };
    if back.find(mac).map(Entry::line) != line {
        return Err(NotKept::Changed("another program changed /etc/network meanwhile"));
    }
    Ok(done)
}
