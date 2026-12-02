//! Names to addresses (K31): getaddrinfo, freeaddrinfo, gai_strerror
//! (netdb.h).
//!
//! The lookup itself is `taaj::net::Net::resolve`: an address written as
//! one is itself, "localhost" is 127.0.0.1, anything else is asked of a
//! name server - the environment's TAAJ_NAMESERVER ("ADDRESS" or
//! "ADDRESS:PORT") if set, else the one DHCP named, else QEMU's. Here
//! the answer is made into C's list: one entry per address, and per
//! socket type unless the hints ask for one, each with its struct
//! sockaddr_in, all from malloc in one piece each.

use core::ffi::{c_char, c_int, c_uint, c_void, CStr};

use taaj::net::{Ipv4, Lookup};

const AF_UNSPEC: c_int = 0;
const AF_INET: c_int = 2;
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

/// A struct sockaddr_in (netinet/in.h): 16 bytes.
#[repr(C)]
struct SockAddrIn {
    family: u16,
    port: [u8; 2],
    address: [u8; 4],
    zero: [u8; 8],
}

/// One entry, its address and its name, in one allocation.
#[repr(C)]
struct Entry {
    info: AddrInfo,
    address: SockAddrIn,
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
    if family != AF_UNSPEC && family != AF_INET {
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
    let (addresses, name) = if node.is_null() {
        (alloc::vec![if flags & AI_PASSIVE != 0 { Ipv4::NONE } else { Ipv4([127, 0, 0, 1]) }], None)
    } else {
        // SAFETY: the caller's promise.
        let Ok(name) = unsafe { CStr::from_ptr(node) }.to_str() else { return EAI_NONAME };
        if flags & AI_NUMERICHOST != 0 && Ipv4::parse(name).is_none() {
            return EAI_NONAME;
        }
        // What needs no lookup needs no network either.
        let local = Ipv4::parse(name).or_else(|| name.trim_end_matches('.').eq_ignore_ascii_case("localhost").then_some(Ipv4([127, 0, 0, 1])));
        let looked_up = match (local, crate::sockets::net()) {
            (Some(address), _) => Ok(alloc::vec![address]),
            (None, Ok(net)) => net.resolve(name, named_server()),
            // Not given the network: no name can be looked up.
            (None, Err(_)) => return EAI_FAIL,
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
                e.address = SockAddrIn { family: AF_INET as u16, port: port.to_be_bytes(), address: address.0, zero: [0; 8] };
                e.info.ai_family = AF_INET;
                e.info.ai_socktype = kind;
                e.info.ai_protocol = protocol;
                e.info.ai_addrlen = size_of::<SockAddrIn>() as c_uint;
                e.info.ai_addr = (&raw mut e.address).cast();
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
        EAI_FAMILY => c"an address family that is not IPv4",
        EAI_SOCKTYPE => c"a socket type that is not TCP or UDP",
        EAI_SERVICE => c"no such service",
        EAI_MEMORY => c"no memory for the answer",
        _ => c"getaddrinfo failed",
    };
    text.as_ptr()
}
