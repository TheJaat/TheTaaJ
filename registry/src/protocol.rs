//! The registry's messages. The first byte says which.
//!
//! On the admin channel, from init - each with one handle, no reply:
//!
//!   [REGISTER] [rights: u32 LE] [name]      + the service's handle
//!   [NAMESPACE] [label] 0 [name] 0 ...      + the receiving end of a
//!                                             client's channel
//!
//! and one with no handle:
//!
//!   [WITHDRAW] [name]                       the name means nothing now
//!
//! WITHDRAW is for a service that went - a USB stick pulled out (K78):
//! the registry drops its copy of the handle and closes nothing else.
//! What clients were given stays theirs, and sees the channel closed
//! when the service closes its end. A lookup then finds nothing; the
//! name may be registered again (the stick put back). Only init sends
//! it, as only init registers: it comes on the admin channel.
//!
//! `rights` are the rights a client gets on its copy of the handle.
//! `label` says whose namespace it is - "shell" - for the log only.
//! Registering a name again replaces the handle; a namespace with a
//! label already in use replaces that namespace.
//!
//! On a client channel - each with one handle, the sending end of a
//! channel for the reply, as the file service's requests have:
//!
//!   [LOOKUP] [name]    reply: [OK] + a handle, or [NOT_FOUND]
//!   [LIST]             reply: [OK] [name] 0 [name] 0 ...
//!   [NARROW] [label] 0 [new] 0 [old] 0 [new] 0 [old] 0 ...
//!                      reply: [OK] + the sending end of a channel to
//!                      a new namespace, or [NOT_FOUND]
//!
//! In NARROW each pair is a name the new namespace is to have, and the
//! name in the asker's own namespace that it is to mean. NOT_FOUND if
//! one of the old names is not in the asker's namespace: nobody can
//! give what they cannot reach. `label` is for the log, as init's is.
//!
//!   [GIVE] [count: u8] [label] 0 [given] 0 ... [new] 0 [old] 0 ...
//!                      + the reply's channel, then `count` handles
//!                      reply: as NARROW's
//!
//! GIVE (K108, users-2) is a NARROW that also brings handles: the first
//! `count` names after the label are names the new namespace is to
//! have, each meaning the handle in the same place after the reply's
//! channel - a user's view of the files (`files`, `files.look`), which
//! is registered nowhere. The pairs after them are narrowed as NARROW's
//! are. Only a namespace init made with GIVE_NAME in it may send it:
//! `login`'s. Each handle must be the sending end of a channel (SEND
//! and DUPLICATE, no RECEIVE, KILL, DEBUG or POWER); it is moved into
//! the registry, and lives as long as a namespace means it.
//!
//! And a test:
//!
//!   [CRASH]            a test: the registry ends, as if it had failed
//!
//! Lists of names travel as arguments do (abi::arguments): each
//! followed by a zero byte.

use alloc::string::String;
use alloc::vec::Vec;

pub const REGISTER: u8 = 1;
pub const NAMESPACE: u8 = 2;
pub const LOOKUP: u8 = 3;
pub const LIST: u8 = 4;
pub const CRASH: u8 = 5;
pub const NARROW: u8 = 6;
pub const WITHDRAW: u8 = 7;
/// A client's (K108, users-2). Not 7: that is init's WITHDRAW.
pub const GIVE: u8 = 8;

/// The name that, in a namespace init makes, lets its client GIVE
/// (`login`'s). It is never registered, so never looked up or listed,
/// and never narrowed or given on.
pub const GIVE_NAME: &str = "registry.give";

/// A carried name's prefix (k261-cargo-1): `carried.build-code` in a
/// namespace is the right to have build-code handed to the program it
/// goes to (the system's rustc), never build-code itself. Since
/// k261-cargo-2's second review it means a service of its own,
/// `build-code.carry` (`carried_service`): init's channel on which a
/// start of /bin/rustc may ask for build-code (abi::init::CARRY_CODE) -
/// init checks the rest, and hands build-code as a startup handle, never
/// through the registry. A LOOKUP finds that channel, which lets its
/// holder load nothing. A carried name goes on only as itself, never as
/// another name nor another name as it (`code_named`); only init makes
/// one (k261-cargo-2): a namespace it makes may have one (the shell's
/// `carried.build-code`); NARROW and GIVE never make one from a plain
/// name, and no service is registered or handle given under one.
pub const CARRIED_PREFIX: &str = "carried.";

/// What a carried name's service is called: `build-code.carry` for
/// `carried.build-code` (`carried_service`). A service with this ending
/// is meant by its carried name alone.
pub const CARRY_SUFFIX: &str = ".carry";

/// The service the carried name `name` means: what it carries, with
/// CARRY_SUFFIX - `build-code.carry` for `carried.build-code`. None for a
/// name that is not well carried (`carried`).
pub fn carried_service(name: &str) -> Option<String> {
    carried(name).map(|carried| alloc::format!("{carried}{CARRY_SUFFIX}"))
}

/// The name `name` carries, if it is a carried one: `build-code` for
/// `carried.build-code`. None for a name that is not carried, and for
/// one that carries nothing (`carried.`) or a carried name itself
/// (`carried.carried.x`, k261-cargo-2): neither is a name anywhere.
pub fn carried(name: &str) -> Option<&str> {
    name.strip_prefix(CARRIED_PREFIX).filter(|carried| !carried.is_empty() && !carried.starts_with(CARRIED_PREFIX))
}

/// Whether `name` may be in a namespace as far as carrying goes
/// (k261-cargo-2): a name that is not carried, or a carried one that
/// carries a plain name (`carried(name)` is Some).
pub fn well_carried(name: &str) -> bool {
    !name.starts_with(CARRIED_PREFIX) || carried(name).is_some()
}

/// imaged's channel for unsigned code (k261-macros-2). Since
/// k261-cargo-2's second review init hands it as a startup handle
/// (abi::startup::CODE) and no namespace needs it; a name meaning it is
/// `build-code`, and `build-code` means nothing else: libc's posix_spawn
/// withholds it by its name, so it may never go by another.
pub const CODE_NAME: &str = "build-code";

/// Whether `name` is one libc's posix_spawn never hands down as it is:
/// build-code, or a carried name. LIST lists these whether or not a
/// service is registered under them - libc decides by what is held.
pub fn withheld(name: &str) -> bool {
    name == CODE_NAME || name.starts_with(CARRIED_PREFIX)
}

/// Whether `name` may mean the service `service` (k261-cargo-2): build-code
/// only as `build-code`, and `build-code` only it; a carried name only
/// its own service (`carried_service`: `carried.build-code` is
/// `build-code.carry`), and such a service only by that name. So neither
/// is ever renamed - to slip past libc's withholding by name - nor a
/// carried name turned into what it carries.
pub fn code_named(name: &str, service: &str) -> bool {
    let own_carry = match (carried(name), service.strip_suffix(CARRY_SUFFIX)) {
        (Some(carried), Some(carry)) => carried == carry,
        (None, None) => !name.starts_with(CARRIED_PREFIX),
        _ => false,
    };
    (service == CODE_NAME) == (name == CODE_NAME) && own_carry
}

/// LIST's reply, written into `out` (its first byte the status): OK and
/// the names, or NOT_FOUND alone if they do not fit (k261-cargo-2: never
/// an empty OK - libc's posix_spawn takes the list for every name the
/// asker has, and a list cut to nothing would say it holds no carried
/// name and no build-code). Its length: 0 only if `out` is empty.
pub fn list_reply<'a>(names: impl Iterator<Item = &'a str>, out: &mut [u8]) -> usize {
    let Some((status, rest)) = out.split_first_mut() else { return 0 };
    match abi::arguments::encode(names, rest) {
        Some(length) => {
            *status = OK;
            1 + length
        }
        None => {
            *status = NOT_FOUND;
            1
        }
    }
}

/// Most handles one GIVE brings: a message carries 8, one of them the
/// reply's channel.
pub const GIVEN_MAX: usize = 7;

/// A reply's first byte.
pub const OK: u8 = 0;
/// No such name - in this namespace. The reply does not say whether
/// the name exists for someone else: for this client it does not.
pub const NOT_FOUND: u8 = 1;
/// Not a request the registry understands.
pub const BAD_REQUEST: u8 = 2;

/// Most bytes in a name.
pub const NAME_MAX: usize = 32;

/// Whether `name` can name a service: 1 to NAME_MAX of a-z, 0-9, '.'
/// and '-'. Strict, because names are compared byte for byte and shown
/// to the user: no two names should look alike.
pub fn valid_name(name: &str) -> bool {
    (1..=NAME_MAX).contains(&name.len())
        && name.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'.' || byte == b'-')
}

/// What init tells the registry.
#[derive(Debug, PartialEq, Eq)]
pub enum Admin<'a> {
    Register { name: &'a str, rights: u32 },
    Namespace { label: &'a str, names: Vec<&'a str> },
    Withdraw { name: &'a str },
}

impl<'a> Admin<'a> {
    /// Writes the message into `out`; its length, or None if a name is
    /// not valid or it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        match self {
            Admin::Register { name, rights } => {
                let length = 5 + name.len();
                if !valid_name(name) || out.len() < length {
                    return None;
                }
                out[0] = REGISTER;
                out[1..5].copy_from_slice(&rights.to_le_bytes());
                out[5..length].copy_from_slice(name.as_bytes());
                Some(length)
            }
            Admin::Namespace { label, names } => {
                if !valid_name(label) || !names.iter().all(|name| valid_name(name)) || out.is_empty() {
                    return None;
                }
                out[0] = NAMESPACE;
                // `once` makes an iterator of one item, `chain` puts
                // the names after it: the label, then every name.
                let words = core::iter::once(*label).chain(names.iter().copied());
                abi::arguments::encode(words, &mut out[1..]).map(|length| length + 1)
            }
            Admin::Withdraw { name } => {
                let length = 1 + name.len();
                if !valid_name(name) || out.len() < length {
                    return None;
                }
                out[0] = WITHDRAW;
                out[1..length].copy_from_slice(name.as_bytes());
                Some(length)
            }
        }
    }

    /// Reads a message. None if it is not one, or a name in it is not
    /// valid.
    pub fn decode(message: &'a [u8]) -> Option<Admin<'a>> {
        let (&kind, rest) = message.split_first()?;
        match kind {
            REGISTER => {
                let rights = u32::from_le_bytes(rest.get(..4)?.try_into().ok()?);
                let name = name(&rest[4..])?;
                Some(Admin::Register { name, rights })
            }
            NAMESPACE => {
                // `collect` into an Option: None if any name was bad.
                let mut words = abi::arguments::decode(rest).map(name).collect::<Option<Vec<&str>>>()?.into_iter();
                let label = words.next()?;
                Some(Admin::Namespace { label, names: words.collect() })
            }
            WITHDRAW => Some(Admin::Withdraw { name: name(rest)? }),
            _ => None,
        }
    }
}

/// What a client asks.
#[derive(Debug, PartialEq, Eq)]
pub enum Request<'a> {
    Lookup(&'a str),
    List,
    Crash,
    /// A new namespace: its label, and its names - each with the name
    /// in the asker's namespace that it is to mean.
    Narrow { label: &'a str, names: Vec<(&'a str, &'a str)> },
    /// A new namespace with handles in it (K108): its label, the names
    /// meaning the handles that come with it (in their order), and
    /// names narrowed from the asker's, as Narrow's.
    Give { label: &'a str, given: Vec<&'a str>, names: Vec<(&'a str, &'a str)> },
}

impl<'a> Request<'a> {
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let (kind, name) = match self {
            Request::Lookup(name) => (LOOKUP, *name),
            Request::List => (LIST, ""),
            Request::Crash => (CRASH, ""),
            Request::Narrow { label, names } => {
                let valid = valid_name(label) && names.iter().all(|(new, old)| valid_name(new) && valid_name(old));
                if !valid || out.is_empty() {
                    return None;
                }
                out[0] = NARROW;
                // `flat_map` turns each pair into its two names, one
                // after the other: the label, new, old, new, old, ...
                let words = core::iter::once(*label).chain(names.iter().flat_map(|&(new, old)| [new, old]));
                return abi::arguments::encode(words, &mut out[1..]).map(|length| length + 1);
            }
            Request::Give { label, given, names } => {
                let valid = valid_name(label)
                    && given.len() <= GIVEN_MAX
                    && given.iter().all(|name| valid_name(name))
                    && names.iter().all(|(new, old)| valid_name(new) && valid_name(old));
                if !valid || out.len() < 2 {
                    return None;
                }
                out[0] = GIVE;
                out[1] = given.len() as u8;
                let words = core::iter::once(*label).chain(given.iter().copied()).chain(names.iter().flat_map(|&(new, old)| [new, old]));
                return abi::arguments::encode(words, &mut out[2..]).map(|length| length + 2);
            }
        };
        // Any text of a name's length may be asked for: asking for a
        // name that could never exist gets "not found", like any other.
        let length = 1 + name.len();
        if name.len() > NAME_MAX || out.len() < length {
            return None;
        }
        out[0] = kind;
        out[1..length].copy_from_slice(name.as_bytes());
        Some(length)
    }

    pub fn decode(message: &'a [u8]) -> Option<Request<'a>> {
        let (&kind, rest) = message.split_first()?;
        match (kind, rest) {
            (LOOKUP, rest) if rest.len() <= NAME_MAX => core::str::from_utf8(rest).ok().map(Request::Lookup),
            (LIST, []) => Some(Request::List),
            (CRASH, []) => Some(Request::Crash),
            (NARROW, rest) => {
                let words = abi::arguments::decode(rest).map(name).collect::<Option<Vec<&str>>>()?;
                let (label, names) = words.split_first()?;
                // `as_chunks::<2>` gives the names two at a time, as
                // arrays of two, and whatever is left over at the end:
                // a name with no partner.
                let (pairs, []) = names.as_chunks::<2>() else { return None };
                Some(Request::Narrow { label, names: pairs.iter().map(|&[new, old]| (new, old)).collect() })
            }
            (GIVE, rest) => {
                let (&count, rest) = rest.split_first()?;
                let count = usize::from(count);
                if count > GIVEN_MAX {
                    return None;
                }
                let words = abi::arguments::decode(rest).map(name).collect::<Option<Vec<&str>>>()?;
                let (label, rest) = words.split_first()?;
                let (given, names) = (rest.get(..count)?, &rest[count..]);
                let (pairs, []) = names.as_chunks::<2>() else { return None };
                Some(Request::Give { label, given: given.to_vec(), names: pairs.iter().map(|&[new, old]| (new, old)).collect() })
            }
            _ => None,
        }
    }
}

/// The bytes as a valid name, if they are one.
fn name(bytes: &[u8]) -> Option<&str> {
    core::str::from_utf8(bytes).ok().filter(|name| valid_name(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bytes are the ones idl/registry.idl describes (K152): what is
    /// written here by hand and what tools/idl writes out agree.
    #[test]
    fn the_layouts_are_the_ones_idl_registry_describes() {
        use protocols::registry as idl;
        let (mut hand, mut written) = ([0u8; 128], [0u8; 128]);
        let n = Admin::Register { name: "files", rights: 0x13 }.encode(&mut hand).unwrap();
        let m = idl::Register { rights: 0x13, name: "files" }.encode(&mut written).unwrap();
        assert_eq!(&hand[..n], &written[..m]);
        let n = Admin::Namespace { label: "shell", names: vec!["files", "tmp"] }.encode(&mut hand).unwrap();
        let m = idl::Namespace { names: b"shell\0files\0tmp\0" }.encode(&mut written).unwrap();
        assert_eq!(&hand[..n], &written[..m]);
        let n = Request::Lookup("files.look").encode(&mut hand).unwrap();
        let m = idl::Lookup { name: "files.look" }.encode(&mut written).unwrap();
        assert_eq!(&hand[..n], &written[..m]);
        for (request, op) in [(Request::List, idl::OP_LIST), (Request::Crash, idl::OP_CRASH)] {
            let n = request.encode(&mut hand).unwrap();
            assert_eq!(&hand[..n], &[op]);
        }
        let n = Request::Narrow { label: "ls", names: vec![("files", "files.look")] }.encode(&mut hand).unwrap();
        let m = idl::Narrow { names: b"ls\0files\0files.look\0" }.encode(&mut written).unwrap();
        assert_eq!(&hand[..n], &written[..m]);
        assert_eq!((REGISTER, NAMESPACE, LOOKUP, LIST, CRASH, NARROW), (idl::OP_REGISTER, idl::OP_NAMESPACE, idl::OP_LOOKUP, idl::OP_LIST, idl::OP_CRASH, idl::OP_NARROW));
        let n = Admin::Withdraw { name: "usb.disk.2" }.encode(&mut hand).unwrap();
        let m = idl::Withdraw { name: "usb.disk.2" }.encode(&mut written).unwrap();
        assert_eq!(&hand[..n], &written[..m]);
        assert_eq!(WITHDRAW, idl::OP_WITHDRAW);
        let n = Request::Give { label: "ann", given: vec!["files", "files.look"], names: vec![("tmp", "tmp")] }.encode(&mut hand).unwrap();
        let m = idl::Give { given: 2, names: b"ann\0files\0files.look\0tmp\0tmp\0" }.encode(&mut written).unwrap();
        assert_eq!(&hand[..n], &written[..m]);
        assert_eq!(GIVE, idl::OP_GIVE);
    }

    #[test]
    fn names_are_short_plain_and_not_empty() {
        for good in ["files", "files.look", "disk-2", "a", &"x".repeat(NAME_MAX)] {
            assert!(valid_name(good), "{good}");
        }
        for bad in ["", "Files", "my files", "files/look", "café", &"x".repeat(NAME_MAX + 1), "a\0b"] {
            assert!(!valid_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_registration_comes_back_as_it_went() {
        let mut out = [0u8; 64];
        let message = Admin::Register { name: "files.look", rights: 0x0102_0304 };
        let length = message.encode(&mut out).unwrap();
        assert_eq!(length, 5 + "files.look".len());
        assert_eq!(Admin::decode(&out[..length]), Some(message));
    }

    #[test]
    fn a_withdrawal_comes_back_as_it_went() {
        let mut out = [0u8; 64];
        let message = Admin::Withdraw { name: "usb.disk" };
        let length = message.encode(&mut out).unwrap();
        assert_eq!(&out[..length], b"\x07usb.disk");
        assert_eq!(Admin::decode(&out[..length]), Some(message));
        assert_eq!(Admin::Withdraw { name: "USB" }.encode(&mut out), None);
        assert_eq!(Admin::Withdraw { name: "usb.disk" }.encode(&mut out[..4]), None);
        assert_eq!(Admin::decode(&[WITHDRAW]), None, "no name");
        assert_eq!(Admin::decode(&[WITHDRAW, b'A']), None);
    }

    #[test]
    fn a_namespace_comes_back_as_it_went() {
        let mut out = [0u8; 128];
        let message = Admin::Namespace { label: "shell", names: vec!["keys", "display", "files"] };
        let length = message.encode(&mut out).unwrap();
        assert_eq!(Admin::decode(&out[..length]), Some(message));
        // One with no names at all is allowed: a client that may ask
        // for nothing.
        let none = Admin::Namespace { label: "nobody", names: vec![] };
        let length = none.encode(&mut out).unwrap();
        assert_eq!(Admin::decode(&out[..length]), Some(none));
    }

    #[test]
    fn bad_admin_messages_are_not_messages() {
        let mut out = [0u8; 64];
        assert_eq!(Admin::Register { name: "Bad Name", rights: 0 }.encode(&mut out), None);
        assert_eq!(Admin::Register { name: "files", rights: 0 }.encode(&mut out[..7]), None);
        assert_eq!(Admin::Namespace { label: "shell", names: vec!["ok", "NOT"] }.encode(&mut out), None);
        assert_eq!(Admin::decode(&[]), None);
        assert_eq!(Admin::decode(&[REGISTER, 1, 2, 3]), None); // rights cut short
        assert_eq!(Admin::decode(&[REGISTER, 0, 0, 0, 0]), None); // no name
        assert_eq!(Admin::decode(&[REGISTER, 0, 0, 0, 0, b'A']), None);
        assert_eq!(Admin::decode(&[NAMESPACE]), None); // no label
        assert_eq!(Admin::decode(&[NAMESPACE, b's', 0, b'B', 0]), None);
        assert_eq!(Admin::decode(&[LOOKUP, b'x']), None); // a client's request
        assert_eq!(Admin::decode(&[99]), None);
    }

    #[test]
    fn requests_come_back_as_they_went() {
        let mut out = [0u8; 64];
        for request in [Request::Lookup("files"), Request::Lookup(""), Request::List, Request::Crash] {
            let length = request.encode(&mut out).unwrap();
            assert_eq!(Request::decode(&out[..length]), Some(request));
        }
        // A name that could never be registered may still be asked for.
        let length = Request::Lookup("No Such").encode(&mut out).unwrap();
        assert_eq!(Request::decode(&out[..length]), Some(Request::Lookup("No Such")));
    }

    #[test]
    fn a_narrowing_comes_back_as_it_went() {
        let mut out = [0u8; 128];
        let request = Request::Narrow { label: "ls", names: vec![("files", "files.look"), ("display", "display")] };
        let length = request.encode(&mut out).unwrap();
        assert_eq!(Request::decode(&out[..length]), Some(request));
        // No names: a namespace with nothing in it.
        let none = Request::Narrow { label: "given", names: vec![] };
        let length = none.encode(&mut out).unwrap();
        assert_eq!(Request::decode(&out[..length]), Some(none));
    }

    #[test]
    fn a_bad_narrowing_is_not_a_request() {
        let mut out = [0u8; 128];
        assert_eq!(Request::Narrow { label: "Bad", names: vec![] }.encode(&mut out), None);
        assert_eq!(Request::Narrow { label: "ls", names: vec![("files", "NOT")] }.encode(&mut out), None);
        assert_eq!(Request::Narrow { label: "ls", names: vec![("", "files")] }.encode(&mut out), None);
        assert_eq!(Request::decode(&[NARROW]), None); // no label
        assert_eq!(Request::decode(&[NARROW, b'l', 0, b'a', 0]), None); // a name with no partner
        assert_eq!(Request::decode(&[NARROW, b'l', 0, b'a', 0, b'B', 0]), None);
    }

    #[test]
    fn a_giving_comes_back_as_it_went() {
        let mut out = [0u8; 128];
        let request = Request::Give { label: "ann", given: vec!["files", "files.look"], names: vec![("display", "display"), ("tmp", "tmp")] };
        let length = request.encode(&mut out).unwrap();
        assert_eq!(&out[..2], &[GIVE, 2]);
        assert_eq!(Request::decode(&out[..length]), Some(request));
        // Handles alone, or names alone, or neither.
        for request in [
            Request::Give { label: "ann", given: vec!["files"], names: vec![] },
            Request::Give { label: "ann", given: vec![], names: vec![("files", "files.look")] },
            Request::Give { label: "ann", given: vec![], names: vec![] },
        ] {
            let length = request.encode(&mut out).unwrap();
            assert_eq!(Request::decode(&out[..length]), Some(request));
        }
    }

    #[test]
    fn a_bad_giving_is_not_a_request() {
        let mut out = [0u8; 256];
        let eight = vec!["a", "b", "c", "d", "e", "f", "g", "h"];
        assert_eq!(Request::Give { label: "ann", given: eight, names: vec![] }.encode(&mut out), None, "more handles than a message carries");
        assert_eq!(Request::Give { label: "Ann", given: vec![], names: vec![] }.encode(&mut out), None);
        assert_eq!(Request::Give { label: "ann", given: vec!["Files"], names: vec![] }.encode(&mut out), None);
        assert_eq!(Request::Give { label: "ann", given: vec![], names: vec![("x", "NOT")] }.encode(&mut out), None);
        assert_eq!(Request::decode(&[GIVE]), None, "no count");
        assert_eq!(Request::decode(&[GIVE, 0]), None, "no label");
        assert_eq!(Request::decode(&[GIVE, 8, b'l', 0]), None, "a count over GIVEN_MAX");
        assert_eq!(Request::decode(&[GIVE, 2, b'l', 0, b'f', 0]), None, "fewer names than the count");
        assert_eq!(Request::decode(&[GIVE, 1, b'l', 0, b'f', 0, b'a', 0]), None, "a pair cut short");
        assert_eq!(Request::decode(&[GIVE, 1, b'l', 0, b'F', 0]), None);
    }

    #[test]
    fn bad_requests_are_not_requests() {
        let mut out = [0u8; 64];
        assert_eq!(Request::Lookup(&"x".repeat(NAME_MAX + 1)).encode(&mut out), None);
        assert_eq!(Request::decode(&[]), None);
        assert_eq!(Request::decode(&[LIST, 1]), None);
        assert_eq!(Request::decode(&[CRASH, 0]), None);
        assert_eq!(Request::decode(&[LOOKUP, 0xff]), None); // not UTF-8
        assert_eq!(Request::decode(&[REGISTER, 0, 0, 0, 0, b'x']), None); // init's, not a client's
        let mut long = vec![LOOKUP];
        long.extend_from_slice(&[b'x'; NAME_MAX + 1]);
        assert_eq!(Request::decode(&long), None);
    }
}
