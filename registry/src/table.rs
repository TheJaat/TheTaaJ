//! The registry's memory: the services, and the namespaces.
//!
//! Generic over what a handle is, so that the host tests can use
//! numbers where the program uses kernel handles. The table never
//! closes or copies a handle: whatever it stops holding it gives back,
//! and the program does what must be done with it.

use alloc::string::String;
use alloc::vec::Vec;

use crate::protocol::{carried, carried_service, code_named, valid_name, well_carried, withheld, CARRIED_PREFIX, GIVEN_MAX, GIVE_NAME};

/// Most services registered at once. (It was 32: the keyring's two
/// names, K182, made 34 with init's, and the last two registered -
/// init.services and init.power - were dropped, with one line in the
/// log; `service` and `poweroff` then found nothing. It was 64 until
/// usb-hotplug-fix-1: stack-night-2's build-code.carry and gpio.pins
/// made 63 names at boot, and a stick plugged in had its `usb.disk`
/// registered and its `usb.disk.look` dropped. 128 holds the 77 names
/// init may register - every service file's, init.conf's, and seven
/// sticks' two each - which servicefile's every_name_fits_the_registry
/// counts.)
pub const SERVICES_MAX: usize = 128;
/// Most namespaces. It was 30 while the program waited on every client
/// channel and the admin channel with one object_wait, which takes 32
/// things at most; since K286 it waits on a port. 256: each namespace is
/// a handle of the registry's, with up to two given to it (K108,
/// GIVEN_TOTAL_MAX) - 256 + 516 + SERVICES_MAX (128), and a few of its
/// own, within a process's 1024.
pub const NAMESPACES_MAX: usize = 256;
/// Most names in one namespace: as many as there may be services.
/// (It was 16, and the shell's namespace reached 17 with "audio",
/// K47: the registry refused the whole namespace, and the shell found
/// nothing - not even its keyboard.)
pub const NAMES_MAX: usize = SERVICES_MAX;
/// Most handles given (GIVE, K108) held at once, all namespaces
/// together: two for each namespace there may be, and room to spare.
pub const GIVEN_TOTAL_MAX: usize = 2 * NAMESPACES_MAX + 4;

struct Service<H> {
    name: String,
    handle: H,
    /// The rights a client's copy is to have.
    rights: u32,
}

struct Namespace<H> {
    label: String,
    /// The names that exist here, each with the service it means - the
    /// name it was registered under. In a namespace init made the two
    /// are the same; in a narrowed one they need not be.
    names: Vec<(String, String)>,
    /// The receiving end of the client's channel.
    channel: H,
    /// Whether a client asked for it (NARROW, GIVE), and not init. Such
    /// a one is never replaced by label: two programs may be called `ls`.
    narrowed: bool,
    /// Whether its client may GIVE (K108): init made it, with GIVE_NAME
    /// among its names. Never so for a namespace a client asked for.
    may_give: bool,
}

/// Why a lookup found nothing. The client is told only "not found"
/// either way; the difference is for the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Miss {
    /// The name is not in the client's namespace.
    NotInNamespace,
    /// It is, but nothing is registered under it - the service has not
    /// started, or the machine has no such device.
    NotRegistered,
}

impl Miss {
    /// Whether the registry says this miss in the log. Every program
    /// asks at its start for the services `taaj::with_mounts` mounts
    /// (/tmp, /mnt, /dev, /system, /proc), given or not: `probed` are
    /// their names. A probed name outside the namespace is the program
    /// finding out it was not given that one, said for every program
    /// started, so it is not said (MaK-WSL's mail 341, (b)). Any other
    /// name outside it is a program asking for what it was not given,
    /// and is said; so is a name inside it that nothing answers to, even
    /// a probed one - a service that did not start.
    pub fn is_said(self, name: &str, probed: &[&str]) -> bool {
        !(self == Miss::NotInNamespace && probed.contains(&name))
    }
}

pub struct Table<H> {
    services: Vec<Service<H>>,
    /// The handles given with GIVE (K108), each under a name of the
    /// table's own making, "#N" - not a valid name, so init can neither
    /// register nor withdraw one, and only a namespace that was given
    /// it (or narrowed from one that was) means it. Each is held while
    /// a namespace means it (`release`).
    given: Vec<Service<H>>,
    /// The next given handle's number.
    next_given: u64,
    namespaces: Vec<Namespace<H>>,
}

/// Why a GIVE was refused, with every handle it brought handed back:
/// the new namespace's channel, then the given handles in their order.
pub type Refused<H> = (H, Vec<H>);

// Written out, not derived: `#[derive(Default)]` would demand that H
// have a default too, and an empty table holds no H at all.
impl<H> Default for Table<H> {
    fn default() -> Self {
        Table { services: Vec::new(), given: Vec::new(), next_given: 0, namespaces: Vec::new() }
    }
}

impl<H> Table<H> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Makes `handle` what `name` means. `Ok(Some(old))` if the name
    /// meant something before - the old handle, no longer held.
    /// `Err(handle)` if the name is not valid or the table is full:
    /// the handle was not taken.
    pub fn register(&mut self, name: &str, handle: H, rights: u32) -> Result<Option<H>, H> {
        // Never under a carried name (k261-cargo-2): one means its own
        // service (`protocol::carried_service`), registered under that.
        if !valid_name(name) || name.starts_with(CARRIED_PREFIX) {
            return Err(handle);
        }
        if let Some(service) = self.services.iter_mut().find(|service| service.name == name) {
            service.rights = rights;
            // `replace` puts the new handle in and returns the old.
            return Ok(Some(core::mem::replace(&mut service.handle, handle)));
        }
        if self.services.len() == SERVICES_MAX {
            return Err(handle);
        }
        self.services.push(Service { name: String::from(name), handle, rights });
        Ok(None)
    }

    /// Why `register(name, ..)` was just refused, for the registry's
    /// line (usb-hotplug-fix-1: "no room, or a bad name" said neither
    /// which, nor the name - a stick's second name was dropped unseen).
    /// Asked after the refusal: the table is as it was then.
    pub fn register_refused(&self, name: &str) -> &'static str {
        if !valid_name(name) || name.starts_with(CARRIED_PREFIX) {
            "a bad name"
        } else if self.services.len() >= SERVICES_MAX && !self.services.iter().any(|service| service.name == name) {
            "no room: the table holds SERVICES_MAX services"
        } else {
            "refused"
        }
    }

    /// Why `add_namespace(label, names, ..)` was just refused, as
    /// `register_refused`.
    pub fn namespace_refused(&self, label: &str, names: &[&str]) -> &'static str {
        if !valid_name(label) {
            "a bad label"
        } else if names.len() > NAMES_MAX {
            "more names than NAMES_MAX"
        } else if !names.iter().all(|name| valid_name(name) && well_carried(name)) {
            "a bad name among its names"
        } else if self.namespaces.len() >= NAMESPACES_MAX && !self.namespaces.iter().any(|namespace| !namespace.narrowed && namespace.label == label) {
            "no room: the table holds NAMESPACES_MAX namespaces"
        } else {
            "refused"
        }
    }

    /// `name` means nothing from now on (WITHDRAW): its handle, which
    /// the table no longer holds - for the caller to close, its copy
    /// only - or None if nothing was registered under it. Namespaces
    /// keep the name: a lookup finds it not registered, as before the
    /// service started, and registering it again makes it findable.
    pub fn withdraw(&mut self, name: &str) -> Option<H> {
        let at = self.services.iter().position(|service| service.name == name)?;
        Some(self.services.remove(at).handle)
    }

    /// Adds a namespace: a client's channel, and the names that exist
    /// on it. `Ok(Some(old))` if there was a namespace with this label:
    /// it is replaced, and its channel is no longer held.
    /// `Err(channel)` if a name is not valid, there are too many, or
    /// the table is full.
    ///
    /// A carried name (k261-cargo-2) means its own service
    /// (`protocol::carried_service`): the shell's `carried.build-code` is
    /// `build-code.carry`, init's channel to ask for build-code for the
    /// system's rustc on (cargo's manifest says `carries build-code`).
    /// init is the only maker of carried names; `carried.` and
    /// `carried.carried.x` are refused.
    pub fn add_namespace(&mut self, label: &str, names: &[&str], channel: H) -> Result<Option<H>, H> {
        if !valid_name(label) || names.len() > NAMES_MAX || !names.iter().all(|name| valid_name(name) && well_carried(name)) {
            return Err(channel);
        }
        let may_give = names.contains(&GIVE_NAME);
        let names = names.iter().map(|&name| (String::from(name), carried_service(name).unwrap_or_else(|| String::from(name)))).collect();
        if let Some(namespace) = self.namespaces.iter_mut().find(|namespace| !namespace.narrowed && namespace.label == label) {
            namespace.names = names;
            namespace.may_give = may_give;
            return Ok(Some(core::mem::replace(&mut namespace.channel, channel)));
        }
        if self.namespaces.len() == NAMESPACES_MAX {
            return Err(channel);
        }
        self.namespaces.push(Namespace { label: String::from(label), names, channel, narrowed: false, may_give });
        Ok(None)
    }

    /// Adds a namespace made from the one at `index`: each of `names`
    /// is a name it is to have, and the name in the namespace at
    /// `index` that it is to mean. `Err(channel)` if one of those is
    /// not there - a client cannot give away what it cannot find - or
    /// a name is not valid, there are too many, or the table is full.
    ///
    /// What is recorded is the *service* each name means, looked up
    /// now: the new namespace does not depend on the old one staying.
    /// GIVE_NAME is never handed on, under any name.
    pub fn narrow(&mut self, index: usize, label: &str, names: &[(&str, &str)], channel: H) -> Result<(), H> {
        if !valid_name(label) || names.len() > NAMES_MAX || self.namespaces.len() == NAMESPACES_MAX {
            return Err(channel);
        }
        match self.narrowed(index, names) {
            Some(meant) => {
                self.namespaces.push(Namespace { label: String::from(label), names: meant, channel, narrowed: true, may_give: false });
                Ok(())
            }
            None => Err(channel),
        }
    }

    /// `names` (new, old) as the namespace at `index` means them: each
    /// new name with the service its old one means. None if one is not
    /// there, a new name is not valid, or GIVE_NAME is either.
    fn narrowed(&self, index: usize, names: &[(&str, &str)]) -> Option<Vec<(String, String)>> {
        let from = self.namespaces.get(index)?;
        let mut meant = Vec::new();
        for &(new, old) in names {
            if new == GIVE_NAME || old == GIVE_NAME || !valid_name(new) {
                return None;
            }
            // A carried name (k261-cargo-1) is handed on as itself, under
            // no other name - and never as what it carries (k261-cargo-2,
            // second review: `build-code` from `carried.build-code` made
            // the carried name a formality - its holder could narrow
            // build-code for itself). Never made from a plain name: only
            // init makes carried names. Nor `carried.carried.x`.
            let marked = |name: &str| name.starts_with(CARRIED_PREFIX);
            if (marked(old) || marked(new)) && !(new == old && carried(old).is_some()) {
                return None;
            }
            let (_, service) = from.names.iter().find(|(name, _)| name == old)?;
            // build-code and a carried name's service by no other name
            // (k261-cargo-2, second review).
            if !code_named(new, service) {
                return None;
            }
            meant.push((String::from(new), service.clone()));
        }
        Some(meant)
    }

    /// GIVE (K108, users-2): a namespace for a user's session, from the
    /// one at `index` - which init must have made with GIVE_NAME in it.
    /// `given` are names it is to have, each meaning a handle that comes
    /// with it and the rights a client's copy is to carry; `names` are
    /// narrowed as NARROW's. No name twice. `Err` hands back every
    /// handle, untouched: the asker may not give, a name is not valid or
    /// not there, or there are too many.
    pub fn give(&mut self, index: usize, label: &str, given: Vec<(&str, H, u32)>, names: &[(&str, &str)], channel: H) -> Result<(), Refused<H>> {
        let allowed = self.namespaces.get(index).is_some_and(|from| from.may_give && !from.narrowed);
        let new_names = || given.iter().map(|(name, _, _)| *name).chain(names.iter().map(|(new, _)| *new));
        let distinct = new_names().enumerate().all(|(at, name)| !new_names().take(at).any(|before| before == name));
        let fits = given.len() <= GIVEN_MAX
            && given.len() + names.len() <= NAMES_MAX
            && self.namespaces.len() < NAMESPACES_MAX
            && self.given.len() + given.len() <= GIVEN_TOTAL_MAX;
        // No handle given under a carried name (k261-cargo-2): only init
        // makes those; nor as build-code, which is imaged's alone.
        let valid = valid_name(label) && given.iter().all(|(name, _, _)| valid_name(name) && *name != GIVE_NAME && !withheld(name)) && distinct;
        let narrowed = if allowed && fits && valid { self.narrowed(index, names) } else { None };
        let Some(mut meant) = narrowed else {
            return Err((channel, given.into_iter().map(|(_, handle, _)| handle).collect()));
        };
        for (name, handle, rights) in given {
            let service = alloc::format!("#{}", self.next_given);
            self.next_given += 1;
            meant.push((String::from(name), service.clone()));
            self.given.push(Service { name: service, handle, rights });
        }
        self.namespaces.push(Namespace { label: String::from(label), names: meant, channel, narrowed: true, may_give: false });
        Ok(())
    }

    /// The given handles no namespace means any more - their last one
    /// has gone: no longer held, for the caller to close.
    pub fn release(&mut self) -> Vec<H> {
        let mut released = Vec::new();
        let mut at = 0;
        while at < self.given.len() {
            let name = &self.given[at].name;
            if self.namespaces.iter().any(|namespace| namespace.names.iter().any(|(_, service)| service == name)) {
                at += 1;
            } else {
                released.push(self.given.remove(at).handle);
            }
        }
        released
    }

    /// The service a namespace's name means: registered by init, or given.
    fn service(&self, meant: &str) -> Option<&Service<H>> {
        self.services.iter().chain(self.given.iter()).find(|service| service.name == meant)
    }

    /// The given handles the namespace at `index` means, in the order
    /// `describe` numbers them ("#0", "#1", ...).
    fn given_order(&self, index: usize) -> Vec<usize> {
        let mut order = Vec::new();
        for (_, service) in self.namespaces.get(index).map_or(&[][..], |namespace| &namespace.names[..]) {
            if let Some(at) = self.given.iter().position(|given| given.name == *service) {
                if !order.contains(&at) {
                    order.push(at);
                }
            }
        }
        order
    }

    /// The given handles the namespace at `index` means, in the order
    /// its description numbers them: for the hold to keep with it.
    pub fn given_of(&self, index: usize) -> Vec<&H> {
        self.given_order(index).into_iter().map(|at| &self.given[at].handle).collect()
    }

    /// What the narrowed namespace at `index` is, in bytes, for a
    /// registry started again to make it anew (registry-hold-1): its
    /// label, then each name and the service it means, each ending in a
    /// zero byte. None if init made it (init says those again itself).
    /// A name meaning a given handle (K108) has "#K" for its service:
    /// the Kth of `given_of`, kept beside the bytes.
    pub fn describe(&self, index: usize) -> Option<Vec<u8>> {
        let namespace = self.namespaces.get(index).filter(|namespace| namespace.narrowed)?;
        let order = self.given_order(index);
        let mut bytes = Vec::new();
        let mut word = |text: &str| {
            bytes.extend_from_slice(text.as_bytes());
            bytes.push(0);
        };
        word(&namespace.label);
        for (name, service) in &namespace.names {
            word(name);
            match self.given.iter().position(|given| given.name == *service) {
                Some(at) => word(&alloc::format!("#{}", order.iter().position(|&o| o == at).unwrap_or(0))),
                None => word(service),
            }
        }
        Some(bytes)
    }

    /// The narrowed namespace `described`, answered on `channel` again.
    /// `Err(channel)` if the bytes are not `describe`'s, or the table is
    /// full.
    pub fn restore(&mut self, described: &[u8], channel: H) -> Result<(), H> {
        self.restore_given(described, channel, Vec::new()).map_err(|(channel, _)| channel)
    }

    /// `restore`, with the given handles kept beside the description
    /// (K108), each with the rights a client's copy is to carry: "#K" is
    /// the Kth. One the description does not mean is held only until
    /// the next `release`.
    pub fn restore_given(&mut self, described: &[u8], channel: H, given: Vec<(H, u32)>) -> Result<(), Refused<H>> {
        let words = described.strip_suffix(&[0]).and_then(|bytes| bytes.split(|&b| b == 0).map(|word| core::str::from_utf8(word).ok()).collect::<Option<Vec<_>>>());
        let refuse = |channel, given: Vec<(H, u32)>| Err((channel, given.into_iter().map(|(handle, _)| handle).collect()));
        let Some((label, names)) = words.as_deref().and_then(|words| words.split_first()) else { return refuse(channel, given) };
        let (pairs, odd) = names.as_chunks::<2>();
        let kth = |service: &str| service.strip_prefix('#').and_then(|k| k.parse::<usize>().ok()).filter(|&k| k < given.len());
        let valid = valid_name(label)
            && odd.is_empty()
            && pairs.len() <= NAMES_MAX
            && given.len() <= GIVEN_MAX
            && pairs.iter().all(|&[name, service]| valid_name(name) && well_carried(name) && code_named(name, service) && name != GIVE_NAME && (valid_name(service) || kth(service).is_some()));
        if !valid || self.namespaces.len() == NAMESPACES_MAX || self.given.len() + given.len() > GIVEN_TOTAL_MAX {
            return refuse(channel, given);
        }
        let first = self.next_given;
        let names = pairs
            .iter()
            .map(|&[name, service]| (String::from(name), kth(service).map_or_else(|| String::from(service), |k| alloc::format!("#{}", first + k as u64))))
            .collect();
        for (handle, rights) in given {
            let service = alloc::format!("#{}", self.next_given);
            self.next_given += 1;
            self.given.push(Service { name: service, handle, rights });
        }
        self.namespaces.push(Namespace { label: String::from(*label), names, channel, narrowed: true, may_give: false });
        Ok(())
    }

    /// Forgets the namespace at `index` - its client has gone - and
    /// returns its channel. The namespaces after it move down one.
    pub fn remove_namespace(&mut self, index: usize) -> Option<H> {
        (index < self.namespaces.len()).then(|| self.namespaces.remove(index).channel)
    }

    /// The service `name`, as seen from the namespace at `index`: its
    /// handle, and the rights a copy is to carry.
    ///
    /// A carried name is found too (k261-cargo-2, second review): it
    /// means init's channel to ask on (`protocol::carried_service`),
    /// never what it carries.
    pub fn lookup(&self, index: usize, name: &str) -> Result<(&H, u32), Miss> {
        let meant = self.namespaces.get(index).and_then(|namespace| namespace.names.iter().find(|(allowed, _)| allowed == name));
        let Some((_, meant)) = meant else { return Err(Miss::NotInNamespace) };
        self.service(meant).map(|service| (&service.handle, service.rights)).ok_or(Miss::NotRegistered)
    }

    /// The names a lookup from the namespace at `index` would find, in
    /// the namespace's order - and every withheld name it holds
    /// (`protocol::withheld`), registered or not (k261-cargo-2, second
    /// review): libc's posix_spawn decides what to hand down by this
    /// list, and must see build-code held while imaged restarts.
    pub fn list(&self, index: usize) -> Vec<&str> {
        let names = self.namespaces.get(index).map_or(&[][..], |namespace| &namespace.names[..]);
        names
            .iter()
            .filter(|(name, meant)| self.service(meant).is_some() || withheld(name))
            .map(|(name, _)| name.as_str())
            .collect()
    }

    /// Whose namespace the one at `index` is.
    pub fn label(&self, index: usize) -> &str {
        self.namespaces.get(index).map_or("?", |namespace| namespace.label.as_str())
    }

    /// The client channels, in the order of their indexes.
    pub fn channels(&self) -> impl Iterator<Item = &H> {
        self.namespaces.iter().map(|namespace| &namespace.channel)
    }

    pub fn service_count(&self) -> usize {
        self.services.len()
    }

    pub fn namespace_count(&self) -> usize {
        self.namespaces.len()
    }

    /// How many given handles are held (K108).
    pub fn given_count(&self) -> usize {
        self.given.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_probed_name_not_given_is_not_said_but_every_other_miss_is() {
        let probed = ["tmp", "tmp.look", "mnt", "mnt.look", "dev", "packages", "proc"];
        assert!(!Miss::NotInNamespace.is_said("mnt", &probed));
        assert!(!Miss::NotInNamespace.is_said("packages", &probed));
        assert!(Miss::NotInNamespace.is_said("disk", &probed), "not a probe: a program asking for what it was not given");
        assert!(Miss::NotInNamespace.is_said("mnt.lookx", &probed), "only the names themselves");
        assert!(Miss::NotRegistered.is_said("mnt", &probed), "given, and nothing answers: a service that did not start");
        assert!(Miss::NotInNamespace.is_said("mnt", &[]));
    }

    /// A table as init would fill it: handles are numbers here.
    fn filled() -> Table<u32> {
        let mut table = Table::new();
        assert_eq!(table.register("files", 10, 1), Ok(None));
        assert_eq!(table.register("files.look", 11, 1), Ok(None));
        assert_eq!(table.register("disk", 12, 3), Ok(None));
        assert_eq!(table.add_namespace("shell", &["files", "files.look", "display"], 100), Ok(None));
        assert_eq!(table.add_namespace("fs", &["disk"], 101), Ok(None));
        table
    }

    /// usb-hotplug-fix-1: a refusal says which it was - a bad name or a
    /// full table - for the line that names what was dropped.
    #[test]
    fn a_refusal_says_why() {
        let mut table = filled();
        assert_eq!(table.register("Bad", 20, 1), Err(20));
        assert_eq!(table.register_refused("Bad"), "a bad name");
        assert_eq!(table.register_refused("carried.build-code"), "a bad name");
        for n in table.services.len()..SERVICES_MAX {
            assert_eq!(table.register(&alloc::format!("s{n}"), 30, 1), Ok(None));
        }
        assert_eq!(table.register("one.more", 21, 1), Err(21));
        assert_eq!(table.register_refused("one.more"), "no room: the table holds SERVICES_MAX services");
        // A name already there is replaced, full or not: never "no room".
        assert_eq!(table.register("files", 22, 1), Ok(Some(10)));
        assert_eq!(table.register_refused("files"), "refused");
        assert_eq!(table.register_refused("Bad name"), "a bad name", "a bad name before a full table");

        assert_eq!(table.add_namespace("Bad", &["files"], 200), Err(200));
        assert_eq!(table.namespace_refused("Bad", &["files"]), "a bad label");
        let many: Vec<String> = (0..=NAMES_MAX).map(|n| alloc::format!("n{n}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        assert_eq!(table.add_namespace("big", &many, 201), Err(201));
        assert_eq!(table.namespace_refused("big", &many), "more names than NAMES_MAX");
        assert_eq!(table.namespace_refused("ok", &["files", "Bad"]), "a bad name among its names");
        for n in table.namespaces.len()..NAMESPACES_MAX {
            assert_eq!(table.add_namespace(&alloc::format!("c{n}"), &["files"], 300), Ok(None));
        }
        assert_eq!(table.add_namespace("late", &["files"], 202), Err(202));
        assert_eq!(table.namespace_refused("late", &["files"]), "no room: the table holds NAMESPACES_MAX namespaces");
        assert_eq!(table.namespace_refused("shell", &["files"]), "refused", "a label there is replaced, full or not");
    }

    #[test]
    fn a_client_finds_what_is_in_its_namespace() {
        let table = filled();
        assert_eq!(table.lookup(0, "files"), Ok((&10, 1)));
        assert_eq!(table.lookup(0, "files.look"), Ok((&11, 1)));
        assert_eq!(table.lookup(1, "disk"), Ok((&12, 3)));
    }

    #[test]
    fn a_name_outside_the_namespace_is_not_there() {
        let table = filled();
        // The disk is registered - but not for the shell.
        assert_eq!(table.lookup(0, "disk"), Err(Miss::NotInNamespace));
        assert_eq!(table.lookup(1, "files"), Err(Miss::NotInNamespace));
        assert_eq!(table.lookup(0, "nosuch"), Err(Miss::NotInNamespace));
        assert_eq!(table.lookup(0, ""), Err(Miss::NotInNamespace));
        // And a namespace that does not exist has nothing in it.
        assert_eq!(table.lookup(7, "files"), Err(Miss::NotInNamespace));
    }

    #[test]
    fn a_name_allowed_but_not_registered_is_not_there_either() {
        let mut table = filled();
        assert_eq!(table.lookup(0, "display"), Err(Miss::NotRegistered));
        // Until it is: services may register after the namespace is made.
        assert_eq!(table.register("display", 13, 1), Ok(None));
        assert_eq!(table.lookup(0, "display"), Ok((&13, 1)));
    }

    #[test]
    fn the_list_is_what_a_lookup_would_find() {
        let mut table = filled();
        assert_eq!(table.list(0), ["files", "files.look"]);
        assert_eq!(table.list(1), ["disk"]);
        assert!(table.list(7).is_empty());
        table.register("display", 13, 1).unwrap();
        assert_eq!(table.list(0), ["files", "files.look", "display"]);
    }

    #[test]
    fn registering_again_replaces_and_returns_the_old_handle() {
        let mut table = filled();
        assert_eq!(table.register("files", 20, 7), Ok(Some(10)));
        assert_eq!(table.lookup(0, "files"), Ok((&20, 7)));
        assert_eq!(table.service_count(), 3);
    }

    #[test]
    fn a_namespace_with_a_label_in_use_replaces_it() {
        let mut table = filled();
        assert_eq!(table.add_namespace("shell", &["disk"], 200), Ok(Some(100)));
        assert_eq!(table.namespace_count(), 2);
        // Its place - its index - is kept; its names are the new ones.
        assert_eq!(table.label(0), "shell");
        assert_eq!(table.lookup(0, "disk"), Ok((&12, 3)));
        assert_eq!(table.lookup(0, "files"), Err(Miss::NotInNamespace));
        assert_eq!(table.channels().copied().collect::<Vec<_>>(), [200, 101]);
    }

    #[test]
    fn a_removed_namespace_gives_its_channel_back() {
        let mut table = filled();
        assert_eq!(table.remove_namespace(0), Some(100));
        assert_eq!(table.remove_namespace(5), None);
        // The one after it moved down.
        assert_eq!(table.label(0), "fs");
        assert_eq!(table.lookup(0, "disk"), Ok((&12, 3)));
        assert_eq!(table.namespace_count(), 1);
    }

    #[test]
    fn a_narrowed_namespace_has_fewer_names_and_may_rename_them() {
        let mut table = filled();
        // The shell (0) makes one for `ls`: "files", meaning files.look.
        assert_eq!(table.narrow(0, "ls", &[("files", "files.look")], 300), Ok(()));
        assert_eq!(table.label(2), "ls");
        assert_eq!(table.lookup(2, "files"), Ok((&11, 1))); // the read-only channel
        assert_eq!(table.lookup(2, "files.look"), Err(Miss::NotInNamespace));
        assert_eq!(table.lookup(2, "disk"), Err(Miss::NotInNamespace));
        assert_eq!(table.list(2), ["files"]);
        // And the shell's own is as it was.
        assert_eq!(table.lookup(0, "files"), Ok((&10, 1)));
    }

    /// k261-cargo-1: cargo's namespace has `carried.build-code`, handed on
    /// as itself and under no other name. k261-cargo-2: init alone makes
    /// it (the shell's namespace); nobody makes one from a plain name.
    /// k261-cargo-2's second review: it means init's channel to ask on,
    /// `build-code.carry` - found by a lookup, never build-code - and a
    /// NARROW never turns it into `build-code`, for anyone.
    #[test]
    fn a_carried_name_is_init_s_channel_never_what_it_carries() {
        let mut table = filled();
        assert_eq!(table.register("build-code", 13, 1), Ok(None));
        assert_eq!(table.register("build-code.carry", 14, 1), Ok(None));
        // init makes the shell's namespace (2) with carried.build-code,
        // meaning init's channel; and build-code too, as a namespace may.
        table.add_namespace("shell2", &["files", "build-code", "carried.build-code"], 102).unwrap();
        assert_eq!(table.lookup(2, "carried.build-code"), Ok((&14, 1)), "init's channel, not build-code");
        assert_eq!(table.list(2), ["files", "build-code", "carried.build-code"]);
        // The shell gives cargo (3) the carried name as itself.
        assert_eq!(table.narrow(2, "cargo", &[("files", "files"), ("carried.build-code", "carried.build-code")], 300), Ok(()));
        assert_eq!(table.lookup(3, "carried.build-code"), Ok((&14, 1)));
        assert_eq!(table.lookup(3, "build-code"), Err(Miss::NotInNamespace));
        assert_eq!(table.list(3), ["files", "carried.build-code"], "listed: how libc knows what it holds");
        // Never as build-code (the second review's finding 0): not for
        // rustc, not for the carrier itself - nobody.
        assert_eq!(table.narrow(3, "rustc", &[("files", "files"), ("build-code", "carried.build-code")], 301), Err(301));
        assert_eq!(table.narrow(2, "rustc", &[("build-code", "carried.build-code")], 302), Err(302));
        // Carried on as itself: the same channel.
        assert_eq!(table.narrow(3, "cargo2", &[("carried.build-code", "carried.build-code")], 303), Ok(()));
        assert_eq!(table.lookup(4, "carried.build-code"), Ok((&14, 1)));
        // Under any other name, or another name as carried: refused.
        assert_eq!(table.narrow(3, "sneak", &[("files.look", "carried.build-code")], 304), Err(304));
        assert_eq!(table.narrow(3, "sneak", &[("carried.files", "carried.build-code")], 305), Err(305));
        assert_eq!(table.narrow(2, "sneak", &[("carried.build-code", "files")], 306), Err(306));
        assert_eq!(table.narrow(2, "sneak", &[("carried.files", "build-code")], 307), Err(307));
        assert_eq!(table.narrow(2, "sneak", &[("carried.", "build-code")], 308), Err(308));
        assert_eq!(table.lookup(0, "carried."), Err(Miss::NotInNamespace));
        // Never made from a plain name - not by the shell, which holds
        // build-code.
        assert_eq!(table.narrow(2, "mint", &[("carried.build-code", "build-code")], 309), Err(309));
        assert_eq!(table.narrow(2, "mint", &[("files", "files"), ("carried.files", "files")], 311), Err(311), "one name refused refuses all");
        // Nor carried twice, nor carrying nothing - in NARROW or from init.
        assert_eq!(table.narrow(3, "twice", &[("carried.carried.build-code", "carried.build-code")], 312), Err(312));
        assert_eq!(table.narrow(3, "twice", &[("carried.build-code", "carried.carried.build-code")], 313), Err(313));
        assert_eq!(table.add_namespace("twice", &["files", "carried.carried.build-code"], 314), Err(314));
        assert_eq!(table.add_namespace("nothing", &["carried."], 315), Err(315));
        // Nor registered under a carried name.
        assert_eq!(table.register("carried.build-code", 15, 1), Err(15));
        // What a name carries, and the service it means.
        assert_eq!(crate::protocol::carried("carried.build-code"), Some("build-code"));
        assert_eq!(crate::protocol::carried("carried."), None);
        assert_eq!(crate::protocol::carried("carried.carried.x"), None);
        assert_eq!(crate::protocol::carried("build-code"), None);
        assert_eq!(crate::protocol::carried_service("carried.build-code").as_deref(), Some("build-code.carry"));
        assert_eq!(crate::protocol::carried_service("build-code"), None);
    }

    /// k261-cargo-2, second review: init's channel to ask on goes by its
    /// carried name alone - a plain name for it would be handed down by
    /// libc, which withholds by name, to every program a carrier starts.
    #[test]
    fn a_carried_name_s_service_is_never_renamed() {
        let mut table = filled();
        assert_eq!(table.register("build-code.carry", 14, 1), Ok(None));
        table.add_namespace("cargo", &["files", "carried.build-code"], 102).unwrap();
        assert_eq!(table.narrow(2, "evil", &[("foo", "carried.build-code")], 300), Err(300));
        assert_eq!(table.narrow(2, "evil", &[("build-code.carry", "carried.build-code")], 301), Err(301));
        // A namespace from init naming the service itself: refused when
        // restored, and found as nothing (its name is not the carried one).
        assert_eq!(table.restore(b"r foo build-code.carry ", 302), Err(302));
        assert_eq!(table.restore(b"r carried.build-code build-code ", 303), Err(303), "nor the carried name as build-code");
        assert_eq!(table.restore(b"r carried.build-code build-code.carry ", 304), Ok(()));
        assert_eq!(table.lookup(3, "carried.build-code"), Ok((&14, 1)));
        assert!(crate::protocol::code_named("carried.build-code", "build-code.carry"));
        assert!(!crate::protocol::code_named("carried.build-code", "build-code"));
        assert!(!crate::protocol::code_named("build-code", "build-code.carry"));
        assert!(!crate::protocol::code_named("carried.files", "build-code.carry"));
        assert!(!crate::protocol::code_named("files", "files.carry"));
        assert!(crate::protocol::code_named("files", "files"));
        assert!(!crate::protocol::code_named("carried.x", "x"));
    }

    /// k261-cargo-2, second review: build-code held but not registered
    /// (imaged not started yet, or restarting) is still listed - libc's
    /// posix_spawn decides by what LIST says is held, and a hidden
    /// build-code would let it hand the whole namespace down.
    #[test]
    fn a_withheld_name_is_listed_registered_or_not() {
        let mut table = filled();
        table.add_namespace("rustc", &["files", "build-code"], 102).unwrap();
        table.add_namespace("cargo", &["files", "carried.build-code", "nic"], 103).unwrap();
        assert_eq!(table.list(2), ["files", "build-code"], "build-code held, nothing registered under it");
        assert_eq!(table.list(3), ["files", "carried.build-code"], "the carried name too; nic, not registered, is not");
        assert_eq!(table.lookup(2, "build-code"), Err(Miss::NotRegistered));
    }

    /// k261-cargo-2, second review: build-code goes by no other name - a
    /// name meaning it is `build-code`, and that name means nothing else -
    /// so libc's check of the name cannot be passed by renaming it (`foo`
    /// meaning build-code).
    #[test]
    fn build_code_is_never_renamed() {
        let mut table = filled();
        assert_eq!(table.register("build-code", 13, 1), Ok(None));
        table.add_namespace("rustc", &["files", "build-code"], 102).unwrap();
        assert_eq!(table.narrow(2, "evil", &[("foo", "build-code")], 300), Err(300));
        assert_eq!(table.narrow(2, "evil", &[("files", "build-code")], 301), Err(301));
        assert_eq!(table.narrow(2, "evil", &[("build-code", "files")], 302), Err(302), "nor another service as build-code");
        assert_eq!(table.narrow(2, "linker", &[("build-code", "build-code"), ("files", "files")], 303), Ok(()), "as itself: still build-code");
        table.add_namespace("login", &[GIVE_NAME, "build-code"], 104).unwrap();
        let login = 4;
        assert_eq!(table.give(login, "s", alloc::vec![("build-code", 50, 1)], &[], 304), Err((304, alloc::vec![50])), "no handle given as build-code");
        assert_eq!(table.give(login, "s", alloc::vec![("files", 51, 1)], &[("x", "build-code")], 305), Err((305, alloc::vec![51])));
        // A restored namespace keeps the rule.
        assert_eq!(table.restore(b"r\0foo\0build-code\0", 306), Err(306));
        assert_eq!(table.restore(b"r\0build-code\0files\0", 307), Err(307));
        assert_eq!(table.restore(b"r\0build-code\0build-code\0", 308), Ok(()));
    }

    /// k261-cargo-2: a GIVE (the log-in's) hands a carried name on as
    /// itself, never makes one - from a plain name, or for a given handle.
    #[test]
    fn a_give_never_makes_a_carried_name() {
        let mut table = Table::new();
        assert_eq!(table.register("build-code", 13, 1), Ok(None));
        table.add_namespace("login", &[GIVE_NAME, "build-code", "carried.build-code"], 100).unwrap();
        assert!(table.give(0, "session-1", alloc::vec![("files", 50, 1)], &[("carried.build-code", "carried.build-code")], 101).is_ok());
        assert_eq!(table.list(1), ["carried.build-code", "files"], "as itself");
        assert_eq!(table.give(0, "session-2", alloc::vec![("files", 51, 1)], &[("carried.build-code", "build-code")], 102), Err((102, alloc::vec![51])));
        assert_eq!(table.give(0, "session-3", alloc::vec![("carried.files", 52, 1)], &[], 103), Err((103, alloc::vec![52])));
    }

    /// k261-cargo-2: LIST's reply never says OK for names it could not
    /// fit: a list cut to nothing would be an asker holding nothing.
    #[test]
    fn a_list_that_does_not_fit_is_refused() {
        use crate::protocol::{list_reply, NOT_FOUND, OK};
        let mut out = [0xffu8; 32];
        assert_eq!(list_reply(["files", "carried.build-code"].into_iter(), &mut out), 1 + 6 + 19);
        assert_eq!(&out[..26], b"\0files\0carried.build-code\0");
        assert_eq!(out[0], OK);
        let mut small = [0xffu8; 20];
        assert_eq!(list_reply(["files", "carried.build-code"].into_iter(), &mut small), 1);
        assert_eq!(small[0], NOT_FOUND);
        let mut empty = [0xffu8; 4];
        assert_eq!(list_reply(core::iter::empty(), &mut empty), 1, "no names: OK, nothing after");
        assert_eq!(empty[0], OK);
        assert_eq!(list_reply(core::iter::empty(), &mut []), 0);
    }

    #[test]
    fn nobody_can_give_what_they_cannot_find() {
        let mut table = filled();
        // The disk is registered - but not in the shell's namespace.
        assert_eq!(table.narrow(0, "sneak", &[("disk", "disk")], 300), Err(300));
        assert_eq!(table.narrow(0, "sneak", &[("files", "files"), ("x", "nosuch")], 301), Err(301));
        assert_eq!(table.narrow(9, "sneak", &[], 302), Err(302)); // no such namespace
        assert_eq!(table.namespace_count(), 2);
        // Through a narrowed one, only what it was given.
        table.narrow(0, "ls", &[("files", "files.look")], 303).unwrap();
        assert_eq!(table.narrow(2, "child", &[("files", "files")], 304), Ok(()));
        assert_eq!(table.lookup(3, "files"), Ok((&11, 1))); // still the read-only one
        assert_eq!(table.narrow(2, "child", &[("more", "files.look")], 305), Err(305));
    }

    #[test]
    fn a_narrowed_name_may_be_allowed_before_it_is_registered() {
        let mut table = filled();
        assert_eq!(table.narrow(0, "early", &[("screen", "display")], 300), Ok(()));
        assert_eq!(table.lookup(2, "screen"), Err(Miss::NotRegistered));
        assert!(table.list(2).is_empty());
        table.register("display", 13, 1).unwrap();
        assert_eq!(table.lookup(2, "screen"), Ok((&13, 1)));
        assert_eq!(table.list(2), ["screen"]);
    }

    #[test]
    fn a_narrowed_namespace_is_made_again_from_its_description() {
        let mut table = filled();
        table.narrow(0, "ls", &[("files", "files.look"), ("screen", "display")], 300).unwrap();
        table.narrow(0, "none", &[], 301).unwrap();
        assert_eq!(table.describe(0), None, "init's own it says again itself");
        assert_eq!(table.describe(9), None);
        let (ls, none) = (table.describe(2).unwrap(), table.describe(3).unwrap());
        assert_eq!(ls, b"ls\0files\0files.look\0screen\0display\0");
        // A new registry: what init says, then what was kept.
        let mut table = filled();
        assert_eq!(table.restore(&ls, 400), Ok(()));
        assert_eq!(table.restore(&none, 401), Ok(()));
        assert_eq!((table.label(2), table.label(3)), ("ls", "none"));
        assert_eq!(table.lookup(2, "files"), Ok((&11, 1)), "still the read-only one");
        assert_eq!(table.lookup(2, "screen"), Err(Miss::NotRegistered));
        assert_eq!(table.lookup(2, "disk"), Err(Miss::NotInNamespace));
        assert!(table.list(3).is_empty());
        assert_eq!(table.describe(2), Some(ls), "and kept again the same");
        // A program of its own can still give no more than it has.
        assert_eq!(table.narrow(2, "child", &[("files", "files")], 402), Ok(()));
        assert_eq!(table.lookup(4, "files"), Ok((&11, 1)));
    }

    #[test]
    fn a_description_that_is_not_one_makes_nothing() {
        let mut table = filled();
        let long = [b"a\0".to_vec(), b"x\0y\0".repeat(NAMES_MAX + 1)].concat();
        for bytes in [&b""[..], b"\0", b"ls", b"ls\0files\0", b"ls\0files\0\0", b"ls\0\xff\0y\0", b"a b\0", &long] {
            assert_eq!(table.restore(bytes, 400), Err(400), "{bytes:?}");
        }
        assert_eq!(table.namespace_count(), 2);
        while table.restore(b"ls\0", 400).is_ok() {}
        assert_eq!(table.namespace_count(), NAMESPACES_MAX);
    }

    #[test]
    fn narrowed_namespaces_are_never_replaced_by_label() {
        let mut table = filled();
        table.narrow(0, "ls", &[("files", "files.look")], 300).unwrap();
        table.narrow(0, "ls", &[("files", "files")], 301).unwrap();
        assert_eq!(table.namespace_count(), 4);
        assert_eq!(table.lookup(2, "files"), Ok((&11, 1)));
        assert_eq!(table.lookup(3, "files"), Ok((&10, 1)));
        // A program that calls itself "shell" does not become init's
        // shell: init's is replaced, the program's is left alone.
        table.narrow(0, "shell", &[], 302).unwrap();
        assert_eq!(table.add_namespace("shell", &["disk"], 400), Ok(Some(100)));
        assert_eq!(table.namespace_count(), 5);
        assert_eq!(table.lookup(0, "disk"), Ok((&12, 3)));
        assert!(table.list(4).is_empty());
        // It still means what it meant: the service, not the shell's name for it.
        assert_eq!(table.lookup(2, "files"), Ok((&11, 1)));
    }

    #[test]
    fn a_bad_narrowing_hands_the_channel_back() {
        let mut table = filled();
        assert_eq!(table.narrow(0, "BAD", &[], 1), Err(1));
        assert_eq!(table.narrow(0, "ok", &[("BAD", "files")], 2), Err(2));
        let many: Vec<(&str, &str)> = core::iter::repeat_n(("files", "files"), NAMES_MAX + 1).collect();
        assert_eq!(table.narrow(0, "many", &many, 3), Err(3));
        for n in 2..NAMESPACES_MAX {
            assert_eq!(table.narrow(0, "p", &[], n as u32), Ok(()));
        }
        assert_eq!(table.narrow(0, "p", &[], 999), Err(999));
    }

    #[test]
    fn what_is_not_taken_is_handed_back() {
        let mut table = filled();
        assert_eq!(table.register("Not A Name", 1, 0), Err(1));
        assert_eq!(table.add_namespace("ok", &["BAD"], 2), Err(2));
        assert_eq!(table.add_namespace("BAD", &[], 3), Err(3));
        let many: Vec<&str> = core::iter::repeat_n("x", NAMES_MAX + 1).collect();
        assert_eq!(table.add_namespace("many", &many, 4), Err(4));
        // A namespace with no names is fine: it can ask for nothing.
        assert_eq!(table.add_namespace("nobody", &[], 5), Ok(None));
        assert!(table.list(2).is_empty());
    }

    #[test]
    fn a_full_table_takes_no_more_but_still_replaces() {
        let mut table: Table<u32> = Table::new();
        for n in 0..SERVICES_MAX {
            assert_eq!(table.register(&format!("s{n}"), n as u32, 0), Ok(None));
        }
        assert_eq!(table.register("one-more", 999, 0), Err(999));
        assert_eq!(table.register("s0", 500, 0), Ok(Some(0)));
        for n in 0..NAMESPACES_MAX {
            assert_eq!(table.add_namespace(&format!("n{n}"), &[], n as u32), Ok(None));
        }
        assert_eq!(table.add_namespace("one-more", &[], 999), Err(999));
        assert_eq!(table.add_namespace("n0", &["s1"], 500), Ok(Some(0)));
    }

    // K108, users-2: GIVE. init's login namespace may give; a session's
    // namespace holds the view's handles; nothing else may give.
    fn with_login() -> Table<u32> {
        let mut table = filled();
        table.register("display", 13, 1).unwrap();
        assert_eq!(table.add_namespace("login", &["files", "display", GIVE_NAME], 102), Ok(None));
        table
    }

    #[test]
    fn login_gives_a_session_its_view_and_narrowed_names() {
        let mut table = with_login();
        let given = vec![("files", 50, 1), ("files.look", 51, 1)];
        assert_eq!(table.give(2, "ann", given, &[("display", "display")], 300), Ok(()));
        assert_eq!(table.label(3), "ann");
        assert_eq!(table.lookup(3, "files"), Ok((&50, 1)), "the view, not the root's files");
        assert_eq!(table.lookup(3, "files.look"), Ok((&51, 1)));
        assert_eq!(table.lookup(3, "display"), Ok((&13, 1)));
        assert_eq!(table.lookup(3, "disk"), Err(Miss::NotInNamespace));
        assert_eq!(table.lookup(3, GIVE_NAME), Err(Miss::NotInNamespace), "the right to give is not given");
        assert_eq!(table.list(3), ["display", "files", "files.look"]);
        assert_eq!(table.given_count(), 2);
        // login's own names are as they were; GIVE_NAME is never found.
        assert_eq!(table.lookup(2, "files"), Ok((&10, 1)));
        assert_eq!(table.lookup(2, GIVE_NAME), Err(Miss::NotRegistered));
        assert_eq!(table.list(2), ["files", "display"]);
    }

    #[test]
    fn only_a_namespace_init_made_with_the_name_may_give() {
        let mut table = with_login();
        // The shell (0) and fs (1) were made without it.
        assert_eq!(table.give(0, "ann", vec![("files", 50, 1)], &[], 300), Err((300, vec![50])));
        assert_eq!(table.give(1, "ann", vec![], &[], 301), Err((301, vec![])));
        assert_eq!(table.give(9, "ann", vec![("files", 52, 1)], &[], 302), Err((302, vec![52])), "no such namespace");
        // A namespace narrowed from login's may not give, even when asked
        // to carry the name on - it is never handed on.
        assert_eq!(table.narrow(2, "child", &[("registry.give", GIVE_NAME)], 303), Err(303));
        assert_eq!(table.narrow(2, "child", &[(GIVE_NAME, "files")], 304), Err(304));
        assert_eq!(table.narrow(2, "child", &[("files", "files")], 305), Ok(()));
        assert_eq!(table.give(3, "ann", vec![("files", 53, 1)], &[], 306), Err((306, vec![53])));
        // Nor a session login made.
        table.give(2, "ann", vec![("files", 54, 1)], &[], 307).unwrap();
        assert_eq!(table.give(4, "bob", vec![("files", 55, 1)], &[], 308), Err((308, vec![55])));
        assert_eq!(table.give(2, "ann", vec![], &[("x", GIVE_NAME)], 309), Err((309, vec![])));
        // A namespace init made again without the name loses it.
        assert_eq!(table.add_namespace("login", &["files"], 110), Ok(Some(102)));
        assert_eq!(table.give(2, "ann", vec![("files", 56, 1)], &[], 310), Err((310, vec![56])));
        assert_eq!(table.given_count(), 1);
    }

    #[test]
    fn a_bad_giving_hands_every_handle_back() {
        let mut table = with_login();
        let two = || vec![("files", 50, 1), ("files.look", 51, 1)];
        assert_eq!(table.give(2, "BAD", two(), &[], 1), Err((1, vec![50, 51])));
        assert_eq!(table.give(2, "ann", vec![("BAD", 50, 1)], &[], 2), Err((2, vec![50])));
        assert_eq!(table.give(2, "ann", vec![(GIVE_NAME, 50, 1)], &[], 3), Err((3, vec![50])));
        assert_eq!(table.give(2, "ann", two(), &[("disk", "disk")], 4), Err((4, vec![50, 51])), "not in login's namespace");
        assert_eq!(table.give(2, "ann", vec![("files", 50, 1), ("files", 51, 1)], &[], 5), Err((5, vec![50, 51])), "a name twice");
        assert_eq!(table.give(2, "ann", vec![("files", 50, 1)], &[("files", "display")], 6), Err((6, vec![50])), "a given name also narrowed");
        let eight: Vec<(&str, u32, u32)> = ["a", "b", "c", "d", "e", "f", "g", "h"].iter().map(|&n| (n, 60, 1)).collect();
        assert_eq!(table.give(2, "ann", eight, &[], 7), Err((7, vec![60; 8])));
        assert_eq!(table.given_count(), 0);
        assert_eq!(table.namespace_count(), 3);
        // Room for namespaces runs out as for NARROW.
        while table.narrow(0, "p", &[], 8).is_ok() {}
        assert_eq!(table.give(2, "ann", two(), &[], 9), Err((9, vec![50, 51])));
    }

    #[test]
    fn a_given_handle_lives_while_a_namespace_means_it() {
        let mut table = with_login();
        table.give(2, "ann", vec![("files", 50, 1), ("files.look", 51, 1)], &[("display", "display")], 300).unwrap();
        // The session's shell narrows for `ls`: the view's read-only half.
        table.narrow(3, "ls", &[("files", "files.look")], 301).unwrap();
        assert_eq!(table.lookup(4, "files"), Ok((&51, 1)));
        assert!(table.release().is_empty(), "both still meant");
        // The session ends; `ls` still runs: only "files" is let go.
        table.remove_namespace(3);
        assert_eq!(table.release(), vec![50]);
        assert_eq!(table.lookup(3, "files"), Ok((&51, 1)));
        table.remove_namespace(3);
        assert_eq!(table.release(), vec![51]);
        assert_eq!(table.given_count(), 0);
        assert!(table.release().is_empty());
    }

    #[test]
    fn init_cannot_touch_a_given_handle() {
        let mut table = with_login();
        table.give(2, "ann", vec![("files", 50, 1)], &[], 300).unwrap();
        // The table's own names for them are not names init can send.
        assert_eq!(table.register("#0", 1, 1), Err(1));
        assert_eq!(table.withdraw("#0"), None);
        assert_eq!(table.add_namespace("sneak", &["#0"], 2), Err(2));
        // A namespace init makes with the session's name for it finds the
        // root's files, not the view: names mean what init registered.
        assert_eq!(table.lookup(3, "files"), Ok((&50, 1)));
        assert_eq!(table.lookup(0, "files"), Ok((&10, 1)));
    }

    #[test]
    fn a_session_is_kept_with_its_handles_and_made_again() {
        let mut table = with_login();
        table.give(2, "ann", vec![("files", 50, 1), ("files.look", 51, 3)], &[("display", "display")], 300).unwrap();
        table.narrow(3, "ls", &[("files", "files.look")], 301).unwrap();
        let ann = table.describe(3).unwrap();
        assert_eq!(ann, b"ann\0display\0display\0files\0#0\0files.look\0#1\0");
        assert_eq!(table.given_of(3), [&50, &51]);
        let ls = table.describe(4).unwrap();
        assert_eq!(ls, b"ls\0files\0#0\0", "numbered within each namespace");
        assert_eq!(table.given_of(4), [&51]);
        assert!(table.given_of(0).is_empty());
        // A new registry: what init says, then what the hold kept - each
        // with copies of its handles.
        let mut table = with_login();
        assert_eq!(table.restore_given(&ann, 400, vec![(70, 1), (71, 3)]), Ok(()));
        assert_eq!(table.restore_given(&ls, 401, vec![(72, 3)]), Ok(()));
        assert_eq!(table.lookup(3, "files"), Ok((&70, 1)));
        assert_eq!(table.lookup(3, "files.look"), Ok((&71, 3)));
        assert_eq!(table.lookup(3, "display"), Ok((&13, 1)));
        assert_eq!(table.lookup(4, "files"), Ok((&72, 3)));
        assert_eq!(table.describe(3), Some(ann), "and kept again the same");
        assert!(table.release().is_empty());
        // A description naming a handle that did not come with it, or one
        // with the right to give in it, makes nothing; all handed back.
        assert_eq!(table.restore_given(b"x\0files\0#1\0", 402, vec![(73, 1)]), Err((402, vec![73])));
        assert_eq!(table.restore_given(b"x\0files\0#0\0", 403, vec![]), Err((403, vec![])));
        assert_eq!(table.restore_given(b"x\0registry.give\0registry.give\0", 404, vec![]), Err((404, vec![])));
        assert_eq!(table.restore(b"x\0files\0#0\0", 405), Err(405));
        // One that comes but is not meant is let go at the next release.
        assert_eq!(table.restore_given(b"y\0display\0display\0", 406, vec![(74, 1)]), Ok(()));
        assert_eq!(table.release(), vec![74]);
    }

    #[test]
    fn two_names_for_one_given_handle_keep_one_copy() {
        // A session narrowed with two names for its view: the handle is
        // kept once, and both names say "#0".
        let mut table = with_login();
        table.give(2, "ann", vec![("files", 50, 1)], &[], 300).unwrap();
        table.narrow(3, "two", &[("files", "files"), ("home", "files")], 301).unwrap();
        assert_eq!(table.given_of(4), [&50]);
        let two = table.describe(4).unwrap();
        assert_eq!(two.split(|&b| b == 0).filter(|word| *word == b"#0").count(), 2);
        let mut again = with_login();
        assert_eq!(again.restore_given(&two, 400, vec![(70, 1)]), Ok(()));
        assert_eq!(again.lookup(3, "home"), Ok((&70, 1)));
        assert_eq!(again.lookup(3, "files"), Ok((&70, 1)));
    }

    /// K78: a stick's name withdrawn when it is pulled out, and given
    /// again when it is put back. The table hands the old handle back
    /// (for the registry to close its copy), clients' namespaces keep
    /// the name, and a lookup finds it not registered meanwhile.
    #[test]
    fn a_withdrawn_name_is_not_found_and_can_come_back() {
        let mut table = Table::new();
        table.register("usb.disk", 10, 0x3).unwrap();
        table.register("files", 20, 0x3).unwrap();
        table.add_namespace("mnt", &["usb.disk", "files"], 99).unwrap();
        assert_eq!(table.lookup(0, "usb.disk"), Ok((&10, 0x3)));
        assert_eq!(table.withdraw("usb.disk"), Some(10), "the copy handed back, to close");
        assert_eq!(table.lookup(0, "usb.disk"), Err(Miss::NotRegistered));
        // The namespace keeps the name (not "not in the namespace"), and
        // lists only what can be found now, as for a service not started.
        assert_ne!(table.lookup(0, "usb.disk"), Err(Miss::NotInNamespace));
        assert_eq!(table.list(0), ["files"]);
        assert_eq!(table.lookup(0, "files"), Ok((&20, 0x3)), "nothing else touched");
        assert_eq!(table.withdraw("usb.disk"), None, "withdrawn twice: nothing");
        assert_eq!(table.withdraw("never"), None);
        assert_eq!(table.service_count(), 1);
        // Put back: registered again, found again - a new handle.
        assert_eq!(table.register("usb.disk", 11, 0x1), Ok(None));
        assert_eq!(table.lookup(0, "usb.disk"), Ok((&11, 0x1)));
    }
}
