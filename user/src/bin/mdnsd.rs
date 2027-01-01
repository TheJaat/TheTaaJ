//! mdnsd (mdns-1, docs/design/mdns.md): Multicast DNS and DNS-SD for
//! the machine - RFC 6762 and 6763. A querier always: programs ask it
//! for `.local` names' addresses (the resolver does, for every program),
//! for the services of a type on the link, and for one service's host
//! and port. A responder only when `mdns.announce=yes` (off by default:
//! a machine says nothing of itself on a network until told to): then it
//! probes for `mdns.name` (default `taaj`) and the services published on
//! "mdns.publish", announces them, answers for them, renames on a
//! conflict, and says goodbye when turned off.
//!
//! Every rule of the RFCs - what is sent, when, what is kept - is the
//! `mdns` crate's (`mdns::engine`), host-tested and fuzzed. This program
//! moves bytes: from net's mDNS socket ("net.mdns", abi::net::MDNS_BIND)
//! into the engine and out again, and answers the programs.
//!
//! What it holds (mdnsd.service): the names channel; "net.mdns" (port
//! 5353 and the groups, nothing else of net.admin's), "settings" to read
//! its two settings; it serves "mdns" and "mdns.publish". No files, no
//! other service.
//!
//! Startup handles: 0, its names; 1, "mdns"'s requests; 2,
//! "mdns.publish"'s.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use mdns::client::{self as shared, list_encode};
use mdns::engine::{Ask, Dest, Engine, Family, Interface, Packet, GROUP4, GROUP6};
use mdns::name::Name;
use protocols::mdns as protocol;
use taaj::net::{Ipv6, Net};
use taaj::services::Services;
use taaj::settings::{Event, Watched};
use taaj::{println, Error, Handle};

taaj::program!(main);

const ANNOUNCE: &str = "mdns.announce";
const HOST: &str = "mdns.name";
const HOST_DEFAULT: &str = "taaj";
/// How often net is asked for the interfaces' addresses (a lease, a
/// router's prefix, a card plugged in).
const INTERFACES_EVERY_MS: u64 = 2000;
/// How often the socket is asked for again after net went.
const BIND_AGAIN_MS: u64 = 1000;
/// Publish's own wait for its probes: past it, answered with the name
/// as it stands.
const PUBLISH_WAIT_MS: u64 = 4000;
const PUBLISHED_MAX: usize = mdns::engine::SERVICES_MAX;

fn now_ms() -> u64 {
    taaj::ticks() * 1000 / abi::TICKS_PER_SECOND
}

/// Milliseconds as ticks, at least one.
fn ticks_of(ms: u64) -> u64 {
    (ms.saturating_mul(abi::TICKS_PER_SECOND)).div_ceil(1000).max(1)
}

/// A program's question, waiting for the link.
struct Waiting {
    answer: Handle,
    /// The engine's question (forgotten when answered).
    id: u32,
    until: u64,
    what: What,
}

enum What {
    Resolve(Name, Family),
    Browse(Name),
    Lookup(Name),
}

/// A service published, while its program keeps `keep` open.
struct Published {
    id: u32,
    keep: Handle,
    /// Publish's answer, until the service is probed (or its wait ends).
    answer: Option<(Handle, u64)>,
}

struct Mdnsd {
    engine: Engine,
    net: Net,
    socket: Option<Handle>,
    bind_at: u64,
    interfaces_at: u64,
    waiting: Vec<Waiting>,
    published: Vec<Published>,
    /// What the settings say: announcing on, and the name.
    announce: bool,
    host: String,
    /// Said once each: the socket refused, the name refused.
    said_refused: bool,
    /// The host name last said claimed: a rename (`taaj-2`) is told in
    /// the log, so the user learns the name the link knows.
    host_said: Option<Name>,
}

fn main() -> i64 {
    let (Some(names), Some(requests), Some(publish)) = (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2)) else {
        println!("[mdnsd] started without its channels");
        return 1;
    };
    let services = Services::new(names);
    let net = match services.lookup("net.mdns") {
        Ok(handle) => Net::new(handle),
        Err(why) => {
            println!("[mdnsd] no net.mdns ({}): no Multicast DNS", why.describe());
            return 1;
        }
    };
    // Settings may be missing (a recovery start): then announcing stays
    // off, and the querier works.
    let settings = services.lookup("settings").ok();
    let mut announce_watch = settings.map(|s| Watched::start(s, ANNOUNCE, ANNOUNCE));
    let mut host_watch = settings.map(|s| Watched::start(s, HOST, HOST));
    let mut seed = [0u8; 8];
    let _ = taaj::random(&mut seed);
    let mut mdnsd = Mdnsd {
        engine: Engine::new(u64::from_le_bytes(seed)),
        net,
        socket: None,
        bind_at: 0,
        interfaces_at: 0,
        waiting: Vec::new(),
        published: Vec::new(),
        announce: false,
        host: String::from(HOST_DEFAULT),
        said_refused: false,
        host_said: None,
    };
    println!("[mdnsd] started: a querier; announcing is off until mdns.announce=yes");
    loop {
        let now = now_ms();
        mdnsd.keep_up(now);
        let out = mdnsd.engine.poll(now);
        mdnsd.send(&out);
        mdnsd.answer_due(now);

        // What to wait on: the socket, the two request channels, the
        // settings' channels, each published service's keep.
        let mut waits: Vec<Handle> = Vec::new();
        if let Some(socket) = mdnsd.socket {
            waits.push(socket);
        }
        waits.push(requests);
        waits.push(publish);
        if let Some(watch) = &announce_watch {
            waits.extend(watch.waits());
        }
        let host_at = waits.len();
        if let Some(watch) = &host_watch {
            waits.extend(watch.waits());
        }
        let keeps_at = waits.len();
        waits.extend(mdnsd.published.iter().map(|p| p.keep));

        let mut due = mdnsd.next_due();
        for watch in [&announce_watch, &host_watch].into_iter().flatten() {
            if let Some(at) = watch.retry_at() {
                due = due.min(at * 1000 / abi::TICKS_PER_SECOND);
            }
        }
        let deadline = taaj::ticks() + ticks_of(due.saturating_sub(now_ms()));
        let Ok(ready) = taaj::object_wait_until(&waits, deadline) else {
            taaj::sleep(1);
            continue;
        };
        let Some(index) = ready else { continue };
        let handle = waits[index];
        let now = now_ms();
        if Some(handle) == mdnsd.socket {
            mdnsd.receive(now);
        } else if handle == requests {
            mdnsd.request(requests, false, now);
        } else if handle == publish {
            mdnsd.request(publish, true, now);
        } else if index < host_at {
            if let Some(watch) = announce_watch.as_mut() {
                if let Some(value) = setting(watch.event(handle)) {
                    mdnsd.announce = value.as_deref() == Some("yes");
                    mdnsd.apply_host(now);
                }
            }
        } else if index < keeps_at {
            if let Some(watch) = host_watch.as_mut() {
                if let Some(value) = setting(watch.event(handle)) {
                    mdnsd.host = value.unwrap_or_else(|| String::from(HOST_DEFAULT));
                    mdnsd.apply_host(now);
                }
            }
        } else {
            mdnsd.keep_closed(handle, now);
        }
        for watch in [announce_watch.as_mut(), host_watch.as_mut()].into_iter().flatten() {
            watch.retry(taaj::ticks());
        }
    }
}

/// A setting's event as its value: Some(None) if it is gone (the
/// default then); None if the event says nothing.
fn setting(event: Event) -> Option<Option<String>> {
    match event {
        Event::Value(value) => Some(value),
        Event::Changed(change) => Some(change.split_once('=').map(|(_, value)| String::from(value)).filter(|value| !value.is_empty())),
        Event::Gone | Event::Nothing => None,
    }
}

impl Mdnsd {
    /// The socket (again, after net went), and the interfaces as net
    /// has them now.
    fn keep_up(&mut self, now: u64) {
        if self.socket.is_none() && now >= self.bind_at {
            match self.net.mdns_bind() {
                Ok(socket) => {
                    println!("[mdnsd] the mDNS socket is bound: port 5353, 224.0.0.251 and ff02::fb");
                    self.socket = Some(socket);
                    self.said_refused = false;
                    self.interfaces_at = now;
                }
                Err(why) => {
                    if !self.said_refused {
                        println!("[mdnsd] net did not give the mDNS socket ({}): asking again each second", why.describe());
                        self.said_refused = true;
                    }
                    self.bind_at = now + BIND_AGAIN_MS;
                }
            }
        }
        if self.socket.is_some() && now >= self.interfaces_at {
            self.interfaces_at = now + INTERFACES_EVERY_MS;
            let interfaces = self.interfaces();
            let out = self.engine.set_interfaces(interfaces, now);
            self.send(&out);
        }
    }

    /// Each interface with an address, and its IPv6 link-local one once
    /// checked (Info6 lists every interface's; each is matched to its
    /// card by the card's address, RFC 4291's EUI-64).
    fn interfaces(&self) -> Vec<Interface> {
        let Ok(cards) = self.net.interfaces() else { return self.engine.interfaces().to_vec() };
        let six = self.net.info6().ok();
        cards
            .iter()
            .enumerate()
            .filter(|(_, card)| card.up)
            .map(|(index, card)| {
                let v4 = (card.address != [0; 4]).then_some((card.address, card.prefix));
                let link_local = Ipv6::link_local(card.mac).0;
                let v6 = six.as_ref().and_then(|info| {
                    info.addresses[..info.count.min(abi::net::INFO6_ADDRESSES_MAX)]
                        .iter()
                        .find(|(address, _, state)| *address == link_local && *state == abi::net::ADDRESS_PREFERRED)
                        .map(|(address, _, _)| *address)
                });
                Interface { index: index as u8, v4, v6 }
            })
            .filter(|interface| interface.v4.is_some() || interface.v6.is_some())
            .collect()
    }

    /// The host name announced, as the settings say now.
    fn apply_host(&mut self, now: u64) {
        let label = self.announce.then_some(self.host.as_str());
        if self.announce && !mdns::wire::is_host_label(&self.host) {
            println!("[mdnsd] mdns.name \"{}\" is not a host name (letters, digits and hyphens): announcing stays off", shared::escape(self.host.as_bytes()));
        }
        let was = self.engine.announcing();
        let out = self.engine.set_host(label, now);
        self.send(&out);
        match (was, self.engine.announcing()) {
            (false, true) => println!("[mdnsd] announcing on: probing for {}.local", self.host),
            (true, false) => println!("[mdnsd] announcing off: goodbyes said"),
            _ => {}
        }
        // Held services are answered now they may be probed; those
        // published while on, when they are again.
    }

    fn next_due(&self) -> u64 {
        let mut due = self.engine.next_wake().unwrap_or(u64::MAX);
        due = due.min(self.interfaces_at.max(now_ms() + 1));
        if self.socket.is_none() {
            due = due.min(self.bind_at);
        }
        for waiting in &self.waiting {
            due = due.min(waiting.until);
        }
        for published in &self.published {
            if let Some((_, until)) = published.answer {
                due = due.min(until);
            }
        }
        due.min(now_ms() + 60_000)
    }

    /// The engine's packets, onto the socket.
    fn send(&mut self, packets: &[Packet]) {
        let Some(socket) = self.socket else { return };
        let mut message = [0u8; abi::net::MDNS_HEADER + mdns::wire::PACKET_MAX];
        for packet in packets {
            let (address, port) = match packet.dest {
                Dest::Group4 => (GROUP4, mdns::engine::PORT),
                Dest::Group6 => (GROUP6, mdns::engine::PORT),
                Dest::To(address, port) => (address, port),
            };
            // The group flag says the same as the address (net checks).
            let group = matches!(packet.dest, Dest::Group4 | Dest::Group6);
            let datagram = abi::net::MdnsDatagram { interface: packet.on, group, hops: 0, address, port, data: &packet.bytes };
            let Some(length) = abi::net::mdns_datagram_encode(&mut message, &datagram) else { continue };
            match taaj::send(socket, &message[..length], &[]) {
                Ok(()) | Err(Error::QueueFull) => {}
                Err(_) => return self.lost_socket(),
            }
        }
    }

    /// Net went (restarted, or stopped): what waits is answered NO_SUCH,
    /// the interfaces forgotten (so probing starts again once bound).
    fn lost_socket(&mut self) {
        if let Some(socket) = self.socket.take() {
            let _ = taaj::close(socket);
            println!("[mdnsd] net closed the mDNS socket: asking for it again");
        }
        let now = now_ms();
        self.bind_at = now;
        let _ = self.engine.set_interfaces(Vec::new(), now);
        for waiting in core::mem::take(&mut self.waiting) {
            self.engine.forget(waiting.id, now);
            refuse(waiting.answer, shared::NO_SUCH);
        }
    }

    /// Everything waiting on the socket.
    fn receive(&mut self, now: u64) {
        let Some(socket) = self.socket else { return };
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        for _ in 0..64 {
            if !matches!(taaj::poll(&[socket]), Ok(Some(_))) {
                return;
            }
            match taaj::receive(socket, &mut message, &mut []) {
                Ok((length, _)) => {
                    let Some(datagram) = abi::net::mdns_datagram_decode(&message[..length]) else { continue };
                    let out = self.engine.receive(datagram.interface, datagram.address, datagram.port, datagram.group, datagram.hops, datagram.data, now);
                    self.send(&out);
                }
                Err(_) => return self.lost_socket(),
            }
        }
    }

    /// One request, from "mdns" or (`publish`) "mdns.publish".
    fn request(&mut self, channel: Handle, publish: bool, now: u64) {
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let Ok((length, count)) = taaj::receive(channel, &mut message, &mut handles) else {
            // Nobody holds the other end: it cannot come back. Waited
            // on no more would need the loop to know; a short sleep keeps
            // a closed channel from spinning.
            taaj::sleep(ticks_of(1000));
            return;
        };
        let request = &message[..length];
        let handles = &handles[..count];
        let Some(&answer) = handles.first() else { return };
        for &extra in handles.iter().skip(2) {
            let _ = taaj::close(extra);
        }
        let extra = handles.get(1).copied();
        let close_extra = || {
            if let Some(extra) = extra {
                let _ = taaj::close(extra);
            }
        };
        let wait = |wait_ms: u16| now + u64::from(wait_ms.min(shared::WAIT_MAX_MS));
        if protocol::Version::decode(request).is_some() {
            // Its version, as every service answers (review 1, finding 23).
            close_extra();
            let mut out = [0u8; 3];
            out[1..].copy_from_slice(&protocol::VERSION.to_le_bytes());
            let _ = taaj::send(answer, &out, &[]);
            let _ = taaj::close(answer);
        } else if let Some(resolve) = protocol::Resolve::decode(request) {
            close_extra();
            let family = match resolve.family {
                shared::FAMILY_V4 => Family::V4,
                shared::FAMILY_V6 => Family::V6,
                _ => Family::Both,
            };
            match Name::parse(resolve.name).filter(Name::is_local) {
                Some(name) => self.ask(answer, Ask::Addresses(name.clone(), family), What::Resolve(name, family), wait(resolve.wait_ms), now),
                None => refuse(answer, shared::BAD_REQUEST),
            }
        } else if let Some(browse) = protocol::Browse::decode(request) {
            close_extra();
            match Name::parse(browse.kind).filter(Name::is_local) {
                Some(kind) => self.ask(answer, Ask::Browse(kind.clone()), What::Browse(kind), wait(browse.wait_ms), now),
                None => refuse(answer, shared::BAD_REQUEST),
            }
        } else if let Some(lookup) = protocol::Lookup::decode(request) {
            close_extra();
            let instance = Name::parse(lookup.kind).filter(Name::is_local).and_then(|kind| Name::instance(lookup.instance, &kind));
            match instance {
                Some(instance) => self.ask(answer, Ask::Service(instance.clone()), What::Lookup(instance), wait(lookup.wait_ms), now),
                None => refuse(answer, shared::BAD_REQUEST),
            }
        } else if protocol::Status::decode(request).is_some() {
            close_extra();
            let text = self.status(now);
            reply_text(answer, shared::OK, &text);
        } else if let Some(request) = protocol::Publish::decode(request) {
            let Some(keep) = extra else { return refuse(answer, shared::BAD_REQUEST) };
            if !publish {
                let _ = taaj::close(keep);
                return refuse(answer, shared::NOT_ALLOWED);
            }
            self.publish(answer, keep, &request, now);
        } else {
            close_extra();
            refuse(answer, shared::BAD_REQUEST);
        }
    }

    fn ask(&mut self, answer: Handle, ask: Ask, what: What, until: u64, now: u64) {
        if self.waiting.len() >= shared::WAITING_MAX {
            return refuse(answer, shared::NO_ROOM);
        }
        match self.engine.ask(ask, now) {
            Some(id) => {
                self.waiting.push(Waiting { answer, id, until, what });
                // What the cache knows may answer it at once.
                self.answer_due(now);
            }
            None => refuse(answer, shared::NO_ROOM),
        }
    }

    fn publish(&mut self, answer: Handle, keep: Handle, request: &protocol::Publish, now: u64) {
        let refused = |status| {
            let _ = taaj::close(keep);
            refuse(answer, status);
        };
        if self.published.len() >= PUBLISHED_MAX {
            return refused(shared::NO_ROOM);
        }
        let Some(txt) = shared::list_decode(request.txt) else { return refused(shared::BAD_REQUEST) };
        let txt: Vec<Vec<u8>> = txt.into_iter().map(<[u8]>::to_vec).collect();
        let Some(kind) = Name::parse(request.kind).filter(Name::is_local) else { return refused(shared::BAD_REQUEST) };
        let Some(id) = self.engine.publish(request.instance, &kind, request.port, txt, now) else { return refused(shared::BAD_REQUEST) };
        println!("[mdnsd] published: \"{}\" ({}, port {})", shared::escape(request.instance.as_bytes()), kind, request.port);
        let mut published = Published { id, keep, answer: Some((answer, now + PUBLISH_WAIT_MS)) };
        if !self.engine.announcing() {
            reply_published(answer, shared::HELD, request.instance);
            published.answer = None;
        }
        self.published.push(published);
    }

    /// A published service's program let go of it: goodbyes.
    fn keep_closed(&mut self, handle: Handle, now: u64) {
        let Some(at) = self.published.iter().position(|p| p.keep == handle) else { return };
        // A message on it is not one the protocol has: it is its closing
        // that matters.
        let mut message = [0u8; 16];
        if taaj::receive(handle, &mut message, &mut []).is_ok() {
            return;
        }
        let published = self.published.remove(at);
        let _ = taaj::close(published.keep);
        if let Some((answer, _)) = published.answer {
            refuse(answer, shared::NO_SUCH);
        }
        let out = self.engine.unpublish(published.id, now);
        self.send(&out);
    }

    /// Every question whose answer is in, or whose time is up; every
    /// publish whose probes are done.
    fn answer_due(&mut self, now: u64) {
        let mut at = 0;
        while at < self.waiting.len() {
            let waiting = &self.waiting[at];
            let over = now >= waiting.until;
            let done = match &waiting.what {
                What::Resolve(name, family) => {
                    let found = self.engine.addresses(name, *family, now);
                    if !found.is_empty() {
                        let bytes: Vec<u8> = found.iter().take(abi::MESSAGE_MAX as usize / 16 - 1).flatten().copied().collect();
                        reply(waiting.answer, &protocol::Addresses { status: shared::OK, addresses: &bytes });
                        true
                    } else if over {
                        refuse(waiting.answer, shared::NO_SUCH);
                        true
                    } else {
                        false
                    }
                }
                What::Browse(kind) if over => {
                    let labels: Vec<Vec<u8>> = self.engine.instances(kind, now).iter().filter_map(|name| name.labels().first().cloned()).collect();
                    let mut bytes = list_encode(&labels).unwrap_or_default();
                    // A full answer says what fits.
                    bytes.truncate(fit_list(&bytes, abi::MESSAGE_MAX as usize - 16));
                    reply(waiting.answer, &protocol::Instances { status: shared::OK, instances: &bytes });
                    true
                }
                What::Browse(_) => false,
                What::Lookup(instance) => match self.engine.service(instance, now) {
                    Some(found) if !found.addresses.is_empty() || over => {
                        let host = format!("{}", found.host);
                        let addresses: Vec<u8> = found.addresses.iter().take(15).flatten().copied().collect();
                        let txt = list_encode(&found.txt).unwrap_or_default();
                        let host = if host.len() > 255 { String::new() } else { host };
                        reply(waiting.answer, &protocol::Service { status: shared::OK, port: found.port, host: &host, addresses: &addresses, txt: &txt });
                        true
                    }
                    None if over => {
                        refuse(waiting.answer, shared::NO_SUCH);
                        true
                    }
                    _ => false,
                },
            };
            if done {
                // (Its answer sent, and its channel closed.)
                let waiting = self.waiting.remove(at);
                self.engine.forget(waiting.id, now);
            } else {
                at += 1;
            }
        }
        for published in &mut self.published {
            let Some((answer, until)) = published.answer else { continue };
            let Some((name, owned)) = self.engine.service_name(published.id) else { continue };
            if owned || now >= until || !self.engine.announcing() {
                let status = if self.engine.announcing() { shared::OK } else { shared::HELD };
                reply_published(answer, status, &name);
                published.answer = None;
                if owned {
                    println!("[mdnsd] announced: \"{}\"", shared::escape(name.as_bytes()));
                }
            }
        }
        if let Some((name, true)) = self.engine.host_name() {
            if self.host_said.as_ref() != Some(&name) {
                println!("[mdnsd] this machine is {name} on the link");
                self.host_said = Some(name);
            }
        }
    }

    /// Status's lines.
    fn status(&self, now: u64) -> String {
        let mut text = String::new();
        match self.engine.host_name() {
            Some((name, true)) => text.push_str(&format!("announcing: on, as {name}\n")),
            Some((name, false)) => text.push_str(&format!("announcing: on, probing for {name}\n")),
            None if self.announce => text.push_str(&format!("announcing: off (mdns.name \"{}\" is not a host name)\n", shared::escape(self.host.as_bytes()))),
            None => text.push_str("announcing: off (mdns.announce=yes turns it on)\n"),
        }
        text.push_str(if self.socket.is_some() { "socket: bound\n" } else { "socket: not bound (net did not give it)\n" });
        for interface in self.engine.interfaces() {
            text.push_str(&format!("interface {}:", interface.index));
            if let Some((v4, prefix)) = interface.v4 {
                text.push_str(&format!(" {}.{}.{}.{}/{prefix}", v4[0], v4[1], v4[2], v4[3]));
            }
            if let Some(v6) = interface.v6 {
                text.push_str(&format!(" {}", Ipv6(v6)));
            }
            text.push('\n');
        }
        for published in &self.published {
            if let Some((name, owned)) = self.engine.service_name(published.id) {
                text.push_str(&format!("published: \"{}\"{}\n", shared::escape(name.as_bytes()), if owned { "" } else { " (not yet announced)" }));
            }
        }
        let c = &self.engine.counters;
        text.push_str(&format!("cache: {} records ({} put out to keep within bounds)\n", self.engine.cache.len(), self.engine.cache.evicted));
        text.push_str(&format!(
            "received {}, answered {}, sent {}; dropped: malformed {}, not TTL 255 {}, not from the link {}, refused {}, flooded {}, not kept {}; held back {}; conflicts {}\n",
            c.received, c.answered, c.sent, c.malformed, c.not_255, c.not_local, c.refused, c.flooded, c.not_kept, c.held_back, c.conflicts
        ));
        let _ = now;
        text
    }
}

/// The longest prefix of list `bytes` that is whole items and at most
/// `most` bytes.
fn fit_list(bytes: &[u8], most: usize) -> usize {
    let mut at = 0;
    while at < bytes.len() {
        let next = at + 1 + usize::from(bytes[at]);
        if next > most {
            break;
        }
        at = next;
    }
    at
}

trait Reply {
    fn write(&self, out: &mut [u8]) -> Option<usize>;
}

impl Reply for protocol::Addresses<'_> {
    fn write(&self, out: &mut [u8]) -> Option<usize> {
        self.encode(out)
    }
}

impl Reply for protocol::Instances<'_> {
    fn write(&self, out: &mut [u8]) -> Option<usize> {
        self.encode(out)
    }
}

impl Reply for protocol::Service<'_> {
    fn write(&self, out: &mut [u8]) -> Option<usize> {
        self.encode(out)
    }
}

// Each answer is sent and its channel closed: one answer a request.

fn reply(answer: Handle, message: &dyn Reply) {
    let mut out = [0u8; abi::MESSAGE_MAX as usize];
    if let Some(length) = message.write(&mut out) {
        let _ = taaj::send(answer, &out[..length], &[]);
    }
    let _ = taaj::close(answer);
}

fn reply_text(answer: Handle, status: u8, text: &str) {
    let mut out = [0u8; abi::MESSAGE_MAX as usize];
    let text = &text[..floor_boundary(text, out.len() - 1)];
    if let Some(length) = (protocol::Answer { status, text }).encode(&mut out) {
        let _ = taaj::send(answer, &out[..length], &[]);
    }
    let _ = taaj::close(answer);
}

fn reply_published(answer: Handle, status: u8, instance: &str) {
    let mut out = [0u8; 512];
    if let Some(length) = (protocol::Published { status, instance }).encode(&mut out) {
        let _ = taaj::send(answer, &out[..length], &[]);
    }
    let _ = taaj::close(answer);
}

fn refuse(answer: Handle, status: u8) {
    reply_text(answer, status, "");
}

fn floor_boundary(text: &str, most: usize) -> usize {
    let mut at = most.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}
