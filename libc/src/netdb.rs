//! Names to addresses (K31): getaddrinfo, freeaddrinfo, gai_strerror
//! (netdb.h).
//!
//! The lookup: an address written as one is itself; then `/etc/hosts`
//! and `localhost` (`taaj::net::Net::known`: the file as the network
//! service reads it, again whenever it changes - or as this program
//! does, given no network; `localhost` both loopbacks if the file does
//! not name it), with no name server needed; anything else is asked of a name server by
//! `taaj::net::Net::resolve` - the environment's TAAJ_NAMESERVER
//! ("ADDRESS" or "ADDRESS:PORT") if set, else the one DHCP named, else
//! QEMU's. Here
//! the answer is made into C's list: one entry per address, and per
//! socket type unless the hints ask for one, each with its struct
//! sockaddr_in, all from malloc in one piece each.
//!
//! IPv6 (K36, dns6-1): an IPv6 address written as one is itself, with a
//! struct sockaddr_in6, for AF_INET6 or AF_UNSPEC; so is an IPv6 address
//! /etc/hosts gives (and ::1 for "localhost"). A name server is asked
//! for the family's records: A for AF_INET, AAAA for AF_INET6, both for
//! AF_UNSPEC - IPv6's first only if this machine has a route for IPv6
//! (`Net::prefers_ipv6`).

use core::ffi::{c_char, c_int, c_uint, c_void, CStr};

use taaj::net::{Family, Ip, Ipv4, Ipv6, Lookup};

const AF_UNSPEC: c_int = 0;
const AF_INET: c_int = 2;
const AF_INET6: c_int = 10;
const SOCK_STREAM: c_int = 1;
const SOCK_DGRAM: c_int = 2;
const IPPROTO_TCP: c_int = 6;
const IPPROTO_UDP: c_int = 17;

const AI_PASSIVE: c_int = 0x0001;
const AI_CANONNAME: c_int = 0x0002;
const AI_NUMERICHOST: c_int = 0x0004;
const AI_NUMERICSERV: c_int = 0x0400;
const AI_KNOWN: c_int = AI_PASSIVE | AI_CANONNAME | AI_NUMERICHOST | AI_NUMERICSERV;

const EAI_BADFLAGS: c_int = -1;
const EAI_NONAME: c_int = -2;
const EAI_AGAIN: c_int = -3;
const EAI_FAIL: c_int = -4;
const EAI_NODATA: c_int = -5;
const EAI_FAMILY: c_int = -6;
const EAI_SOCKTYPE: c_int = -7;
const EAI_SERVICE: c_int = -8;
const EAI_MEMORY: c_int = -10;
const EAI_ADDRFAMILY: c_int = -9;
const EAI_OVERFLOW: c_int = -12;

/// netdb.h's struct addrinfo.
#[repr(C)]
pub struct AddrInfo {
    pub ai_flags: c_int,
    pub ai_family: c_int,
    pub ai_socktype: c_int,
    pub ai_protocol: c_int,
    pub ai_addrlen: c_uint,
    pub ai_addr: *mut c_void,
    pub ai_canonname: *mut c_char,
    pub ai_next: *mut AddrInfo,
}

/// A struct sockaddr_in (netinet/in.h): 16 bytes; or a struct
/// sockaddr_in6, 28 (K36).
const SOCKADDR_IN: usize = 16;
const SOCKADDR_IN6: usize = 28;

/// One entry, its address and its name, in one allocation.
#[repr(C)]
struct Entry {
    info: AddrInfo,
    /// The struct sockaddr_in or sockaddr_in6, aligned as either.
    address: [u32; SOCKADDR_IN6 / 4],
    name: [u8; 256],
}

extern "C" {
    fn getenv(name: *const c_char) -> *const c_char;
}

/// A port, from its number or one of the few names everyone uses.
fn port_of(service: &str, numeric_only: bool) -> Option<u16> {
    if let Ok(port) = service.parse::<u16>() {
        return Some(port);
    }
    if numeric_only {
        return None;
    }
    Some(match service {
        "ftp" => 21,
        "ssh" => 22,
        "telnet" => 23,
        "smtp" => 25,
        "domain" => 53,
        "http" => 80,
        "ntp" => 123,
        "https" => 443,
        _ => return None,
    })
}

/// The name server TAAJ_NAMESERVER names, if it does.
fn named_server() -> Option<(Ipv4, u16)> {
    // SAFETY: a name ending in a 0; getenv returns null or a string.
    let value = unsafe { getenv(c"TAAJ_NAMESERVER".as_ptr()) };
    if value.is_null() {
        return None;
    }
    // SAFETY: getenv's string, ending in a 0.
    let text = unsafe { CStr::from_ptr(value) }.to_str().ok()?;
    match text.split_once(':') {
        Some((address, port)) => Some((Ipv4::parse(address)?, port.parse().ok()?)),
        None => Some((Ipv4::parse(text)?, 53)),
    }
}

/// `getaddrinfo(node, service, hints, res)`.
///
/// # Safety
/// `node` and `service` null or strings; `hints` null or an addrinfo;
/// `res` a place for the list.
#[no_mangle]
pub unsafe extern "C" fn getaddrinfo(node: *const c_char, service: *const c_char, hints: *const AddrInfo, res: *mut *mut AddrInfo) -> c_int {
    if res.is_null() || (node.is_null() && service.is_null()) {
        return EAI_NONAME;
    }
    // SAFETY: the caller's promise.
    let (flags, family, socktype, protocol) = match unsafe { hints.as_ref() } {
        Some(hints) => (hints.ai_flags, hints.ai_family, hints.ai_socktype, hints.ai_protocol),
        None => (0, AF_UNSPEC, 0, 0),
    };
    if flags & !AI_KNOWN != 0 {
        return EAI_BADFLAGS;
    }
    if family != AF_UNSPEC && family != AF_INET && family != AF_INET6 {
        return EAI_FAMILY;
    }
    let kinds: &[(c_int, c_int)] = match (socktype, protocol) {
        (0, 0) => &[(SOCK_STREAM, IPPROTO_TCP), (SOCK_DGRAM, IPPROTO_UDP)],
        (0 | SOCK_STREAM, IPPROTO_TCP) | (SOCK_STREAM, 0) => &[(SOCK_STREAM, IPPROTO_TCP)],
        (0 | SOCK_DGRAM, IPPROTO_UDP) | (SOCK_DGRAM, 0) => &[(SOCK_DGRAM, IPPROTO_UDP)],
        _ => return EAI_SOCKTYPE,
    };
    let port = if service.is_null() {
        0
    } else {
        // SAFETY: the caller's promise.
        let Ok(text) = unsafe { CStr::from_ptr(service) }.to_str() else { return EAI_SERVICE };
        match port_of(text, flags & AI_NUMERICSERV != 0) {
            Some(port) => port,
            None => return EAI_SERVICE,
        }
    };
    let loopback = if family == AF_INET6 { Ip::V6(Ipv6::LOOPBACK) } else { Ip::V4(Ipv4([127, 0, 0, 1])) };
    let (addresses, name) = if node.is_null() {
        let any = if family == AF_INET6 { Ip::V6(Ipv6::UNSPECIFIED) } else { Ip::V4(Ipv4::NONE) };
        (alloc::vec![if flags & AI_PASSIVE != 0 { any } else { loopback }], None)
    } else {
        // SAFETY: the caller's promise.
        let Ok(name) = unsafe { CStr::from_ptr(node) }.to_str() else { return EAI_NONAME };
        let written = Ip::parse(name);
        if flags & AI_NUMERICHOST != 0 && written.is_none() {
            return EAI_NONAME;
        }
        // An address of the other family than the one asked for.
        match (family, written) {
            (AF_INET, Some(Ip::V6(_))) | (AF_INET6, Some(Ip::V4(_))) => return EAI_ADDRFAMILY,
            _ => {}
        }
        // What needs no lookup needs no network either: an address, or
        // a name /etc/hosts gives addresses of the family asked for.
        let local = match written {
            Some(address) => alloc::vec![address],
            None => match crate::sockets::net() {
                Ok(net) => net.known(name),
                Err(_) => taaj::net::hosts(name),
            }
            .into_iter()
                .filter(|ip| matches!((family, ip), (AF_UNSPEC, _) | (AF_INET, Ip::V4(_)) | (AF_INET6, Ip::V6(_))))
                .collect(),
        };
        let looked_up = match (local.is_empty(), crate::sockets::net()) {
            (false, _) => Ok(local),
            // A name server asked for the family's records (dns6-1):
            // A for AF_INET, AAAA for AF_INET6, both for AF_UNSPEC.
            (true, Ok(net)) => {
                let wanted = match family {
                    AF_INET => Family::V4,
                    AF_INET6 => Family::V6,
                    _ => Family::Both,
                };
                net.resolve_family(name, named_server(), wanted)
            }
            // Not given the network: no other name can be looked up.
            (true, Err(_)) => return EAI_FAIL,
        };
        match looked_up {
            Ok(addresses) => (addresses, Some(name)),
            Err(Lookup::NoSuchName) => return EAI_NONAME,
            Err(Lookup::NoAddress) => return EAI_NODATA,
            Err(Lookup::NoAnswer) => return EAI_AGAIN,
            Err(Lookup::Failed) => return EAI_FAIL,
        }
    };
    // The list, first to last.
    let mut first: *mut AddrInfo = core::ptr::null_mut();
    let mut last: *mut AddrInfo = core::ptr::null_mut();
    for address in &addresses {
        for &(kind, protocol) in kinds {
            let entry = crate::memory::calloc(1, size_of::<Entry>()).cast::<Entry>();
            if entry.is_null() {
                // SAFETY: what was made so far, from here.
                unsafe { freeaddrinfo(first) };
                return EAI_MEMORY;
            }
            // SAFETY: a fresh, zeroed Entry.
            unsafe {
                let e = &mut *entry;
                // The family in this machine's order, the port and the
                // address in the network's.
                let bytes = (&raw mut e.address).cast::<u8>();
                let out = core::slice::from_raw_parts_mut(bytes, SOCKADDR_IN6);
                out[2..4].copy_from_slice(&port.to_be_bytes());
                let (family, length) = match address {
                    Ip::V4(v4) => {
                        out[4..8].copy_from_slice(&v4.0);
                        (AF_INET, SOCKADDR_IN)
                    }
                    Ip::V6(v6) => {
                        out[8..24].copy_from_slice(&v6.0);
                        (AF_INET6, SOCKADDR_IN6)
                    }
                };
                out[..2].copy_from_slice(&(family as u16).to_ne_bytes());
                e.info.ai_family = family;
                e.info.ai_socktype = kind;
                e.info.ai_protocol = protocol;
                e.info.ai_addrlen = length as c_uint;
                e.info.ai_addr = bytes.cast();
                if first.is_null() && flags & AI_CANONNAME != 0 {
                    if let Some(name) = name {
                        let n = name.len().min(255);
                        e.name[..n].copy_from_slice(&name.as_bytes()[..n]);
                        e.info.ai_canonname = e.name.as_mut_ptr().cast();
                    }
                }
                if last.is_null() {
                    first = entry.cast();
                } else {
                    (*last).ai_next = entry.cast();
                }
            }
            last = entry.cast();
        }
    }
    // SAFETY: the caller's promise.
    unsafe { *res = first };
    0
}

/// `freeaddrinfo(res)`: the list getaddrinfo made.
///
/// # Safety
/// `res` null or a list from getaddrinfo, not freed yet.
#[no_mangle]
pub unsafe extern "C" fn freeaddrinfo(mut res: *mut AddrInfo) {
    while !res.is_null() {
        // SAFETY: an entry of getaddrinfo's, each one allocation.
        let next = unsafe { (*res).ai_next };
        crate::memory::free(res.cast());
        res = next;
    }
}

/// `gai_strerror(code)`: getaddrinfo's error, in words.
#[no_mangle]
pub extern "C" fn gai_strerror(code: c_int) -> *const c_char {
    let text: &CStr = match code {
        0 => c"no error",
        EAI_BADFLAGS => c"flags that are not known",
        EAI_NONAME => c"no such name",
        EAI_AGAIN => c"the name server did not answer: try again",
        EAI_FAIL => c"the name could not be looked up",
        EAI_NODATA => c"the name has no address",
        EAI_FAMILY => c"an address family that is not IPv4 or IPv6",
        EAI_ADDRFAMILY => c"an address of the other family than the one asked for",
        EAI_SOCKTYPE => c"a socket type that is not TCP or UDP",
        EAI_SERVICE => c"no such service",
        EAI_MEMORY => c"no memory for the answer",
        EAI_OVERFLOW => c"the answer does not fit in the room given",
        _ => c"getaddrinfo failed",
    };
    text.as_ptr()
}

/// An address's family and bytes (`sa_family`'s, 4 or 16 of them) as an
/// address; None if they are not one.
///
/// # Safety
/// `bytes` is 4 bytes for AF_INET, 16 for AF_INET6.
unsafe fn address_of(family: c_int, bytes: *const c_void) -> Option<Ip> {
    if bytes.is_null() {
        return None;
    }
    // SAFETY: the caller's promise, for the family's length.
    unsafe {
        match family {
            AF_INET => Some(Ip::V4(Ipv4(*bytes.cast::<[u8; 4]>()))),
            AF_INET6 => Some(Ip::V6(Ipv6(*bytes.cast::<[u8; 16]>()))),
            _ => None,
        }
    }
}

/// An address's name (dns6-1), for getnameinfo (libc/c/inet.c):
/// `/etc/hosts`'s - as the network service reads it, or this program if
/// it has no network - then a name server's (PTR), through
/// TAAJ_NAMESERVER's or the usual one. 0 and the name, ending in a 0, in
/// `host`; EAI_NONAME if the address has none; EAI_OVERFLOW if it does
/// not fit; EAI_AGAIN if no name server answered, EAI_FAIL if one failed.
///
/// # Safety
/// `bytes` as for `address_of`; `host` has room for `size` bytes.
#[no_mangle]
pub unsafe extern "C" fn __taaj_name_of(family: c_int, bytes: *const c_void, host: *mut c_char, size: c_uint) -> c_int {
    // SAFETY: the caller's promise.
    let Some(address) = (unsafe { address_of(family, bytes) }) else { return EAI_FAMILY };
    let found = match crate::sockets::net() {
        Ok(net) => net.name_of(address, named_server()),
        Err(_) => taaj::net::address_name(address),
    };
    let name = match found {
        Ok(name) => name,
        Err(Lookup::NoSuchName | Lookup::NoAddress) => return EAI_NONAME,
        Err(Lookup::NoAnswer) => return EAI_AGAIN,
        Err(Lookup::Failed) => return EAI_FAIL,
    };
    if host.is_null() || name.len() + 1 > size as usize {
        return EAI_OVERFLOW;
    }
    // SAFETY: `host` has room for `size` bytes, and the name and its 0
    // are no more.
    unsafe {
        core::ptr::copy_nonoverlapping(name.as_ptr(), host.cast::<u8>(), name.len());
        *host.add(name.len()) = 0;
    }
    0
}

// gethostbyname and gethostbyaddr (dns6-1): POSIX's older calls, IPv4
// only, as it defines them; the answer in storage of this library's,
// overwritten by the next call (as POSIX allows), and why there is none
// in h_errno.

const HOST_NOT_FOUND: c_int = 1;
const TRY_AGAIN: c_int = 2;
const NO_RECOVERY: c_int = 3;
const NO_DATA: c_int = 4;
/// The most addresses one answer here holds.
const HOST_ADDRESSES_MAX: usize = 16;

/// netdb.h's struct hostent.
#[repr(C)]
pub struct HostEnt {
    pub h_name: *mut c_char,
    pub h_aliases: *mut *mut c_char,
    pub h_addrtype: c_int,
    pub h_length: c_int,
    pub h_addr_list: *mut *mut c_char,
}

/// Why gethostbyname or gethostbyaddr found nothing: HOST_NOT_FOUND,
/// TRY_AGAIN, NO_RECOVERY, NO_DATA. (One for the whole program: C's
/// `extern int h_errno`, an int as the atomic is.)
#[no_mangle]
pub static h_errno: core::sync::atomic::AtomicI32 = core::sync::atomic::AtomicI32::new(0);

/// The answer's storage: the entry, and what its pointers point into.
struct HostStore {
    entry: HostEnt,
    name: [u8; 256],
    addresses: [[u8; 4]; HOST_ADDRESSES_MAX],
    list: [*mut c_char; HOST_ADDRESSES_MAX + 1],
    aliases: [*mut c_char; 1],
}

struct HostCell(core::cell::UnsafeCell<HostStore>);
// SAFETY: the store is only written under HOST_LOCK; what a caller reads
// of it afterwards may be overwritten by another call, which POSIX says
// of these calls (they are not thread-safe).
unsafe impl Sync for HostCell {}

static HOST: HostCell = HostCell(core::cell::UnsafeCell::new(HostStore {
    entry: HostEnt { h_name: core::ptr::null_mut(), h_aliases: core::ptr::null_mut(), h_addrtype: 0, h_length: 0, h_addr_list: core::ptr::null_mut() },
    name: [0; 256],
    addresses: [[0; 4]; HOST_ADDRESSES_MAX],
    list: [core::ptr::null_mut(); HOST_ADDRESSES_MAX + 1],
    aliases: [core::ptr::null_mut(); 1],
}));
static HOST_LOCK: taaj::sync::Mutex<()> = taaj::sync::Mutex::new(());

/// The answer: `name` and `addresses` in the store, which is returned.
fn host_entry(name: &str, addresses: &[Ipv4]) -> *mut HostEnt {
    let _held = HOST_LOCK.lock();
    let store = HOST.0.get();
    // SAFETY: the store is static, and written only here, under the lock.
    unsafe {
        let s = &mut *store;
        let n = name.len().min(s.name.len() - 1);
        s.name[..n].copy_from_slice(&name.as_bytes()[..n]);
        s.name[n] = 0;
        let count = addresses.len().min(HOST_ADDRESSES_MAX);
        for (k, address) in addresses[..count].iter().enumerate() {
            s.addresses[k] = address.0;
            s.list[k] = s.addresses[k].as_mut_ptr().cast();
        }
        s.list[count] = core::ptr::null_mut();
        s.aliases[0] = core::ptr::null_mut();
        s.entry = HostEnt { h_name: s.name.as_mut_ptr().cast(), h_aliases: s.aliases.as_mut_ptr(), h_addrtype: AF_INET, h_length: 4, h_addr_list: s.list.as_mut_ptr() };
        &mut s.entry
    }
}

/// Nothing, and why in h_errno.
fn no_host(why: Lookup) -> *mut HostEnt {
    let code = match why {
        Lookup::NoSuchName => HOST_NOT_FOUND,
        Lookup::NoAddress => NO_DATA,
        Lookup::NoAnswer => TRY_AGAIN,
        Lookup::Failed => NO_RECOVERY,
    };
    h_errno.store(code, core::sync::atomic::Ordering::Relaxed);
    core::ptr::null_mut()
}

/// `gethostbyname(name)`: its IPv4 addresses, as getaddrinfo finds them
/// (an address written as one; /etc/hosts; a name server's A records).
/// NULL, and h_errno, if it has none.
///
/// # Safety
/// `name` null or a string.
#[no_mangle]
pub unsafe extern "C" fn gethostbyname(name: *const c_char) -> *mut HostEnt {
    if name.is_null() {
        return no_host(Lookup::NoSuchName);
    }
    // SAFETY: the caller's promise.
    let Ok(name) = unsafe { CStr::from_ptr(name) }.to_str() else { return no_host(Lookup::NoSuchName) };
    let v4 = |found: alloc::vec::Vec<Ip>| found.into_iter().filter_map(|ip| if let Ip::V4(v4) = ip { Some(v4) } else { None }).collect::<alloc::vec::Vec<Ipv4>>();
    if let Some(address) = Ipv4::parse(name) {
        return host_entry(name, &[address]);
    }
    let found = match crate::sockets::net() {
        Ok(net) => net.resolve(name, named_server()),
        // No network: what the file says, and localhost.
        Err(_) => Some(v4(taaj::net::hosts(name))).filter(|found| !found.is_empty()).ok_or(Lookup::NoSuchName),
    };
    match found {
        Ok(addresses) if !addresses.is_empty() => host_entry(name, &addresses),
        Ok(_) => no_host(Lookup::NoAddress),
        Err(why) => no_host(why),
    }
}

/// `gethostbyaddr(address, length, type)`: the name of an IPv4 address
/// (AF_INET, 4 bytes), as getnameinfo finds it. NULL, and h_errno, if it
/// has none - or for any other kind of address.
///
/// # Safety
/// `address` has `length` bytes.
#[no_mangle]
pub unsafe extern "C" fn gethostbyaddr(address: *const c_void, length: c_uint, kind: c_int) -> *mut HostEnt {
    if kind != AF_INET || length != 4 {
        return no_host(Lookup::NoAddress);
    }
    // SAFETY: four bytes, the caller's promise.
    let Some(Ip::V4(v4)) = (unsafe { address_of(AF_INET, address) }) else { return no_host(Lookup::NoAddress) };
    let found = match crate::sockets::net() {
        Ok(net) => net.name_of(Ip::V4(v4), named_server()),
        Err(_) => taaj::net::address_name(Ip::V4(v4)),
    };
    match found {
        Ok(name) => host_entry(&name, &[v4]),
        Err(why) => no_host(why),
    }
}
