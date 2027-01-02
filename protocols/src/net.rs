//! The `net` protocol, version 1. The network service (abi::net, user/src/bin/net.rs): what a program asks of the machine's network stack, on "net", "net.ssh" (sshd-k7: what "net" may, and a listener on TCP port 22, for the machine's sshd) or "net.admin". A port below 1024 is net.admin's (Status NOT_ALLOWED otherwise), but for port 22 on "net.ssh". Each request comes with a channel for the answer first among its handles. An address is its four bytes in order, written here as a u32 (u32::from_le_bytes of them). Messages without a byte of their own here travel on a socket's, a listener's or a connection's channel, not the request channel. The service does not serve Version yet.
//!
//! Written by tools/idl from idl/net.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "net";
pub const VERSION: u16 = 1;

pub const OP_VERSION: u8 = 0;
pub const OP_INFO: u8 = 1;
pub const OP_PING: u8 = 2;
pub const OP_UDP_BIND: u8 = 3;
pub const OP_TCP_CONNECT: u8 = 4;
pub const OP_TCP_LISTEN: u8 = 5;
pub const OP_FILTER_SET: u8 = 6;
pub const OP_FILTER_GET: u8 = 7;
pub const OP_TIME_SYNC: u8 = 8;
pub const OP_LOSS_SET: u8 = 9;
pub const OP_PING6: u8 = 10;
pub const OP_UDP_BIND6: u8 = 11;
pub const OP_TCP_CONNECT6: u8 = 12;
pub const OP_TCP_LISTEN6: u8 = 13;
pub const OP_TCP_CONNECT_RINGED: u8 = 24;
pub const OP_TCP_CONNECT6_RINGED: u8 = 25;
pub const OP_TCP_LISTEN_RINGED: u8 = 26;
pub const OP_TCP_LISTEN6_RINGED: u8 = 27;
pub const OP_TCP_CONNECTOR: u8 = 28;
pub const OP_INFO6: u8 = 14;
pub const OP_RESTART: u8 = 15;
pub const OP_CRASH: u8 = 23;
pub const OP_HOSTS: u8 = 16;
pub const OP_HOSTS_NAME: u8 = 17;
pub const OP_INTERFACES: u8 = 18;
pub const OP_ROUTES: u8 = 19;
pub const OP_ROUTE_ADD: u8 = 20;
pub const OP_ROUTE_REMOVE: u8 = 21;
pub const OP_GATEWAY_SET: u8 = 22;
pub const OP_ADDRESS_SET: u8 = 32;
pub const OP_ADDRESS_CONFIRM: u8 = 33;
pub const OP_ADDRESSING: u8 = 34;
pub const OP_FIREWALL_SET: u8 = 40;
pub const OP_FIREWALL_GET: u8 = 41;
pub const OP_FIREWALL_STATUS: u8 = 42;
pub const OP_FIREWALL_FLOWS: u8 = 43;
pub const OP_KEEP_READY: u8 = 44;
pub const OP_MDNS_BIND: u8 = 30;

/// The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Version {
    pub version: u16,
}

impl Version {
    pub const OP: u8 = 0;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u16(out, &mut at, self.version)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let version = get_u16(message, &mut at)?;
        (at == message.len()).then_some(Version { version })
    }
}

/// Who this machine is, and what the stack has counted: answered Described.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Info;

impl Info {
    pub const OP: u8 = 1;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(Info)
    }
}

/// An echo request to `to`, with `sequence` sent back, `length` bytes of data (PING_DATA_MAX at most), waiting `wait` ticks (1 to PING_WAIT_MAX): answered Pong, or Status (TIMED_OUT, UNREACHABLE, BAD_REQUEST).
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ping {
    pub to: u32,
    pub sequence: u16,
    pub length: u16,
    pub wait: u32,
}

impl Ping {
    pub const OP: u8 = 2;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.to)?;
        put_u16(out, &mut at, self.sequence)?;
        put_u16(out, &mut at, self.length)?;
        put_u32(out, &mut at, self.wait)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let to = get_u32(message, &mut at)?;
        let sequence = get_u16(message, &mut at)?;
        let length = get_u16(message, &mut at)?;
        let wait = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Ping { to, sequence, length, wait })
    }
}

/// A UDP port (0: any free one); `socket` is from now on the socket, its messages Datagram. Answered Bound, or Status.
///
/// Its handles, in order: answer, socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UdpBind {
    pub port: u16,
}

impl UdpBind {
    pub const OP: u8 = 3;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u16(out, &mut at, self.port)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let port = get_u16(message, &mut at)?;
        (at == message.len()).then_some(UdpBind { port })
    }
}

/// A TCP connection to `port` on `to` (not port 0); `connection` is its channel, its messages Stream ones. Answered Bound (the port here) when it is made, or Status.
///
/// Its handles, in order: answer, connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TcpConnect {
    pub to: u32,
    pub port: u16,
}

impl TcpConnect {
    pub const OP: u8 = 4;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.to)?;
        put_u16(out, &mut at, self.port)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let to = get_u32(message, &mut at)?;
        let port = get_u16(message, &mut at)?;
        (at == message.len()).then_some(TcpConnect { to, port })
    }
}

/// Listening on `port` (0: any free one); `listener` is its channel (Accept and Connection). Answered Bound, or Status.
///
/// Its handles, in order: answer, listener.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TcpListen {
    pub port: u16,
}

impl TcpListen {
    pub const OP: u8 = 5;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u16(out, &mut at, self.port)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let port = get_u16(message, &mut at)?;
        (at == message.len()).then_some(TcpListen { port })
    }
}

/// The packet filter's rules from now on, net.admin's only: `rules` is FilterRule::SIZE (8) bytes each - address (4), prefix (u8), protocol (u8), port (u16) - FILTER_RULES_MAX at most. Answered Status: OK, NOT_ALLOWED, NO_ROOM or BAD_REQUEST.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FilterSet<'a> {
    pub rules: &'a [u8],
}

impl<'a> FilterSet<'a> {
    pub const OP: u8 = 6;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes(out, &mut at, self.rules)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let rules = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(FilterSet { rules })
    }
}

/// The packet filter's rules: answered Rules.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FilterGet;

impl FilterGet {
    pub const OP: u8 = 7;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(FilterGet)
    }
}

/// net.admin's: the time asked of the SNTP server at `port` on `to`, and the clock set. Answered Time, or Status (TIMED_OUT, NOT_ALLOWED, NO_ROOM, IN_USE).
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeSync {
    pub to: u32,
    pub port: u16,
}

impl TimeSync {
    pub const OP: u8 = 8;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.to)?;
        put_u16(out, &mut at, self.port)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let to = get_u32(message, &mut at)?;
        let port = get_u16(message, &mut at)?;
        (at == message.len()).then_some(TimeSync { to, port })
    }
}

/// net.admin's, for tests (K35): from now on, `percent` frames in a hundred dropped on purpose, each way - a lossy network made of a good one. 0: none. Answered Status (OK, BAD_REQUEST above 50, NOT_ALLOWED).
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LossSet {
    pub percent: u8,
}

impl LossSet {
    pub const OP: u8 = 9;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.percent)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let percent = get_u8(message, &mut at)?;
        (at == message.len()).then_some(LossSet { percent })
    }
}

/// IPv6 (K36): an address is sixteen bytes in order, written here as two u64s (u64::from_le_bytes of the first eight and of the last eight). A socket, connection or listener asked for by these speaks IPv6's addresses, and IPv4's as ::ffff:a.b.c.d. As Ping, to an IPv6 address: answered Pong6, or Status.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ping6 {
    pub to_first: u64,
    pub to_last: u64,
    pub sequence: u16,
    pub length: u16,
    pub wait: u32,
}

impl Ping6 {
    pub const OP: u8 = 10;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u64(out, &mut at, self.to_first)?;
        put_u64(out, &mut at, self.to_last)?;
        put_u16(out, &mut at, self.sequence)?;
        put_u16(out, &mut at, self.length)?;
        put_u32(out, &mut at, self.wait)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let to_first = get_u64(message, &mut at)?;
        let to_last = get_u64(message, &mut at)?;
        let sequence = get_u16(message, &mut at)?;
        let length = get_u16(message, &mut at)?;
        let wait = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Ping6 { to_first, to_last, sequence, length, wait })
    }
}

/// As UdpBind; the socket's messages are Datagram6 and Undelivered6.
///
/// Its handles, in order: answer, socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UdpBind6 {
    pub port: u16,
}

impl UdpBind6 {
    pub const OP: u8 = 11;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u16(out, &mut at, self.port)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let port = get_u16(message, &mut at)?;
        (at == message.len()).then_some(UdpBind6 { port })
    }
}

/// As TcpConnect, to an address of either kind.
///
/// Its handles, in order: answer, connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TcpConnect6 {
    pub to_first: u64,
    pub to_last: u64,
    pub port: u16,
}

impl TcpConnect6 {
    pub const OP: u8 = 12;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u64(out, &mut at, self.to_first)?;
        put_u64(out, &mut at, self.to_last)?;
        put_u16(out, &mut at, self.port)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let to_first = get_u64(message, &mut at)?;
        let to_last = get_u64(message, &mut at)?;
        let port = get_u16(message, &mut at)?;
        (at == message.len()).then_some(TcpConnect6 { to_first, to_last, port })
    }
}

/// As TcpListen; connections, from machines of either kind, arrive as Connection6.
///
/// Its handles, in order: answer, listener.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TcpListen6 {
    pub port: u16,
}

impl TcpListen6 {
    pub const OP: u8 = 13;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u16(out, &mut at, self.port)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let port = get_u16(message, &mut at)?;
        (at == message.len()).then_some(TcpListen6 { port })
    }
}

/// As TcpConnect, with fewer hops (net-fast-4): answered BoundRinged when made - the port here, and the connection's rings, memory of STREAM_RING_MEMORY bytes that the program maps and uses at once, following grown rings (as having answered StreamRingsTaken 2); nothing about them comes on `connection`. Answered Bound with no handle when there was no memory for rings (the stream in messages), or Status.
///
/// Its handles, in order: answer, connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TcpConnectRinged {
    pub to: u32,
    pub port: u16,
}

impl TcpConnectRinged {
    pub const OP: u8 = 24;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.to)?;
        put_u16(out, &mut at, self.port)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let to = get_u32(message, &mut at)?;
        let port = get_u16(message, &mut at)?;
        (at == message.len()).then_some(TcpConnectRinged { to, port })
    }
}

/// As TcpConnectRinged, to an address of either kind.
///
/// Its handles, in order: answer, connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TcpConnect6Ringed {
    pub to_first: u64,
    pub to_last: u64,
    pub port: u16,
}

impl TcpConnect6Ringed {
    pub const OP: u8 = 25;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u64(out, &mut at, self.to_first)?;
        put_u64(out, &mut at, self.to_last)?;
        put_u16(out, &mut at, self.port)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let to_first = get_u64(message, &mut at)?;
        let to_last = get_u64(message, &mut at)?;
        let port = get_u16(message, &mut at)?;
        (at == message.len()).then_some(TcpConnect6Ringed { to_first, to_last, port })
    }
}

/// As TcpListen, but on `listener` the program asks with AcceptMany, and each connection comes as ConnectionRinged (or as Connection, in messages, with no memory for rings).
///
/// Its handles, in order: answer, listener.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TcpListenRinged {
    pub port: u16,
}

impl TcpListenRinged {
    pub const OP: u8 = 26;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u16(out, &mut at, self.port)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let port = get_u16(message, &mut at)?;
        (at == message.len()).then_some(TcpListenRinged { port })
    }
}

/// As TcpListenRinged, the connections as ConnectionRinged6 (or Connection6).
///
/// Its handles, in order: answer, listener.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TcpListen6Ringed {
    pub port: u16,
}

impl TcpListen6Ringed {
    pub const OP: u8 = 27;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u16(out, &mut at, self.port)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let port = get_u16(message, &mut at)?;
        (at == message.len()).then_some(TcpListen6Ringed { port })
    }
}

/// A channel straight to one of the service's shards' threads (net-fast-4): TcpConnectRinged and TcpConnect6Ringed sent there are served by it, answered as on "net". Answered Connector, or Status. A service before it answers BAD_REQUEST.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TcpConnector;

impl TcpConnector {
    pub const OP: u8 = 28;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(TcpConnector)
    }
}

/// IPv6's side of Info: answered Described6.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Info6;

impl Info6 {
    pub const OP: u8 = 14;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(Info6)
    }
}

/// net.admin's, a test (K59): answered Status OK, then the service ends and init starts it again; its sockets and listeners are taken back.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Restart;

impl Restart {
    pub const OP: u8 = 15;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(Restart)
    }
}

/// net.admin's, a test (K148, crash-count-1): the service dies serving it, unanswered; refused (Status BAD_REQUEST) after it has twice. Answered Status NOT_ALLOWED on "net".
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crash;

impl Crash {
    pub const OP: u8 = 23;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(Crash)
    }
}

/// The addresses /etc/hosts gives `name` (hosts-1), as the service reads it: for programs given the network and not the files. Answered HostsFound (none if the file does not name it), or Status.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hosts<'a> {
    pub name: &'a [u8],
}

impl<'a> Hosts<'a> {
    pub const OP: u8 = 16;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes(out, &mut at, self.name)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Hosts { name })
    }
}

/// The name /etc/hosts gives `address` (dns6-1), an IPv4 one as ::ffff:a.b.c.d: the first name on the first line with it. Answered HostsNamed (no name if none), or Status.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostsName {
    pub address_first: u64,
    pub address_last: u64,
}

impl HostsName {
    pub const OP: u8 = 17;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u64(out, &mut at, self.address_first)?;
        put_u64(out, &mut at, self.address_last)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let address_first = get_u64(message, &mut at)?;
        let address_last = get_u64(message, &mut at)?;
        (at == message.len()).then_some(HostsName { address_first, address_last })
    }
}

/// The machine's interfaces (K209): answered InterfacesDescribed.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interfaces;

impl Interfaces {
    pub const OP: u8 = 18;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(Interfaces)
    }
}

/// The routing table (K209), in the order a lookup prefers its lines: answered RoutesDescribed.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Routes;

impl Routes {
    pub const OP: u8 = 19;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(Routes)
    }
}

/// net.admin's (K209): a route to `network`/`prefix` out of interface `interface`, by way of the router `via` (0: straight to the machine), in place of one set for the same network and prefix. Answered Status: OK, NOT_ALLOWED, BAD_REQUEST (no such interface, bits past the prefix, or a router that is not a neighbour on that interface's network), NO_ROOM.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RouteAdd {
    pub network: u32,
    pub prefix: u8,
    pub via: u32,
    pub interface: u8,
}

impl RouteAdd {
    pub const OP: u8 = 20;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.network)?;
        put_u8(out, &mut at, self.prefix)?;
        put_u32(out, &mut at, self.via)?;
        put_u8(out, &mut at, self.interface)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let network = get_u32(message, &mut at)?;
        let prefix = get_u8(message, &mut at)?;
        let via = get_u32(message, &mut at)?;
        let interface = get_u8(message, &mut at)?;
        (at == message.len()).then_some(RouteAdd { network, prefix, via, interface })
    }
}

/// net.admin's (K209): the route set for `network`/`prefix` taken away. Answered Status: OK, NOT_ALLOWED, NO_SUCH_ROUTE.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RouteRemove {
    pub network: u32,
    pub prefix: u8,
}

impl RouteRemove {
    pub const OP: u8 = 21;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.network)?;
        put_u8(out, &mut at, self.prefix)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let network = get_u32(message, &mut at)?;
        let prefix = get_u8(message, &mut at)?;
        (at == message.len()).then_some(RouteRemove { network, prefix })
    }
}

/// net.admin's (K209): interface `interface`'s router from now on, the default by way of it; 0: none. An admin's choice, kept over each new lease's; 255.255.255.255 (GATEWAY_FROM_DHCP) lets it go, for the lease's again. Answered Status: OK, NOT_ALLOWED, BAD_REQUEST (no such interface, or not a neighbour there).
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GatewaySet {
    pub interface: u8,
    pub gateway: u32,
}

impl GatewaySet {
    pub const OP: u8 = 22;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.interface)?;
        put_u32(out, &mut at, self.gateway)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let interface = get_u8(message, &mut at)?;
        let gateway = get_u32(message, &mut at)?;
        (at == message.len()).then_some(GatewaySet { interface, gateway })
    }
}

/// net.admin's (settings-net-1): interface `interface`'s IPv4 from now on - set by hand (`mode` 1: `address`/`prefix`, the router `gateway` and the name server `dns`, 0.0.0.0 for none; the prefix 1 to 30, checked as net::addressing::Manual::check does) or DHCP's again (`mode` 0, the rest ignored: DHCP asked). A set address is kept over the link's coming back and a Wi-Fi network's joining: DHCP is not asked for it. With `trial` 1 to TRIAL_MAX_SECONDS (300), what was there before is put back by the service itself when the trial ends unless AddressConfirm keeps it - so a setting that cuts the machine off its network comes undone whoever asked; 0: for good at once. Answered Status: OK, NOT_ALLOWED, BAD_REQUEST (no such interface, a setting no machine can have, a trial too long), IN_USE (a trial is running on it). Not kept across a restart of the service or a boot.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AddressSet {
    pub interface: u8,
    pub mode: u8,
    pub address: u32,
    pub prefix: u8,
    pub gateway: u32,
    pub dns: u32,
    pub trial: u16,
}

impl AddressSet {
    pub const OP: u8 = 32;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.interface)?;
        put_u8(out, &mut at, self.mode)?;
        put_u32(out, &mut at, self.address)?;
        put_u8(out, &mut at, self.prefix)?;
        put_u32(out, &mut at, self.gateway)?;
        put_u32(out, &mut at, self.dns)?;
        put_u16(out, &mut at, self.trial)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let interface = get_u8(message, &mut at)?;
        let mode = get_u8(message, &mut at)?;
        let address = get_u32(message, &mut at)?;
        let prefix = get_u8(message, &mut at)?;
        let gateway = get_u32(message, &mut at)?;
        let dns = get_u32(message, &mut at)?;
        let trial = get_u16(message, &mut at)?;
        (at == message.len()).then_some(AddressSet { interface, mode, address, prefix, gateway, dns, trial })
    }
}

/// net.admin's (settings-net-1): the trial on interface `interface` kept (`keep` 1) or undone now (0). Undone, what was there is put back whole: a `route default` set on the interface while the trial ran goes with it. Answered Status: OK, NOT_ALLOWED, BAD_REQUEST (no such interface, `keep` not 0 or 1), TIMED_OUT (no trial is running: it ran out and what was there before is back, or there never was one).
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AddressConfirm {
    pub interface: u8,
    pub keep: u8,
}

impl AddressConfirm {
    pub const OP: u8 = 33;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.interface)?;
        put_u8(out, &mut at, self.keep)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let interface = get_u8(message, &mut at)?;
        let keep = get_u8(message, &mut at)?;
        (at == message.len()).then_some(AddressConfirm { interface, keep })
    }
}

/// How each interface has its address (settings-net-1): answered AddressingDescribed.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Addressing;

impl Addressing {
    pub const OP: u8 = 34;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(Addressing)
    }
}

/// The stateful firewall (K305, docs/design/firewall.md). net.admin's: the rules and policy from now on - `policy` is the listener policy (0 closed, 1 admin, 2 all; bit 7: log the policy's drops), `rules` FIREWALL_RULE_SIZE (56) bytes each, FIREWALL_RULES_MAX (64) at most. Answered Status: OK, NOT_ALLOWED, NO_ROOM or BAD_REQUEST.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FirewallSet<'a> {
    pub policy: u8,
    pub rules: &'a [u8],
}

impl<'a> FirewallSet<'a> {
    pub const OP: u8 = 40;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.policy)?;
        put_bytes(out, &mut at, self.rules)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let policy = get_u8(message, &mut at)?;
        let rules = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(FirewallSet { policy, rules })
    }
}

/// The firewall's rules in force: answered FirewallRules.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FirewallGet;

impl FirewallGet {
    pub const OP: u8 = 41;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(FirewallGet)
    }
}

/// The firewall's counts: answered FirewallCounts.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FirewallStatus;

impl FirewallStatus {
    pub const OP: u8 = 42;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(FirewallStatus)
    }
}

/// net.admin's: the firewall's flows from place `from` of its table: answered FirewallFlowList, or Status NOT_ALLOWED.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FirewallFlows {
    pub from: u32,
}

impl FirewallFlows {
    pub const OP: u8 = 43;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.from)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let from = get_u32(message, &mut at)?;
        (at == message.len()).then_some(FirewallFlows { from })
    }
}

/// Whether /etc/network, the interfaces kept across a boot (net-keep-1, docs/design/net-keep.md), has been read: net.admin's; a program keeping an interface's setting asks first. Answered Status: OK; TIMED_OUT while it has not been read (the service tries once more, briefly); UNREACHABLE once it was given up on (read again only when the network service starts again); NOT_ALLOWED on "net".
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeepReady;

impl KeepReady {
    pub const OP: u8 = 44;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(KeepReady)
    }
}

/// On "net.mdns" only (mdns-1, docs/design/mdns.md): the Multicast DNS socket - UDP port 5353 on every interface, the groups 224.0.0.251 and ff02::fb taken while it is bound; `socket` is from now on its channel, its messages MdnsDatagram both ways. One at a time. Answered Status: OK, IN_USE, NO_ROOM, NOT_ALLOWED (on another channel). Numbers 24 to 29, 32 to 34 and 35 to 44 are other branches' (net-fast-4/5, settings-net-1; firewall-1's 40 to 43 and net-keep-1's 44, 35 to 39 left for branches in flight): a further request takes 45 or above (mak-hand-1).
///
/// Its handles, in order: answer, socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MdnsBind;

impl MdnsBind {
    pub const OP: u8 = 30;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(MdnsBind)
    }
}

/// What a request that fails is answered, and FilterSet: just the status (0 OK, 1 BAD_REQUEST ... 10 NOT_ALLOWED, 11 NO_SUCH_ROUTE).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status {
    pub status: u8,
}

impl Status {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Status { status })
    }
}

/// What UdpBind, TcpListen and TcpConnect are answered: OK and the port here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bound {
    pub status: u8,
    pub port: u16,
}

impl Bound {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_u16(out, &mut at, self.port)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let port = get_u16(message, &mut at)?;
        (at == message.len()).then_some(Bound { status, port })
    }
}

/// What TcpConnectRinged is answered (net-fast-4): OK, the port here, and the connection's rings.
///
/// Its handles, in order: rings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoundRinged {
    pub status: u8,
    pub port: u16,
}

impl BoundRinged {
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_u16(out, &mut at, self.port)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let port = get_u16(message, &mut at)?;
        (at == message.len()).then_some(BoundRinged { status, port })
    }
}

/// What TcpConnector is answered: OK and the channel to a shard's thread.
///
/// Its handles, in order: connector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Connector {
    pub status: u8,
}

impl Connector {
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Connector { status })
    }
}

/// What Info is answered: OK, then abi::net::Info's bytes. The card's address is six bytes: its first four as `mac_first`, its last two as `mac_last`. Then the counters, in abi::net's order (COUNTERS of them), and the name server DHCP named.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Described {
    pub status: u8,
    pub mac_first: u32,
    pub mac_last: u16,
    pub address: u32,
    pub prefix: u8,
    pub gateway: u32,
    pub frames_in: u64,
    pub frames_out: u64,
    pub arp_answered: u64,
    pub echoes_answered: u64,
    pub datagrams_in: u64,
    pub bad: u64,
    pub not_for_us: u64,
    pub unsupported: u64,
    pub undelivered: u64,
    pub no_such_port: u64,
    pub not_taken: u64,
    pub segments_in: u64,
    pub segments_again: u64,
    pub segments_refused: u64,
    pub reassembled: u64,
    pub pieces_dropped: u64,
    pub icmp_errors: u64,
    pub filtered: u64,
    pub dns: u32,
}

impl Described {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_u32(out, &mut at, self.mac_first)?;
        put_u16(out, &mut at, self.mac_last)?;
        put_u32(out, &mut at, self.address)?;
        put_u8(out, &mut at, self.prefix)?;
        put_u32(out, &mut at, self.gateway)?;
        put_u64(out, &mut at, self.frames_in)?;
        put_u64(out, &mut at, self.frames_out)?;
        put_u64(out, &mut at, self.arp_answered)?;
        put_u64(out, &mut at, self.echoes_answered)?;
        put_u64(out, &mut at, self.datagrams_in)?;
        put_u64(out, &mut at, self.bad)?;
        put_u64(out, &mut at, self.not_for_us)?;
        put_u64(out, &mut at, self.unsupported)?;
        put_u64(out, &mut at, self.undelivered)?;
        put_u64(out, &mut at, self.no_such_port)?;
        put_u64(out, &mut at, self.not_taken)?;
        put_u64(out, &mut at, self.segments_in)?;
        put_u64(out, &mut at, self.segments_again)?;
        put_u64(out, &mut at, self.segments_refused)?;
        put_u64(out, &mut at, self.reassembled)?;
        put_u64(out, &mut at, self.pieces_dropped)?;
        put_u64(out, &mut at, self.icmp_errors)?;
        put_u64(out, &mut at, self.filtered)?;
        put_u32(out, &mut at, self.dns)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let mac_first = get_u32(message, &mut at)?;
        let mac_last = get_u16(message, &mut at)?;
        let address = get_u32(message, &mut at)?;
        let prefix = get_u8(message, &mut at)?;
        let gateway = get_u32(message, &mut at)?;
        let frames_in = get_u64(message, &mut at)?;
        let frames_out = get_u64(message, &mut at)?;
        let arp_answered = get_u64(message, &mut at)?;
        let echoes_answered = get_u64(message, &mut at)?;
        let datagrams_in = get_u64(message, &mut at)?;
        let bad = get_u64(message, &mut at)?;
        let not_for_us = get_u64(message, &mut at)?;
        let unsupported = get_u64(message, &mut at)?;
        let undelivered = get_u64(message, &mut at)?;
        let no_such_port = get_u64(message, &mut at)?;
        let not_taken = get_u64(message, &mut at)?;
        let segments_in = get_u64(message, &mut at)?;
        let segments_again = get_u64(message, &mut at)?;
        let segments_refused = get_u64(message, &mut at)?;
        let reassembled = get_u64(message, &mut at)?;
        let pieces_dropped = get_u64(message, &mut at)?;
        let icmp_errors = get_u64(message, &mut at)?;
        let filtered = get_u64(message, &mut at)?;
        let dns = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Described { status, mac_first, mac_last, address, prefix, gateway, frames_in, frames_out, arp_answered, echoes_answered, datagrams_in, bad, not_for_us, unsupported, undelivered, no_such_port, not_taken, segments_in, segments_again, segments_refused, reassembled, pieces_dropped, icmp_errors, filtered, dns })
    }
}

/// What Ping6 is answered: OK, who answered and the hop limit its packet came with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pong6 {
    pub status: u8,
    pub from_first: u64,
    pub from_last: u64,
    pub hop_limit: u8,
}

impl Pong6 {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_u64(out, &mut at, self.from_first)?;
        put_u64(out, &mut at, self.from_last)?;
        put_u8(out, &mut at, self.hop_limit)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let from_first = get_u64(message, &mut at)?;
        let from_last = get_u64(message, &mut at)?;
        let hop_limit = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Pong6 { status, from_first, from_last, hop_limit })
    }
}

/// What Info6 is answered: OK, the router and the name server a router named (all zeros: none), then the addresses, abi::net::INFO6_ADDRESS (18) bytes each - the address (16), its prefix's length, its state (abi::net::ADDRESS_*).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Described6<'a> {
    pub status: u8,
    pub router_first: u64,
    pub router_last: u64,
    pub dns_first: u64,
    pub dns_last: u64,
    pub addresses: &'a [u8],
}

impl<'a> Described6<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_u64(out, &mut at, self.router_first)?;
        put_u64(out, &mut at, self.router_last)?;
        put_u64(out, &mut at, self.dns_first)?;
        put_u64(out, &mut at, self.dns_last)?;
        put_bytes(out, &mut at, self.addresses)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let router_first = get_u64(message, &mut at)?;
        let router_last = get_u64(message, &mut at)?;
        let dns_first = get_u64(message, &mut at)?;
        let dns_last = get_u64(message, &mut at)?;
        let addresses = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Described6 { status, router_first, router_last, dns_first, dns_last, addresses })
    }
}

/// Hosts's answer: each address 16 bytes, an IPv4 one as ::ffff:a.b.c.d; HOSTS_ADDRESSES_MAX at most.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostsFound<'a> {
    pub status: u8,
    pub addresses: &'a [u8],
}

impl<'a> HostsFound<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_bytes(out, &mut at, self.addresses)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let addresses = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(HostsFound { status, addresses })
    }
}

/// HostsName's answer: the name, as text; empty if the file has none for the address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostsNamed<'a> {
    pub status: u8,
    pub name: &'a [u8],
}

impl<'a> HostsNamed<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_bytes(out, &mut at, self.name)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let name = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(HostsNamed { status, name })
    }
}

/// What Interfaces is answered: OK, then abi::net::Interface::SIZE (34) bytes each - the card's address (6), the IPv4 address (4), its prefix's length, the router (4), the MTU (u16), 1 if the link is up, and the frames in and out (u64 each), counted by the service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InterfacesDescribed<'a> {
    pub status: u8,
    pub interfaces: &'a [u8],
}

impl<'a> InterfacesDescribed<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_bytes(out, &mut at, self.interfaces)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let interfaces = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(InterfacesDescribed { status, interfaces })
    }
}

/// What Addressing is answered: OK, then abi::net::Addressing::SIZE (16) bytes each, in Interfaces' order - the mode (0 DHCP, 1 by hand), the card (0 one found at start, 1 a USB adapter, 2 the Wi-Fi station, 3 the WireGuard tunnel), the seconds left of a trial (u16, 0 none), the name server (4: set by hand, or the lease's), and the last lease's server (4) and length in seconds (u32) - the lease's two all zeros when set by hand or none was had.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AddressingDescribed<'a> {
    pub status: u8,
    pub interfaces: &'a [u8],
}

impl<'a> AddressingDescribed<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_bytes(out, &mut at, self.interfaces)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let interfaces = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(AddressingDescribed { status, interfaces })
    }
}

/// What Routes is answered: OK, then abi::net::Route::SIZE (12) bytes each - the network (4), its prefix's length, the router (4, 0 for none), the interface, the kind (abi::net::ROUTE_DEFAULT, ROUTE_NETWORK or ROUTE_SET), and where it came from (ORIGIN_LINK, ORIGIN_DHCP, or ORIGIN_ADMIN: kept over each new lease).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoutesDescribed<'a> {
    pub status: u8,
    pub routes: &'a [u8],
}

impl<'a> RoutesDescribed<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_bytes(out, &mut at, self.routes)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let routes = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(RoutesDescribed { status, routes })
    }
}

/// On an IPv6 socket's channel, both ways: one datagram, as Datagram.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Datagram6<'a> {
    pub address_first: u64,
    pub address_last: u64,
    pub port: u16,
    pub data: &'a [u8],
}

impl<'a> Datagram6<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u64(out, &mut at, self.address_first)?;
        put_u64(out, &mut at, self.address_last)?;
        put_u16(out, &mut at, self.port)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let address_first = get_u64(message, &mut at)?;
        let address_last = get_u64(message, &mut at)?;
        let port = get_u16(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Datagram6 { address_first, address_last, port, data })
    }
}

/// On an IPv6 socket's channel, as Undelivered: from ffff:...:ffff port 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Undelivered6 {
    pub from_first: u64,
    pub from_last: u64,
    pub from_port: u16,
    pub status: u8,
    pub to_first: u64,
    pub to_last: u64,
    pub to_port: u16,
}

impl Undelivered6 {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u64(out, &mut at, self.from_first)?;
        put_u64(out, &mut at, self.from_last)?;
        put_u16(out, &mut at, self.from_port)?;
        put_u8(out, &mut at, self.status)?;
        put_u64(out, &mut at, self.to_first)?;
        put_u64(out, &mut at, self.to_last)?;
        put_u16(out, &mut at, self.to_port)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let from_first = get_u64(message, &mut at)?;
        let from_last = get_u64(message, &mut at)?;
        let from_port = get_u16(message, &mut at)?;
        let status = get_u8(message, &mut at)?;
        let to_first = get_u64(message, &mut at)?;
        let to_last = get_u64(message, &mut at)?;
        let to_port = get_u16(message, &mut at)?;
        (at == message.len()).then_some(Undelivered6 { from_first, from_last, from_port, status, to_first, to_last, to_port })
    }
}

/// On an IPv6 listener's channel, to the program: as Connection.
///
/// Its handles, in order: connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Connection6 {
    pub address_first: u64,
    pub address_last: u64,
    pub port: u16,
}

impl Connection6 {
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u64(out, &mut at, self.address_first)?;
        put_u64(out, &mut at, self.address_last)?;
        put_u16(out, &mut at, self.port)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let address_first = get_u64(message, &mut at)?;
        let address_last = get_u64(message, &mut at)?;
        let port = get_u16(message, &mut at)?;
        (at == message.len()).then_some(Connection6 { address_first, address_last, port })
    }
}

/// What Ping is answered: OK, who answered and the time to live its packet came with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pong {
    pub status: u8,
    pub from: u32,
    pub ttl: u8,
}

impl Pong {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_u32(out, &mut at, self.from)?;
        put_u8(out, &mut at, self.ttl)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let from = get_u32(message, &mut at)?;
        let ttl = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Pong { status, from, ttl })
    }
}

/// What FilterGet is answered: OK and the rules, 8 bytes each as in FilterSet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rules<'a> {
    pub status: u8,
    pub rules: &'a [u8],
}

impl<'a> Rules<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_bytes(out, &mut at, self.rules)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let rules = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Rules { status, rules })
    }
}

/// What FirewallGet is answered: OK, the policy, how many rules, the rules (56 bytes each), then each rule's count (u64 each).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FirewallRules<'a> {
    pub status: u8,
    pub policy: u8,
    pub count: u8,
    pub rules: &'a [u8],
}

impl<'a> FirewallRules<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_u8(out, &mut at, self.policy)?;
        put_u8(out, &mut at, self.count)?;
        put_bytes(out, &mut at, self.rules)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let policy = get_u8(message, &mut at)?;
        let count = get_u8(message, &mut at)?;
        let rules = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(FirewallRules { status, policy, count, rules })
    }
}

/// What FirewallStatus is answered: OK and FIREWALL_COUNTS (11) counts, u64 each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FirewallCounts<'a> {
    pub status: u8,
    pub counts: &'a [u8],
}

impl<'a> FirewallCounts<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_bytes(out, &mut at, self.counts)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let counts = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(FirewallCounts { status, counts })
    }
}

/// What FirewallFlows is answered: OK, the place to ask from next (0: no more), and the flows (56 bytes each).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FirewallFlowList<'a> {
    pub status: u8,
    pub next: u32,
    pub flows: &'a [u8],
}

impl<'a> FirewallFlowList<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_u32(out, &mut at, self.next)?;
        put_bytes(out, &mut at, self.flows)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let next = get_u32(message, &mut at)?;
        let flows = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(FirewallFlowList { status, next, flows })
    }
}

/// What TimeSync is answered: OK (or NOT_ALLOWED if the clock could not be set), the time now (ns since 1970), how far the clock moved (ns), and the server's stratum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Time {
    pub status: u8,
    pub now: u64,
    pub moved: i64,
    pub stratum: u8,
}

impl Time {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_u64(out, &mut at, self.now)?;
        put_i64(out, &mut at, self.moved)?;
        put_u8(out, &mut at, self.stratum)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let now = get_u64(message, &mut at)?;
        let moved = get_i64(message, &mut at)?;
        let stratum = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Time { status, now, moved, stratum })
    }
}

/// On a socket's channel, both ways: one datagram. From the program, where it goes; from the service, where it came from (DATAGRAM_MAX bytes of data at most).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Datagram<'a> {
    pub address: u32,
    pub port: u16,
    pub data: &'a [u8],
}

impl<'a> Datagram<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u32(out, &mut at, self.address)?;
        put_u16(out, &mut at, self.port)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let address = get_u32(message, &mut at)?;
        let port = get_u16(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Datagram { address, port, data })
    }
}

/// On a socket's channel, to the program: a datagram sent from here was not delivered. From 255.255.255.255 port 0, then the status (REFUSED or UNREACHABLE) and where it was going.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Undelivered {
    pub from: u32,
    pub from_port: u16,
    pub status: u8,
    pub to: u32,
    pub to_port: u16,
}

impl Undelivered {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u32(out, &mut at, self.from)?;
        put_u16(out, &mut at, self.from_port)?;
        put_u8(out, &mut at, self.status)?;
        put_u32(out, &mut at, self.to)?;
        put_u16(out, &mut at, self.to_port)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let from = get_u32(message, &mut at)?;
        let from_port = get_u16(message, &mut at)?;
        let status = get_u8(message, &mut at)?;
        let to = get_u32(message, &mut at)?;
        let to_port = get_u16(message, &mut at)?;
        (at == message.len()).then_some(Undelivered { from, from_port, status, to, to_port })
    }
}

/// On a listener's channel, from the program: one more connection will be taken. `accept` is always 1 (LISTENER_ACCEPT).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Accept {
    pub accept: u8,
}

impl Accept {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.accept)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let accept = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Accept { accept })
    }
}

/// On a listener's channel, to the program: a connection made, who it is with, and its channel.
///
/// Its handles, in order: connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Connection {
    pub address: u32,
    pub port: u16,
}

impl Connection {
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u32(out, &mut at, self.address)?;
        put_u16(out, &mut at, self.port)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let address = get_u32(message, &mut at)?;
        let port = get_u16(message, &mut at)?;
        (at == message.len()).then_some(Connection { address, port })
    }
}

/// On a ringed listener's channel, from the program (net-fast-4): `count` more connections will be taken (1 to ACCEPT_AHEAD_MAX). `accept` is always 1 (LISTENER_ACCEPT).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AcceptMany {
    pub accept: u8,
    pub count: u8,
}

impl AcceptMany {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.accept)?;
        put_u8(out, &mut at, self.count)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let accept = get_u8(message, &mut at)?;
        let count = get_u8(message, &mut at)?;
        (at == message.len()).then_some(AcceptMany { accept, count })
    }
}

/// On a ringed listener's channel, to the program (net-fast-4): as Connection, with the connection's rings.
///
/// Its handles, in order: connection, rings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectionRinged {
    pub address: u32,
    pub port: u16,
}

impl ConnectionRinged {
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u32(out, &mut at, self.address)?;
        put_u16(out, &mut at, self.port)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let address = get_u32(message, &mut at)?;
        let port = get_u16(message, &mut at)?;
        (at == message.len()).then_some(ConnectionRinged { address, port })
    }
}

/// On a ringed IPv6 listener's channel, to the program: as Connection6, with the connection's rings.
///
/// Its handles, in order: connection, rings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectionRinged6 {
    pub address_first: u64,
    pub address_last: u64,
    pub port: u16,
}

impl ConnectionRinged6 {
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u64(out, &mut at, self.address_first)?;
        put_u64(out, &mut at, self.address_last)?;
        put_u16(out, &mut at, self.port)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let address_first = get_u64(message, &mut at)?;
        let address_last = get_u64(message, &mut at)?;
        let port = get_u16(message, &mut at)?;
        (at == message.len()).then_some(ConnectionRinged6 { address_first, address_last, port })
    }
}

/// On a connection's channel, both ways: the next bytes of the stream. `what` is always 1 (STREAM_DATA); STREAM_DATA_MAX bytes at most.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamData<'a> {
    pub what: u8,
    pub data: &'a [u8],
}

impl<'a> StreamData<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.what)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let what = get_u8(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(StreamData { what, data })
    }
}

/// On a connection's channel, both ways: no more will come this way. `what` is always 2 (STREAM_END).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamEnd {
    pub what: u8,
}

impl StreamEnd {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.what)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let what = get_u8(message, &mut at)?;
        (at == message.len()).then_some(StreamEnd { what })
    }
}

/// On a connection's channel, to the program, and the last there: the connection failed. `what` is always 3 (STREAM_FAILED).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamFailed {
    pub what: u8,
    pub status: u8,
}

impl StreamFailed {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.what)?;
        put_u8(out, &mut at, self.status)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let what = get_u8(message, &mut at)?;
        let status = get_u8(message, &mut at)?;
        (at == message.len()).then_some(StreamFailed { what, status })
    }
}

/// On a connection's channel, to the program, the first there if any (K210): the stream's rings, memory of STREAM_RING_MEMORY bytes. Sent again, to a program that answered 2, with grown rings of STREAM_GROWN_MEMORY bytes, before the STREAM_RECORD_MOVED record that says to take them (net-fast-2). `what` is always 4 (STREAM_RINGS).
///
/// Its handles, in order: memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamRings {
    pub what: u8,
}

impl StreamRings {
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.what)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let what = get_u8(message, &mut at)?;
        (at == message.len()).then_some(StreamRings { what })
    }
}

/// On a connection's channel, from the program, its first (K210): 1 if it took the rings, 2 if it took them and follows grown ones (net-fast-2), 0 if it keeps to messages. `what` is always 4 (STREAM_RINGS).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamRingsTaken {
    pub what: u8,
    pub taken: u8,
}

impl StreamRingsTaken {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.what)?;
        put_u8(out, &mut at, self.taken)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let what = get_u8(message, &mut at)?;
        let taken = get_u8(message, &mut at)?;
        (at == message.len()).then_some(StreamRingsTaken { what, taken })
    }
}

/// On a connection's channel, both ways (K210): records in the ring the receiver reads. `what` is always 5 (STREAM_READY).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamReady {
    pub what: u8,
}

impl StreamReady {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.what)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let what = get_u8(message, &mut at)?;
        (at == message.len()).then_some(StreamReady { what })
    }
}

/// On a connection's channel, both ways (K210): room in the ring the receiver writes. `what` is always 6 (STREAM_ROOM).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamRoom {
    pub what: u8,
}

impl StreamRoom {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.what)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let what = get_u8(message, &mut at)?;
        (at == message.len()).then_some(StreamRoom { what })
    }
}

/// On the mDNS socket's channel (MdnsBind), both ways: one datagram. To the program: the interface it came in on, `flags` 1 if it came to the group (0: to this machine alone), the TTL or hop limit it came with, and who sent it (an IPv4 address as ::ffff:a.b.c.d). From the program: the interface to send out of, and where to - the group (224.0.0.251 as ::ffff:224.0.0.251, or ff02::fb) or one machine; `flags` and `hops` 0: it goes with TTL 255 (RFC 6762 11). At most 9000 bytes of data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MdnsDatagram<'a> {
    pub interface: u8,
    pub flags: u8,
    pub hops: u8,
    pub address_first: u64,
    pub address_last: u64,
    pub port: u16,
    pub data: &'a [u8],
}

impl<'a> MdnsDatagram<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.interface)?;
        put_u8(out, &mut at, self.flags)?;
        put_u8(out, &mut at, self.hops)?;
        put_u64(out, &mut at, self.address_first)?;
        put_u64(out, &mut at, self.address_last)?;
        put_u16(out, &mut at, self.port)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let interface = get_u8(message, &mut at)?;
        let flags = get_u8(message, &mut at)?;
        let hops = get_u8(message, &mut at)?;
        let address_first = get_u64(message, &mut at)?;
        let address_last = get_u64(message, &mut at)?;
        let port = get_u16(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(MdnsDatagram { interface, flags, hops, address_first, address_last, port, data })
    }
}

/// Any request of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<'a> {
    Version(Version),
    Info(Info),
    Ping(Ping),
    UdpBind(UdpBind),
    TcpConnect(TcpConnect),
    TcpListen(TcpListen),
    FilterSet(FilterSet<'a>),
    FilterGet(FilterGet),
    TimeSync(TimeSync),
    LossSet(LossSet),
    Ping6(Ping6),
    UdpBind6(UdpBind6),
    TcpConnect6(TcpConnect6),
    TcpListen6(TcpListen6),
    TcpConnectRinged(TcpConnectRinged),
    TcpConnect6Ringed(TcpConnect6Ringed),
    TcpListenRinged(TcpListenRinged),
    TcpListen6Ringed(TcpListen6Ringed),
    TcpConnector(TcpConnector),
    Info6(Info6),
    Restart(Restart),
    Crash(Crash),
    Hosts(Hosts<'a>),
    HostsName(HostsName),
    Interfaces(Interfaces),
    Routes(Routes),
    RouteAdd(RouteAdd),
    RouteRemove(RouteRemove),
    GatewaySet(GatewaySet),
    AddressSet(AddressSet),
    AddressConfirm(AddressConfirm),
    Addressing(Addressing),
    FirewallSet(FirewallSet<'a>),
    FirewallGet(FirewallGet),
    FirewallStatus(FirewallStatus),
    FirewallFlows(FirewallFlows),
    KeepReady(KeepReady),
    MdnsBind(MdnsBind),
}

impl<'a> Request<'a> {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            Info::OP => Info::decode(message).map(Request::Info),
            Ping::OP => Ping::decode(message).map(Request::Ping),
            UdpBind::OP => UdpBind::decode(message).map(Request::UdpBind),
            TcpConnect::OP => TcpConnect::decode(message).map(Request::TcpConnect),
            TcpListen::OP => TcpListen::decode(message).map(Request::TcpListen),
            FilterSet::OP => FilterSet::decode(message).map(Request::FilterSet),
            FilterGet::OP => FilterGet::decode(message).map(Request::FilterGet),
            TimeSync::OP => TimeSync::decode(message).map(Request::TimeSync),
            LossSet::OP => LossSet::decode(message).map(Request::LossSet),
            Ping6::OP => Ping6::decode(message).map(Request::Ping6),
            UdpBind6::OP => UdpBind6::decode(message).map(Request::UdpBind6),
            TcpConnect6::OP => TcpConnect6::decode(message).map(Request::TcpConnect6),
            TcpListen6::OP => TcpListen6::decode(message).map(Request::TcpListen6),
            TcpConnectRinged::OP => TcpConnectRinged::decode(message).map(Request::TcpConnectRinged),
            TcpConnect6Ringed::OP => TcpConnect6Ringed::decode(message).map(Request::TcpConnect6Ringed),
            TcpListenRinged::OP => TcpListenRinged::decode(message).map(Request::TcpListenRinged),
            TcpListen6Ringed::OP => TcpListen6Ringed::decode(message).map(Request::TcpListen6Ringed),
            TcpConnector::OP => TcpConnector::decode(message).map(Request::TcpConnector),
            Info6::OP => Info6::decode(message).map(Request::Info6),
            Restart::OP => Restart::decode(message).map(Request::Restart),
            Crash::OP => Crash::decode(message).map(Request::Crash),
            Hosts::OP => Hosts::decode(message).map(Request::Hosts),
            HostsName::OP => HostsName::decode(message).map(Request::HostsName),
            Interfaces::OP => Interfaces::decode(message).map(Request::Interfaces),
            Routes::OP => Routes::decode(message).map(Request::Routes),
            RouteAdd::OP => RouteAdd::decode(message).map(Request::RouteAdd),
            RouteRemove::OP => RouteRemove::decode(message).map(Request::RouteRemove),
            GatewaySet::OP => GatewaySet::decode(message).map(Request::GatewaySet),
            AddressSet::OP => AddressSet::decode(message).map(Request::AddressSet),
            AddressConfirm::OP => AddressConfirm::decode(message).map(Request::AddressConfirm),
            Addressing::OP => Addressing::decode(message).map(Request::Addressing),
            FirewallSet::OP => FirewallSet::decode(message).map(Request::FirewallSet),
            FirewallGet::OP => FirewallGet::decode(message).map(Request::FirewallGet),
            FirewallStatus::OP => FirewallStatus::decode(message).map(Request::FirewallStatus),
            FirewallFlows::OP => FirewallFlows::decode(message).map(Request::FirewallFlows),
            KeepReady::OP => KeepReady::decode(message).map(Request::KeepReady),
            MdnsBind::OP => MdnsBind::decode(message).map(Request::MdnsBind),
            _ => None,
        }
    }
}

#[cfg(test)]
mod written_tests {
    use super::*;

    #[test]
    fn every_message_goes_out_and_comes_back() {
        let mut out = [0u8; 512];
        let sent = Version { version: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Version::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Version(sent)));
        assert_eq!(Version::decode(&out[..n + 1]), None);
        let sent = Info;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Info::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Info(sent)));
        assert_eq!(Info::decode(&out[..n + 1]), None);
        let sent = Ping { to: 0x1234_5678, sequence: 0x1234, length: 0x1234, wait: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Ping::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Ping(sent)));
        assert_eq!(Ping::decode(&out[..n + 1]), None);
        let sent = UdpBind { port: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(UdpBind::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::UdpBind(sent)));
        assert_eq!(UdpBind::decode(&out[..n + 1]), None);
        let sent = TcpConnect { to: 0x1234_5678, port: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(TcpConnect::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::TcpConnect(sent)));
        assert_eq!(TcpConnect::decode(&out[..n + 1]), None);
        let sent = TcpListen { port: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(TcpListen::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::TcpListen(sent)));
        assert_eq!(TcpListen::decode(&out[..n + 1]), None);
        let sent = FilterSet { rules: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(FilterSet::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::FilterSet(sent)));
        let sent = FilterGet;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(FilterGet::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::FilterGet(sent)));
        assert_eq!(FilterGet::decode(&out[..n + 1]), None);
        let sent = TimeSync { to: 0x1234_5678, port: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(TimeSync::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::TimeSync(sent)));
        assert_eq!(TimeSync::decode(&out[..n + 1]), None);
        let sent = LossSet { percent: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(LossSet::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::LossSet(sent)));
        assert_eq!(LossSet::decode(&out[..n + 1]), None);
        let sent = Ping6 { to_first: 0x1234_5678_9abc_def0, to_last: 0x1234_5678_9abc_def0, sequence: 0x1234, length: 0x1234, wait: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Ping6::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Ping6(sent)));
        assert_eq!(Ping6::decode(&out[..n + 1]), None);
        let sent = UdpBind6 { port: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(UdpBind6::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::UdpBind6(sent)));
        assert_eq!(UdpBind6::decode(&out[..n + 1]), None);
        let sent = TcpConnect6 { to_first: 0x1234_5678_9abc_def0, to_last: 0x1234_5678_9abc_def0, port: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(TcpConnect6::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::TcpConnect6(sent)));
        assert_eq!(TcpConnect6::decode(&out[..n + 1]), None);
        let sent = TcpListen6 { port: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(TcpListen6::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::TcpListen6(sent)));
        assert_eq!(TcpListen6::decode(&out[..n + 1]), None);
        let sent = TcpConnectRinged { to: 0x1234_5678, port: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(TcpConnectRinged::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::TcpConnectRinged(sent)));
        assert_eq!(TcpConnectRinged::decode(&out[..n + 1]), None);
        let sent = TcpConnect6Ringed { to_first: 0x1234_5678_9abc_def0, to_last: 0x1234_5678_9abc_def0, port: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(TcpConnect6Ringed::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::TcpConnect6Ringed(sent)));
        assert_eq!(TcpConnect6Ringed::decode(&out[..n + 1]), None);
        let sent = TcpListenRinged { port: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(TcpListenRinged::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::TcpListenRinged(sent)));
        assert_eq!(TcpListenRinged::decode(&out[..n + 1]), None);
        let sent = TcpListen6Ringed { port: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(TcpListen6Ringed::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::TcpListen6Ringed(sent)));
        assert_eq!(TcpListen6Ringed::decode(&out[..n + 1]), None);
        let sent = TcpConnector;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(TcpConnector::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::TcpConnector(sent)));
        assert_eq!(TcpConnector::decode(&out[..n + 1]), None);
        let sent = Info6;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Info6::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Info6(sent)));
        assert_eq!(Info6::decode(&out[..n + 1]), None);
        let sent = Restart;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Restart::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Restart(sent)));
        assert_eq!(Restart::decode(&out[..n + 1]), None);
        let sent = Crash;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Crash::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Crash(sent)));
        assert_eq!(Crash::decode(&out[..n + 1]), None);
        let sent = Hosts { name: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Hosts::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Hosts(sent)));
        let sent = HostsName { address_first: 0x1234_5678_9abc_def0, address_last: 0x1234_5678_9abc_def0 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(HostsName::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::HostsName(sent)));
        assert_eq!(HostsName::decode(&out[..n + 1]), None);
        let sent = Interfaces;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Interfaces::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Interfaces(sent)));
        assert_eq!(Interfaces::decode(&out[..n + 1]), None);
        let sent = Routes;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Routes::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Routes(sent)));
        assert_eq!(Routes::decode(&out[..n + 1]), None);
        let sent = RouteAdd { network: 0x1234_5678, prefix: 7, via: 0x1234_5678, interface: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(RouteAdd::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::RouteAdd(sent)));
        assert_eq!(RouteAdd::decode(&out[..n + 1]), None);
        let sent = RouteRemove { network: 0x1234_5678, prefix: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(RouteRemove::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::RouteRemove(sent)));
        assert_eq!(RouteRemove::decode(&out[..n + 1]), None);
        let sent = GatewaySet { interface: 7, gateway: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(GatewaySet::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::GatewaySet(sent)));
        assert_eq!(GatewaySet::decode(&out[..n + 1]), None);
        let sent = AddressSet { interface: 7, mode: 7, address: 0x1234_5678, prefix: 7, gateway: 0x1234_5678, dns: 0x1234_5678, trial: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(AddressSet::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::AddressSet(sent)));
        assert_eq!(AddressSet::decode(&out[..n + 1]), None);
        let sent = AddressConfirm { interface: 7, keep: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(AddressConfirm::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::AddressConfirm(sent)));
        assert_eq!(AddressConfirm::decode(&out[..n + 1]), None);
        let sent = Addressing;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Addressing::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Addressing(sent)));
        assert_eq!(Addressing::decode(&out[..n + 1]), None);
        let sent = FirewallSet { policy: 7, rules: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(FirewallSet::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::FirewallSet(sent)));
        let sent = FirewallGet;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(FirewallGet::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::FirewallGet(sent)));
        assert_eq!(FirewallGet::decode(&out[..n + 1]), None);
        let sent = FirewallStatus;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(FirewallStatus::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::FirewallStatus(sent)));
        assert_eq!(FirewallStatus::decode(&out[..n + 1]), None);
        let sent = FirewallFlows { from: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(FirewallFlows::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::FirewallFlows(sent)));
        assert_eq!(FirewallFlows::decode(&out[..n + 1]), None);
        let sent = KeepReady;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(KeepReady::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::KeepReady(sent)));
        assert_eq!(KeepReady::decode(&out[..n + 1]), None);
        let sent = MdnsBind;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(MdnsBind::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::MdnsBind(sent)));
        assert_eq!(MdnsBind::decode(&out[..n + 1]), None);
        let sent = Status { status: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Status::decode(&out[..n]), Some(sent));
        assert_eq!(Status::decode(&out[..n + 1]), None);
        let sent = Bound { status: 7, port: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Bound::decode(&out[..n]), Some(sent));
        assert_eq!(Bound::decode(&out[..n + 1]), None);
        let sent = BoundRinged { status: 7, port: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(BoundRinged::decode(&out[..n]), Some(sent));
        assert_eq!(BoundRinged::decode(&out[..n + 1]), None);
        let sent = Connector { status: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Connector::decode(&out[..n]), Some(sent));
        assert_eq!(Connector::decode(&out[..n + 1]), None);
        let sent = Described { status: 7, mac_first: 0x1234_5678, mac_last: 0x1234, address: 0x1234_5678, prefix: 7, gateway: 0x1234_5678, frames_in: 0x1234_5678_9abc_def0, frames_out: 0x1234_5678_9abc_def0, arp_answered: 0x1234_5678_9abc_def0, echoes_answered: 0x1234_5678_9abc_def0, datagrams_in: 0x1234_5678_9abc_def0, bad: 0x1234_5678_9abc_def0, not_for_us: 0x1234_5678_9abc_def0, unsupported: 0x1234_5678_9abc_def0, undelivered: 0x1234_5678_9abc_def0, no_such_port: 0x1234_5678_9abc_def0, not_taken: 0x1234_5678_9abc_def0, segments_in: 0x1234_5678_9abc_def0, segments_again: 0x1234_5678_9abc_def0, segments_refused: 0x1234_5678_9abc_def0, reassembled: 0x1234_5678_9abc_def0, pieces_dropped: 0x1234_5678_9abc_def0, icmp_errors: 0x1234_5678_9abc_def0, filtered: 0x1234_5678_9abc_def0, dns: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Described::decode(&out[..n]), Some(sent));
        assert_eq!(Described::decode(&out[..n + 1]), None);
        let sent = Pong6 { status: 7, from_first: 0x1234_5678_9abc_def0, from_last: 0x1234_5678_9abc_def0, hop_limit: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Pong6::decode(&out[..n]), Some(sent));
        assert_eq!(Pong6::decode(&out[..n + 1]), None);
        let sent = Described6 { status: 7, router_first: 0x1234_5678_9abc_def0, router_last: 0x1234_5678_9abc_def0, dns_first: 0x1234_5678_9abc_def0, dns_last: 0x1234_5678_9abc_def0, addresses: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Described6::decode(&out[..n]), Some(sent));
        let sent = HostsFound { status: 7, addresses: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(HostsFound::decode(&out[..n]), Some(sent));
        let sent = HostsNamed { status: 7, name: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(HostsNamed::decode(&out[..n]), Some(sent));
        let sent = InterfacesDescribed { status: 7, interfaces: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(InterfacesDescribed::decode(&out[..n]), Some(sent));
        let sent = AddressingDescribed { status: 7, interfaces: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(AddressingDescribed::decode(&out[..n]), Some(sent));
        let sent = RoutesDescribed { status: 7, routes: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(RoutesDescribed::decode(&out[..n]), Some(sent));
        let sent = Datagram6 { address_first: 0x1234_5678_9abc_def0, address_last: 0x1234_5678_9abc_def0, port: 0x1234, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Datagram6::decode(&out[..n]), Some(sent));
        let sent = Undelivered6 { from_first: 0x1234_5678_9abc_def0, from_last: 0x1234_5678_9abc_def0, from_port: 0x1234, status: 7, to_first: 0x1234_5678_9abc_def0, to_last: 0x1234_5678_9abc_def0, to_port: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Undelivered6::decode(&out[..n]), Some(sent));
        assert_eq!(Undelivered6::decode(&out[..n + 1]), None);
        let sent = Connection6 { address_first: 0x1234_5678_9abc_def0, address_last: 0x1234_5678_9abc_def0, port: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Connection6::decode(&out[..n]), Some(sent));
        assert_eq!(Connection6::decode(&out[..n + 1]), None);
        let sent = Pong { status: 7, from: 0x1234_5678, ttl: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Pong::decode(&out[..n]), Some(sent));
        assert_eq!(Pong::decode(&out[..n + 1]), None);
        let sent = Rules { status: 7, rules: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Rules::decode(&out[..n]), Some(sent));
        let sent = FirewallRules { status: 7, policy: 7, count: 7, rules: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(FirewallRules::decode(&out[..n]), Some(sent));
        let sent = FirewallCounts { status: 7, counts: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(FirewallCounts::decode(&out[..n]), Some(sent));
        let sent = FirewallFlowList { status: 7, next: 0x1234_5678, flows: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(FirewallFlowList::decode(&out[..n]), Some(sent));
        let sent = Time { status: 7, now: 0x1234_5678_9abc_def0, moved: -3, stratum: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Time::decode(&out[..n]), Some(sent));
        assert_eq!(Time::decode(&out[..n + 1]), None);
        let sent = Datagram { address: 0x1234_5678, port: 0x1234, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Datagram::decode(&out[..n]), Some(sent));
        let sent = Undelivered { from: 0x1234_5678, from_port: 0x1234, status: 7, to: 0x1234_5678, to_port: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Undelivered::decode(&out[..n]), Some(sent));
        assert_eq!(Undelivered::decode(&out[..n + 1]), None);
        let sent = Accept { accept: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Accept::decode(&out[..n]), Some(sent));
        assert_eq!(Accept::decode(&out[..n + 1]), None);
        let sent = Connection { address: 0x1234_5678, port: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Connection::decode(&out[..n]), Some(sent));
        assert_eq!(Connection::decode(&out[..n + 1]), None);
        let sent = AcceptMany { accept: 7, count: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(AcceptMany::decode(&out[..n]), Some(sent));
        assert_eq!(AcceptMany::decode(&out[..n + 1]), None);
        let sent = ConnectionRinged { address: 0x1234_5678, port: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(ConnectionRinged::decode(&out[..n]), Some(sent));
        assert_eq!(ConnectionRinged::decode(&out[..n + 1]), None);
        let sent = ConnectionRinged6 { address_first: 0x1234_5678_9abc_def0, address_last: 0x1234_5678_9abc_def0, port: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(ConnectionRinged6::decode(&out[..n]), Some(sent));
        assert_eq!(ConnectionRinged6::decode(&out[..n + 1]), None);
        let sent = StreamData { what: 7, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(StreamData::decode(&out[..n]), Some(sent));
        let sent = StreamEnd { what: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(StreamEnd::decode(&out[..n]), Some(sent));
        assert_eq!(StreamEnd::decode(&out[..n + 1]), None);
        let sent = StreamFailed { what: 7, status: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(StreamFailed::decode(&out[..n]), Some(sent));
        assert_eq!(StreamFailed::decode(&out[..n + 1]), None);
        let sent = StreamRings { what: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(StreamRings::decode(&out[..n]), Some(sent));
        assert_eq!(StreamRings::decode(&out[..n + 1]), None);
        let sent = StreamRingsTaken { what: 7, taken: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(StreamRingsTaken::decode(&out[..n]), Some(sent));
        assert_eq!(StreamRingsTaken::decode(&out[..n + 1]), None);
        let sent = StreamReady { what: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(StreamReady::decode(&out[..n]), Some(sent));
        assert_eq!(StreamReady::decode(&out[..n + 1]), None);
        let sent = StreamRoom { what: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(StreamRoom::decode(&out[..n]), Some(sent));
        assert_eq!(StreamRoom::decode(&out[..n + 1]), None);
        let sent = MdnsDatagram { interface: 7, flags: 7, hops: 7, address_first: 0x1234_5678_9abc_def0, address_last: 0x1234_5678_9abc_def0, port: 0x1234, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(MdnsDatagram::decode(&out[..n]), Some(sent));
    }
}
