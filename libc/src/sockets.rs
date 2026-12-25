//! Sockets: socket, connect, bind, listen, accept, send, recv, sendto,
//! recvfrom, shutdown, setsockopt, getsockname, getpeername (sys/socket.h).
//!
//! The Berkeley socket calls are how a C program has used the network
//! since 1983, and most network code ever written is in them. Here
//! each is a few lines in front of what the Rust programs use
//! (`taaj::net`): a socket is a descriptor in the same table as the
//! files (descriptors.rs), and is one of these:
//!
//!   socket()          Fresh: nothing yet, perhaps a port (bind)
//!   connect()         Connected: a `TcpStream`
//!   listen()          Listening: a `TcpListener`, which `accept`
//!                     asks for the next connection
//!   SOCK_DGRAM        Datagram: a `UdpSocket` (K33), bound at the first
//!                     bind, sendto or connect; connect only names where
//!                     send goes and from where recv takes
//!
//! read and write on a connected socket are the stream's; so are send
//! and recv. A socket may be non-blocking (K33: SOCK_NONBLOCK, fcntl's
//! O_NONBLOCK, or MSG_DONTWAIT for one call): what would wait fails with
//! EAGAIN instead - a read with nothing come, a write with no room, an
//! accept with nobody waiting. (connect still waits: EINPROGRESS is not
//! here.) poll asks each socket whether it is ready (K49, `ready`).
//!
//! AF_INET6 (K36): the same, with a struct sockaddr_in6 for an address;
//! an IPv6 socket reaches IPv4 machines too, as ::ffff:a.b.c.d (Linux's
//! default - IPV6_V6ONLY 0, and 1 is not offered).

use core::ffi::{c_int, c_uint, c_void};

use alloc::sync::Arc;

use taaj::net::{Arrival, Ip, Ipv4, Ipv6, NetError, TcpListener, TcpStream, UdpSocket};
use taaj::{Error, Handle};

use crate::descriptors::{fail, shared, with, Open, Shared, State};
use crate::errno::*;

const AF_INET: c_int = 2;
const AF_INET6: c_int = 10;
const IPPROTO_IPV6: c_int = 41;
const IPV6_V6ONLY: c_int = 26;
const SOCK_STREAM: c_int = 1;
const SOCK_DGRAM: c_int = 2;
/// Flags in socket()'s type, as Linux has them.
pub const SOCK_NONBLOCK: c_int = 0o4000;
pub const SOCK_CLOEXEC: c_int = 0o2000000;
const IPPROTO_TCP: c_int = 6;
const IPPROTO_UDP: c_int = 17;
const SOL_SOCKET: c_int = 1;
const SO_REUSEADDR: c_int = 2;
const SO_TYPE: c_int = 3;
const SO_ERROR: c_int = 4;
const TCP_NODELAY: c_int = 1;
const SHUT_RD: c_int = 0;
const SHUT_WR: c_int = 1;
const SHUT_RDWR: c_int = 2;
/// recv's and send's flag: this call does not wait.
const MSG_DONTWAIT: c_int = 0x40;
/// send's flag (Linux's): a connection found ended is EPIPE alone, no
/// SIGPIPE (k264-2) - what servers ask so that one client gone
/// cannot end them.
const MSG_NOSIGNAL: c_int = 0x4000;
/// The size of a struct sockaddr_in (netinet/in.h), and of a struct
/// sockaddr_in6.
const SOCKADDR_IN: usize = 16;
const SOCKADDR_IN6: usize = 28;

// Shared in the descriptor table (`Open::Socket`): one allocation per
// socket, whichever kind it is, with its own lock - a thread waiting in
// `accept` or `read` holds that, not the table.
pub struct Socket {
    pub is: Is,
    /// What would wait fails with EAGAIN instead (K33).
    pub nonblocking: bool,
    /// AF_INET6 (K36): its addresses are struct sockaddr_in6.
    pub six: bool,
}

#[allow(clippy::large_enum_variant)]
pub enum Is {
    Fresh { port: u16, datagram: bool },
    Connected { stream: TcpStream, shut: bool },
    Listening(TcpListener),
    Datagram { socket: UdpSocket, peer: Option<(Ip, u16)> },
}

/// The network service's reasons, as errno numbers.
fn reason(error: NetError) -> c_int {
    use abi::net as status;
    match error {
        NetError::Refused(status::REFUSED) => ECONNREFUSED,
        NetError::Refused(status::RESET) => ECONNRESET,
        NetError::Refused(status::TIMED_OUT) => ETIMEDOUT,
        NetError::Refused(status::UNREACHABLE) => EHOSTUNREACH,
        NetError::Refused(status::NO_ROUTE) => ENETUNREACH,
        NetError::Refused(status::IN_USE) => EADDRINUSE,
        // A port below 1024 without "net.admin" (K56): as on Unix.
        NetError::Refused(status::NOT_ALLOWED) => EACCES,
        NetError::Refused(status::NO_ROOM) => ENOBUFS,
        NetError::Refused(_) => EIO,
        NetError::Unreachable(Error::TimedOut) => ETIMEDOUT,
        // The network service is not there, or went away - and with it
        // every connection (K59): its sockets and listeners come back.
        NetError::Unreachable(Error::PeerClosed) => ENETDOWN,
        NetError::Unreachable(_) => EIO,
    }
}

/// What poll learns of a socket (K49): readable, writable, ended or
/// failed, and a channel and what of it to wait for if neither.
pub struct Readiness {
    pub readable: bool,
    pub writable: bool,
    pub hung_up: bool,
    pub wait_on: Option<[Handle; 2]>,
}

impl Socket {
    /// `read` on this socket.
    pub fn read(&mut self, out: &mut [u8]) -> isize {
        let nonblocking = self.nonblocking;
        self.receive(out, nonblocking).map_or_else(fail, |(count, _)| count as isize)
    }

    /// `write` on this socket: all of `bytes` - or, non-blocking, what
    /// could be written without waiting - or why not. EPIPE is for the
    /// caller to say (descriptors.rs's `broken_pipe`, SIGPIPE), once
    /// this socket's lock is let go.
    pub fn write(&mut self, bytes: &[u8]) -> Result<usize, c_int> {
        let nonblocking = self.nonblocking;
        self.send(bytes, nonblocking, None)
    }

    /// Bytes in, and who sent them (for a datagram). `dont_wait`: EAGAIN
    /// rather than wait. A wait ends with EINTR if a handler installed
    /// without SA_RESTART runs on this thread meanwhile (eintr-1,
    /// interrupt.rs): it is made here, on what `ready` says to wait on,
    /// and each look after it does not wait.
    fn receive(&mut self, out: &mut [u8], dont_wait: bool) -> Result<(usize, Option<(Ip, u16)>), c_int> {
        if dont_wait {
            return self.receive_now(out);
        }
        let unless = crate::interrupt::Unless::restartable();
        loop {
            match self.receive_now(out) {
                Err(EAGAIN) => {}
                got => return got,
            }
            let Some(entry) = self.ready().wait_on else { continue };
            if unless.wait(&[entry], None) == Err(Error::Interrupted) {
                return Err(EINTR);
            }
        }
    }

    /// `receive` that does not wait: EAGAIN if nothing is there.
    fn receive_now(&mut self, out: &mut [u8]) -> Result<(usize, Option<(Ip, u16)>), c_int> {
        let deadline = 0;
        match &mut self.is {
            Is::Connected { stream, .. } => match stream.read_until(out, deadline) {
                Ok(Some(count)) => Ok((count, None)),
                Ok(None) => Err(EAGAIN),
                Err(error) => Err(reason(error)),
            },
            Is::Datagram { socket, peer } => {
                let mut datagram = [0u8; abi::net::DATAGRAM_MAX];
                loop {
                    match socket.arrival_until(&mut datagram, deadline) {
                        // An ICMP error about a datagram to the peer (K34):
                        // the next receive says so, as on Linux. A socket
                        // with no peer is not told: it sends anywhere.
                        Ok(Some(Arrival::Undelivered { to, port, status })) => {
                            if *peer == Some((to, port)) {
                                return Err(if status == abi::net::REFUSED { ECONNREFUSED } else { EHOSTUNREACH });
                            }
                        }
                        Ok(Some(Arrival::Datagram { from, port, length })) => {
                            // Connected: only from the peer.
                            if peer.is_some_and(|peer| peer != (from, port)) {
                                continue;
                            }
                            // What does not fit is lost, as on Unix.
                            let count = length.min(out.len());
                            out[..count].copy_from_slice(&datagram[..count]);
                            return Ok((count, Some((from, port))));
                        }
                        Ok(None) => return Err(EAGAIN),
                        Err(_) => return Err(EIO),
                    }
                }
            }
            _ => Err(ENOTCONN),
        }
    }

    /// Bytes out: to `to` for a datagram socket (or its peer), on the
    /// connection for a stream. How many went.
    fn send(&mut self, bytes: &[u8], dont_wait: bool, to: Option<(Ip, u16)>) -> Result<usize, c_int> {
        if let Is::Fresh { port, datagram: true } = self.is {
            // A datagram socket's first send: bound now, to a free port
            // if bind did not name one.
            self.is = Is::Datagram { socket: udp_bind(port, self.six)?, peer: None };
        }
        match &mut self.is {
            Is::Connected { shut: true, .. } => Err(EPIPE),
            Is::Connected { .. } if to.is_some() => Err(EISCONN),
            Is::Connected { stream, .. } if dont_wait => match stream.try_write(bytes) {
                Ok(0) if !bytes.is_empty() => Err(EAGAIN),
                Ok(count) => Ok(count),
                Err(NetError::Refused(abi::net::RESET)) => Err(EPIPE),
                Err(error) => Err(reason(error)),
            },
            Is::Connected { stream, .. } => match stream.write_counted(bytes) {
                Ok(()) => Ok(bytes.len()),
                // Part of it went, then the connection failed: the count,
                // as Linux's send says (k264-3; TheJat-WSL's review, mail
                // 369) - it was -1, as if nothing had gone. The stream
                // keeps the failure: the next send says it (EPIPE, and
                // SIGPIPE as broken_pipe decides).
                Err((went, _)) if went > 0 => Ok(went),
                // Cut off, or ended: on Unix that is EPIPE too.
                Err((_, NetError::Refused(abi::net::RESET))) => Err(EPIPE),
                Err((_, error)) => Err(reason(error)),
            },
            Is::Datagram { socket, peer } => {
                let Some((ip, port)) = to.or(*peer) else { return Err(EDESTADDRREQ) };
                let most = if self.six { abi::net::DATAGRAM6_MAX } else { abi::net::DATAGRAM_MAX };
                if bytes.len() > most {
                    return Err(EMSGSIZE);
                }
                let unless = crate::interrupt::Unless::restartable();
                loop {
                    match socket.send_to(ip, port, bytes) {
                        Ok(()) => return Ok(bytes.len()),
                        Err(Error::QueueFull) if dont_wait => return Err(EAGAIN),
                        // Room, or a handler without SA_RESTART (eintr-1).
                        Err(Error::QueueFull) => {
                            if unless.wait(&[[socket.channel(), abi::wait::WRITABLE]], None) == Err(Error::Interrupted) {
                                return Err(EINTR);
                            }
                        }
                        Err(_) => return Err(EIO),
                    }
                }
            }
            _ => Err(if to.is_some() { EOPNOTSUPP } else { ENOTCONN }),
        }
    }

    /// Whether a read or a write would wait (K49), and what to wait on.
    pub fn ready(&mut self) -> Readiness {
        let none = Readiness { readable: false, writable: false, hung_up: false, wait_on: None };
        match &mut self.is {
            Is::Connected { stream, shut } => {
                let readable = stream.readable();
                let writable = !*shut && stream.writable();
                let wait_on = if !readable {
                    Some([stream.channel(), abi::wait::READY])
                } else if !writable && !*shut {
                    // Room on the channel, or (K210) the service's
                    // doorbell saying there is room in the ring.
                    Some([stream.channel(), stream.write_wait()])
                } else {
                    None
                };
                Readiness { readable, writable, hung_up: false, wait_on }
            }
            Is::Listening(listener) => match listener.acceptable() {
                Ok(true) => Readiness { readable: true, ..none },
                Ok(false) => Readiness { wait_on: Some([listener.channel(), abi::wait::READY]), ..none },
                Err(_) => Readiness { hung_up: true, ..none },
            },
            Is::Datagram { socket, .. } => {
                let (readable, writable) = (socket.readable(), socket.writable());
                let wait_on = if !readable {
                    Some([socket.channel(), abi::wait::READY])
                } else if !writable {
                    Some([socket.channel(), abi::wait::WRITABLE])
                } else {
                    None
                };
                Readiness { readable, writable, hung_up: false, wait_on }
            }
            // Nothing to read from yet, nor to write to; a datagram socket
            // can be written to (sendto binds it).
            Is::Fresh { datagram, .. } => Readiness { writable: *datagram, ..none },
        }
    }
}

/// A UDP socket of the service's, on `port` (0: any free one); `six`,
/// for machines of either kind (K36).
fn udp_bind(port: u16, six: bool) -> Result<UdpSocket, c_int> {
    match net().map(|net| if six { net.udp_bind6(port) } else { net.udp_bind(port) }) {
        Ok(Ok(socket)) => Ok(socket),
        Ok(Err(error)) => Err(reason(error)),
        Err(code) => Err(code),
    }
}

/// The socket behind descriptor `fd`, or why there is none: taken out
/// of the table, which is let go again before the socket is used.
fn socket_of(fd: c_int) -> Result<Shared<Socket>, c_int> {
    with(|state| match usize::try_from(fd).ok().and_then(|fd| state.table.get(fd)).and_then(Option::as_ref) {
        Some(Open::Socket(socket)) => Ok(socket.clone()),
        Some(_) => Err(ENOTSOCK),
        None => Err(EBADF),
    })
}

/// An address and port from C's struct sockaddr_in - or, for an IPv6
/// socket (`six`, K36), struct sockaddr_in6, in which ::ffff:a.b.c.d is
/// an IPv4 machine's.
///
/// # Safety
/// `address` must be null or point to `length` readable bytes.
unsafe fn address_from(address: *const c_void, length: c_uint, six: bool) -> Result<(Ip, u16), c_int> {
    if address.is_null() {
        return Err(EFAULT);
    }
    let size = if six { SOCKADDR_IN6 } else { SOCKADDR_IN };
    if (length as usize) < size {
        return Err(EINVAL);
    }
    // SAFETY: not null, and the caller's promise of `length` bytes,
    // which is at least `size`.
    let bytes = unsafe { core::slice::from_raw_parts(address.cast::<u8>(), size) };
    // The family is in this machine's order; the port and the address
    // in the network's.
    let family = c_int::from(u16::from_ne_bytes([bytes[0], bytes[1]]));
    let port = u16::from_be_bytes([bytes[2], bytes[3]]);
    match family {
        AF_INET if !six => Ok((Ip::V4(Ipv4([bytes[4], bytes[5], bytes[6], bytes[7]])), port)),
        AF_INET6 if six => {
            let mut v6 = [0u8; 16];
            v6.copy_from_slice(&bytes[8..24]);
            Ok((Ip::from_ipv6(Ipv6(v6)), port))
        }
        _ => Err(EAFNOSUPPORT),
    }
}

/// Writes an address and port as a struct sockaddr_in to `address`,
/// cut to the room `*length` says there is, and sets `*length` to the
/// size of the whole - as C asks.
///
/// # Safety
/// Both must be null, or `length` point to a socklen_t and `address`
/// to that many writable bytes.
/// (An IPv6 socket's, `six`: a struct sockaddr_in6, an IPv4 machine's
/// address as ::ffff:a.b.c.d, K36.)
unsafe fn address_to(address: *mut c_void, length: *mut c_uint, ip: Ip, port: u16, six: bool) {
    if address.is_null() || length.is_null() {
        return;
    }
    let mut bytes = [0u8; SOCKADDR_IN6];
    let size = if six {
        bytes[..2].copy_from_slice(&(AF_INET6 as u16).to_ne_bytes());
        bytes[8..24].copy_from_slice(&ip.to_ipv6().0);
        SOCKADDR_IN6
    } else {
        bytes[..2].copy_from_slice(&(AF_INET as u16).to_ne_bytes());
        if let Ip::V4(v4) = ip {
            bytes[4..8].copy_from_slice(&v4.0);
        }
        SOCKADDR_IN
    };
    bytes[2..4].copy_from_slice(&port.to_be_bytes());
    // SAFETY: the caller's promise: `length` points to a socklen_t,
    // and `address` to that many bytes, of which no more are written.
    unsafe {
        let room = (*length as usize).min(size);
        core::ptr::copy_nonoverlapping(bytes.as_ptr(), address.cast::<u8>(), room);
        *length = size as c_uint;
    }
}

/// The network service: asked for once, at the first socket.
fn net_in(state: &mut State) -> Result<Arc<taaj::net::Net>, c_int> {
    // EACCES, as for files: the program was not given it.
    state.net.get_or_insert_with(|| taaj::net::Net::find().map(Arc::new)).clone().ok_or(EACCES)
}

pub(crate) fn net() -> Result<Arc<taaj::net::Net>, c_int> {
    with(net_in)
}

/// `socket(family, type, protocol)`: a new descriptor that is a socket,
/// connected to nothing yet. SOCK_STREAM is TCP, SOCK_DGRAM UDP (K33);
/// SOCK_NONBLOCK and SOCK_CLOEXEC may be or'd into `type`.
#[no_mangle]
pub extern "C" fn socket(family: c_int, kind: c_int, protocol: c_int) -> c_int {
    if family != AF_INET && family != AF_INET6 {
        return fail(EAFNOSUPPORT);
    }
    let six = family == AF_INET6;
    let (nonblocking, cloexec) = (kind & SOCK_NONBLOCK != 0, kind & SOCK_CLOEXEC != 0);
    let datagram = match (kind & !(SOCK_NONBLOCK | SOCK_CLOEXEC), protocol) {
        (SOCK_STREAM, 0 | IPPROTO_TCP) => false,
        (SOCK_DGRAM, 0 | IPPROTO_UDP) => true,
        _ => return fail(EPROTONOSUPPORT),
    };
    with(|state| {
        if let Err(code) = net_in(state) {
            return fail(code);
        }
        let Some(slot) = state.free_slot() else { return fail(EMFILE) };
        state.table[slot] = Some(Open::Socket(shared(Socket { is: Is::Fresh { port: 0, datagram }, nonblocking, six })));
        state.set_cloexec(slot, cloexec);
        slot as c_int
    })
}

/// `connect(fd, address, length)`: a stream socket makes a connection to
/// the address, and waits until it is made or known not to be. A
/// datagram socket only remembers it: where send goes, and from where
/// recv takes.
///
/// # Safety
/// `address` must be null or point to `length` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn connect(fd: c_int, address: *const c_void, length: c_uint) -> c_int {
    let socket = match socket_of(fd) {
        Ok(socket) => socket,
        Err(code) => return fail(code),
    };
    let mut socket = socket.lock();
    // SAFETY: the caller's promise.
    let (to, port) = match unsafe { address_from(address, length, socket.six) } {
        Ok(found) => found,
        Err(code) => return fail(code),
    };
    match &mut socket.is {
        Is::Fresh { port: bound, datagram: true } => {
            let udp = match udp_bind(*bound, socket.six) {
                Ok(udp) => udp,
                Err(code) => return fail(code),
            };
            socket.is = Is::Datagram { socket: udp, peer: Some((to, port)) };
            return 0;
        }
        Is::Datagram { peer, .. } => {
            *peer = Some((to, port));
            return 0;
        }
        Is::Fresh { port: 0, .. } => {}
        // (A connection from a port chosen with bind is not something
        // the service can make yet.)
        Is::Fresh { .. } => return fail(EOPNOTSUPP),
        Is::Connected { .. } => return fail(EISCONN),
        Is::Listening(_) => return fail(EOPNOTSUPP),
    }
    if port == 0 {
        return fail(EINVAL);
    }
    let stream = match net().map(|net| net.tcp_connect(to, port)) {
        Ok(Ok(stream)) => stream,
        Ok(Err(error)) => return fail(reason(error)),
        Err(code) => return fail(code),
    };
    socket.is = Is::Connected { stream, shut: false };
    0
}

/// `bind(fd, address, length)`: the port the socket is to listen on, or
/// a datagram socket's port. The address part must be INADDR_ANY or this
/// machine's: a machine with one card has nothing else to choose.
///
/// # Safety
/// `address` must be null or point to `length` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn bind(fd: c_int, address: *const c_void, length: c_uint) -> c_int {
    let socket = match socket_of(fd) {
        Ok(socket) => socket,
        Err(code) => return fail(code),
    };
    let mut socket = socket.lock();
    // SAFETY: the caller's promise.
    let (_, port) = match unsafe { address_from(address, length, socket.six) } {
        Ok(found) => found,
        Err(code) => return fail(code),
    };
    let six = socket.six;
    match &mut socket.is {
        // A datagram socket is the service's at once: its port taken,
        // datagrams to it kept.
        Is::Fresh { port: 0, datagram: true } => match udp_bind(port, six) {
            Ok(udp) => {
                socket.is = Is::Datagram { socket: udp, peer: None };
                0
            }
            Err(code) => fail(code),
        },
        Is::Fresh { port: bound @ 0, .. } => {
            *bound = port;
            0
        }
        _ => fail(EINVAL),
    }
}

/// `listen(fd, backlog)`: connections to the bound port are taken from
/// now on. (Unbound: a free port of the service's choosing, which
/// getsockname tells.)
#[no_mangle]
pub extern "C" fn listen(fd: c_int, _backlog: c_int) -> c_int {
    let socket = match socket_of(fd) {
        Ok(socket) => socket,
        Err(code) => return fail(code),
    };
    let mut socket = socket.lock();
    let port = match &socket.is {
        Is::Fresh { port, datagram: false } => *port,
        Is::Listening(_) => return 0,
        Is::Connected { .. } => return fail(EISCONN),
        Is::Fresh { .. } | Is::Datagram { .. } => return fail(EOPNOTSUPP),
    };
    let six = socket.six;
    let listener = match net().map(|net| if six { net.tcp_listen6(port) } else { net.tcp_listen(port) }) {
        Ok(Ok(listener)) => listener,
        Ok(Err(error)) => return fail(reason(error)),
        Err(code) => return fail(code),
    };
    socket.is = Is::Listening(listener);
    0
}

/// `accept(fd, address, length)`: waits for the next connection to a
/// listening socket; a new descriptor for it. Non-blocking: EAGAIN if
/// none waits.
///
/// # Safety
/// `address` and `length` must be null, or as `getsockname` asks.
#[no_mangle]
pub unsafe extern "C" fn accept(fd: c_int, address: *mut c_void, length: *mut c_uint) -> c_int {
    if with(|state| state.free_slot().is_none()) {
        return fail(EMFILE);
    }
    let socket = match socket_of(fd) {
        Ok(socket) => socket,
        Err(code) => return fail(code),
    };
    // Waiting for a connection, with only this socket's lock held.
    let six = socket.lock().six;
    // A handler installed without SA_RESTART ends the wait (eintr-1):
    // made here, each look at the listener not waiting.
    let unless = crate::interrupt::Unless::restartable();
    let stream = {
        let mut socket = socket.lock();
        let nonblocking = socket.nonblocking;
        match &mut socket.is {
            Is::Listening(listener) => loop {
                match listener.accept_until(0) {
                    Ok(Some(stream)) => break stream,
                    Ok(None) if nonblocking => return fail(EAGAIN),
                    Ok(None) => {
                        if unless.wait_ready(listener.channel()) == Err(Error::Interrupted) {
                            return fail(EINTR);
                        }
                    }
                    Err(error) => return fail(reason(error)),
                }
            },
            _ => return fail(EINVAL),
        }
    };
    let (from, from_port) = stream.peer();
    // SAFETY: the caller's promise.
    unsafe { address_to(address, length, from, from_port, six) };
    // (Another thread may have taken the last free descriptor
    // meanwhile; then the connection is dropped, closed, as Unix would
    // leave it waiting.)
    with(|state| {
        let Some(slot) = state.free_slot() else { return fail(EMFILE) };
        state.table[slot] = Some(Open::Socket(shared(Socket { is: Is::Connected { stream, shut: false }, nonblocking: false, six })));
        slot as c_int
    })
}

/// `sendto(fd, buffer, count, flags, address, length)`: a datagram to the
/// address (a null address: the connected peer); on a stream socket, as
/// `send`. MSG_DONTWAIT and MSG_NOSIGNAL the flags known. A connection
/// found ended (EPIPE) raises SIGPIPE as write does (k264-2) -
/// unless MSG_NOSIGNAL - once the socket's lock is let go.
///
/// # Safety
/// `buffer` must point to `count` readable bytes; `address` be null or
/// point to `length` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn sendto(fd: c_int, buffer: *const c_void, count: usize, flags: c_int, address: *const c_void, length: c_uint) -> isize {
    if flags & !(MSG_DONTWAIT | MSG_NOSIGNAL) != 0 {
        return fail(EOPNOTSUPP);
    }
    if buffer.is_null() && count > 0 {
        return fail(EFAULT);
    }
    // SAFETY: the caller's promise of `count` bytes.
    let bytes = if count == 0 { &[][..] } else { unsafe { core::slice::from_raw_parts(buffer.cast::<u8>(), count) } };
    let socket = match socket_of(fd) {
        Ok(socket) => socket,
        Err(code) => return fail(code),
    };
    let mut socket = socket.lock();
    let to = if address.is_null() {
        None
    } else {
        // SAFETY: the caller's promise.
        match unsafe { address_from(address, length, socket.six) } {
            Ok(found) => Some(found),
            Err(code) => return fail(code),
        }
    };
    let dont_wait = socket.nonblocking || flags & MSG_DONTWAIT != 0;
    let sent = socket.send(bytes, dont_wait, to);
    drop(socket);
    match sent {
        Ok(count) => count as isize,
        Err(EPIPE) => crate::descriptors::broken_pipe(flags & MSG_NOSIGNAL == 0),
        Err(code) => fail(code),
    }
}

/// `recvfrom(fd, buffer, count, flags, address, length)`: a datagram, and
/// who sent it (to `address`, if not null); on a stream socket, as
/// `recv`. MSG_DONTWAIT the one flag known.
///
/// # Safety
/// `buffer` must point to `count` writable bytes; `address` and `length`
/// be null, or as `getsockname` asks.
#[no_mangle]
pub unsafe extern "C" fn recvfrom(fd: c_int, buffer: *mut c_void, count: usize, flags: c_int, address: *mut c_void, length: *mut c_uint) -> isize {
    if flags & !MSG_DONTWAIT != 0 {
        return fail(EOPNOTSUPP);
    }
    if buffer.is_null() && count > 0 {
        return fail(EFAULT);
    }
    // SAFETY: the caller's promise of `count` bytes.
    let out = if count == 0 { &mut [][..] } else { unsafe { core::slice::from_raw_parts_mut(buffer.cast::<u8>(), count) } };
    let socket = match socket_of(fd) {
        Ok(socket) => socket,
        Err(code) => return fail(code),
    };
    let mut socket = socket.lock();
    let dont_wait = socket.nonblocking || flags & MSG_DONTWAIT != 0;
    match socket.receive(out, dont_wait) {
        Ok((count, from)) => {
            if let Some((ip, port)) = from {
                // SAFETY: the caller's promise.
                unsafe { address_to(address, length, ip, port, socket.six) };
            }
            count as isize
        }
        Err(code) => fail(code),
    }
}

/// `send(fd, buffer, count, flags)`: `sendto` to the connected peer.
///
/// # Safety
/// As `write`'s.
#[no_mangle]
pub unsafe extern "C" fn send(fd: c_int, buffer: *const c_void, count: usize, flags: c_int) -> isize {
    // SAFETY: the caller's promise, passed on.
    unsafe { sendto(fd, buffer, count, flags, core::ptr::null(), 0) }
}

/// `recv(fd, buffer, count, flags)`: `recvfrom`, not asking who.
///
/// # Safety
/// As `read`'s.
#[no_mangle]
pub unsafe extern "C" fn recv(fd: c_int, buffer: *mut c_void, count: usize, flags: c_int) -> isize {
    // SAFETY: the caller's promise, passed on.
    unsafe { recvfrom(fd, buffer, count, flags, core::ptr::null_mut(), core::ptr::null_mut()) }
}

/// `shutdown(fd, how)`: SHUT_WR (or SHUT_RDWR) - nothing more will be
/// written; the other side reads to the end. SHUT_RD changes nothing
/// here: what arrives is kept until it is read or the socket closed.
#[no_mangle]
pub extern "C" fn shutdown(fd: c_int, how: c_int) -> c_int {
    let socket = match socket_of(fd) {
        Ok(socket) => socket,
        Err(code) => return fail(code),
    };
    let mut socket = socket.lock();
    match (&mut socket.is, how) {
        (Is::Connected { .. }, SHUT_RD) => 0,
        (Is::Connected { shut: true, .. }, SHUT_WR | SHUT_RDWR) => 0,
        (Is::Connected { stream, shut }, SHUT_WR | SHUT_RDWR) => match stream.shutdown() {
            Ok(()) => {
                *shut = true;
                0
            }
            Err(error) => fail(reason(error)),
        },
        (Is::Connected { .. }, _) => fail(EINVAL),
        (_, _) => fail(ENOTCONN),
    }
}

/// `setsockopt(fd, level, option, value, length)`: SO_REUSEADDR is
/// taken and changes nothing - a port is free again as soon as nothing
/// uses it. Nothing else is known.
#[no_mangle]
pub extern "C" fn setsockopt(fd: c_int, level: c_int, option: c_int, value: *const c_void, length: c_uint) -> c_int {
    match socket_of(fd) {
        Ok(_) if level == SOL_SOCKET && option == SO_REUSEADDR => 0,
        // TCP here never holds a small write back (no Nagle): "no delay"
        // is what every connection does; asking for delay is refused.
        Ok(socket) if level == IPPROTO_TCP && option == TCP_NODELAY && !is_datagram(&socket.lock()) => {
            if value.is_null() || (length as usize) < core::mem::size_of::<c_int>() {
                return fail(EINVAL);
            }
            // SAFETY: not null, and the caller's promise of `length`
            // bytes, enough for an int.
            match unsafe { value.cast::<c_int>().read_unaligned() } {
                0 => fail(ENOPROTOOPT),
                _ => 0,
            }
        }
        // An IPv6 socket for IPv4 machines too (K36): what every one is.
        Ok(socket) if level == IPPROTO_IPV6 && option == IPV6_V6ONLY && socket.lock().six => {
            if value.is_null() || (length as usize) < core::mem::size_of::<c_int>() {
                return fail(EINVAL);
            }
            // SAFETY: not null, and the caller's promise of `length`
            // bytes, enough for an int.
            match unsafe { value.cast::<c_int>().read_unaligned() } {
                0 => 0,
                _ => fail(ENOPROTOOPT),
            }
        }
        Ok(_) => fail(ENOPROTOOPT),
        Err(code) => fail(code),
    }
}

/// Whether the socket is UDP's.
fn is_datagram(socket: &Socket) -> bool {
    matches!(socket.is, Is::Fresh { datagram: true, .. } | Is::Datagram { .. })
}

/// `getsockopt(fd, level, option, value, length)`: an option's value, an
/// int, as setsockopt leaves it here: SO_ERROR 0 (each call says its own
/// failure, none is kept for later), SO_TYPE, SO_REUSEADDR 1 (always so),
/// TCP_NODELAY 1 (never delayed), IPV6_V6ONLY 0 (every IPv6 socket
/// reaches IPv4 too). Any other: -1 with ENOPROTOOPT. For Rust's std
/// (J15), which asks SO_ERROR after a connection with a time limit.
///
/// # Safety
/// `length` must point to a socklen_t, and `value` to that many
/// writable bytes.
#[no_mangle]
pub unsafe extern "C" fn getsockopt(fd: c_int, level: c_int, option: c_int, value: *mut c_void, length: *mut c_uint) -> c_int {
    if value.is_null() || length.is_null() {
        return fail(EFAULT);
    }
    let socket = match socket_of(fd) {
        Ok(socket) => socket,
        Err(code) => return fail(code),
    };
    let answer = {
        let socket = socket.lock();
        let datagram = is_datagram(&socket);
        match (level, option) {
            (SOL_SOCKET, SO_ERROR) => 0,
            (SOL_SOCKET, SO_TYPE) => {
                if datagram {
                    SOCK_DGRAM
                } else {
                    SOCK_STREAM
                }
            }
            (SOL_SOCKET, SO_REUSEADDR) => 1,
            (IPPROTO_TCP, TCP_NODELAY) if !datagram => 1,
            (IPPROTO_IPV6, IPV6_V6ONLY) if socket.six => 0,
            _ => return fail(ENOPROTOOPT),
        }
    };
    // SAFETY: the caller's promise.
    if (unsafe { length.read() } as usize) < core::mem::size_of::<c_int>() {
        return fail(EINVAL);
    }
    // SAFETY: the caller's promise: `*length` writable bytes, at least an
    // int's (just checked).
    unsafe {
        value.cast::<c_int>().write_unaligned(answer);
        length.write(core::mem::size_of::<c_int>() as c_uint);
    }
    0
}

/// `getsockname(fd, address, length)`: the port of this machine the
/// socket uses. (The address part is left 0.0.0.0, "this machine":
/// the library does not ask the service which address that is.)
///
/// # Safety
/// `length` must point to a socklen_t and `address` to that many
/// writable bytes.
#[no_mangle]
pub unsafe extern "C" fn getsockname(fd: c_int, address: *mut c_void, length: *mut c_uint) -> c_int {
    if address.is_null() || length.is_null() {
        return fail(EFAULT);
    }
    let socket = match socket_of(fd) {
        Ok(socket) => socket,
        Err(code) => return fail(code),
    };
    let socket = socket.lock();
    let port = match &socket.is {
        Is::Fresh { port, .. } => *port,
        Is::Connected { stream, .. } => stream.local_port(),
        Is::Listening(listener) => listener.port(),
        Is::Datagram { socket, .. } => socket.port(),
    };
    let nobody = if socket.six { Ip::V6(Ipv6::UNSPECIFIED) } else { Ip::V4(Ipv4::NONE) };
    // SAFETY: the caller's promise.
    unsafe { address_to(address, length, nobody, port, socket.six) };
    0
}

/// `getpeername(fd, address, length)`: the machine and port at the other
/// end - a connected stream's peer, or the address a datagram socket was
/// connected to (libc-gaps-1, for LLDB). Not connected: ENOTCONN, as on
/// Unix; a listening socket has no peer either.
///
/// # Safety
/// As `getsockname`'s.
#[no_mangle]
pub unsafe extern "C" fn getpeername(fd: c_int, address: *mut c_void, length: *mut c_uint) -> c_int {
    if address.is_null() || length.is_null() {
        return fail(EFAULT);
    }
    let socket = match socket_of(fd) {
        Ok(socket) => socket,
        Err(code) => return fail(code),
    };
    let socket = socket.lock();
    let (ip, port) = match &socket.is {
        Is::Connected { stream, .. } => stream.peer(),
        Is::Datagram { peer: Some(peer), .. } => *peer,
        Is::Fresh { .. } | Is::Listening(_) | Is::Datagram { peer: None, .. } => return fail(ENOTCONN),
    };
    // SAFETY: the caller's promise.
    unsafe { address_to(address, length, ip, port, socket.six) };
    0
}
