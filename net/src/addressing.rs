//! An interface's IPv4 address chosen by hand or asked of DHCP
//! (settings-net-1), and the trial that keeps a bad choice from locking
//! anyone out.
//!
//! The network service asks DHCP for each card's address (K30). An
//! administrator may instead set one by hand - the address, its
//! prefix, the router and the name server - on "net.admin", from the
//! Settings app's Network page or `route address`. A change may be a
//! trial: it holds for so many seconds, and unless it is confirmed in
//! that time the service puts back what was there before by itself -
//! the way a display's new mode is kept only when its "keep these
//! settings?" is answered. So an address that cuts the machine off its
//! network (a wrong router, an address another machine has, the wrong
//! network altogether) comes undone whoever was at the other end: the
//! Settings window closed or crashed, or the administrator was on SSH
//! through the very address changed. The timer is the service's, not
//! the page's, for that reason.
//!
//! Here, as everywhere in this crate, nothing touches a card or a
//! clock: the text typed is read strictly (`parse_address`,
//! `parse_prefix`), a setting is checked whole (`Manual::check`), and
//! each interface's state - by hand or DHCP's, its name server, its
//! last lease and a trial running - is a `Table` the service keeps,
//! told the time in milliseconds. What the service had before a trial
//! (its stack's configuration) is the service's own type `T`, handed
//! back to it when the trial is undone.

use crate::Ipv4;

/// The longest trial, in seconds: five minutes.
pub const TRIAL_MAX_SECONDS: u16 = 300;

/// A prefix set by hand: 1 to 30 bits. /31 (RFC 3021's point to point)
/// and /32 leave no room for a router on the network, which the stack
/// needs to be a neighbour.
pub const PREFIX_MOST: u8 = 30;

/// Which of a setting's addresses is meant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Address,
    Router,
    NameServer,
}

impl Field {
    pub fn name(self) -> &'static str {
        match self {
            Field::Address => "the address",
            Field::Router => "the router",
            Field::NameServer => "the name server",
        }
    }
}

/// Why an address cannot be a machine's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unusable {
    /// 0.0.0.0/8: "this network", only a source before an address is had.
    ThisNetwork,
    /// 127.0.0.0/8: the machine itself.
    Loopback,
    /// 224.0.0.0/4: a group, not a machine.
    Multicast,
    /// 240.0.0.0/4, 255.255.255.255 among them.
    Reserved,
}

/// What is wrong with a setting typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// Not four numbers of 0 to 255 with dots between (no leading zeros,
    /// no signs, nothing else).
    NotAnAddress(Field),
    /// Not 1 to 30, "/24", or a mask of leading ones ("255.255.255.0").
    NotAPrefix,
    /// An address no machine may have.
    Unusable(Field, Unusable),
    /// The address is its network's own (all host bits 0) or its
    /// broadcast (all 1).
    NetworkAddress,
    BroadcastAddress,
    /// The router is not on the address's network: it could not be
    /// reached without a router.
    RouterElsewhere,
    /// The router is the machine itself, or its network's own address or
    /// broadcast.
    RouterIsThisMachine,
    RouterNotAMachine,
    /// The name server is the machine itself (it answers no names), or
    /// its network's own address or broadcast.
    NameServerNotAMachine,
}

impl Problem {
    /// Said to whoever typed it.
    pub fn describe(self) -> alloc::string::String {
        use alloc::format;
        match self {
            Problem::NotAnAddress(field) => format!("{} is not an address: four numbers, 0 to 255, with dots between (10.0.2.50)", field.name()),
            Problem::NotAPrefix => format!("the prefix is not 1 to {PREFIX_MOST} (24, /24 or 255.255.255.0)"),
            Problem::Unusable(field, why) => format!(
                "{} cannot be a machine's: {}",
                field.name(),
                match why {
                    Unusable::ThisNetwork => "0.x.x.x means no address yet",
                    Unusable::Loopback => "127.x.x.x is this machine itself",
                    Unusable::Multicast => "224 to 239 are groups, not machines",
                    Unusable::Reserved => "240 to 255 are reserved",
                }
            ),
            Problem::NetworkAddress => alloc::string::String::from("the address is its network's own (its host part all zeros)"),
            Problem::BroadcastAddress => alloc::string::String::from("the address is its network's broadcast (its host part all ones)"),
            Problem::RouterElsewhere => alloc::string::String::from("the router is not on the address's network"),
            Problem::RouterIsThisMachine => alloc::string::String::from("the router is this machine's own address"),
            Problem::RouterNotAMachine => alloc::string::String::from("the router is its network's own address or broadcast"),
            Problem::NameServerNotAMachine => alloc::string::String::from("the name server is this machine's own address, or its network's own or broadcast"),
        }
    }
}

/// An address as typed: four decimal numbers of 0 to 255, dots between,
/// blanks round it let be. Stricter than `Ipv4::parse`: "010" is
/// refused - some read it as octal 8 - and so is anything but digits.
pub fn parse_address(text: &str, field: Field) -> Result<Ipv4, Problem> {
    let bad = Problem::NotAnAddress(field);
    let text = text.trim();
    let mut bytes = [0u8; 4];
    let mut parts = text.split('.');
    for byte in &mut bytes {
        let part = parts.next().ok_or(bad)?;
        if part.is_empty() || part.len() > 3 || !part.bytes().all(|c| c.is_ascii_digit()) || (part.len() > 1 && part.starts_with('0')) {
            return Err(bad);
        }
        *byte = part.parse().map_err(|_| bad)?;
    }
    if parts.next().is_some() {
        return Err(bad);
    }
    Ok(Ipv4(bytes))
}

/// An optional address (the router, the name server): empty is none.
pub fn parse_optional(text: &str, field: Field) -> Result<Ipv4, Problem> {
    if text.trim().is_empty() {
        Ok(Ipv4::NONE)
    } else {
        parse_address(text, field)
    }
}

/// A prefix as typed: "24", "/24", or a mask whose ones all come first
/// ("255.255.255.0"); 1 to PREFIX_MOST bits.
pub fn parse_prefix(text: &str) -> Result<u8, Problem> {
    let text = text.trim();
    let text = text.strip_prefix('/').unwrap_or(text);
    let bits = if text.contains('.') {
        let mask = parse_address(text, Field::Address).map_err(|_| Problem::NotAPrefix)?.to_u32();
        // Ones then zeros: its complement plus one is a power of two.
        let ones = mask.leading_ones();
        if mask.checked_shl(ones).unwrap_or(0) != 0 {
            return Err(Problem::NotAPrefix);
        }
        ones as u8
    } else {
        // As an address's numbers: no leading zero ("08" is refused).
        if text.is_empty() || text.len() > 2 || !text.bytes().all(|c| c.is_ascii_digit()) || (text.len() == 2 && text.starts_with('0')) {
            return Err(Problem::NotAPrefix);
        }
        text.parse().map_err(|_| Problem::NotAPrefix)?
    };
    if (1..=PREFIX_MOST).contains(&bits) {
        Ok(bits)
    } else {
        Err(Problem::NotAPrefix)
    }
}

/// Whether a machine may have `address`.
pub fn usable(address: Ipv4) -> Result<(), Unusable> {
    match address.0[0] {
        0 => Err(Unusable::ThisNetwork),
        127 => Err(Unusable::Loopback),
        224..=239 => Err(Unusable::Multicast),
        240..=255 => Err(Unusable::Reserved),
        _ => Ok(()),
    }
}

/// An interface's IPv4 set by hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Manual {
    pub address: Ipv4,
    pub prefix: u8,
    /// The router, the default by way of it; NONE for none (a network of
    /// its own, nothing beyond it).
    pub router: Ipv4,
    /// NONE for none.
    pub name_server: Ipv4,
}

impl Manual {
    /// The four fields as typed, read and checked.
    pub fn from_text(address: &str, prefix: &str, router: &str, name_server: &str) -> Result<Manual, Problem> {
        let manual = Manual {
            address: parse_address(address, Field::Address)?,
            prefix: parse_prefix(prefix)?,
            router: parse_optional(router, Field::Router)?,
            name_server: parse_optional(name_server, Field::NameServer)?,
        };
        manual.check()?;
        Ok(manual)
    }

    /// Whether it is a setting a machine can have - the service checks
    /// again what it is sent, whoever sent it.
    pub fn check(&self) -> Result<(), Problem> {
        usable(self.address).map_err(|why| Problem::Unusable(Field::Address, why))?;
        if !(1..=PREFIX_MOST).contains(&self.prefix) {
            return Err(Problem::NotAPrefix);
        }
        let network = Ipv4::from_u32(self.address.to_u32() & Ipv4::mask(self.prefix));
        let broadcast = self.address.network_broadcast(self.prefix);
        if self.address == network {
            return Err(Problem::NetworkAddress);
        }
        if self.address == broadcast {
            return Err(Problem::BroadcastAddress);
        }
        if self.router != Ipv4::NONE {
            usable(self.router).map_err(|why| Problem::Unusable(Field::Router, why))?;
            if !self.address.same_network(self.router, self.prefix) {
                return Err(Problem::RouterElsewhere);
            }
            if self.router == self.address {
                return Err(Problem::RouterIsThisMachine);
            }
            if self.router == network || self.router == broadcast {
                return Err(Problem::RouterNotAMachine);
            }
        }
        if self.name_server != Ipv4::NONE {
            usable(self.name_server).map_err(|why| Problem::Unusable(Field::NameServer, why))?;
            // On another network it may be anything usable; on this one
            // not the machine, nor the network's own or broadcast.
            if self.name_server == self.address || self.name_server == network || self.name_server == broadcast {
                return Err(Problem::NameServerNotAMachine);
            }
        }
        Ok(())
    }
}

/// What an administrator asks for an interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wanted {
    /// DHCP's address again: asked of the network.
    Dhcp,
    Manual(Manual),
}

/// Why a request was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Only on "net.admin".
    NotAllowed,
    /// No such interface, a trial longer than TRIAL_MAX_SECONDS, or a
    /// setting with a problem.
    Bad(Option<Problem>),
    /// A trial is running on it: confirmed or undone first.
    Busy,
    /// No trial is running on it - never one, or it ran out and was
    /// undone (which is what a late "keep" must hear).
    NoTrial,
}

/// The last lease DHCP gave an interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lease {
    pub server: Ipv4,
    pub seconds: u32,
}

/// An interface's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
struct State {
    /// Set by hand: no DHCP asked for it, whatever its link does.
    manual: bool,
    /// Its name server: the one set by hand, or its lease's; NONE none.
    name_server: Ipv4,
    /// Its last lease; None when set by hand, or none was had.
    lease: Option<Lease>,
}

/// A trial: what to put back, and when.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Trial<T> {
    /// The service's own (its stack's configuration before).
    before: T,
    /// This table's, before.
    state: State,
    /// In milliseconds of the service's clock.
    ends: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Entry<T> {
    state: State,
    trial: Option<Trial<T>>,
}

impl<T> Default for Entry<T> {
    fn default() -> Self {
        Entry { state: State::default(), trial: None }
    }
}

/// What the service says of an interface (its ADDRESSING answer).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Described {
    pub manual: bool,
    /// Seconds left of a trial, rounded up; 0 for none.
    pub trial_left: u16,
    pub name_server: Ipv4,
    pub lease: Option<Lease>,
}

/// Every interface's state, by its number.
#[derive(Clone, Debug)]
pub struct Table<T, const N: usize> {
    entries: [Entry<T>; N],
}

impl<T: Copy, const N: usize> Default for Table<T, N> {
    fn default() -> Self {
        Table { entries: [Entry::default(); N] }
    }
}

impl<T: Copy, const N: usize> Table<T, N> {
    /// `wanted` for interface `on` (of `interfaces` the service has),
    /// asked on "net.admin" if `admin`; a trial of `trial` seconds (0:
    /// for good at once), starting `now` (ms). `before` is what the
    /// service has now, to put back if the trial is not confirmed. Ok:
    /// the service then does it - sets the address, or asks DHCP.
    #[allow(clippy::too_many_arguments)]
    pub fn set(&mut self, admin: bool, on: usize, interfaces: usize, wanted: Wanted, trial: u16, now: u64, before: T) -> Result<(), Refused> {
        // The right first: nothing is looked at for a channel without it.
        if !admin {
            return Err(Refused::NotAllowed);
        }
        if on >= interfaces.min(N) || trial > TRIAL_MAX_SECONDS {
            return Err(Refused::Bad(None));
        }
        if let Wanted::Manual(manual) = wanted {
            manual.check().map_err(|problem| Refused::Bad(Some(problem)))?;
        }
        let entry = &mut self.entries[on];
        if entry.trial.is_some() {
            return Err(Refused::Busy);
        }
        let was = entry.state;
        entry.state = match wanted {
            Wanted::Manual(manual) => State { manual: true, name_server: manual.name_server, lease: None },
            // DHCP's, once it answers (`leased`); until then what it had.
            Wanted::Dhcp => State { manual: false, ..was },
        };
        entry.trial = (trial > 0).then_some(Trial { before, state: was, ends: now + u64::from(trial) * 1000 });
        Ok(())
    }

    /// The trial on interface `on` (of `interfaces`) kept (`keep`) or
    /// undone `now` (ms), asked on "net.admin" if `admin`. Undone: what
    /// to put back. A trial whose end has passed is not kept, though
    /// `due` has not undone it yet (a request handled later in the same
    /// turn of the service's loop): NoTrial, and `due` undoes it - a late
    /// "keep" is never taken for a kept one.
    pub fn confirm(&mut self, admin: bool, on: usize, interfaces: usize, keep: bool, now: u64) -> Result<Option<T>, Refused> {
        if !admin {
            return Err(Refused::NotAllowed);
        }
        if on >= interfaces.min(N) {
            return Err(Refused::Bad(None));
        }
        let entry = &mut self.entries[on];
        if entry.trial.is_none_or(|trial| trial.ends <= now) {
            return Err(Refused::NoTrial);
        }
        let trial = entry.trial.take().ok_or(Refused::NoTrial)?;
        if keep {
            return Ok(None);
        }
        entry.state = trial.state;
        Ok(Some(trial.before))
    }

    /// A trial that has run out at `now`, undone: its interface and what
    /// to put back. Called until None.
    pub fn due(&mut self, now: u64) -> Option<(usize, T)> {
        let on = self.entries.iter().position(|entry| entry.trial.is_some_and(|trial| trial.ends <= now))?;
        let trial = self.entries[on].trial.take()?;
        self.entries[on].state = trial.state;
        Some((on, trial.before))
    }

    /// When the next trial runs out, if one is running.
    pub fn next_end(&self) -> Option<u64> {
        self.entries.iter().filter_map(|entry| entry.trial.map(|trial| trial.ends)).min()
    }

    /// Whether interface `on`'s address is set by hand: DHCP is not asked
    /// for it (its link back, a Wi-Fi network joined) - nor its answer
    /// taken.
    pub fn manual(&self, on: usize) -> bool {
        self.entries.get(on).is_some_and(|entry| entry.state.manual)
    }

    /// Its name server: the one set by hand, or its lease's.
    pub fn name_server(&self, on: usize) -> Ipv4 {
        self.entries.get(on).map_or(Ipv4::NONE, |entry| entry.state.name_server)
    }

    /// DHCP gave interface `on` a lease (the service took it: the
    /// interface is not set by hand).
    pub fn leased(&mut self, on: usize, lease: Lease, name_server: Option<Ipv4>) {
        if let Some(entry) = self.entries.get_mut(on).filter(|entry| !entry.state.manual) {
            entry.state.lease = Some(lease);
            entry.state.name_server = name_server.unwrap_or(Ipv4::NONE);
        }
    }

    /// Interface `on`'s card gone, or another in its place: DHCP's again,
    /// nothing kept of the old one's - a trial on it let go, nothing put
    /// back (there is nothing to put it back on).
    pub fn forget(&mut self, on: usize) {
        if let Some(entry) = self.entries.get_mut(on) {
            *entry = Entry::default();
        }
    }

    /// What is said of interface `on` at `now`.
    pub fn describe(&self, on: usize, now: u64) -> Described {
        let entry = self.entries.get(on).copied().unwrap_or_default();
        let trial_left = entry.trial.map_or(0, |trial| trial.ends.saturating_sub(now).div_ceil(1000).clamp(1, u64::from(TRIAL_MAX_SECONDS)) as u16);
        Described { manual: entry.state.manual, trial_left, name_server: entry.state.name_server, lease: entry.state.lease }
    }
}

#[cfg(test)]
mod tests;
