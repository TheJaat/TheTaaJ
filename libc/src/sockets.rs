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
//! write on an end while another waits to read from it. A SOCK_STREAM
//! pair is a stream channel (pipe-capacity-1): 64 KiB however small the
//! writes. Not here: SOCK_DGRAM pairs, and descriptors passed over a
//! pair (SCM_RIGHTS).
//!
//! **Named AF_UNIX sockets** (unix-named-1; the design in its journal
//! entry): socket(AF_UNIX, SOCK_STREAM or SOCK_SEQPACKET), then
//!
//!   bind(path)        the file service makes a socket node at `path`
//!                     (S_IFSOCK; EADDRINUSE if anything is there) and
//!                     keeps the other end of this socket's *port*, a
//!                     channel only connections come on (`UnixBound`)
//!   listen()          they are taken from now on
//!   accept()          the next connection on the port: the
//!                     connector's end of a channel it made, which
//!                     becomes a pair's end here
//!   connect(path)     a channel made, one end sent to the file service
//!                     with the path - which hands it to the listener's
//!                     port if this program's channel may write that
//!                     node (EACCES, ENOENT) and someone listens
//!                     (ECONNREFUSED) - the other kept as a pair's end
//!
//! so read, write, poll and shutdown on a connection are the pair's,
//! and the file service carries none of its bytes. unlink(path) takes
//! the name away (the listener keeps the connections it has; no more
//! come). getsockname says the path a socket was bound to (an accepted
//! one: its listener's), getpeername the path connected to; an unnamed
//! end says the family alone. SOCK_SEQPACKET is a plain channel, each
//! write one message (16383 bytes at most, EMSGSIZE past them) and each
//! read one, what does not fit dropped. SO_PEERCRED: the peer's pid as
//! its library said it (the kernel does not say who sent a message: a
//! claim, never proof), uid and gid nobody's (65534, unix-named-2): never
//! authority, never root's. Not here: SOCK_DGRAM
//! names, abstract names (a leading NUL), autobind (listen or connect
//! of an unbound socket naming none) - EOPNOTSUPP, EINVAL.
//!
//! **socket(AF_UNIX, ...)** (k264-4) makes a socket unnamed until it is
//! bound or connected (`Unnamed`). It was EAFNOSUPPORT at the socket
//! call, and programs that see AF_UNIX defined make one to find out
//! whether bind works (CPython's tests ask so before every AF_UNIX test,
//! and a failed socket call ended whole modules of them).

use core::ffi::{c_int, c_uint, c_void};

use alloc::sync::Arc;

use taaj::net::{Arrival, Connecting, Ip, Ipv4, Ipv6, NetError, TcpListener, TcpStream, UdpSocket};
use taaj::{Error, Handle};

use crate::descriptors::{fail, with, Open, State};
use crate::pipes::Reader;
use crate::errno::*;

const AF_UNIX: c_int = 1;
const AF_INET: c_int = 2;
const AF_INET6: c_int = 10;
const IPPROTO_IPV6: c_int = 41;
const IPV6_V6ONLY: c_int = 26;
const SOCK_STREAM: c_int = 1;
const SOCK_DGRAM: c_int = 2;
const SOCK_SEQPACKET: c_int = 5;
/// getsockopt's peer credentials (Linux's number): a struct ucred.
const SO_PEERCRED: c_int = 17;
/// The uid and gid SO_PEERCRED says (unix-named-2): Linux's overflow
/// id, "nobody" - no peer is vouched for, so none is said to be root.
const PEER_NOBODY: u32 = 65534;
/// A struct sockaddr_un: the family, then sun_path's 108 bytes.
const SOCKADDR_UN: usize = 110;
const SUN_PATH: usize = 108;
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
const SO_ACCEPTCONN: c_int = 30;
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
/// recvmsg's flag (Linux's, webkit-1): the descriptors a message brings
/// are close-on-exec, made so as they are numbered. GLib asks it of
/// every receive once sys/socket.h defines it.
const MSG_CMSG_CLOEXEC: c_int = 0x4000_0000;
/// What recvmsg says in msg_flags: the record had more data than fitted
/// (the rest dropped) ...
const MSG_TRUNC: c_int = 0x20;
/// ... and it brought descriptors that are not given (no room in the
/// control buffer or the table, or refused: design webkit.md §10).
const MSG_CTRUNC: c_int = 0x8;
/// The size of a struct sockaddr_in (netinet/in.h), and of a struct
/// sockaddr_in6.
const SOCKADDR_IN: usize = 16;
const SOCKADDR_IN6: usize = 28;

/// A socket as the descriptor table shares it (`Open::Socket`): its
/// lock, and - outside the lock, fixed when it is made - whether it is
/// an unnamed socket pair's end, the one kind that travels (webkit-1,
/// passing.rs). So a spawn decides without waiting for the lock a TCP or
/// UDP socket holds across a blocking call; a pair's end holds it only
/// for a moment. (A socket made otherwise never becomes such an end: a
/// connect or accept makes a named connection's.)
pub(crate) struct SocketCell {
    socket: taaj::sync::Mutex<Socket>,
    pub(crate) travels: bool,
}

impl core::ops::Deref for SocketCell {
    type Target = taaj::sync::Mutex<Socket>;
    fn deref(&self) -> &Self::Target {
        &self.socket
    }
}

pub(crate) type SharedSocket = Arc<SocketCell>;

fn shared_socket(socket: Socket, travels: bool) -> SharedSocket {
    Arc::new(SocketCell { socket: taaj::sync::Mutex::new(socket), travels })
}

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
    /// The answer channel of the connect `settle` finished, kept open
    /// until the socket goes (k203-threads-2's review): another thread
    /// may be waiting on it (poll, a blocking connect or send), and a
    /// handle closed under a wait may come back as another's number.
    answered: Option<taaj::net::Answered>,
    /// An AF_UNIX socket's names and peer (unix-named-1).
    unix: Unix,
}

/// What an AF_UNIX socket knows of itself and its peer (unix-named-1).
#[derive(Default)]
pub(crate) struct Unix {
    /// The path it was bound to as the program gave it (an accepted
    /// connection: its listener's), which getsockname says.
    local: Option<alloc::vec::Vec<u8>>,
    /// The path it connected to, which getpeername says.
    peer: Option<alloc::vec::Vec<u8>>,
    /// The peer's pid, as its library said it: SO_PEERCRED's.
    peer_pid: Option<u32>,
    /// SOCK_SEQPACKET: a pair whose messages are records, each read
    /// whole or cut short, never joined.
    seq: bool,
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
    /// socket(AF_UNIX, ...) (k264-4): not yet bound or connected.
    /// `kind`: SOCK_STREAM, SOCK_DGRAM or SOCK_SEQPACKET.
    Unnamed { kind: c_int },
    /// A named AF_UNIX socket bound (unix-named-1): this end of its
    /// port, on which each connection comes (the file service holds
    /// the other); taking them once `listening`.
    UnixBound { port: crate::pipes::Channel, kind: c_int, listening: bool },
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
        // The address at this end went (dhcp-renew-1): what Linux's
        // SOCK_DESTROY and Windows give a connection whose address is
        // taken away.
        NetError::Refused(status::ADDRESS_GONE) => ECONNABORTED,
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
        Socket { is, nonblocking, six, at: None, reuse: false, buffers: [BUFFER_FIRST; 2], error: 0, answered: None, unix: Unix::default() }
    }

    /// `read` on this socket.
    pub fn read(&mut self, out: &mut [u8]) -> isize {
        let nonblocking = self.nonblocking;
        self.receive(out, nonblocking).map_or_else(fail, |(count, _)| count as isize)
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
            Is::Pair { end, .. } if self.unix.seq => record_read(end, out, true).map(|count| (count, None)),
            Is::Pair { end, .. } => pair_read(end, out, true).map(|count| (count, None)),
            _ => Err(ENOTCONN),
        }
    }

    /// Bytes out: to `to` for a datagram socket (or its peer), on the
    /// connection for a stream. How many went.
    fn send(&mut self, bytes: &[u8], dont_wait: bool, to: Option<(Ip, u16)>) -> Result<usize, c_int> {
        // A connection being made: EAGAIN - waited for by the caller
        // with this socket's lock let go (`send_made`: as on Linux, sent
        // to once made). One that failed says why, once (k203-threads-2).
        if let Some(code) = self.unmade() {
            return Err(code);
        }
        if let Is::Fresh { port, datagram: true } = self.is {
            // A datagram socket's first send: bound now, to a free port
            // if bind did not name one.
            self.is = Is::Datagram { socket: udp_bind(port, self.six)?, peer: None };
        }
        match &mut self.is {
            Is::Connected { shut: true, .. } | Is::Pair { shut: true, .. } => Err(EPIPE),
            Is::Pair { .. } if to.is_some() => Err(EISCONN),
            Is::Pair { end, .. } if self.unix.seq => record_write(end.channel.0, bytes, dont_wait),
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
        match connecting.finish_keeping_answer() {
            Ok((outcome, answered)) => {
                self.answered = Some(answered);
                match outcome {
                    Ok(stream) => self.is = Is::Connected { stream, shut: false },
                    Err(error) => self.error = reason(error),
                }
            }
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
            Is::UnixBound { listening: false, .. } => none,
            // A listener (unix-named-1): readable with a connection
            // waiting on its port. Its port closed (its name removed):
            // none will come, and nothing to wait on.
            Is::UnixBound { port, .. } => match port_look(port.0) {
                Some(true) => Readiness { readable: true, ..none },
                Some(false) => Readiness { wait_on: Some([port.0, abi::wait::READY]), ..none },
                None => none,
            },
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
        end.read_now(out)
    } else {
        end.read(out)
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
            // No memory for a message that must go whole (signal-safe-1).
            Err((_, Error::OutOfMemory)) => Err(ENOMEM),
            Err(_) => Err(EIO),
        };
    }
    // On the stack's room as a pipe's (signal-safe-1, interrupt::send_now).
    let (written, stopped) = crate::interrupt::send_now(channel, bytes);
    let code = match stopped {
        None => return Ok(written),
        Some(Error::QueueFull | Error::OutOfMemory) => EAGAIN,
        Some(Error::PeerClosed) => EPIPE,
        Some(_) => EIO,
    };
    if written > 0 { Ok(written) } else { Err(code) }
}

/// A read from a SOCK_SEQPACKET pair's end (unix-named-1): one record,
/// what does not fit in `out` dropped - or, `dont_wait`, EAGAIN for none
/// there now; 0 at the end. Descriptors a record brings are closed
/// (`Reader::read_record`): only recvmsg asks for them.
fn record_read(end: &Reader, out: &mut [u8], dont_wait: bool) -> Result<usize, c_int> {
    end.read_record(out, dont_wait, None).map(|record| record.length)
}

/// A write on a SOCK_SEQPACKET pair's end (unix-named-1): `bytes` as one
/// message, whole or not at all - EMSGSIZE past one message's data,
/// waiting for room (EINTR, as a pipe's write, if a handler without
/// SA_RESTART ends the wait) or, `dont_wait`, EAGAIN. The other end
/// gone: EPIPE.
fn record_write(channel: Handle, bytes: &[u8], dont_wait: bool) -> Result<usize, c_int> {
    if bytes.len() > abi::stream::DATA_MAX {
        return Err(EMSGSIZE);
    }
    let mut message = alloc::vec![0u8; 1 + bytes.len()];
    message[0] = abi::stream::DATA;
    message[1..].copy_from_slice(bytes);
    let unless = crate::interrupt::Unless::restartable();
    loop {
        match taaj::send(channel, &message, &[]) {
            Ok(()) => return Ok(bytes.len()),
            Err(Error::QueueFull) if dont_wait => return Err(EAGAIN),
            Err(Error::QueueFull) => {
                if unless.wait(&[[channel, abi::wait::WRITABLE]], None) == Err(Error::Interrupted) {
                    return Err(EINTR);
                }
            }
            Err(Error::PeerClosed) => return Err(EPIPE),
            Err(_) => return Err(EIO),
        }
    }
}

/// Whether a connection waits on a listener's port (unix-named-1),
/// found out without taking it: a receive into one byte is refused by
/// the connection's message (five bytes and a handle), which stays.
/// None if the port is closed - the file service let go of it, its name
/// removed - or holds anything else (taken and dropped).
fn port_look(port: Handle) -> Option<bool> {
    loop {
        if !matches!(taaj::poll(&[port]), Ok(Some(_))) {
            return Some(false);
        }
        match taaj::receive(port, &mut [0u8; 1], &mut []) {
            Err(Error::BufferTooSmall) => return Some(true),
            Err(_) => return None,
            Ok(_) => {}
        }
    }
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
fn pair_of(socket: &SharedSocket) -> Option<PairEnd> {
    let socket = socket.lock();
    match &socket.is {
        Is::Pair { end, shut } => Some(PairEnd { end: end.clone(), nonblocking: socket.nonblocking, shut: *shut, seq: socket.unix.seq }),
        _ => None,
    }
}

/// A pair's end, taken from its socket under the lock (`pair_of`).
struct PairEnd {
    end: Arc<Reader>,
    nonblocking: bool,
    shut: bool,
    /// SOCK_SEQPACKET (unix-named-1): records.
    seq: bool,
}

impl PairEnd {
    fn read(&self, out: &mut [u8], dont_wait: bool) -> Result<usize, c_int> {
        if self.seq {
            record_read(&self.end, out, dont_wait)
        } else {
            pair_read(&self.end, out, dont_wait)
        }
    }

    fn write(&self, bytes: &[u8], dont_wait: bool) -> Result<usize, c_int> {
        if self.shut {
            Err(EPIPE)
        } else if self.seq {
            record_write(self.end.channel.0, bytes, dont_wait)
        } else {
            pair_write(self.end.channel.0, bytes, dont_wait)
        }
    }
}

/// `read` on a socket (descriptors.rs): a pair's with its lock let go.
pub(crate) fn read(socket: &SharedSocket, out: &mut [u8]) -> isize {
    match pair_of(socket) {
        Some(pair) => pair.read(out, pair.nonblocking).map_or_else(fail, |count| count as isize),
        None => socket.lock().read(out),
    }
}

/// `write` on a socket (descriptors.rs): all of `bytes` - or,
/// non-blocking, what could be written without waiting - or why not; a pair's
/// with its lock let go, and a connection being made waited for with
/// it let go too (`send_made`). EPIPE is the caller's to say.
pub(crate) fn write(socket: &SharedSocket, bytes: &[u8]) -> Result<usize, c_int> {
    match pair_of(socket) {
        Some(pair) => pair.write(bytes, pair.nonblocking),
        None => send_made(socket, bytes, None, None),
    }
}

/// A send on a socket that may still be making its connection
/// (k203-threads-2's review): the wait for the service's answer - up
/// to the SYN's 31 s - made with the socket's lock let go, as
/// `connect_wait`'s is, so that another thread may poll the socket, ask
/// its name, or close it meanwhile. Without waiting (O_NONBLOCK, or
/// `dont_wait`), EAGAIN while it is being made; a handler without
/// SA_RESTART ends the wait, EINTR.
fn send_made(socket: &SharedSocket, bytes: &[u8], dont_wait: Option<bool>, to: Option<(Ip, u16)>) -> Result<usize, c_int> {
    let unless = crate::interrupt::Unless::restartable();
    loop {
        let answer = {
            let mut socket = socket.lock();
            let dont_wait = dont_wait.unwrap_or(socket.nonblocking);
            match socket.send(bytes, dont_wait, to) {
                Err(EAGAIN) if !dont_wait => match &socket.is {
                    Is::Connecting(connecting) => connecting.answer_channel(),
                    // (A full stream waits in `send` itself.)
                    _ => return Err(EAGAIN),
                },
                sent => return sent,
            }
        };
        // The handle stays open while the socket lives (`answered`): it
        // is still this connect's, whoever settles it meanwhile.
        if unless.wait_ready(answer) == Err(Error::Interrupted) {
            return Err(EINTR);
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
fn socket_of(fd: c_int) -> Result<SharedSocket, c_int> {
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
        state.table[slot] = Some(Open::Socket(shared_socket(Socket::new(Is::Fresh { port: 0, datagram }, nonblocking, six), false)));
        state.set_cloexec(slot, cloexec);
        slot as c_int
    })
}

/// socket(AF_UNIX, ...) (k264-4): SOCK_STREAM, SOCK_SEQPACKET
/// (unix-named-1) or SOCK_DGRAM, protocol 0, the flags as socket takes
/// them; no network service asked - it will never reach one.
fn unnamed(kind: c_int, protocol: c_int) -> c_int {
    let (nonblocking, cloexec) = (kind & SOCK_NONBLOCK != 0, kind & SOCK_CLOEXEC != 0);
    let kind = match (kind & !(SOCK_NONBLOCK | SOCK_CLOEXEC), protocol) {
        (kind @ (SOCK_STREAM | SOCK_DGRAM | SOCK_SEQPACKET), 0) => kind,
        _ => return fail(EPROTONOSUPPORT),
    };
    with(|state| {
        let Some(slot) = state.free_slot() else { return fail(EMFILE) };
        state.table[slot] = Some(Open::Socket(shared_socket(Socket::new(Is::Unnamed { kind }, nonblocking, false), false)));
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
    if matches!(socket.is, Is::Unnamed { .. } | Is::UnixBound { .. }) {
        // SAFETY: the caller's promise.
        return match unsafe { unix_connect(&mut socket, address, length) } {
            Ok(()) => 0,
            Err(code) => fail(code),
        };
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
    // Still being made: EALREADY, blocking or not - as Linux says to a
    // blocking connect a signal ended, asked again (k203-threads-2's
    // review: it waited again); poll and SO_ERROR say how it went.
    if let Is::Connecting(_) = &socket.is {
        return fail(EALREADY);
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
        Is::Listening(_) | Is::Unnamed { .. } | Is::UnixBound { .. } => return fail(EOPNOTSUPP),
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
fn connect_wait(socket: &SharedSocket, answer: Handle) -> c_int {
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
    if matches!(socket.is, Is::Unnamed { .. } | Is::UnixBound { .. }) {
        // SAFETY: the caller's promise.
        return match unsafe { unix_bind(&mut socket, address, length) } {
            Ok(()) => 0,
            Err(code) => fail(code),
        };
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
    // A named AF_UNIX socket (unix-named-1): connections taken from its
    // port from now on.
    if let Is::UnixBound { listening, .. } = &mut socket.is {
        *listening = true;
        return 0;
    }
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
        Is::UnixBound { .. } => return 0,
        // Unbound: Linux would bind it to an abstract name of its own
        // choosing (autobind), which is not here.
        Is::Unnamed { kind: SOCK_STREAM | SOCK_SEQPACKET } => return fail(EINVAL),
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
    if matches!(socket.lock().is, Is::UnixBound { .. }) {
        // SAFETY: the caller's promise.
        return unsafe { unix_accept(&socket, address, length) };
    }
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
        state.table[slot] = Some(Open::Socket(shared_socket(Socket::new(Is::Connected { stream, shut: false }, false, six), false)));
        slot as c_int
    })
}

/// The path in a struct sockaddr_un (unix-named-1): sun_path's bytes up
/// to its first NUL, or to `length`. EINVAL for another family or no
/// path, EOPNOTSUPP for an abstract name (a leading NUL: Linux's own
/// namespace, not here), ENAMETOOLONG past sun_path.
///
/// # Safety
/// `address` must be null or point to `length` readable bytes.
unsafe fn unix_path(address: *const c_void, length: c_uint) -> Result<alloc::vec::Vec<u8>, c_int> {
    if address.is_null() {
        return Err(EFAULT);
    }
    let length = length as usize;
    if length > SOCKADDR_UN {
        return Err(EINVAL);
    }
    if length < 2 {
        return Err(EINVAL);
    }
    // SAFETY: not null, and the caller's promise of `length` bytes.
    let bytes = unsafe { core::slice::from_raw_parts(address.cast::<u8>(), length) };
    if c_int::from(u16::from_ne_bytes([bytes[0], bytes[1]])) != AF_UNIX {
        return Err(EINVAL);
    }
    let path = &bytes[2..];
    match path.first() {
        // No name at all: Linux's autobind - not here.
        None => Err(EOPNOTSUPP),
        Some(0) => Err(EOPNOTSUPP),
        Some(_) => {
            let path = &path[..path.iter().position(|&b| b == 0).unwrap_or(path.len())];
            if path.len() >= SUN_PATH {
                return Err(ENAMETOOLONG);
            }
            Ok(path.to_vec())
        }
    }
}

/// The file service's word for an AF_UNIX socket type.
fn unix_kind(kind: c_int) -> u64 {
    if kind == SOCK_SEQPACKET {
        taaj::files::SOCK_TYPE_SEQPACKET
    } else {
        taaj::files::SOCK_TYPE_STREAM
    }
}

/// The program's file service, for a socket's path.
fn unix_files() -> Result<Arc<taaj::files::Files>, c_int> {
    with(|state| state.files().cloned()).ok_or(EACCES)
}

/// The file service's refusal of a bind or connect as errno: the
/// channel's permission is EACCES, as Linux's for a directory one may
/// not write; a name in use EADDRINUSE; a store without socket nodes
/// EOPNOTSUPP; the service's table of ports full ENOBUFS, and so its
/// table of open files, where no channel of this program's own could be
/// had for the request (Busy, `Files::sock_bind`).
fn unix_reason(error: taaj::files::FileError) -> c_int {
    use taaj::files::{FileError, Status};
    match error {
        FileError::Refused(Status::Busy) => ENOBUFS,
        FileError::Refused(Status::ReadOnly) => EACCES,
        FileError::Refused(Status::Exists) => EADDRINUSE,
        FileError::Refused(Status::NotSupported) => EOPNOTSUPP,
        FileError::Refused(Status::Full) => ENOBUFS,
        error => crate::descriptors::reason(error),
    }
}

/// bind on an AF_UNIX socket (unix-named-1): its node made and its port
/// given to the file service; the socket becomes `UnixBound`. Bound
/// already, or connected: EINVAL; SOCK_DGRAM: EOPNOTSUPP.
///
/// # Safety
/// As `bind`'s.
unsafe fn unix_bind(socket: &mut Socket, address: *const c_void, length: c_uint) -> Result<(), c_int> {
    let kind = match socket.is {
        Is::Unnamed { kind: SOCK_DGRAM } => return Err(EOPNOTSUPP),
        Is::Unnamed { kind } => kind,
        _ => return Err(EINVAL),
    };
    // SAFETY: the caller's promise.
    let path = unsafe { unix_path(address, length) }?;
    let text = core::str::from_utf8(&path).map_err(|_| EINVAL)?;
    // The mode Linux gives a socket's node: 0777 less the umask.
    let mode = 0o777 & !crate::status::umask(0o022);
    let port = unix_files()?.sock_bind(text, unix_kind(kind), mode, taaj::process_id() as u32).map_err(unix_reason)?;
    socket.is = Is::UnixBound { port: crate::pipes::Channel(port), kind, listening: false };
    socket.unix.local = Some(path);
    Ok(())
}

/// How long a blocking connect waits before asking again when the
/// listener's queue is full (unix-named-1): the file service cannot
/// wait for room in another program's port for it.
const CONNECT_AGAIN_NS: u64 = 2_000_000;

/// connect on an AF_UNIX socket (unix-named-1): a channel made - a
/// stream channel for SOCK_STREAM, plain for SOCK_SEQPACKET - one end
/// sent to the listener through the file service, the other kept as a
/// pair's end. A socket bound and not listening connects too, its name
/// kept and its port let go (nobody can connect to it after). A full
/// queue: EAGAIN non-blocking, else asked again until there is room or
/// a handler without SA_RESTART ends the wait (EINTR).
/// No channel of this program's own for it (the file service's open
/// files full): EAGAIN, at once.
///
/// # Safety
/// As `connect`'s.
unsafe fn unix_connect(socket: &mut Socket, address: *const c_void, length: c_uint) -> Result<(), c_int> {
    let kind = match socket.is {
        Is::Unnamed { kind: SOCK_DGRAM } => return Err(EOPNOTSUPP),
        Is::Unnamed { kind } | Is::UnixBound { kind, listening: false, .. } => kind,
        _ => return Err(EINVAL),
    };
    // SAFETY: the caller's promise.
    let path = unsafe { unix_path(address, length) }?;
    let text = core::str::from_utf8(&path).map_err(|_| EINVAL)?;
    let files = unix_files()?;
    let unless = crate::interrupt::Unless::restartable();
    let (end, listener) = loop {
        match files.sock_connect(text, unix_kind(kind), taaj::process_id() as u32, kind == SOCK_STREAM) {
            Ok(made) => break made,
            Err(taaj::files::FileError::Refused(taaj::files::Status::WouldBlock)) if !socket.nonblocking => {
                let again = taaj::monotonic_ns().saturating_add(CONNECT_AGAIN_NS);
                if unless.wait(&[], Some(again)) == Err(Error::Interrupted) {
                    return Err(EINTR);
                }
            }
            // No channel of this program's own for the request (the
            // service's open files full): EAGAIN, as Linux's connect says
            // for no room - not asked again every 2 ms.
            Err(taaj::files::FileError::Refused(taaj::files::Status::Busy)) => return Err(EAGAIN),
            // The file service ended with the request taken (it may have
            // handed the connection over): never asked again by the
            // library - ECONNRESET, as a connection lost.
            Err(taaj::files::FileError::Unreachable(Error::PeerClosed)) => return Err(ECONNRESET),
            Err(error) => return Err(unix_reason(error)),
        }
    };
    socket.is = Is::Pair { end: Arc::new(Reader::for_pair(end)), shut: false };
    socket.unix.peer = Some(path);
    socket.unix.peer_pid = Some(listener);
    socket.unix.seq = kind == SOCK_SEQPACKET;
    Ok(())
}

/// For passing.rs's `describe` (webkit-1): a socket pair's end as a PAIR
/// entry says it - its channel (the end's, not to be closed by the
/// caller) and abi::descriptors' PAIR_* flags. EOPNOTSUPP for anything
/// else: a TCP or UDP socket, a listener, an AF_UNIX socket unnamed or
/// bound, and the end of a named connection, whose peer's pid and name
/// would not go with it. Bytes - or the peer's end - this program's
/// reader already took from the channel stay here: a copy handed on
/// that waits for an end this program has read waits for ever, as a
/// pipe's does (passing.rs's snapshot rule).
pub(crate) fn pair_described(socket: &Socket) -> Result<(Handle, u8), c_int> {
    use abi::descriptors::{PAIR_NONBLOCK, PAIR_SEQPACKET, PAIR_SHUT_WRITE};
    match &socket.is {
        Is::Pair { end, shut } if socket.unix.peer_pid.is_none() && socket.unix.peer.is_none() && socket.unix.local.is_none() => {
            let flags = if socket.unix.seq { PAIR_SEQPACKET } else { 0 }
                | if socket.nonblocking { PAIR_NONBLOCK } else { 0 }
                | if *shut { PAIR_SHUT_WRITE } else { 0 };
            Ok((end.channel.0, flags))
        }
        _ => Err(EOPNOTSUPP),
    }
}

/// For passing.rs's `adopt` (webkit-1): a socket pair's end that came
/// from another program, `flags` abi::descriptors' PAIR_* - an unnamed
/// end, as socketpair's; `channel` the descriptor's to close.
pub(crate) fn pair_adopted(channel: Handle, flags: u8) -> Open {
    use abi::descriptors::{PAIR_NONBLOCK, PAIR_SEQPACKET, PAIR_SHUT_WRITE};
    let mut socket = Socket::new(Is::Pair { end: Arc::new(Reader::for_pair(channel)), shut: flags & PAIR_SHUT_WRITE != 0 }, flags & PAIR_NONBLOCK != 0, false);
    socket.unix.seq = flags & PAIR_SEQPACKET != 0;
    Open::Socket(shared_socket(socket, true))
}

/// accept on a named AF_UNIX listener (unix-named-1): the next
/// connection on its port, waited for with no lock held, as a TCP
/// listener's; a new descriptor that is a pair's end, named as its
/// listener. Its peer is unnamed: `address` gets the family alone.
/// Not listening: EINVAL. Its port closed - its name removed - none
/// will come: EAGAIN non-blocking, else a wait only a signal ends.
///
/// # Safety
/// As `accept`'s.
unsafe fn unix_accept(socket: &SharedSocket, address: *mut c_void, length: *mut c_uint) -> c_int {
    let unless = crate::interrupt::Unless::restartable();
    let (end, pid, kind, local) = loop {
        let (port, nonblocking) = {
            let socket = socket.lock();
            match &socket.is {
                Is::UnixBound { port, listening: true, .. } => (port.0, socket.nonblocking),
                _ => return fail(EINVAL),
            }
        };
        match port_look(port) {
            Some(true) => {
                let mut message = [0u8; taaj::files::SOCK_CONNECTION_BYTES];
                let mut handles = [0 as Handle; 1];
                // Another thread may have taken it since the look: then
                // this one waits again.
                let socket = socket.lock();
                let Is::UnixBound { kind, .. } = socket.is else { return fail(EINVAL) };
                if !matches!(taaj::poll(&[port]), Ok(Some(_))) {
                    continue;
                }
                match taaj::receive(port, &mut message, &mut handles) {
                    Ok((n, 1)) if n == message.len() && message[0] == taaj::files::SOCK_CONNECTION => {
                        let pid = u32::from_le_bytes([message[1], message[2], message[3], message[4]]);
                        break (handles[0], pid, kind, socket.unix.local.clone());
                    }
                    Ok((_, count)) => {
                        for &handle in &handles[..count] {
                            let _ = taaj::close(handle);
                        }
                    }
                    Err(_) => {}
                }
            }
            Some(false) if nonblocking => return fail(EAGAIN),
            Some(false) => {
                if unless.wait_ready(port) == Err(Error::Interrupted) {
                    return fail(EINTR);
                }
            }
            None if nonblocking => return fail(EAGAIN),
            None => {
                let _ = unless.wait(&[], None);
                return fail(EINTR);
            }
        }
    };
    if !address.is_null() && !length.is_null() {
        // SAFETY: the caller's promise.
        unsafe { unnamed_to(address, length) };
    }
    let mut accepted = Socket::new(Is::Pair { end: Arc::new(Reader::for_pair(end)), shut: false }, false, false);
    accepted.unix = Unix { local, peer: None, peer_pid: Some(pid), seq: kind == SOCK_SEQPACKET };
    with(|state| {
        let Some(slot) = state.free_slot() else { return fail(EMFILE) };
        state.table[slot] = Some(Open::Socket(shared_socket(accepted, false)));
        slot as c_int
    })
}

/// A struct sockaddr_un naming `path` written to `address` (unix-named-1),
/// no more than `*length` bytes of it; `*length` the whole address's
/// length (the family, the path and its NUL), as Linux says it.
///
/// # Safety
/// As `address_to`'s.
unsafe fn unix_path_to(address: *mut c_void, length: *mut c_uint, path: &[u8]) {
    let mut whole = alloc::vec::Vec::with_capacity(3 + path.len());
    whole.extend_from_slice(&(AF_UNIX as u16).to_ne_bytes());
    whole.extend_from_slice(path);
    whole.push(0);
    // SAFETY: the caller's promise: `length` points to a socklen_t, and
    // `address` to that many bytes, of which no more are written.
    unsafe {
        let room = (*length as usize).min(whole.len());
        core::ptr::copy_nonoverlapping(whole.as_ptr(), address.cast::<u8>(), room);
        *length = whole.len() as c_uint;
    }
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
    if let Some(pair) = pair_of(&socket) {
        // A pair's end (k264-4): its lock let go; connected, so no
        // address (EISCONN, as Linux says for a connected AF_UNIX one).
        let sent = match () {
            _ if !address.is_null() => Err(EISCONN),
            _ => pair.write(bytes, pair.nonblocking || flags & MSG_DONTWAIT != 0),
        };
        return match sent {
            Ok(count) => count as isize,
            Err(EPIPE) => crate::descriptors::broken_pipe(flags & MSG_NOSIGNAL == 0),
            Err(code) => fail(code),
        };
    }
    let (six, nonblocking) = {
        let socket = socket.lock();
        (socket.six, socket.nonblocking)
    };
    let to = if address.is_null() {
        None
    } else {
        // SAFETY: the caller's promise.
        match unsafe { address_from(address, length, six) } {
            Ok((to, port)) => Some((this_machine(to), port)),
            Err(code) => return fail(code),
        }
    };
    let dont_wait = nonblocking || flags & MSG_DONTWAIT != 0;
    let sent = send_made(&socket, bytes, Some(dont_wait), to);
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
    if let Some(pair) = pair_of(&socket) {
        // A pair's end (k264-4): its lock let go. Its peer has no name:
        // the address is left unwritten, its length 0 (Linux's for an
        // unnamed AF_UNIX peer).
        if !length.is_null() {
            // SAFETY: the caller's promise.
            unsafe { length.write(0) };
        }
        return pair.read(out, pair.nonblocking || flags & MSG_DONTWAIT != 0).map_or_else(fail, |count| count as isize);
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

/// `__taaj_sendmsg(fd, buffer, count, flags, address, length, fds,
/// fd_count, bad)` (for unix.c's sendmsg, which has checked the control
/// data - SOL_SOCKET and SCM_RIGHTS only, each well formed: else `bad`
/// is its errno, EINVAL or EFAULT - and gathered the bytes and the
/// descriptors; webkit-1, design webkit.md §10): a record
/// of `count` bytes carrying the `fd_count` descriptors, on a
/// SOCK_SEQPACKET pair's end or a named SOCK_SEQPACKET connection's.
/// One message carries them all, atomically: all of it is sent, or none.
///
/// Control data on any other socket - a SOCK_STREAM pair's data joins
/// up in its channel, and handles cannot join with it - EOPNOTSUPP,
/// well formed or not (as before; a program that tries IP_PKTINFO falls
/// back on it); then `bad`; with an address, EISCONN (as sendto on a pair). More than SET_MAX
/// descriptors (8: a message's handles), ETOOMANYREFS - Linux's "too
/// many in flight": the control data is well formed, but this system
/// carries no more in one message. Past one message, EMSGSIZE, before
/// any handle is copied where the bytes alone say so. A descriptor that
/// is not open, EBADF; one that cannot travel, `passing::describe`'s
/// errno (EOPNOTSUPP, or EINVAL for an object not sized): nothing sent.
/// No descriptors (an SCM_RIGHTS with none), a plain record.
///
/// Every failure closes the copies made: EAGAIN with MSG_DONTWAIT or
/// O_NONBLOCK and the queue full; EINTR; EPIPE (SIGPIPE unless
/// MSG_NOSIGNAL); EINVAL when the kernel refuses a handle - a channel's
/// end sent over its own channel, or one that would close a cycle (K66;
/// Linux takes both and collects them later); ENOBUFS for no memory. A
/// blocking send finding the queue full keeps its copies while it waits
/// for room, and sends them then.
///
/// # Safety
/// `buffer` points to `count` readable bytes; `address` is null or
/// points to `length` readable bytes (only whether there is one
/// matters: a pair is connected); `fds` points to `fd_count` ints (none
/// is read when there are more than SET_MAX).
#[no_mangle]
pub unsafe extern "C" fn __taaj_sendmsg(
    fd: c_int,
    buffer: *const c_void,
    count: usize,
    flags: c_int,
    address: *const c_void,
    _length: c_uint,
    fds: *const c_int,
    fd_count: usize,
    bad: c_int,
) -> isize {
    if flags & !(MSG_DONTWAIT | MSG_NOSIGNAL) != 0 {
        return fail(EOPNOTSUPP);
    }
    if (buffer.is_null() && count > 0) || (fds.is_null() && fd_count > 0) {
        return fail(EFAULT);
    }
    let socket = match socket_of(fd) {
        Ok(socket) => socket,
        Err(code) => return fail(code),
    };
    let Some(pair) = pair_of(&socket).filter(|pair| pair.seq) else { return fail(EOPNOTSUPP) };
    if bad != 0 {
        return fail(bad);
    }
    if !address.is_null() {
        return fail(EISCONN);
    }
    if fd_count > abi::descriptors::SET_MAX {
        return fail(ETOOMANYREFS);
    }
    // SAFETY: the caller's promise of `count` bytes and `fd_count` ints.
    let (bytes, fds) = unsafe {
        (
            if count == 0 { &[][..] } else { core::slice::from_raw_parts(buffer.cast::<u8>(), count) },
            if fd_count == 0 { &[][..] } else { core::slice::from_raw_parts(fds, fd_count) },
        )
    };
    let dont_wait = pair.nonblocking || flags & MSG_DONTWAIT != 0;
    let sent = if fds.is_empty() { pair.write(bytes, dont_wait) } else { send_rights(&pair, bytes, fds, dont_wait) };
    match sent {
        Ok(count) => count as isize,
        Err(EPIPE) => crate::descriptors::broken_pipe(flags & MSG_NOSIGNAL == 0),
        Err(code) => fail(code),
    }
}

/// A RIGHTS record of `bytes` and `fds` on a SOCK_SEQPACKET pair's end
/// (`__taaj_sendmsg`, which has checked there are 1 to SET_MAX).
fn send_rights(pair: &PairEnd, bytes: &[u8], fds: &[c_int], dont_wait: bool) -> Result<usize, c_int> {
    use abi::stream::Rights;
    if pair.shut {
        return Err(EPIPE);
    }
    // The least such a record takes - its kind, its count, and each
    // entry's length and two bytes at least - before any handle is
    // copied; the whole, once each is described, below.
    if 2 + 4 * fds.len() + bytes.len() > abi::MESSAGE_MAX as usize {
        return Err(EMSGSIZE);
    }
    // What each descriptor is, taken under the table's lock; described
    // with it let go (`describe` takes each one's own lock, and may ask
    // the file service).
    let opens = with(|state| {
        fds.iter()
            .map(|&fd| usize::try_from(fd).ok().and_then(|fd| state.table.get(fd)).and_then(Option::as_ref).cloned().ok_or(EBADF))
            .collect::<Result<alloc::vec::Vec<Open>, c_int>>()
    })?;
    // A refusal drops the copies made so far: closed (`Copied`).
    let described = opens.iter().map(crate::passing::describe).collect::<Result<alloc::vec::Vec<_>, c_int>>()?;
    drop(opens);
    let entries: alloc::vec::Vec<_> = described.iter().map(|described| described.entry(0)).collect();
    let length = Rights::length(&entries, bytes.len());
    if length > abi::MESSAGE_MAX as usize {
        return Err(EMSGSIZE);
    }
    let mut message = alloc::vec![0u8; length];
    // Never None: it fits, and describe makes only kinds a record takes.
    Rights::encode(&entries, bytes, &mut message).ok_or(EINVAL)?;
    drop(entries);
    let handles: alloc::vec::Vec<Handle> = described.iter().map(|described| described.handle.handle()).collect();
    let channel = pair.end.channel.0;
    let unless = crate::interrupt::Unless::restartable();
    loop {
        match taaj::send(channel, &message, &handles) {
            Ok(()) => {
                // They went with the message: no longer this program's.
                for described in described {
                    described.handle.release();
                }
                return Ok(bytes.len());
            }
            Err(Error::QueueFull) if dont_wait => return Err(EAGAIN),
            Err(Error::QueueFull) => {
                if unless.wait(&[[channel, abi::wait::WRITABLE]], None) == Err(Error::Interrupted) {
                    return Err(EINTR);
                }
            }
            Err(Error::PeerClosed) => return Err(EPIPE),
            Err(Error::InvalidArgument) => return Err(EINVAL),
            Err(Error::OutOfMemory) => return Err(ENOBUFS),
            Err(_) => return Err(EIO),
        }
    }
}

/// `__taaj_recvmsg(fd, buffer, count, flags, address, length, fds, room,
/// received, said)` (for unix.c's recvmsg, which spreads the bytes over
/// the iovecs and writes the control data; webkit-1, design webkit.md
/// §10): what recvfrom gives - into `buffer`, at most `count` bytes - and
/// on a SOCK_SEQPACKET pair's end one record's descriptors too, numbered
/// into `fds` (at most `room`: what the control buffer holds), how many
/// in `received`; MSG_TRUNC and MSG_CTRUNC in `said`.
///
/// Flags: MSG_DONTWAIT; MSG_NOSIGNAL (nothing on a receive, as on
/// Linux); MSG_CMSG_CLOEXEC - the descriptors are close-on-exec, marked
/// so under the same hold of the table that numbers them, so a
/// posix_spawn on another thread never hands one on before. Any other
/// flag: EOPNOTSUPP, as recvfrom.
///
/// The descriptors take the lowest free numbers. Those that do not fit
/// - in `room`, or in the table (OPEN_MAX: Linux's rule for a full
/// table too) - are closed, as are those the record's entries could not
/// give (`passing::Adopted`), and MSG_CTRUNC says so. Its data longer
/// than `count`: the rest dropped, MSG_TRUNC. A record whose head is not
/// sound: EBADMSG, dropped. This program's handle table too full for
/// the record's handles: EMFILE, and the record stays to be read again
/// (`Reader::read_record`).
///
/// # Safety
/// `buffer` points to `count` writable bytes; `address` and `length` as
/// recvfrom's; `fds` to `room` writable ints; `received` and `said` are
/// writable.
#[no_mangle]
pub unsafe extern "C" fn __taaj_recvmsg(
    fd: c_int,
    buffer: *mut c_void,
    count: usize,
    flags: c_int,
    address: *mut c_void,
    length: *mut c_uint,
    fds: *mut c_int,
    room: usize,
    received: *mut usize,
    said: *mut c_int,
) -> isize {
    // SAFETY: the caller's promise.
    unsafe {
        received.write(0);
        said.write(0);
    }
    if flags & !(MSG_DONTWAIT | MSG_NOSIGNAL | MSG_CMSG_CLOEXEC) != 0 {
        return fail(EOPNOTSUPP);
    }
    if buffer.is_null() && count > 0 {
        return fail(EFAULT);
    }
    let socket = match socket_of(fd) {
        Ok(socket) => socket,
        Err(code) => return fail(code),
    };
    let Some(pair) = pair_of(&socket) else {
        drop(socket);
        // SAFETY: the caller's promise, passed on.
        return unsafe { recvfrom(fd, buffer, count, flags & MSG_DONTWAIT, address, length) };
    };
    // Its peer has no name (recvfrom's rule).
    if !length.is_null() {
        // SAFETY: the caller's promise.
        unsafe { length.write(0) };
    }
    // SAFETY: the caller's promise of `count` bytes.
    let out = if count == 0 { &mut [][..] } else { unsafe { core::slice::from_raw_parts_mut(buffer.cast::<u8>(), count) } };
    let dont_wait = pair.nonblocking || flags & MSG_DONTWAIT != 0;
    if !pair.seq {
        // A stream carries no descriptors: a raw send's are closed.
        return pair_read(&pair.end, out, dont_wait).map_or_else(fail, |count| count as isize);
    }
    let mut adopted = crate::passing::Adopted::new();
    let record = match pair.end.read_record(out, dont_wait, Some(&mut adopted)) {
        Ok(record) => record,
        Err(code) => return fail(code),
    };
    let room = room.min(abi::descriptors::SET_MAX);
    let cloexec = flags & MSG_CMSG_CLOEXEC != 0;
    let mut numbers = [0 as c_int; abi::descriptors::SET_MAX];
    let given = with(|state| {
        let mut given = 0;
        for open in adopted.opens.iter_mut().filter(|open| open.is_some()) {
            if given == room {
                break;
            }
            let Some(slot) = state.free_slot() else { break };
            state.table[slot] = open.take();
            state.set_cloexec(slot, cloexec);
            numbers[given] = slot as c_int;
            given += 1;
        }
        given
    });
    // Any not given is closed with `adopted`, the table's lock let go.
    let cut = adopted.refused || adopted.opens.iter().any(Option::is_some);
    drop(adopted);
    // SAFETY: the caller's promise of `room` ints, and the two words.
    unsafe {
        if given > 0 {
            core::ptr::copy_nonoverlapping(numbers.as_ptr(), fds, given);
        }
        received.write(given);
        said.write(if record.truncated { MSG_TRUNC } else { 0 } | if cut { MSG_CTRUNC } else { 0 });
    }
    record.length as isize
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
    matches!(socket.is, Is::Fresh { datagram: true, .. } | Is::Datagram { .. } | Is::Unnamed { kind: SOCK_DGRAM })
}

/// `getsockopt(fd, level, option, value, length)`: an option's value, an
/// int, as setsockopt leaves it here: SO_ERROR why a connection made
/// without waiting was not (k203-threads-2), else 0 (each other call says
/// its own failure), SO_TYPE, SO_ACCEPTCONN 1 once listen() was called
/// on it (a TCP listener, or a named AF_UNIX socket), else 0 (libsoup's
/// server takes a listening socket by it), SO_REUSEADDR as set (k264-5;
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
    if (level, option) == (SOL_SOCKET, SO_PEERCRED) {
        // SAFETY: the caller's promise.
        return unsafe { peer_credentials(&socket.lock(), value, length) };
    }
    let answer = {
        let mut socket = socket.lock();
        let datagram = is_datagram(&socket);
        let seq = socket.unix.seq || matches!(socket.is, Is::Unnamed { kind: SOCK_SEQPACKET } | Is::UnixBound { kind: SOCK_SEQPACKET, .. });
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
                } else if seq {
                    SOCK_SEQPACKET
                } else {
                    SOCK_STREAM
                }
            }
            (SOL_SOCKET, SO_ACCEPTCONN) => c_int::from(matches!(socket.is, Is::Listening(_) | Is::UnixBound { listening: true, .. })),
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

/// SO_PEERCRED (unix-named-1): a struct ucred - the peer's pid, uid and
/// gid. Never authority on TheTaaJ (unix-named-2): the pid is what the
/// peer's library said when it connected or accepted (the kernel does
/// not say who sent a message: a claim, never proof); a socketpair's
/// peer is this program. uid and gid are NOBODY's, 65534 - a user no
/// check grants anything - and never 0, which code written for Linux
/// takes for root and trusts. A socket never connected says this
/// program's pid, as Linux gives a socket's own creator's.
///
/// # Safety
/// As `getsockopt`'s.
unsafe fn peer_credentials(socket: &Socket, value: *mut c_void, length: *mut c_uint) -> c_int {
    let pid = socket.unix.peer_pid.unwrap_or(taaj::process_id() as u32);
    let mut credentials = [0u8; 12];
    credentials[..4].copy_from_slice(&pid.to_ne_bytes());
    credentials[4..8].copy_from_slice(&PEER_NOBODY.to_ne_bytes());
    credentials[8..].copy_from_slice(&PEER_NOBODY.to_ne_bytes());
    // SAFETY: the caller's promise.
    let room = unsafe { length.read() } as usize;
    if room < credentials.len() {
        return fail(EINVAL);
    }
    // SAFETY: the caller's promise: `*length` writable bytes, at least
    // twelve (just checked).
    unsafe {
        core::ptr::copy_nonoverlapping(credentials.as_ptr(), value.cast::<u8>(), credentials.len());
        length.write(credentials.len() as c_uint);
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
        // A named AF_UNIX socket, or a connection accepted from one
        // (unix-named-1): the path it was bound to.
        Is::Pair { .. } | Is::Unnamed { .. } | Is::UnixBound { .. } => {
            // SAFETY: the caller's promise.
            return unsafe {
                match &socket.unix.local {
                    Some(path) => unix_path_to(address, length, path),
                    None => {
                        unnamed_to(address, length);
                    }
                }
                0
            };
        }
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
        // The path connected to (unix-named-1); an accepted connection's
        // peer, and a socketpair's, have none.
        Is::Pair { .. } => {
            // SAFETY: the caller's promise.
            return unsafe {
                match &socket.unix.peer {
                    Some(path) => unix_path_to(address, length, path),
                    None => {
                        unnamed_to(address, length);
                    }
                }
                0
            };
        }
        Is::Fresh { .. } | Is::Connecting(_) | Is::Listening(_) | Is::Bound { .. } | Is::Datagram { peer: None, .. } | Is::Unnamed { .. } | Is::UnixBound { .. } => return fail(ENOTCONN),
    };
    // SAFETY: the caller's promise.
    unsafe { address_to(address, length, ip, port, socket.six) };
    0
}

/// `socketpair(domain, type, protocol, sockets)` (k264-4): two sockets
/// connected to each other - AF_UNIX (AF_LOCAL) and SOCK_STREAM (or
/// SOCK_SEQPACKET, unix-named-1: records), with
/// SOCK_NONBLOCK and SOCK_CLOEXEC or'd in as socket takes them; made of
/// one channel (above), the lowest two free descriptors, `sockets[0]`
/// first. Refused, as Linux refuses them: another AF_UNIX type
/// (EPROTONOSUPPORT here - SOCK_DGRAM is not made),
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
    let seq = match kind & !(SOCK_NONBLOCK | SOCK_CLOEXEC) {
        SOCK_STREAM if protocol == 0 => false,
        SOCK_SEQPACKET if protocol == 0 => true,
        _ => return fail(EPROTONOSUPPORT),
    };
    if sockets.is_null() {
        return fail(EFAULT);
    }
    // A stream's bytes in a stream channel (pipe-capacity-1): 64 KiB
    // however small the writes, as a pipe's; records in a plain one.
    let made = if seq { taaj::channel_create() } else { taaj::channel_create_stream() };
    let Ok((one, other)) = made else { return fail(ENFILE) };
    let end = |handle| {
        let mut socket = Socket::new(Is::Pair { end: Arc::new(Reader::for_pair(handle)), shut: false }, nonblocking, false);
        socket.unix.seq = seq;
        Open::Socket(shared_socket(socket, true))
    };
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

/// For tests only (clib's pass checks, webkit-1, design webkit.md §10):
/// `length` bytes at `bytes` sent as one message, as they are and never
/// waiting, on the channel of the socket pair's end `fd`, with `count`
/// handles (at most SET_MAX) - records a library never makes, to see a
/// receiver refuse them. Handle i is: for `sources[i]` a descriptor, a
/// copy of its own handle (a pair's or a pipe's channel, a sized memory
/// object) with exactly `rights[i]` (taaj's rights bits); for -1, a new
/// plain memory object of a page; for -2, a new memory object of a page
/// filled by a pager, its pager gone at once. 0 if sent; -1 with EBADF,
/// EINVAL (no such source, too many) or the send's errno (EAGAIN,
/// EPIPE, EIO) - and the copies closed.
///
/// # Safety
/// `bytes` points to `length` readable bytes; `sources` and `rights` to
/// `count` ints each.
#[no_mangle]
pub unsafe extern "C" fn __taaj_test_send_raw(fd: c_int, bytes: *const u8, length: usize, sources: *const c_int, rights: *const c_uint, count: usize) -> c_int {
    use crate::passing::Copied;
    if count > abi::descriptors::SET_MAX {
        return fail(EINVAL);
    }
    // SAFETY: the caller's promise.
    let (bytes, sources, rights) = unsafe {
        (
            core::slice::from_raw_parts(bytes, length),
            if count == 0 { &[][..] } else { core::slice::from_raw_parts(sources, count) },
            if count == 0 { &[][..] } else { core::slice::from_raw_parts(rights, count) },
        )
    };
    let pair = match socket_of(fd).map(|socket| pair_of(&socket)) {
        Ok(Some(pair)) => pair,
        Ok(None) => return fail(EINVAL),
        Err(code) => return fail(code),
    };
    let page = taaj::page_size();
    let mut copies: alloc::vec::Vec<Copied> = alloc::vec::Vec::new();
    for (&source, &right) in sources.iter().zip(rights) {
        // A new object, as a copy with exactly `right`.
        let restricted = |object: Result<Handle, c_int>| {
            object.and_then(|object| {
                let copy = taaj::duplicate(object, right).map_err(|_| EINVAL);
                let _ = taaj::close(object);
                copy
            })
        };
        let made = match source {
            -1 => restricted(taaj::memory_create(page).map_err(|_| ENOMEM)),
            -2 => restricted(taaj::channel_create().map_err(|_| EMFILE).and_then(|(pager, other)| {
                let object = taaj::memory_paged(page, pager, 0, false).map_err(|_| ENOMEM);
                let _ = taaj::close(pager);
                let _ = taaj::close(other);
                object
            })),
            _ => {
                let open = with(|state| usize::try_from(source).ok().and_then(|fd| state.table.get(fd)).and_then(Option::as_ref).cloned());
                let handle = match &open {
                    Some(Open::Socket(socket)) => pair_of(socket).map(|pair| pair.end.channel.0),
                    Some(Open::PipeRead(end)) => Some(end.channel.0),
                    Some(Open::PipeWrite(end)) => Some(end.channel.0),
                    Some(Open::Shm(shm)) => shm.lock().object,
                    _ => None,
                };
                // `open` holds the handle open while it is copied.
                match handle {
                    Some(handle) => taaj::duplicate(handle, right).map_err(|_| EINVAL),
                    None => Err(if open.is_none() { EBADF } else { EINVAL }),
                }
            }
        };
        match made {
            Ok(handle) => copies.push(crate::passing::copied(handle)),
            Err(code) => return fail(code),
        }
    }
    let handles: alloc::vec::Vec<Handle> = copies.iter().map(Copied::handle).collect();
    match taaj::send(pair.end.channel.0, bytes, &handles) {
        Ok(()) => {
            for copy in copies {
                copy.release();
            }
            0
        }
        Err(Error::QueueFull) => fail(EAGAIN),
        Err(Error::PeerClosed) => fail(EPIPE),
        Err(_) => fail(EIO),
    }
}

/// For tests only (clib's pass checks, webkit-1): `leave` 1 or more
/// fills this program's handle table up to `leave - 1` free handles
/// with copies of a memory object, kept here, and says how many it made;
/// 0 closes them all, and says how many it closed. So a receive meets a
/// full table (EMFILE, the record kept) without a thousand descriptors.
#[no_mangle]
pub extern "C" fn __taaj_test_fill_handles(leave: c_int) -> c_int {
    static FILLED: taaj::sync::Mutex<alloc::vec::Vec<Handle>> = taaj::sync::Mutex::new(alloc::vec::Vec::new());
    let mut filled = FILLED.lock();
    if leave <= 0 {
        let closed = filled.len();
        for handle in filled.drain(..) {
            let _ = taaj::close(handle);
        }
        return closed as c_int;
    }
    let Ok(object) = taaj::memory_create(taaj::page_size()) else { return fail(ENOMEM) };
    filled.push(object);
    // Room for the copies' numbers first: no allocation once full.
    filled.reserve(abi::HANDLES_MAX);
    let mut made = 1;
    while let Ok(copy) = taaj::duplicate(object, taaj::rights::READ) {
        filled.push(copy);
        made += 1;
    }
    // Full: as many given back as were asked to be left, less one.
    for _ in 1..leave {
        if let Some(handle) = filled.pop() {
            let _ = taaj::close(handle);
            made -= 1;
        }
    }
    made
}
