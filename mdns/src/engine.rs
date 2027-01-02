//! The whole of mDNS for one machine: what comes in (`receive`), what
//! goes out and when (`poll`, `next_wake`), what is asked (`ask`), and
//! what is ours (`set_host`, `publish`) - as bytes and milliseconds, with
//! the randomness given. `mdnsd` moves the bytes; everything decided is
//! decided here, and host-tested.

use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::cache::{Cache, REFRESH_AT};
use crate::name::Name;
use crate::wire::{self, Data, Message, Question, Record, Writer, AA, PACKET_MAX, QR, TC, TYPE_A, TYPE_AAAA, TYPE_ANY, TYPE_NSEC, TYPE_PTR, TYPE_SRV, TYPE_TXT};

/// mDNS's port (RFC 6762 §3).
const LOOPBACK6: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];

pub const PORT: u16 = 5353;
/// The groups, as IPv6 addresses (IPv4's mapped).
pub const GROUP4: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 224, 0, 0, 251];
pub const GROUP6: [u8; 16] = [0xFF, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFB];

/// TTLs of our records (§10): a host's names and SRV, and the others.
pub const TTL_HOST: u32 = 120;
pub const TTL_OTHER: u32 = 4500;
/// A legacy unicast answer's TTL at most (§6.7).
pub const TTL_LEGACY: u32 = 10;

/// Received packets taken in a second, in all and from one source; the
/// sources remembered. Past these, dropped and counted.
pub const IN_PER_SECOND: u32 = 200;
pub const IN_PER_SOURCE: u32 = 50;
pub const SOURCES: usize = 64;
/// Packets sent in a second at most (a bucket that fills at this rate).
pub const OUT_PER_SECOND: u32 = 20;

/// Questions asked at once (interests), services published.
pub const INTERESTS_MAX: usize = 64;
pub const SERVICES_MAX: usize = 16;
/// How long a closed question's names stay wanted by the cache.
pub const RECENT: u64 = 60_000;
/// A browse's longest interval between queries (§5.2: one hour).
const INTERVAL_MAX: u64 = 3_600_000;
/// Fifteen conflicts in ten seconds: five seconds before the next probe
/// (§8.1).
const CONFLICTS_MAX: usize = 15;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Interface {
    /// net's number for it.
    pub index: u8,
    /// Its IPv4 address and prefix, if it has one.
    pub v4: Option<([u8; 4], u8)>,
    /// Its IPv6 link-local address, once checked.
    pub v6: Option<[u8; 16]>,
}

impl Interface {
    /// Whether `address` (IPv4 mapped) is on this interface's link: its
    /// IPv4 network, or IPv6's link-local prefix (§11). Never the
    /// network's own address or its broadcast (review 2, finding 1: an
    /// answer "to" 10.0.2.255 would go to everyone).
    pub fn on_link(&self, address: &[u8; 16]) -> bool {
        match v4_of(address) {
            Some(v4) => self.v4.is_some_and(|(mine, prefix)| {
                let mask = if prefix == 0 { 0 } else { u32::MAX << (32 - u32::from(prefix.min(32))) };
                let host = u32::from_be_bytes(v4) & !mask;
                u32::from_be_bytes(mine) & mask == u32::from_be_bytes(v4) & mask && (prefix >= 31 || (host != 0 && host != !mask))
            }),
            None => self.v6.is_some() && address[0] == 0xFE && address[1] & 0xC0 == 0x80,
        }
    }
}

/// An IPv4-mapped address's four bytes.
pub fn v4_of(address: &[u8; 16]) -> Option<[u8; 4]> {
    (address[..10] == [0; 10] && address[10..12] == [0xFF, 0xFF]).then(|| [address[12], address[13], address[14], address[15]])
}

pub fn mapped(v4: [u8; 4]) -> [u8; 16] {
    let mut out = [0u8; 16];
    out[10] = 0xFF;
    out[11] = 0xFF;
    out[12..].copy_from_slice(&v4);
    out
}

/// Where a packet goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dest {
    Group4,
    Group6,
    /// One machine (a unicast answer): its address (IPv4 mapped), port.
    To([u8; 16], u16),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packet {
    pub on: u8,
    pub dest: Dest,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    V4,
    V6,
    Both,
}

/// What a client asks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// A host's addresses.
    Addresses(Name, Family),
    /// A service type's instances (`_ipp._tcp.local`).
    Browse(Name),
    /// An instance's SRV and TXT, and its host's addresses.
    Service(Name),
}

/// A service instance, looked up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub host: Name,
    pub port: u16,
    pub txt: Vec<Vec<u8>>,
    pub addresses: Vec<[u8; 16]>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    pub received: u64,
    /// Not well formed (wire::parse refused it).
    pub malformed: u64,
    /// mDNS's own traffic (from port 5353) with an IP TTL other than 255
    /// (the brief's check, stricter than §11: counted apart, as the
    /// interop risk it is).
    pub not_255: u64,
    /// From beyond the link: a source not on it where §11 asks, a legacy
    /// query not sent to the group, or an interface we do not know.
    pub not_local: u64,
    /// Records heard and not kept: of no question of ours, or an address
    /// that cannot be a peer's.
    pub not_kept: u64,
    /// A response not from port 5353, or with an opcode or code.
    pub refused: u64,
    /// Past IN_PER_SECOND or IN_PER_SOURCE.
    pub flooded: u64,
    pub sent: u64,
    /// Past OUT_PER_SECOND: not sent.
    pub held_back: u64,
    /// Conflicts on our names (§8.1, §9).
    pub conflicts: u64,
    /// Queries we answered.
    pub answered: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Nothing to say (announcing off, or no address).
    Idle,
    /// Probing starts at this time.
    Wait(u64),
    Probing { sent: u8, next: u64 },
    Announcing { sent: u8, next: u64 },
    Established,
}

impl Phase {
    fn owned(self) -> bool {
        matches!(self, Phase::Announcing { .. } | Phase::Established)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Of {
    Host,
    Service(u32),
}

/// A set of unique records probed and announced together (§8): the
/// host's names, or one service instance's.
#[derive(Clone, Debug)]
struct Unit {
    /// How many renames: 0 is the name as given.
    attempt: u32,
    phase: Phase,
    /// When each recent conflict was.
    conflicts: VecDeque<u64>,
}

#[derive(Clone, Debug)]
struct Service {
    id: u32,
    instance: String,
    /// `_ipp._tcp.local`.
    kind: Name,
    port: u16,
    txt: Vec<Vec<u8>>,
    unit: Unit,
}

#[derive(Clone, Debug)]
struct Interest {
    id: u32,
    ask: Ask,
    /// Continuous (a browse) or one-shot (three queries).
    continuous: bool,
    next: Option<u64>,
    interval: u64,
    sent: u32,
}

/// A multicast answer waiting for its random delay (§6).
#[derive(Clone, Debug)]
struct Pending {
    on: u8,
    at: u64,
    records: Vec<Record>,
}

pub struct Engine {
    pub cache: Cache,
    interfaces: Vec<Interface>,
    /// The host name asked for (`set_host`), if announcing is on.
    host_base: Option<String>,
    host: Unit,
    services: Vec<Service>,
    interests: Vec<Interest>,
    /// Interests closed in the last RECENT ms, and when.
    recent: Vec<(Ask, u64)>,
    next_id: u32,
    pending: Vec<Pending>,
    /// When each of our records was last multicast on an interface:
    /// (interface, name key, type, data), time.
    multicast_at: Vec<((u8, Vec<u8>, u16, Vec<u8>), u64)>,
    /// Questions other machines asked (QM, with our known answers among
    /// theirs), and when: ours is not asked again that second (§7.3).
    heard: Vec<(Vec<u8>, u16, u64)>,
    /// Questions asked in the last second, so none is asked twice (§5.2).
    asked: Vec<(Vec<u8>, u16, u64)>,
    /// Received packets this second: in all, and per source.
    in_window: (u64, u32),
    sources: VecDeque<([u8; 16], u64, u32)>,
    /// The sending bucket: tokens (thousandths of a packet), last fill.
    bucket: (u64, u64),
    rng: u64,
    pub counters: Counters,
}

impl Engine {
    pub fn new(seed: u64) -> Engine {
        Engine {
            cache: Cache::default(),
            interfaces: Vec::new(),
            host_base: None,
            host: Unit { attempt: 0, phase: Phase::Idle, conflicts: VecDeque::new() },
            services: Vec::new(),
            interests: Vec::new(),
            recent: Vec::new(),
            next_id: 1,
            pending: Vec::new(),
            multicast_at: Vec::new(),
            heard: Vec::new(),
            asked: Vec::new(),
            in_window: (0, 0),
            sources: VecDeque::new(),
            bucket: (u64::from(OUT_PER_SECOND) * 1000, 0),
            rng: seed | 1,
            counters: Counters::default(),
        }
    }

    fn random(&mut self, below: u64) -> u64 {
        // xorshift64*: enough to spread timers; nothing here is a secret.
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D) % below.max(1)
    }

    // ----- what is ours ---------------------------------------------------

    /// The interfaces as they are now. A host whose addresses changed
    /// probes again (§8.4); records of an address gone are said goodbye.
    pub fn set_interfaces(&mut self, interfaces: Vec<Interface>, now: u64) -> Vec<Packet> {
        if interfaces == self.interfaces {
            return Vec::new();
        }
        let mut out = Vec::new();
        // Goodbyes for what each interface had and has no longer.
        for old in self.interfaces.clone() {
            let new = interfaces.iter().find(|i| i.index == old.index).copied();
            if self.host.phase.owned() && new != Some(old) {
                let gone: Vec<Record> = self.host_records(&old).into_iter().filter(|r| new.is_none_or(|new| !self.host_records(&new).iter().any(|n| n.same(r)))).collect();
                self.goodbye(&old, gone, now, &mut out);
                // An interface gone: its services' records too.
                if new.is_none() {
                    let mut gone = Vec::new();
                    for service in self.services.iter().filter(|s| s.unit.phase.owned()) {
                        gone.extend(self.service_records(service, &old));
                    }
                    self.goodbye(&old, gone, now, &mut out);
                }
            }
        }
        self.interfaces = interfaces;
        if self.host_base.is_some() {
            self.start(Of::Host, now);
            // Every service probes again once the host's name is ours
            // again (§8.4; review 1, finding 12): until then its SRV
            // names a host not yet claimed.
            for service in &mut self.services {
                service.unit.phase = Phase::Idle;
            }
        }
        out
    }

    pub fn interfaces(&self) -> &[Interface] {
        &self.interfaces
    }

    /// Announcing on with the host name `label` (`taaj`), or off (None):
    /// then every record of ours is said goodbye.
    pub fn set_host(&mut self, label: Option<&str>, now: u64) -> Vec<Packet> {
        let mut out = Vec::new();
        let label = label.filter(|label| wire::is_host_label(label)).map(String::from);
        if label == self.host_base {
            return out;
        }
        self.withdraw_all(now, &mut out);
        self.host_base = label;
        self.host.attempt = 0;
        self.host.conflicts.clear();
        self.host.phase = Phase::Idle;
        if self.host_base.is_some() {
            self.start(Of::Host, now);
        }
        out
    }

    /// Whether announcing is on.
    pub fn announcing(&self) -> bool {
        self.host_base.is_some()
    }

    /// Our host name now (after any rename), and whether it is ours yet
    /// (probed).
    pub fn host_name(&self) -> Option<(Name, bool)> {
        let name = self.host_label()?;
        Some((Name::from_labels(alloc::vec![name.into_bytes(), b"local".to_vec()])?, self.host.phase.owned()))
    }

    fn host_label(&self) -> Option<String> {
        let base = self.host_base.as_ref()?;
        if self.host.attempt == 0 {
            return Some(base.clone());
        }
        // Cut so the label stays within 63 bytes (review 1, finding 13);
        // a host label is ASCII (is_host_label).
        let suffix = format!("-{}", self.host.attempt + 1);
        let keep = base.len().min(crate::name::LABEL_MAX - suffix.len());
        Some(format!("{}{suffix}", base[..keep].trim_end_matches('-')))
    }

    /// A service published: `instance` of `kind` (`_ipp._tcp.local`) on
    /// `port`, with its TXT strings. Its id, or None if there are
    /// SERVICES_MAX already or the names do not make one.
    pub fn publish(&mut self, instance: &str, kind: &Name, port: u16, txt: Vec<Vec<u8>>, now: u64) -> Option<u32> {
        if self.services.len() >= SERVICES_MAX || instance.is_empty() || !kind.is_local() || Name::instance(instance, kind).is_none() {
            return None;
        }
        let txt = if txt.is_empty() { alloc::vec![Vec::new()] } else { txt };
        // Its TXT record must fit in one packet with its name, as long
        // as a rename can make it (review 1, finding 14): header 12, the
        // name, type, class, TTL and length 10.
        let longest = Name::instance(&instance_label(instance, 99), kind).map_or(crate::name::WIRE_MAX, |n| n.wire_len());
        let txt_bytes = Data::Txt(txt.clone()).canonical().len();
        if txt_bytes > 1300 || txt.iter().any(|s| s.len() > 255) || 12 + longest + 10 + txt_bytes > PACKET_MAX {
            return None;
        }
        let id = self.take_id();
        let unit = Unit { attempt: 0, phase: Phase::Idle, conflicts: VecDeque::new() };
        self.services.push(Service { id, instance: String::from(instance), kind: kind.clone(), port, txt, unit });
        self.start(Of::Service(id), now);
        Some(id)
    }

    /// Service `id` withdrawn: goodbyes for what was announced.
    pub fn unpublish(&mut self, id: u32, now: u64) -> Vec<Packet> {
        let mut out = Vec::new();
        let Some(at) = self.services.iter().position(|s| s.id == id) else { return out };
        if self.services[at].unit.phase.owned() {
            for interface in self.interfaces.clone() {
                let records = self.service_records(&self.services[at], &interface);
                self.goodbye(&interface, records, now, &mut out);
            }
        }
        self.services.remove(at);
        out
    }

    /// Service `id`'s instance name now (after any rename), and whether
    /// it is announced.
    pub fn service_name(&self, id: u32) -> Option<(String, bool)> {
        let service = self.services.iter().find(|s| s.id == id)?;
        Some((instance_label(&service.instance, service.unit.attempt), service.unit.phase.owned()))
    }

    fn take_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        id
    }

    fn unit(&self, of: Of) -> Option<&Unit> {
        match of {
            Of::Host => Some(&self.host),
            Of::Service(id) => self.services.iter().find(|s| s.id == id).map(|s| &s.unit),
        }
    }

    fn unit_mut(&mut self, of: Of) -> Option<&mut Unit> {
        match of {
            Of::Host => Some(&mut self.host),
            Of::Service(id) => self.services.iter_mut().find(|s| s.id == id).map(|s| &mut s.unit),
        }
    }

    /// `of` probes from the start, after 0-250 ms (§8.1) - or, past
    /// fifteen conflicts in ten seconds, after five.
    fn start(&mut self, of: Of, now: u64) {
        let delay = self.random(250);
        let Some(unit) = self.unit_mut(of) else { return };
        while unit.conflicts.front().is_some_and(|&at| at + 10_000 <= now) {
            unit.conflicts.pop_front();
        }
        let wait = if unit.conflicts.len() >= CONFLICTS_MAX { 5000 } else { delay };
        unit.phase = Phase::Wait(now + wait);
    }

    /// `of` lost its name: the next one, and probing again (§9).
    fn rename(&mut self, of: Of, now: u64) {
        self.counters.conflicts += 1;
        if let Some(unit) = self.unit_mut(of) {
            unit.attempt += 1;
            unit.conflicts.push_back(now);
        }
        self.start(of, now);
        // A host renamed changes every service's SRV: they probe again.
        if of == Of::Host {
            let ids: Vec<u32> = self.services.iter().map(|s| s.id).collect();
            for id in ids {
                self.start(Of::Service(id), now);
            }
        }
    }

    fn host_records(&self, interface: &Interface) -> Vec<Record> {
        let Some((name, _)) = self.host_name() else { return Vec::new() };
        let unique = |name: Name, kind, data| Record { name, kind, flush: true, ttl: TTL_HOST, data };
        let mut records = Vec::new();
        if let Some((v4, _)) = interface.v4 {
            records.push(unique(name.clone(), TYPE_A, Data::A(v4)));
        }
        if let Some(v6) = interface.v6 {
            records.push(unique(name.clone(), TYPE_AAAA, Data::Aaaa(v6)));
        }
        if let Some((v4, _)) = interface.v4 {
            if let Some(reverse) = reverse_name(&mapped(v4)) {
                records.push(unique(reverse, TYPE_PTR, Data::Ptr(name.clone())));
            }
        }
        if let Some(v6) = interface.v6 {
            if let Some(reverse) = reverse_name(&v6) {
                records.push(unique(reverse, TYPE_PTR, Data::Ptr(name.clone())));
            }
        }
        records
    }

    fn service_records(&self, service: &Service, interface: &Interface) -> Vec<Record> {
        let Some((host, _)) = self.host_name() else { return Vec::new() };
        let _ = interface;
        let Some(instance) = Name::instance(&instance_label(&service.instance, service.unit.attempt), &service.kind) else { return Vec::new() };
        let Some(services) = Name::parse("_services._dns-sd._udp.local") else { return Vec::new() };
        alloc::vec![
            Record { name: instance.clone(), kind: TYPE_SRV, flush: true, ttl: TTL_HOST, data: Data::Srv { priority: 0, weight: 0, port: service.port, target: host } },
            Record { name: instance.clone(), kind: TYPE_TXT, flush: true, ttl: TTL_OTHER, data: Data::Txt(service.txt.clone()) },
            Record { name: service.kind.clone(), kind: TYPE_PTR, flush: false, ttl: TTL_OTHER, data: Data::Ptr(instance) },
            Record { name: services, kind: TYPE_PTR, flush: false, ttl: TTL_OTHER, data: Data::Ptr(service.kind.clone()) },
        ]
    }

    /// Unit `of`'s records on `interface`.
    fn records_of(&self, of: Of, interface: &Interface) -> Vec<Record> {
        match of {
            Of::Host => self.host_records(interface),
            Of::Service(id) => self.services.iter().find(|s| s.id == id).map(|s| self.service_records(s, interface)).unwrap_or_default(),
        }
    }

    fn units(&self) -> Vec<Of> {
        let mut units = alloc::vec![Of::Host];
        units.extend(self.services.iter().map(|s| Of::Service(s.id)));
        units
    }

    /// Every record of ours that is announced (owned), on `interface`.
    fn owned_records(&self, interface: &Interface) -> Vec<Record> {
        let mut records = Vec::new();
        for of in self.units() {
            if self.unit(of).is_some_and(|u| u.phase.owned()) {
                records.extend(self.records_of(of, interface));
            }
        }
        records
    }

    fn withdraw_all(&mut self, now: u64, out: &mut Vec<Packet>) {
        for interface in self.interfaces.clone() {
            let records = self.owned_records(&interface);
            self.goodbye(&interface, records, now, out);
        }
        for service in &mut self.services {
            service.unit.phase = Phase::Idle;
        }
        self.host.phase = Phase::Idle;
        self.pending.clear();
    }

    fn goodbye(&mut self, interface: &Interface, records: Vec<Record>, now: u64, out: &mut Vec<Packet>) {
        let records: Vec<Record> = records.into_iter().map(|r| Record { ttl: 0, ..r }).collect();
        if !records.is_empty() {
            let _ = self.multicast(interface, &records, &[], now, out);
        }
    }

    // ----- what is asked -------------------------------------------------

    /// A client's question: its id, to read the answers by (`addresses`,
    /// `instances`, `service`) and `forget` when done. None if
    /// INTERESTS_MAX are asked already or the name is not `.local`.
    pub fn ask(&mut self, ask: Ask, now: u64) -> Option<u32> {
        let name = match &ask {
            Ask::Addresses(name, _) | Ask::Browse(name) | Ask::Service(name) => name,
        };
        if !name.is_local() || self.interests.len() >= INTERESTS_MAX {
            return None;
        }
        let continuous = matches!(ask, Ask::Browse(_));
        // A browse's first query after 20-120 ms (§5.2); a one-shot's at
        // once, unless the answer is known (§5.1).
        let first = if continuous { now + 20 + self.random(100) } else { now };
        let id = self.take_id();
        let interest = Interest { id, ask, continuous, next: Some(first), interval: 1000, sent: 0 };
        // What it wants that is cached is refreshed from now on (§5.2),
        // even if nobody wanted it at its last refresh time (review 2,
        // finding 5): its next refresh point still ahead.
        let questions = self.questions(&interest, now);
        for entry in self.cache.entries_mut().iter_mut().filter(|e| questions.iter().any(|q| e.record.answers(q))) {
            entry.refreshed = 0;
            while entry.refresh_due().is_some_and(|at| at <= now) {
                entry.refreshed += 1;
            }
        }
        self.interests.push(interest);
        Some(id)
    }

    /// Interest `id` closed. Its names stay wanted for RECENT ms: a
    /// browse is often followed by a lookup of what it found.
    pub fn forget(&mut self, id: u32, now: u64) {
        if let Some(at) = self.interests.iter().position(|i| i.id == id) {
            let interest = self.interests.remove(at);
            self.recent.retain(|(_, at)| at + RECENT > now);
            if self.recent.len() >= INTERESTS_MAX {
                self.recent.remove(0);
            }
            self.recent.push((interest.ask, now));
        }
    }

    /// `name`'s addresses known now (ours, then the cache's), IPv4 first
    /// for Both.
    pub fn addresses(&self, name: &Name, family: Family, now: u64) -> Vec<[u8; 16]> {
        let mut out: Vec<[u8; 16]> = Vec::new();
        let mut push = |address: [u8; 16]| {
            if !out.contains(&address) {
                out.push(address);
            }
        };
        let own = self.host_name().filter(|(host, owned)| *owned && host == name).is_some();
        if matches!(family, Family::V4 | Family::Both) {
            if own {
                self.interfaces.iter().filter_map(|i| i.v4).for_each(|(v4, _)| push(mapped(v4)));
            }
            // A goodbye's grace second is not a live address.
            for entry in self.cache.find(name, TYPE_A, now).filter(|e| e.record.ttl > 0) {
                if let Data::A(v4) = entry.record.data {
                    push(mapped(v4));
                }
            }
        }
        if matches!(family, Family::V6 | Family::Both) {
            if own {
                self.interfaces.iter().filter_map(|i| i.v6).for_each(&mut push);
            }
            for entry in self.cache.find(name, TYPE_AAAA, now).filter(|e| e.record.ttl > 0) {
                if let Data::Aaaa(v6) = entry.record.data {
                    push(v6);
                }
            }
        }
        out
    }

    /// The instances of service type `kind` known now: their names.
    pub fn instances(&self, kind: &Name, now: u64) -> Vec<Name> {
        let mut out: Vec<Name> = Vec::new();
        let mut push = |name: Name| {
            if !out.contains(&name) {
                out.push(name);
            }
        };
        for interface in &self.interfaces {
            for record in self.owned_records(interface) {
                if let (TYPE_PTR, Data::Ptr(instance)) = (record.kind, &record.data) {
                    if record.name == *kind {
                        push(instance.clone());
                    }
                }
            }
        }
        for entry in self.cache.find(kind, TYPE_PTR, now) {
            if let Data::Ptr(instance) = &entry.record.data {
                // A goodbye's grace second is not a live instance.
                if entry.record.ttl > 0 && instance.parent() == *kind {
                    push(instance.clone());
                }
            }
        }
        out
    }

    /// Service instance `instance` as known now: its SRV, TXT (empty if
    /// none came yet) and its host's addresses.
    pub fn service(&self, instance: &Name, now: u64) -> Option<Found> {
        let own = self.interfaces.iter().flat_map(|i| self.owned_records(i)).filter(|r| r.name == *instance);
        let (mut srv, mut txt) = (None, None);
        for record in own {
            match record.data {
                Data::Srv { port, target, .. } => srv = Some((port, target)),
                Data::Txt(strings) => txt = Some(strings),
                _ => {}
            }
        }
        if srv.is_none() {
            srv = self.cache.find(instance, TYPE_SRV, now).filter(|e| e.record.ttl > 0).find_map(|e| match &e.record.data {
                Data::Srv { port, target, .. } => Some((*port, target.clone())),
                _ => None,
            });
        }
        if txt.is_none() {
            txt = self.cache.find(instance, TYPE_TXT, now).filter(|e| e.record.ttl > 0).find_map(|e| match &e.record.data {
                Data::Txt(strings) => Some(strings.clone()),
                _ => None,
            });
        }
        let (port, host) = srv?;
        let addresses = self.addresses(&host, Family::Both, now);
        Some(Found { host, port, txt: txt.unwrap_or_default(), addresses })
    }

    /// The questions interest `interest` asks now.
    fn questions(&self, interest: &Interest, now: u64) -> Vec<Question> {
        let question = |name: &Name, kind| Question { name: name.clone(), kind, unicast: false };
        match &interest.ask {
            Ask::Addresses(name, family) => {
                let mut out = Vec::new();
                if matches!(family, Family::V4 | Family::Both) {
                    out.push(question(name, TYPE_A));
                }
                if matches!(family, Family::V6 | Family::Both) {
                    out.push(question(name, TYPE_AAAA));
                }
                out
            }
            Ask::Browse(kind) => alloc::vec![question(kind, TYPE_PTR)],
            Ask::Service(instance) => {
                let mut out = alloc::vec![question(instance, TYPE_SRV), question(instance, TYPE_TXT)];
                if let Some(found) = self.service(instance, now) {
                    if found.addresses.is_empty() {
                        out.push(question(&found.host, TYPE_A));
                        out.push(question(&found.host, TYPE_AAAA));
                    }
                }
                out
            }
        }
    }

    /// Whether a one-shot interest has its answer.
    fn answered(&self, interest: &Interest, now: u64) -> bool {
        match &interest.ask {
            Ask::Addresses(name, family) => !self.addresses(name, *family, now).is_empty(),
            Ask::Browse(_) => false,
            Ask::Service(instance) => self.service(instance, now).is_some_and(|found| !found.addresses.is_empty()),
        }
    }

    // ----- what comes in -------------------------------------------------

    /// A datagram net's mDNS socket gave: on interface `on`, from
    /// `from`:`port`, sent to the group (`group`) or to us, with IP TTL
    /// `hops`. Answers that are due at once come back.
    #[allow(clippy::too_many_arguments)]
    pub fn receive(&mut self, on: u8, from: [u8; 16], port: u16, group: bool, hops: u8, bytes: &[u8], now: u64) -> Vec<Packet> {
        let mut out = Vec::new();
        self.counters.received += 1;
        let Some(interface) = self.interfaces.iter().find(|i| i.index == on).copied() else {
            self.counters.not_local += 1;
            return out;
        };
        // The link's alone (§11): mDNS's own traffic with TTL 255; a
        // legacy query, or anything sent to us alone, from the link.
        let legacy = port != PORT;
        if !legacy && hops != 255 {
            self.counters.not_255 += 1;
            return out;
        }
        // A legacy query only to the group (which no router forwards):
        // one sent to us alone could name any victim as its source.
        let local = if legacy { group && interface.on_link(&from) } else { group || interface.on_link(&from) };
        if !local {
            self.counters.not_local += 1;
            return out;
        }
        if !self.take_in(from, now) {
            self.counters.flooded += 1;
            return out;
        }
        let message = match wire::parse(bytes) {
            Ok(message) => message,
            Err(_) => {
                self.counters.malformed += 1;
                return out;
            }
        };
        if !message.is_standard() {
            self.counters.refused += 1;
            return out;
        }
        if message.is_response() {
            // A response must be from 5353 (§6, §11).
            if legacy {
                self.counters.refused += 1;
                return out;
            }
            self.heard_response(&interface, &message, now);
        } else {
            self.heard_query(&interface, from, port, &message, now, &mut out);
        }
        out
    }

    /// The rate limits: in all, and per source (§ "hostile input").
    fn take_in(&mut self, from: [u8; 16], now: u64) -> bool {
        let second = now / 1000;
        if self.in_window.0 != second {
            self.in_window = (second, 0);
        }
        if self.in_window.1 >= IN_PER_SECOND {
            return false;
        }
        self.in_window.1 += 1;
        match self.sources.iter_mut().find(|(source, _, _)| *source == from) {
            Some(entry) => {
                if entry.1 != second {
                    *entry = (from, second, 0);
                }
                entry.2 += 1;
                entry.2 <= IN_PER_SOURCE
            }
            None => {
                if self.sources.len() >= SOURCES {
                    self.sources.pop_front();
                }
                self.sources.push_back((from, second, 1));
                true
            }
        }
    }

    fn heard_response(&mut self, interface: &Interface, message: &Message, now: u64) {
        let all: Vec<&Record> = message.answers.iter().chain(&message.authorities).chain(&message.additionals).collect();
        // Conflicts (§8.1, §9).
        for of in self.units() {
            let Some(phase) = self.unit(of).map(|u| u.phase) else { continue };
            let ours: Vec<Record> = self.interfaces.iter().flat_map(|i| self.records_of(of, i)).collect();
            let unique_names: Vec<&Name> = ours.iter().filter(|r| r.flush).map(|r| &r.name).collect();
            let conflict = match phase {
                // While probing, any record of a name being probed that is
                // not one of ours exactly (§8.1).
                // A goodbye (TTL 0) claims nothing.
                Phase::Probing { .. } => all.iter().any(|theirs| theirs.ttl > 0 && unique_names.contains(&&theirs.name) && !ours.iter().any(|r| r.same(theirs))),
                // Once ours, a unique record of ours with other data (§9).
                Phase::Announcing { .. } | Phase::Established => all.iter().any(|theirs| {
                    theirs.ttl > 0
                        && ours.iter().any(|r| r.flush && r.kind == theirs.kind && r.name == theirs.name)
                        && !ours.iter().any(|r| r.same(theirs))
                }),
                Phase::Idle | Phase::Wait(_) => false,
            };
            if conflict {
                match phase {
                    Phase::Probing { .. } => self.rename(of, now),
                    // Probed again: it keeps its name if the other
                    // does not defend it.
                    // Counted toward the fifteen in ten seconds too: forged
                    // conflicts cannot keep it probing at full speed
                    // (review 1, finding 11).
                    _ => {
                        self.counters.conflicts += 1;
                        if let Some(unit) = self.unit_mut(of) {
                            unit.conflicts.push_back(now);
                        }
                        self.start(of, now);
                    }
                }
            }
        }
        // Answers others gave that we were about to give (§7.4).
        for pending in &mut self.pending {
            if pending.on == interface.index {
                pending.records.retain(|ours| !all.iter().any(|theirs| theirs.same(ours) && theirs.ttl >= ours.ttl / 2));
            }
        }
        self.pending.retain(|p| !p.records.is_empty());
        // Kept: what is wanted, and never an address no peer can have.
        let records: Vec<&Record> = message.answers.iter().chain(&message.additionals).collect();
        for record in &records {
            if !self.wanted(record, &records, now) || !self.peer_address(&record.data) {
                self.counters.not_kept += 1;
                continue;
            }
            let jitter = self.random(21) as u16;
            self.cache.insert(interface.index, record, now, jitter);
        }
    }

    /// The names asked now, or in the last RECENT ms: an interest's
    /// names, the instances of a browsed type, the hosts their SRVs (kept,
    /// or in `packet`) name.
    fn wanted(&self, record: &Record, packet: &[&Record], now: u64) -> bool {
        let asks = self.interests.iter().map(|i| &i.ask).chain(self.recent.iter().filter(|(_, at)| at + RECENT > now).map(|(ask, _)| ask));
        let mut instances: Vec<&Name> = Vec::new();
        for ask in asks {
            match ask {
                Ask::Addresses(name, _) if *name == record.name => return true,
                Ask::Browse(kind) if *kind == record.name || record.name.parent() == *kind => return true,
                Ask::Service(instance) if *instance == record.name => return true,
                Ask::Browse(kind) => instances.push(kind),
                Ask::Service(instance) => instances.push(instance),
                Ask::Addresses(..) => {}
            }
        }
        if !matches!(record.kind, TYPE_A | TYPE_AAAA | TYPE_NSEC) {
            return false;
        }
        // An address of a host an SRV we want names.
        let names_host = |srv: &Record| {
            matches!(&srv.data, Data::Srv { target, .. } if *target == record.name)
                && instances.iter().any(|wanted| srv.name == **wanted || srv.name.parent() == **wanted)
        };
        packet.iter().any(|r| names_host(r)) || self.cache.entries().iter().any(|e| e.expires > now && names_host(&e.record))
    }

    /// Whether `data`, if an address, could be a peer's: not loopback,
    /// unspecified, multicast or broadcast, and not one of ours.
    fn peer_address(&self, data: &Data) -> bool {
        // An AAAA record is looked at as IPv6 even when its bytes are a
        // v4-mapped address: one holding ::ffff:a.b.c.d would otherwise
        // read back as the IPv4 a.b.c.d, a v4 answer no A record gave
        // (found by only_wanted_records_and_real_addresses_are_kept).
        let address = match data {
            Data::A(v4) => {
                if v4[0] == 127 || v4[0] == 0 || v4[0] >= 224 {
                    return false;
                }
                mapped(*v4)
            }
            Data::Aaaa(v6) => {
                if *v6 == [0; 16] || v6[0] == 0xFF || *v6 == LOOPBACK6 || v4_of(v6).is_some() {
                    return false;
                }
                *v6
            }
            _ => return true,
        };
        !self.interfaces.iter().any(|i| i.v4.is_some_and(|(v4, _)| mapped(v4) == address) || i.v6 == Some(address))
    }

    #[allow(clippy::too_many_arguments)]
    fn heard_query(&mut self, interface: &Interface, from: [u8; 16], port: u16, message: &Message, now: u64, out: &mut Vec<Packet>) {
        let legacy = port != PORT;
        let probe = !message.authorities.is_empty();
        // Another's question whose known answers cover ours: ours waits
        // (§7.3).
        if !legacy && !probe {
            for question in message.questions.iter().filter(|q| !q.unicast) {
                // Ours: what we would list as known answers on this
                // interface (more than half the TTL left). Theirs must
                // hold nothing ours would not (§7.3; review 1, finding 6:
                // it was the other way round).
                let ours: Vec<&Record> = self
                    .cache
                    .entries()
                    .iter()
                    .filter(|e| e.on == interface.index && e.record.ttl > 0 && u64::from(e.record.ttl) * 500 < e.expires.saturating_sub(now) && e.record.answers(question))
                    .map(|e| &e.record)
                    .collect();
                if message.answers.iter().filter(|theirs| theirs.answers(question)).all(|theirs| ours.iter().any(|mine| mine.same(theirs))) {
                    self.heard.retain(|(_, _, at)| at + 1000 > now);
                    if self.heard.len() < 64 {
                        self.heard.push((question.name.key(), question.kind, now));
                    }
                }
            }
        }
        // A simultaneous probe of a name we are probing (§8.2).
        if probe {
            for of in self.units() {
                if !matches!(self.unit(of).map(|u| u.phase), Some(Phase::Probing { .. })) {
                    continue;
                }
                let ours: Vec<Record> = self.records_of(of, interface).into_iter().filter(|r| r.flush).collect();
                // Name by name (§8.2.1: each probe question's records
                // apart - review 1, finding 5: a host's reverse PTRs
                // mixed with its addresses made both sides lose for ever).
                let mut lost = false;
                let mut names: Vec<&Name> = Vec::new();
                for record in &ours {
                    if !names.contains(&&record.name) {
                        names.push(&record.name);
                    }
                }
                for name in names {
                    if !message.questions.iter().any(|q| q.name == *name) {
                        continue;
                    }
                    let mine: Vec<Record> = ours.iter().filter(|r| r.name == *name).cloned().collect();
                    let theirs: Vec<Record> = message.authorities.iter().filter(|r| r.name == *name).cloned().collect();
                    lost |= tiebreak(&mine, &theirs) == core::cmp::Ordering::Less;
                }
                if lost {
                    // We lost: a second, then probe again (§8.2).
                    if let Some(unit) = self.unit_mut(of) {
                        unit.phase = Phase::Wait(now + 1000);
                    }
                }
            }
        }
        // A continuation of known answers (§7.2): they are taken off what
        // waits to be multicast on this interface.
        if message.questions.is_empty() && !legacy {
            for pending in &mut self.pending {
                if pending.on == interface.index {
                    pending.records.retain(|ours| !message.answers.iter().any(|theirs| theirs.same(ours) && theirs.ttl >= ours.ttl / 2));
                }
            }
            self.pending.retain(|p| !p.records.is_empty());
            return;
        }
        if self.host_base.is_none() {
            return;
        }
        self.answer(interface, from, port, message, probe, now, out);
    }

    /// Our answers to `message` (§6).
    #[allow(clippy::too_many_arguments)]
    fn answer(&mut self, interface: &Interface, from: [u8; 16], port: u16, message: &Message, probe: bool, now: u64, out: &mut Vec<Packet>) {
        let legacy = port != PORT;
        let owned = self.owned_records(interface);
        let mut answers: Vec<Record> = Vec::new();
        let mut asked_unicast = !message.questions.is_empty();
        for question in &message.questions {
            asked_unicast &= question.unicast;
            let mut matched: Vec<&Record> = owned.iter().filter(|r| r.answers(question)).collect();
            // A unique name of ours without the type asked: NSEC says what
            // it has (§6.1).
            if matched.is_empty() && question.kind != TYPE_ANY {
                let has: Vec<u16> = owned.iter().filter(|r| r.flush && r.name == question.name).map(|r| r.kind).collect();
                if !has.is_empty() {
                    let mut types = has.clone();
                    types.push(TYPE_NSEC);
                    answers.push(Record { name: question.name.clone(), kind: TYPE_NSEC, flush: true, ttl: TTL_HOST, data: Data::Nsec { next: question.name.clone(), types } });
                }
            }
            // Known answers (§7.1): what the asker holds with at least
            // half our TTL is left out. (Not for a legacy asker.)
            if !legacy {
                matched.retain(|ours| !message.answers.iter().any(|theirs| theirs.same(ours) && theirs.ttl >= ours.ttl / 2));
            }
            for record in matched {
                if !answers.iter().any(|a| a.same(record)) {
                    answers.push(record.clone());
                }
            }
        }
        if answers.is_empty() {
            return;
        }
        self.counters.answered += 1;
        if legacy {
            // §6.7: to the asker's port, its id and question, short TTLs,
            // no cache flush.
            let mut writer = Writer::new(message.id, QR | AA, PACKET_MAX);
            for question in &message.questions {
                writer.question(&Question { unicast: false, ..question.clone() });
            }
            for record in &answers {
                writer.record(1, &Record { flush: false, ttl: record.ttl.min(TTL_LEGACY), ..record.clone() });
            }
            let _ = self.send(Packet { on: interface.index, dest: Dest::To(from, port), bytes: writer.finish() }, now, out);
            return;
        }
        // QU (§5.4): by unicast if each answer was multicast within a
        // quarter of its TTL (and the asker is on the link, §11), else by
        // multicast.
        let recent = |engine: &Engine, record: &Record| engine.last_multicast(interface.index, record).is_some_and(|at| at + u64::from(record.ttl) * 250 > now);
        if asked_unicast && interface.on_link(&from) && answers.iter().all(|r| recent(self, r)) {
            let additionals = self.additionals(interface, &answers);
            let mut writer = Writer::new(0, QR | AA, PACKET_MAX);
            for record in &answers {
                writer.record(1, record);
            }
            for record in &additionals {
                writer.record(3, record);
            }
            let _ = self.send(Packet { on: interface.index, dest: Dest::To(from, PORT), bytes: writer.finish() }, now, out);
            return;
        }
        // Multicast: no record more than once a second, but a probe's
        // defence's 250 ms (§6).
        let spacing = if probe { 250 } else { 1000 };
        answers.retain(|r| self.last_multicast(interface.index, r).is_none_or(|at| at + spacing <= now));
        if answers.is_empty() {
            return;
        }
        // Unique answers at once; shared ones after 20-120 ms, or 400-500
        // if more known answers follow (§6, §7.2).
        let unique = answers.iter().all(|r| r.flush);
        if unique && message.flags & TC == 0 {
            let _ = self.multicast(interface, &answers, &[], now, out);
        } else {
            let delay = if message.flags & TC != 0 { 400 + self.random(100) } else { 20 + self.random(100) };
            let at = now + delay;
            match self.pending.iter_mut().find(|p| p.on == interface.index) {
                Some(pending) => {
                    pending.at = pending.at.min(at);
                    for record in answers {
                        if !pending.records.iter().any(|r| r.same(&record)) {
                            pending.records.push(record);
                        }
                    }
                }
                None => self.pending.push(Pending { on: interface.index, at, records: answers }),
            }
        }
    }

    /// The additional records for `answers` (RFC 6763 §12; RFC 6762 §6.2):
    /// a PTR's SRV, TXT and addresses, an SRV's addresses; none already an
    /// answer.
    fn additionals(&self, interface: &Interface, answers: &[Record]) -> Vec<Record> {
        let owned = self.owned_records(interface);
        let mut out: Vec<Record> = Vec::new();
        let add = |record: &Record, out: &mut Vec<Record>| {
            if !answers.iter().any(|a| a.same(record)) && !out.iter().any(|a| a.same(record)) {
                out.push(record.clone());
            }
        };
        for answer in answers {
            let (instance, host) = match &answer.data {
                Data::Ptr(instance) if answer.kind == TYPE_PTR => (Some(instance), None),
                Data::Srv { target, .. } => (None, Some(target.clone())),
                _ => (None, None),
            };
            let mut hosts = Vec::new();
            hosts.extend(host);
            if let Some(instance) = instance {
                for record in owned.iter().filter(|r| r.name == *instance && matches!(r.kind, TYPE_SRV | TYPE_TXT)) {
                    add(record, &mut out);
                    if let Data::Srv { target, .. } = &record.data {
                        hosts.push(target.clone());
                    }
                }
            }
            for host in hosts {
                for record in owned.iter().filter(|r| r.name == host && matches!(r.kind, TYPE_A | TYPE_AAAA)) {
                    add(record, &mut out);
                }
            }
        }
        out
    }

    fn last_multicast(&self, on: u8, record: &Record) -> Option<u64> {
        let key = (on, record.name.key(), record.kind, record.data.canonical());
        self.multicast_at.iter().find(|(k, _)| *k == key).map(|(_, at)| *at)
    }

    fn note_multicast(&mut self, on: u8, record: &Record, now: u64) {
        let key = (on, record.name.key(), record.kind, record.data.canonical());
        match self.multicast_at.iter_mut().find(|(k, _)| *k == key) {
            Some(entry) => entry.1 = now,
            None => {
                // Bounded: what is older than an hour is forgotten first.
                if self.multicast_at.len() >= 256 {
                    if let Some(oldest) = (0..self.multicast_at.len()).min_by_key(|&n| self.multicast_at[n].1) {
                        self.multicast_at.swap_remove(oldest);
                    }
                }
                self.multicast_at.push((key, now));
            }
        }
    }

    /// `answers` (and additionals for them) multicast on `interface`, in
    /// as many packets as they need, to each group it has an address
    /// for; `authority` (a probe's) with `questions`.
    /// Whether any of it went out: a record is noted as multicast only
    /// when its packet was sent (review 1, finding 8) - one the bucket
    /// held back was not, and may be sent again at once.
    fn multicast(&mut self, interface: &Interface, answers: &[Record], questions: &[Question], now: u64, out: &mut Vec<Packet>) -> bool {
        let additionals = if questions.is_empty() { self.additionals(interface, answers) } else { Vec::new() };
        let mut packets: Vec<(Writer, Vec<&Record>)> = Vec::new();
        let mut writer = Writer::new(0, QR | AA, PACKET_MAX);
        let mut carried: Vec<&Record> = Vec::new();
        for record in answers {
            if !writer.record(1, record) {
                packets.push((core::mem::replace(&mut writer, Writer::new(0, QR | AA, PACKET_MAX)), core::mem::take(&mut carried)));
                if !writer.record(1, record) {
                    // Too big for any packet (publish refuses such TXT).
                    self.counters.held_back += 1;
                    continue;
                }
            }
            carried.push(record);
        }
        for record in &additionals {
            writer.record(3, record);
        }
        packets.push((writer, carried));
        let mut any = false;
        for (writer, carried) in packets {
            if writer.is_empty() {
                continue;
            }
            let bytes = writer.finish();
            if self.to_groups(interface, bytes, now, out) {
                any = true;
                for record in carried.into_iter().filter(|r| r.ttl > 0) {
                    self.note_multicast(interface.index, record, now);
                }
            }
        }
        any
    }

    /// Whether it was sent to at least one group.
    fn to_groups(&mut self, interface: &Interface, bytes: Vec<u8>, now: u64, out: &mut Vec<Packet>) -> bool {
        let mut sent = false;
        if interface.v4.is_some() {
            sent |= self.send(Packet { on: interface.index, dest: Dest::Group4, bytes: bytes.clone() }, now, out);
        }
        if interface.v6.is_some() {
            sent |= self.send(Packet { on: interface.index, dest: Dest::Group6, bytes }, now, out);
        }
        sent
    }

    /// The sending bucket (OUT_PER_SECOND): a packet past it is not sent.
    fn send(&mut self, packet: Packet, now: u64, out: &mut Vec<Packet>) -> bool {
        let full = u64::from(OUT_PER_SECOND) * 1000;
        let (tokens, last) = self.bucket;
        let tokens = (tokens + now.saturating_sub(last) * u64::from(OUT_PER_SECOND)).min(full);
        if tokens < 1000 {
            self.bucket = (tokens, now);
            self.counters.held_back += 1;
            return false;
        }
        self.bucket = (tokens - 1000, now);
        self.counters.sent += 1;
        out.push(packet);
        true
    }

    // ----- what goes out, and when ----------------------------------------

    /// Everything due by `now`: probes, announcements, answers whose delay
    /// is over, queries, refreshes. The cache's ended records go.
    pub fn poll(&mut self, now: u64) -> Vec<Packet> {
        let mut out = Vec::new();
        self.cache.expire(now);
        self.poll_units(now, &mut out);
        self.poll_pending(now, &mut out);
        self.poll_queries(now, &mut out);
        out
    }

    fn poll_units(&mut self, now: u64, out: &mut Vec<Packet>) {
        if self.host_base.is_none() {
            return;
        }
        for of in self.units() {
            // Services wait for the host's name: their SRV names it.
            if of != Of::Host && !self.host.phase.owned() {
                continue;
            }
            let Some(phase) = self.unit(of).map(|u| u.phase) else { continue };
            let has_records = self.interfaces.iter().any(|i| !self.records_of(of, i).is_empty());
            match phase {
                Phase::Wait(at) if at <= now && has_records => self.set_phase(of, Phase::Probing { sent: 0, next: now }),
                Phase::Idle if has_records && (of == Of::Host || self.host.phase.owned()) => self.start(of, now),
                _ => {}
            }
            match self.unit(of).map(|u| u.phase) {
                Some(Phase::Probing { sent, next }) if next <= now => {
                    if sent == 3 {
                        self.set_phase(of, Phase::Announcing { sent: 0, next: now });
                    } else {
                        let mut went = false;
                        for interface in self.interfaces.clone() {
                            let records: Vec<Record> = self.records_of(of, &interface).into_iter().filter(|r| r.flush).collect();
                            went |= self.probe(&interface, &records, now, out);
                        }
                        // A probe the bucket held back was not sent: it is
                        // tried again shortly, not counted (finding 8).
                        let phase = if went { Phase::Probing { sent: sent + 1, next: now + 250 } } else { Phase::Probing { sent, next: now + 50 } };
                        self.set_phase(of, phase);
                    }
                }
                _ => {}
            }
            match self.unit(of).map(|u| u.phase) {
                Some(Phase::Announcing { sent, next }) if next <= now => {
                    let mut went = false;
                    for interface in self.interfaces.clone() {
                        let records = self.records_of(of, &interface);
                        if !records.is_empty() {
                            went |= self.multicast(&interface, &records, &[], now, out);
                        }
                    }
                    let phase = if !went && !self.interfaces.is_empty() {
                        Phase::Announcing { sent, next: now + 50 }
                    } else if sent + 1 >= 2 {
                        Phase::Established
                    } else {
                        Phase::Announcing { sent: sent + 1, next: now + 1000 }
                    };
                    self.set_phase(of, phase);
                }
                _ => {}
            }
        }
    }

    fn set_phase(&mut self, of: Of, phase: Phase) {
        if let Some(unit) = self.unit_mut(of) {
            unit.phase = phase;
        }
    }

    /// A probe (§8.1): a QU question of type ANY for each name, our
    /// proposed records as authority.
    fn probe(&mut self, interface: &Interface, records: &[Record], now: u64, out: &mut Vec<Packet>) -> bool {
        if records.is_empty() {
            return false;
        }
        let mut writer = Writer::new(0, 0, PACKET_MAX);
        let mut names: Vec<&Name> = Vec::new();
        for record in records {
            if !names.contains(&&record.name) {
                names.push(&record.name);
                writer.question(&Question { name: record.name.clone(), kind: TYPE_ANY, unicast: true });
            }
        }
        // The cache-flush bit only in responses (§10.2), never in a
        // probe's authority records.
        for record in records {
            writer.record(2, &Record { flush: false, ..record.clone() });
        }
        let bytes = writer.finish();
        self.to_groups(interface, bytes, now, out)
    }

    fn poll_pending(&mut self, now: u64, out: &mut Vec<Packet>) {
        let due: Vec<Pending> = self.pending.iter().filter(|p| p.at <= now).cloned().collect();
        self.pending.retain(|p| p.at > now);
        for pending in due {
            let Some(interface) = self.interfaces.iter().find(|i| i.index == pending.on).copied() else { continue };
            // Still ours, and not multicast meanwhile.
            let owned = self.owned_records(&interface);
            let records: Vec<Record> = pending
                .records
                .into_iter()
                .filter(|r| (r.kind == TYPE_NSEC || owned.iter().any(|o| o.same(r))) && self.last_multicast(pending.on, r).is_none_or(|at| at + 1000 <= now))
                .collect();
            if !records.is_empty() {
                let _ = self.multicast(&interface, &records, &[], now, out);
            }
        }
    }

    fn poll_queries(&mut self, now: u64, out: &mut Vec<Packet>) {
        self.asked.retain(|(_, _, at)| at + 1000 > now);
        self.heard.retain(|(_, _, at)| at + 1000 > now);
        let mut questions: Vec<Question> = Vec::new();
        let mut due = Vec::new();
        for (n, interest) in self.interests.iter().enumerate() {
            if interest.next.is_some_and(|at| at <= now) {
                due.push(n);
            }
        }
        for n in due {
            let interest = self.interests[n].clone();
            let done = !interest.continuous && (interest.sent >= 3 || self.answered(&interest, now));
            if !done {
                for question in self.questions(&interest, now) {
                    let heard = self.heard.iter().any(|(key, kind, _)| *key == question.name.key() && *kind == question.kind);
                    if !heard && !questions.contains(&question) {
                        questions.push(question);
                    }
                }
            }
            let interest = &mut self.interests[n];
            interest.sent += 1;
            interest.next = if interest.continuous {
                let next = now + interest.interval;
                interest.interval = (interest.interval * 2).min(INTERVAL_MAX);
                Some(next)
            } else if done {
                None
            } else {
                // One-shot: again after 1 s, then 2 s (three at most).
                Some(now + 1000 * u64::from(interest.sent))
            };
        }
        // Refreshes (§5.2): a record an interest waits on, at 80-95% of
        // its TTL.
        let wanted: Vec<Question> = self.interests.iter().flat_map(|i| self.questions(i, now)).collect();
        for entry in self.cache.entries_mut() {
            if entry.refresh_due().is_some_and(|at| at <= now) && entry.expires > now {
                if let Some(question) = wanted.iter().find(|q| entry.record.answers(q)) {
                    entry.refreshed += 1;
                    while entry.refresh_due().is_some_and(|at| at <= now) && usize::from(entry.refreshed) < REFRESH_AT.len() {
                        entry.refreshed += 1;
                    }
                    if !questions.contains(question) {
                        questions.push(question.clone());
                    }
                } else {
                    // Nobody waits on it now: never refreshed, so its
                    // refresh times are no reason to wake (review 1,
                    // finding 4: a wake at every tick until it expired).
                    entry.refreshed = REFRESH_AT.len() as u8;
                }
            }
        }
        // None asked twice within a second (§5.2).
        questions.retain(|q| !self.asked.iter().any(|(key, kind, _)| *key == q.name.key() && *kind == q.kind));
        if questions.is_empty() {
            return;
        }
        for question in &questions {
            self.asked.push((question.name.key(), question.kind, now));
        }
        for interface in self.interfaces.clone() {
            let mut writer = Writer::new(0, 0, PACKET_MAX);
            for question in &questions {
                writer.question(question);
            }
            // Known answers (§7.1): what is kept with more than half its
            // TTL left, for as many as fit.
            let known: Vec<Record> = self
                .cache
                .entries()
                .iter()
                .filter(|e| e.on == interface.index && e.record.ttl > 0 && u64::from(e.record.ttl) * 500 < e.expires.saturating_sub(now) && questions.iter().any(|q| e.record.answers(q)))
                // Never the cache-flush bit in a known-answer list (§10.2).
                .map(|e| Record { ttl: e.ttl_left(now), flush: false, ..e.record.clone() })
                .collect();
            for record in &known {
                if !writer.record(1, record) {
                    break;
                }
            }
            let bytes = writer.finish();
            let _ = self.to_groups(&interface, bytes, now, out);
        }
    }

    /// When `poll` has something to do next.
    pub fn next_wake(&self) -> Option<u64> {
        let mut times: Vec<u64> = Vec::new();
        // Only what poll_units would act on (review 1, finding 4): no
        // host name, a service while the host's name is not yet ours, or a
        // wait with nothing to probe (no address yet) wakes nobody - a
        // time already past would be a wake at every tick.
        for of in self.units().into_iter().filter(|_| self.host_base.is_some()) {
            if of != Of::Host && !self.host.phase.owned() {
                continue;
            }
            let has_records = self.interfaces.iter().any(|i| !self.records_of(of, i).is_empty());
            match self.unit(of).map(|u| u.phase) {
                Some(Phase::Wait(at)) if has_records => times.push(at),
                Some(Phase::Probing { next, .. } | Phase::Announcing { next, .. }) => times.push(next),
                _ => {}
            }
        }
        times.extend(self.pending.iter().map(|p| p.at));
        times.extend(self.interests.iter().filter_map(|i| i.next));
        times.extend(self.cache.next_end());
        times.extend(self.cache.entries().iter().filter_map(|e| e.refresh_due()));
        times.into_iter().min()
    }
}

/// `label` after `attempt` renames: `Name`, `Name (2)`, `Name (3)`...
/// The label is cut, at a character's boundary, so that it stays within
/// 63 bytes with its number (review 1, finding 13).
pub fn instance_label(label: &str, attempt: u32) -> String {
    if attempt == 0 {
        return String::from(label);
    }
    let suffix = format!(" ({})", attempt + 1);
    let mut keep = label.len().min(crate::name::LABEL_MAX - suffix.len());
    while !label.is_char_boundary(keep) {
        keep -= 1;
    }
    format!("{}{suffix}", &label[..keep])
}

/// The name a PTR for `address` is asked under (RFC 1035 §3.5, RFC 3596
/// §2.5): `15.2.0.10.in-addr.arpa`, or the nibbles under `ip6.arpa`.
pub fn reverse_name(address: &[u8; 16]) -> Option<Name> {
    let mut labels: Vec<Vec<u8>> = Vec::new();
    match v4_of(address) {
        Some(v4) => {
            for byte in v4.iter().rev() {
                labels.push(format!("{byte}").into_bytes());
            }
            labels.push(b"in-addr".to_vec());
        }
        None => {
            const HEX: &[u8; 16] = b"0123456789abcdef";
            for byte in address.iter().rev() {
                labels.push(alloc::vec![HEX[usize::from(byte & 0xF)]]);
                labels.push(alloc::vec![HEX[usize::from(byte >> 4)]]);
            }
            labels.push(b"ip6".to_vec());
        }
    }
    labels.push(b"arpa".to_vec());
    Name::from_labels(labels)
}

/// §8.2's tie-break: each side's records sorted by class, type and data
/// bytes, compared pairwise; the side with records left over wins.
pub fn tiebreak(ours: &[Record], theirs: &[Record]) -> core::cmp::Ordering {
    let key = |r: &Record| (wire::CLASS_IN, r.kind, r.data.canonical());
    let mut a: Vec<_> = ours.iter().map(key).collect();
    let mut b: Vec<_> = theirs.iter().map(key).collect();
    a.sort();
    b.sort();
    a.cmp(&b)
}
