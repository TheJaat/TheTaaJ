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
//! accept with nobody waiting. poll asks each socket whether it is ready
//! (K49, `ready`).
//!
//! connect (k203-threads-2) asks the service for the connection and
//! follows its making (`taaj::net::Connecting`): a non-blocking socket
//! says EINPROGRESS at once, poll says it writable once the connection
//! is made or known not to be, and SO_ERROR (or the next connect) says
//! which; a blocking one waits, and a handler without SA_RESTART ends
//! the wait with EINTR - the connection goes on being made, as POSIX
//! has it (connect again: EALREADY while it is; then 0, or why not).
//!
//! AF_INET6 (K36): the same, with a struct sockaddr_in6 for an address;
//! an IPv6 socket reaches IPv4 machines too, as ::ffff:a.b.c.d (Linux's
//! default - IPV6_V6ONLY 0, and 1 is not offered).
//!
//! **socketpair(AF_UNIX, SOCK_STREAM)** (k264-4): two sockets connected
//! to each other, made of one channel - a channel carries messages both
//! ways, so each end reads what the other writes, as stream DATA
//! messages, the way a pipe's ends do (pipes.rs's Reader reads them).
//! No network service is asked, and no right is needed: the pair is
//! this program's own, as a pipe is. What CPython's asyncio wakes its
//! loop with (`socket.socketpair()`, its "self-pipe"), and
//! multiprocessing's duplex Pipe. shutdown(SHUT_WR) sends PAIR_SHUT,
//! and the other end reads to the end; a closed end is the other's
//! EPIPE (SIGPIPE as for a pipe) and end of stream. A read or a write
//! on a pair waits with the socket's lock let go, so one thread may
//! write on an end while another waits to read from it. Not here: a
//! named AF_UNIX socket (bind to a path), SOCK_DGRAM and SOCK_SEQPACKET
//! pairs, and descriptors passed over a pair (SCM_RIGHTS).
//!
//! **socket(AF_UNIX, ...)** (k264-4) makes a socket that can be nothing
//! but unnamed: bind and connect - to a name in the file system, which
//! is not here - say EOPNOTSUPP, listen too. It was EAFNOSUPPORT at the
//! socket call, and programs that see AF_UNIX defined make one to find
//! out whether bind works (CPython's tests ask so before every AF_UNIX
//! test, and a failed socket call ended whole modules of them).

use core::ffi::{c_int, c_uint, c_void};

use alloc::sync::Arc;

use taaj::net::{Arrival, Connecting, Ip, Ipv4, Ipv6, NetError, TcpListener, TcpStream, UdpSocket};
use taaj::{Error, Handle};

use crate::descriptors::{fail, shared, with, Open, Shared, State};
use crate::pipes::Reader;
use crate::errno::*;

const AF_UNIX: c_int = 1;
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
const SO_SNDBUF: c_int = 7;
const SO_RCVBUF: c_int = 8;
/// SO_SNDBUF's and SO_RCVBUF's value before any is set (k264-5): the
/// network service's first ring for a connection's bytes each way
/// (net/src/tcp.rs's RING_FIRST), and the least one may set.
const BUFFER_FIRST: c_int = 16 * 1024;
const BUFFER_LEAST: c_int = 2048;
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
    pub(crate) is: Is,
    /// What would wait fails with EAGAIN instead (K33).
    pub nonblocking: bool,
    /// AF_INET6 (K36): its addresses are struct sockaddr_in6.
    pub six: bool,
    /// The address bind named (k264-5), which getsockname says: the
    /// service listens on every address of this machine whichever is
    /// named, but a program that bound 127.0.0.1 asks its socket where
    /// to connect and must hear 127.0.0.1 - CPython's servers do so,
    /// and 0.0.0.0 is no address to connect to. None: none named.
    at: Option<Ip>,
    /// SO_REUSEADDR as the program set it (k264-5): a port is free
    /// again at once here, set or not, so it changes nothing, but it is
    /// said back as set - CPython's tests refuse a socket that says 1
    /// where they set nothing (support.socket_helper.bind_port).
    reuse: bool,
    /// SO_SNDBUF and SO_RCVBUF as the program set them (k264-5): kept
    /// and said back, as a hint is - Linux too takes them as one and
    /// sizes its queues itself; here the service sizes its rings (they
    /// grow as a connection needs) and is not told. Programs and
    /// CPython's tests set them and stop on ENOPROTOOPT.
    buffers: [c_int; 2],
    /// Why a connection made without waiting was not (k203-threads-2):
    /// what SO_ERROR says once, or the next connect; 0 for nothing.
    error: c_int,
}

#[allow(clippy::large_enum_variant)]
pub(crate) enum Is {
    Fresh { port: u16, datagram: bool },
    /// A connection being made (k203-threads-2): a non-blocking
    /// connect's, or a blocking one's that a signal ended.
    Connecting(Connecting),
    Connected { stream: TcpStream, shut: bool },
    Listening(TcpListener),
    /// A stream socket bound, not yet listening (k264-5): the service's
    /// listener made at bind, so that its port is taken then and
    /// getsockname says it - bind to port 0 and ask which (CPython's
    /// servers and tests do; it said 0). `asked`: the port bind named.
    /// Connections that come before listen() wait for it, where Linux
    /// would refuse them.
    Bound { listener: TcpListener, asked: u16 },
    Datagram { socket: UdpSocket, peer: Option<(Ip, u16)> },
    /// One end of a socketpair (k264-4): reads the channel, and writes
    /// on it; `shut` once shutdown(SHUT_WR) sent PAIR_SHUT.
    Pair { end: Arc<Reader>, shut: bool },
    /// socket(AF_UNIX, ...) (k264-4): never named, never connected.
    Unnamed { datagram: bool },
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
    /// What changes it is not all in `wait_on`: poll looks again soon
    /// (a socketpair's end waiting for a message and for room at once).
    pub look_again: bool,
}

impl Socket {
    fn new(is: Is, nonblocking: bool, six: bool) -> Socket {
        Socket { is, nonblocking, six, at: None, reuse: false, buffers: [BUFFER_FIRST; 2], error: 0 }
    }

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
        // A connection being made has nothing yet (`receive` waits on
        // it); one that failed says why, once (k203-threads-2).
        if let Some(code) = self.unmade() {
            return Err(code);
        }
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
            Is::Pair { end, .. } => pair_read(end, out, true).map(|count| (count, None)),
            _ => Err(ENOTCONN),
        }
    }

    /// Bytes out: to `to` for a datagram socket (or its peer), on the
    /// connection for a stream. How many went.
    fn send(&mut self, bytes: &[u8], dont_wait: bool, to: Option<(Ip, u16)>) -> Result<usize, c_int> {
        // A connection being made: sent to once made, as on Linux - at
        // once EAGAIN without waiting, else after the wait (a handler
        // without SA_RESTART ends it: EINTR). One that failed says why,
        // once (k203-threads-2).
        let unless = crate::interrupt::Unless::restartable();
        loop {
            match self.unmade() {
                Some(EAGAIN) if !dont_wait => {
                    let Is::Connecting(connecting) = &self.is else { continue };
                    if unless.wait_ready(connecting.answer_channel()) == Err(Error::Interrupted) {
                        return Err(EINTR);
                    }
                }
                Some(code) => return Err(code),
                None => break,
            }
        }
        if let Is::Fresh { port, datagram: true } = self.is {
            // A datagram socket's first send: bound now, to a free port
            // if bind did not name one.
            self.is = Is::Datagram { socket: udp_bind(port, self.six)?, peer: None };
        }
        match &mut self.is {
            Is::Connected { shut: true, .. } | Is::Pair { shut: true, .. } => Err(EPIPE),
            Is::Pair { .. } if to.is_some() => Err(EISCONN),
            Is::Pair { end, .. } => pair_write(end.channel.0, bytes, dont_wait),
            Is::Connected { .. } if to.is_some() => Err(EISCONN),
            Is::Connected { stream, .. } if dont_wait => match stream.try_write(bytes) {
                Ok(0) if !bytes.is_empty() => Err(EAGAIN),
                Ok(count) => Ok(count),
                Err(NetError::Refused(abi::net::RESET)) => Err(EPIPE),
                Err(error) => Err(reason(error)),
            },
            Is::Connected { stream, .. } => stream_send(stream, bytes),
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

    /// For a read or a write (k203-threads-2): EAGAIN while the
    /// connection is being made, why it was not once it failed (taken:
    /// said once), else None - go on.
    fn unmade(&mut self) -> Option<c_int> {
        self.settle();
        match self.is {
            Is::Connecting(_) => Some(EAGAIN),
            Is::Fresh { datagram: false, .. } if self.error != 0 => Some(core::mem::take(&mut self.error)),
            _ => None,
        }
    }

    /// A connection being made whose answer has come (k203-threads-2):
    /// Connected, or a fresh socket again with why not kept in `error`.
    /// Anything else, or no answer yet: as it was.
    fn settle(&mut self) {
        let Is::Connecting(connecting) = &self.is else { return };
        if !connecting.answered() {
            return;
        }
        let Is::Connecting(connecting) = core::mem::replace(&mut self.is, Is::Fresh { port: 0, datagram: false }) else { return };
        match connecting.finish() {
            Ok(Ok(stream)) => self.is = Is::Connected { stream, shut: false },
            Ok(Err(error)) => self.error = reason(error),
            // (Answered, so never; as it was, if it were.)
            Err(connecting) => self.is = Is::Connecting(connecting),
        }
    }

    /// Whether a read or a write would wait (K49), and what to wait on.
    pub fn ready(&mut self) -> Readiness {
        let none = Readiness { readable: false, writable: false, hung_up: false, wait_on: None, look_again: false };
        // A connection being made: writable once it is (or is known not
        // to be: then hung up too, and SO_ERROR says why), as on Linux.
        self.settle();
        if let Is::Fresh { datagram: false, .. } = self.is {
            if self.error != 0 {
                return Readiness { writable: true, hung_up: true, ..none };
            }
        }
        match &mut self.is {
            Is::Connecting(connecting) => Readiness { wait_on: Some([connecting.answer_channel(), abi::wait::READY]), ..none },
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
                Readiness { readable, writable, hung_up: false, wait_on, look_again: false }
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
                Readiness { readable, writable, hung_up: false, wait_on, look_again: false }
            }
            // Nothing to read from yet, nor to write to; a datagram socket
            // can be written to (sendto binds it).
            Is::Fresh { datagram, .. } => Readiness { writable: *datagram, ..none },
            Is::Bound { .. } => none,
            Is::Unnamed { .. } => none,
            // A pair's end (k264-4): readable with bytes held or come,
            // or at the end; writable with room in the other end's
            // queue, or the other end gone (the write says EPIPE).
            Is::Pair { end, shut } => {
                let channel = end.channel.0;
                // None: another thread is reading it - what it waits
                // for, poll waits for too, on the channel.
                let readable = end.ready().is_some_and(|(bytes, ended)| bytes || ended);
                let writable = !*shut && matches!(taaj::object_wait_for(&[[channel, abi::wait::WRITABLE]], Some(0)), Ok(Some(_)));
                // One thing to wait on: the next message when nothing is
                // readable; room, when it is and a write would wait.
                // Neither readable nor writable (the queue full, nothing
                // come): waited on for a message, and looked at again
                // soon for room.
                let wait_on = if !readable {
                    Some([channel, abi::wait::READY])
                } else if !writable && !*shut {
                    Some([channel, abi::wait::WRITABLE])
                } else {
                    None
                };
                Readiness { readable, writable, hung_up: false, wait_on, look_again: !readable && !writable && !*shut }
            }
        }
    }
}

/// A read from a socketpair's end (k264-4): as a pipe's - waiting for
/// bytes, or `dont_wait` EAGAIN for none there now (or another thread
/// reading it); 0 at the end.
fn pair_read(end: &Reader, out: &mut [u8], dont_wait: bool) -> Result<usize, c_int> {
    if out.is_empty() {
        return Ok(0);
    }
    if dont_wait {
        end.read_now(out).ok_or(EAGAIN)
    } else {
        // -1 only for EINTR: a handler without SA_RESTART (eintr-1).
        usize::try_from(end.read(out)).map_err(|_| EINTR)
    }
}

/// A write on a socketpair's end (k264-4): all of `bytes`, waiting for
/// room - or, `dont_wait`, what fits now (EAGAIN for nothing). The
/// other end gone: EPIPE (the caller says SIGPIPE), unless some went
/// first - then the count, and the next write meets it.
fn pair_write(channel: Handle, bytes: &[u8], dont_wait: bool) -> Result<usize, c_int> {
    if !dont_wait {
        // A handler without SA_RESTART ends the wait for room (eintr-1):
        // EINTR if nothing went, else the count, as a pipe's write.
        return match crate::interrupt::write_stream(channel, bytes, &crate::interrupt::Unless::restartable()) {
            Ok(()) => Ok(bytes.len()),
            Err((went, _)) if went > 0 => Ok(went),
            Err((_, Error::PeerClosed)) => Err(EPIPE),
            Err((_, Error::Interrupted)) => Err(EINTR),
            Err(_) => Err(EIO),
        };
    }
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    message[0] = abi::stream::DATA;
    let mut written = 0;
    for chunk in bytes.chunks(abi::stream::DATA_MAX) {
        message[1..=chunk.len()].copy_from_slice(chunk);
        let code = match taaj::send(channel, &message[..=chunk.len()], &[]) {
            Ok(()) => {
                written += chunk.len();
                continue;
            }
            Err(Error::QueueFull) => EAGAIN,
            Err(Error::PeerClosed) => EPIPE,
            Err(_) => EIO,
        };
        return if written > 0 { Ok(written) } else { Err(code) };
    }
    Ok(written)
}

/// A blocking send on a TCP connection (k264-6): all of `bytes`, each
/// piece handed to the service as there is room for it - or, after a
/// handler installed without SA_RESTART ran on this thread while it
/// waited for room, EINTR if nothing went, else the count (POSIX's rule,
/// as a pipe's write: eintr-1). It went on for ever (the stream's own
/// `write_counted` waits for room itself), so a SIGALRM could not break
/// off a send to a peer that reads nothing (CPython's
/// test_sendall_interrupted). Part of it went and then the connection
/// failed: the count, as Linux's send says (k264-3) - the stream keeps
/// the failure, and the next send says it (EPIPE, SIGPIPE as
/// broken_pipe decides). Cut off or ended, nothing gone: EPIPE.
fn stream_send(stream: &mut TcpStream, bytes: &[u8]) -> Result<usize, c_int> {
    let unless = crate::interrupt::Unless::restartable();
    let mut went = 0;
    let mut idle = false;
    loop {
        match stream.try_write(&bytes[went..]) {
            Ok(count) => {
                idle &= count == 0;
                went += count;
            }
            Err(_) if went > 0 => return Ok(went),
            Err(NetError::Refused(abi::net::RESET)) => return Err(EPIPE),
            Err(error) => return Err(reason(error)),
        }
        if went == bytes.len() {
            return Ok(went);
        }
        // No room: `writable` asks the service to say when there is
        // (the ring's doorbell) - or there is room by now.
        if stream.writable() {
            continue;
        }
        // Messages come in on the same channel (what was received, the
        // doorbell): taken in so that they do not keep it READY. One
        // that cannot be (bytes held, unread) may: then the wait is
        // made again at most every millisecond, not at once. The
        // doorbell may be among those taken: room is looked for again
        // after, or the wait would be for a doorbell already rung.
        let _ = stream.readable();
        if stream.writable() {
            continue;
        }
        let deadline = if idle { Some(taaj::monotonic_ns().saturating_add(1_000_000)) } else { None };
        match unless.wait(&[[stream.channel(), stream.write_wait()]], deadline) {
            Err(Error::Interrupted) => return if went > 0 { Ok(went) } else { Err(EINTR) },
            Ok(Some(_)) => idle = !stream.writable(),
            _ => {}
        }
    }
}

/// A socketpair's end and whether it is non-blocking, if `socket` is
/// one: taken under its lock, used without - a read on it may wait, and
/// a write from another thread must not wait for that (k264-4).
fn pair_of(socket: &Shared<Socket>) -> Option<(Arc<Reader>, bool, bool)> {
    let socket = socket.lock();
    match &socket.is {
        Is::Pair { end, shut } => Some((end.clone(), socket.nonblocking, *shut)),
        _ => None,
    }
}

/// `read` on a socket (descriptors.rs): a pair's with its lock let go.
pub(crate) fn read(socket: &Shared<Socket>, out: &mut [u8]) -> isize {
    match pair_of(socket) {
        Some((end, nonblocking, _)) => pair_read(&end, out, nonblocking).map_or_else(fail, |count| count as isize),
        None => socket.lock().read(out),
    }
}

/// `write` on a socket (descriptors.rs): as `Socket::write`, a pair's
/// with its lock let go. EPIPE is the caller's to say.
pub(crate) fn write(socket: &Shared<Socket>, bytes: &[u8]) -> Result<usize, c_int> {
    match pair_of(socket) {
        Some((_, _, true)) => Err(EPIPE),
        Some((end, nonblocking, false)) => pair_write(end.channel.0, bytes, nonblocking),
        None => socket.lock().write(bytes),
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

/// An unnamed AF_UNIX socket's address, a socketpair end's (k264-4):
/// the family alone, as Linux gives it - sa_family_t's two bytes, and
/// `*length` 2. 0, as getsockname returns.
///
/// # Safety
/// As `address_to`'s.
unsafe fn unnamed_to(address: *mut c_void, length: *mut c_uint) -> c_int {
    let family = (AF_UNIX as u16).to_ne_bytes();
    // SAFETY: the caller's promise: `length` points to a socklen_t, and
    // `address` to that many bytes, of which no more are written.
    unsafe {
        let room = (*length as usize).min(family.len());
        core::ptr::copy_nonoverlapping(family.as_ptr(), address.cast::<u8>(), room);
        *length = family.len() as c_uint;
    }
    0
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
    if family == AF_UNIX {
        return unnamed(kind, protocol);
    }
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
        state.table[slot] = Some(Open::Socket(shared(Socket::new(Is::Fresh { port: 0, datagram }, nonblocking, six))));
        state.set_cloexec(slot, cloexec);
        slot as c_int
    })
}

/// socket(AF_UNIX, ...) (k264-4): SOCK_STREAM or SOCK_DGRAM, protocol
/// 0, the flags as socket takes them; no network service asked - it
/// will never reach one.
fn unnamed(kind: c_int, protocol: c_int) -> c_int {
    let (nonblocking, cloexec) = (kind & SOCK_NONBLOCK != 0, kind & SOCK_CLOEXEC != 0);
    let datagram = match (kind & !(SOCK_NONBLOCK | SOCK_CLOEXEC), protocol) {
        (SOCK_STREAM, 0) => false,
        (SOCK_DGRAM, 0) => true,
        _ => return fail(EPROTONOSUPPORT),
    };
    with(|state| {
        let Some(slot) = state.free_slot() else { return fail(EMFILE) };
        state.table[slot] = Some(Open::Socket(shared(Socket::new(Is::Unnamed { datagram }, nonblocking, false))));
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
    let shared_socket = match socket_of(fd) {
        Ok(socket) => socket,
        Err(code) => return fail(code),
    };
    let mut socket = shared_socket.lock();
    if let Is::Unnamed { .. } = socket.is {
        return fail(EOPNOTSUPP);
    }
    // SAFETY: the caller's promise.
    let (to, port) = match unsafe { address_from(address, length, socket.six) } {
        Ok((to, port)) => (this_machine(to), port),
        Err(code) => return fail(code),
    };
    // A connection made without waiting, answered since (k203-threads-2).
    socket.settle();
    // One that failed: why, once (as Linux's connect says the socket's
    // error), and then a fresh socket.
    if matches!(socket.is, Is::Fresh { port: 0, datagram: false }) && socket.error != 0 {
        return fail(core::mem::take(&mut socket.error));
    }
    // Still being made: EALREADY, without waiting - or waited for again
    // (a blocking connect a signal ended, asked again).
    if let Is::Connecting(connecting) = &socket.is {
        if socket.nonblocking {
            return fail(EALREADY);
        }
        let answer = connecting.answer_channel();
        drop(socket);
        return connect_wait(&shared_socket, answer);
    }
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
        // Bound to port 0, any port (k264-5): the listener let go, and
        // the connection from a port of the service's choosing, as
        // before binding made one.
        Is::Bound { asked: 0, .. } => {}
        // (A connection from a port chosen with bind is not something
        // the service can make yet.)
        Is::Fresh { .. } | Is::Bound { .. } => return fail(EOPNOTSUPP),
        Is::Connected { .. } | Is::Pair { .. } => return fail(EISCONN),
        // (Looked at above.)
        Is::Connecting(_) => return fail(EALREADY),
        Is::Listening(_) | Is::Unnamed { .. } => return fail(EOPNOTSUPP),
    }
    if port == 0 {
        return fail(EINVAL);
    }
    let connecting = match net().map(|net| net.tcp_connect_start(to, port)) {
        Ok(Ok(connecting)) => connecting,
        Ok(Err(error)) => return fail(reason(error)),
        Err(code) => return fail(code),
    };
    let answer = connecting.answer_channel();
    socket.is = Is::Connecting(connecting);
    if socket.nonblocking {
        return fail(EINPROGRESS);
    }
    // The wait with the socket's lock let go: another thread may poll
    // it, or ask its name, meanwhile.
    drop(socket);
    connect_wait(&shared_socket, answer)
}

/// A blocking connect's wait (k203-threads-2): until the service answers
/// on `answer` - then 0, or why not - or a handler without SA_RESTART has
/// run: EINTR, and the connection goes on being made (connect again, or
/// poll and SO_ERROR, say how it went).
fn connect_wait(socket: &Shared<Socket>, answer: Handle) -> c_int {
    let unless = crate::interrupt::Unless::restartable();
    if unless.wait_ready(answer) == Err(Error::Interrupted) {
        return fail(EINTR);
    }
    let mut socket = socket.lock();
    socket.settle();
    match &socket.is {
        Is::Connected { .. } => 0,
        Is::Fresh { .. } if socket.error != 0 => fail(core::mem::take(&mut socket.error)),
        // Closed meanwhile by another thread, or something else now.
        Is::Connecting(_) => fail(EALREADY),
        _ => fail(EBADF),
    }
}

/// `bind(fd, address, length)`: the port the socket is to listen on, or
/// a datagram socket's port. The address part must be INADDR_ANY or this
/// machine's: a machine with one card has nothing else to choose. The
/// address is kept for getsockname (k264-5).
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
    if let Is::Unnamed { .. } = socket.is {
        return fail(EOPNOTSUPP);
    }
    // SAFETY: the caller's promise.
    let (at, port) = match unsafe { address_from(address, length, socket.six) } {
        Ok(found) => found,
        Err(code) => return fail(code),
    };
    let six = socket.six;
    let bound = match &socket.is {
        // A datagram socket is the service's at once: its port taken,
        // datagrams to it kept.
        Is::Fresh { port: 0, datagram: true } => match udp_bind(port, six) {
            Ok(udp) => {
                socket.is = Is::Datagram { socket: udp, peer: None };
                0
            }
            Err(code) => fail(code),
        },
        // A stream socket's listener made now (k264-5): the port is
        // taken (EADDRINUSE here, as Linux says it), and known.
        Is::Fresh { port: 0, datagram: false } => match net().map(|net| if six { net.tcp_listen6(port) } else { net.tcp_listen(port) }) {
            Ok(Ok(listener)) => {
                socket.is = Is::Bound { listener, asked: port };
                0
            }
            Ok(Err(error)) => fail(reason(error)),
            Err(code) => fail(code),
        },
        _ => fail(EINVAL),
    };
    if bound == 0 && !at.is_unspecified() {
        socket.at = Some(at);
    }
    bound
}

/// Where connect and sendto go for an address (k264-5): INADDR_ANY
/// (0.0.0.0) and :: mean this machine, as on Linux - its loopback
/// address. What a server bound to every address and asked where it is
/// says; anything else as it is.
fn this_machine(to: Ip) -> Ip {
    match to {
        Ip::V4(v4) if v4 == Ipv4::NONE => Ip::V4(Ipv4([127, 0, 0, 1])),
        Ip::V6(v6) if v6.is_unspecified() => Ip::V6(Ipv6::LOOPBACK),
        other => other,
    }
}

/// `listen(fd, backlog)`: connections to the bound port are taken from
/// now on - its listener was made at bind (k264-5). (Unbound: a free
/// port of the service's choosing, which getsockname tells.)
#[no_mangle]
pub extern "C" fn listen(fd: c_int, _backlog: c_int) -> c_int {
    let socket = match socket_of(fd) {
        Ok(socket) => socket,
        Err(code) => return fail(code),
    };
    let mut socket = socket.lock();
    let port = match &socket.is {
        Is::Fresh { port, datagram: false } => *port,
        // Bound (k264-5): its listener, made at bind, takes connections.
        Is::Bound { .. } => {
            if let Is::Bound { listener, .. } = core::mem::replace(&mut socket.is, Is::Fresh { port: 0, datagram: false }) {
                socket.is = Is::Listening(listener);
            }
            return 0;
        }
        Is::Listening(_) => return 0,
        Is::Connected { .. } | Is::Pair { .. } => return fail(EISCONN),
        Is::Connecting(_) => return fail(EINVAL),
        Is::Fresh { .. } | Is::Datagram { .. } | Is::Unnamed { .. } => return fail(EOPNOTSUPP),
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
    // Waiting for a connection with no lock held (k264-5): the
    // socket's lock is taken to ask, and let go while the listener's
    // channel is waited on - so that another thread may ask the same
    // socket its name meanwhile (CPython's servers accept in one thread
    // while the other asks getsockname where to connect: it waited for
    // the lock, and both for ever). The Socket stays this call's while
    // it waits (`socket` holds it), and with it the channel.
    let six = socket.lock().six;
    // A handler installed without SA_RESTART ends the wait (eintr-1);
    // made here, before the first look, so one that runs between a look
    // and the wait still counts.
    let unless = crate::interrupt::Unless::restartable();
    let stream = loop {
        let channel = {
            let mut socket = socket.lock();
            let nonblocking = socket.nonblocking;
            match &mut socket.is {
                Is::Listening(listener) => match listener.accept_until(0) {
                    Ok(Some(stream)) => break stream,
                    Ok(None) if nonblocking => return fail(EAGAIN),
                    Ok(None) => listener.channel(),
                    Err(error) => return fail(reason(error)),
                },
                _ => return fail(EINVAL),
            }
        };
        if unless.wait_ready(channel) == Err(Error::Interrupted) {
            return fail(EINTR);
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
        state.table[slot] = Some(Open::Socket(shared(Socket::new(Is::Connected { stream, shut: false }, false, six))));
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
    if let Some((end, nonblocking, shut)) = pair_of(&socket) {
        // A pair's end (k264-4): its lock let go; connected, so no
        // address (EISCONN, as Linux says for a connected AF_UNIX one).
        let sent = match () {
            _ if !address.is_null() => Err(EISCONN),
            _ if shut => Err(EPIPE),
            _ => pair_write(end.channel.0, bytes, nonblocking || flags & MSG_DONTWAIT != 0),
        };
        return match sent {
            Ok(count) => count as isize,
            Err(EPIPE) => crate::descriptors::broken_pipe(flags & MSG_NOSIGNAL == 0),
            Err(code) => fail(code),
        };
    }
    let mut socket = socket.lock();
    let to = if address.is_null() {
        None
    } else {
        // SAFETY: the caller's promise.
        match unsafe { address_from(address, length, socket.six) } {
            Ok((to, port)) => Some((this_machine(to), port)),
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
    if let Some((end, nonblocking, _)) = pair_of(&socket) {
        // A pair's end (k264-4): its lock let go. Its peer has no name:
        // the address is left unwritten, its length 0 (Linux's for an
        // unnamed AF_UNIX peer).
        if !length.is_null() {
            // SAFETY: the caller's promise.
            unsafe { length.write(0) };
        }
        return pair_read(&end, out, nonblocking || flags & MSG_DONTWAIT != 0).map_or_else(fail, |count| count as isize);
    }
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
        // A pair's end (k264-4): SHUT_WR tells the other end nothing
        // more comes (PAIR_SHUT, which it reads as the end); SHUT_RD, as
        // for TCP here, changes nothing.
        (Is::Pair { .. }, SHUT_RD) => 0,
        (Is::Pair { shut: true, .. }, SHUT_WR | SHUT_RDWR) => 0,
        (Is::Pair { end, shut }, SHUT_WR | SHUT_RDWR) => {
            let channel = end.channel.0;
            loop {
                match taaj::send(channel, &[crate::pipes::PAIR_SHUT], &[]) {
                    // The other end gone: nothing to tell.
                    Ok(()) | Err(Error::PeerClosed) => break,
                    Err(Error::QueueFull) => {
                        let _ = taaj::wait_writable(channel, None);
                    }
                    Err(_) => return fail(EIO),
                }
            }
            *shut = true;
            0
        }
        (Is::Pair { .. }, _) => fail(EINVAL),
        (_, _) => fail(ENOTCONN),
    }
}

/// `setsockopt(fd, level, option, value, length)`: SO_REUSEADDR is
/// taken and changes nothing - a port is free again as soon as nothing
/// uses it. Nothing else is known.
#[no_mangle]
pub extern "C" fn setsockopt(fd: c_int, level: c_int, option: c_int, value: *const c_void, length: c_uint) -> c_int {
    match socket_of(fd) {
        Ok(socket) if level == SOL_SOCKET && option == SO_REUSEADDR => {
            if value.is_null() || (length as usize) < core::mem::size_of::<c_int>() {
                return fail(EINVAL);
            }
            // SAFETY: not null, and the caller's promise of `length`
            // bytes, enough for an int.
            socket.lock().reuse = unsafe { value.cast::<c_int>().read_unaligned() } != 0;
            0
        }
        Ok(socket) if level == SOL_SOCKET && (option == SO_SNDBUF || option == SO_RCVBUF) => {
            if value.is_null() || (length as usize) < core::mem::size_of::<c_int>() {
                return fail(EINVAL);
            }
            // SAFETY: not null, and the caller's promise of `length`
            // bytes, enough for an int.
            let asked = unsafe { value.cast::<c_int>().read_unaligned() };
            socket.lock().buffers[usize::from(option == SO_RCVBUF)] = asked.max(BUFFER_LEAST);
            0
        }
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
    matches!(socket.is, Is::Fresh { datagram: true, .. } | Is::Datagram { .. } | Is::Unnamed { datagram: true })
}

/// `getsockopt(fd, level, option, value, length)`: an option's value, an
/// int, as setsockopt leaves it here: SO_ERROR why a connection made
/// without waiting was not (k203-threads-2), else 0 (each other call says
/// its own failure), SO_TYPE, SO_REUSEADDR as set (k264-5;
/// a port is free again at once here either way), SO_SNDBUF and
/// SO_RCVBUF as set (k264-5: 16 KiB before, 2 KiB the least; a hint),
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
        let mut socket = socket.lock();
        let datagram = is_datagram(&socket);
        match (level, option) {
            // Why a connection made without waiting was not, once
            // (k203-threads-2); 0 while it is being made, or was made.
            (SOL_SOCKET, SO_ERROR) => {
                socket.settle();
                core::mem::take(&mut socket.error)
            }
            (SOL_SOCKET, SO_TYPE) => {
                if datagram {
                    SOCK_DGRAM
                } else {
                    SOCK_STREAM
                }
            }
            (SOL_SOCKET, SO_REUSEADDR) => c_int::from(socket.reuse),
            (SOL_SOCKET, SO_SNDBUF) => socket.buffers[0],
            (SOL_SOCKET, SO_RCVBUF) => socket.buffers[1],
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
/// socket uses, and the address bind named (k264-5) - 0.0.0.0, "this
/// machine", if it named none; a connection's, its peer's if that is
/// this machine's loopback, else 0.0.0.0 (the library does not ask the
/// service which of its addresses a connection is from).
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
    let nobody = if socket.six { Ip::V6(Ipv6::UNSPECIFIED) } else { Ip::V4(Ipv4::NONE) };
    let (at, port) = match &socket.is {
        // SAFETY: the caller's promise.
        Is::Pair { .. } | Is::Unnamed { .. } => return unsafe { unnamed_to(address, length) },
        Is::Fresh { port, .. } => (None, *port),
        // (Its port here is the service's to choose, and not said yet.)
        Is::Connecting(_) => (None, 0),
        // A connection to this machine's loopback address is from it
        // too (k264-5); any other's address here is not asked.
        Is::Connected { stream, .. } => (Some(stream.peer().0).filter(|peer| is_loopback(*peer)), stream.local_port()),
        Is::Listening(listener) | Is::Bound { listener, .. } => (socket.at, listener.port()),
        Is::Datagram { socket: udp, .. } => (socket.at, udp.port()),
    };
    // SAFETY: the caller's promise.
    unsafe { address_to(address, length, at.unwrap_or(nobody), port, socket.six) };
    0
}

/// 127.0.0.0/8 or ::1.
fn is_loopback(ip: Ip) -> bool {
    match ip {
        Ip::V4(v4) => v4.0[0] == 127,
        Ip::V6(v6) => v6.is_loopback(),
    }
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
        // SAFETY: the caller's promise.
        Is::Pair { .. } => return unsafe { unnamed_to(address, length) },
        Is::Fresh { .. } | Is::Connecting(_) | Is::Listening(_) | Is::Bound { .. } | Is::Datagram { peer: None, .. } | Is::Unnamed { .. } => return fail(ENOTCONN),
    };
    // SAFETY: the caller's promise.
    unsafe { address_to(address, length, ip, port, socket.six) };
    0
}

/// `socketpair(domain, type, protocol, sockets)` (k264-4): two sockets
/// connected to each other - AF_UNIX (AF_LOCAL) and SOCK_STREAM, with
/// SOCK_NONBLOCK and SOCK_CLOEXEC or'd in as socket takes them; made of
/// one channel (above), the lowest two free descriptors, `sockets[0]`
/// first. Refused, as Linux refuses them: another AF_UNIX type
/// (EPROTONOSUPPORT here - SOCK_DGRAM and SOCK_SEQPACKET are not made),
/// a protocol other than 0 (EPROTONOSUPPORT), TCP and UDP (EOPNOTSUPP:
/// they have no pairs), any other family (EAFNOSUPPORT).
///
/// # Safety
/// `sockets` must be null or valid for writing two ints.
#[no_mangle]
pub unsafe extern "C" fn socketpair(domain: c_int, kind: c_int, protocol: c_int, sockets: *mut c_int) -> c_int {
    match domain {
        AF_UNIX => {}
        AF_INET | AF_INET6 => return fail(EOPNOTSUPP),
        _ => return fail(EAFNOSUPPORT),
    }
    let (nonblocking, cloexec) = (kind & SOCK_NONBLOCK != 0, kind & SOCK_CLOEXEC != 0);
    if kind & !(SOCK_NONBLOCK | SOCK_CLOEXEC) != SOCK_STREAM || protocol != 0 {
        return fail(EPROTONOSUPPORT);
    }
    if sockets.is_null() {
        return fail(EFAULT);
    }
    let Ok((one, other)) = taaj::channel_create() else { return fail(ENFILE) };
    let end = |handle| Open::Socket(shared(Socket::new(Is::Pair { end: Arc::new(Reader::for_pair(handle)), shut: false }, nonblocking, false)));
    let made = with(|state| {
        let Some(first) = state.free_slot() else {
            let _ = taaj::close(one);
            return None;
        };
        state.table[first] = Some(end(one));
        let Some(second) = state.free_slot() else {
            state.table[first] = None; // closes `one`
            return None;
        };
        state.table[second] = Some(end(other));
        state.set_cloexec(first, cloexec);
        state.set_cloexec(second, cloexec);
        Some((first, second))
    });
    match made {
        Some((first, second)) => {
            // SAFETY: the caller's promise, and not null.
            unsafe {
                *sockets = first as c_int;
                *sockets.add(1) = second as c_int;
            }
            0
        }
        None => {
            let _ = taaj::close(other);
            fail(EMFILE)
        }
    }
}
