//! net - the network service: this machine on its network.
//!
//! It owns the card's frames of two kinds - IPv4 and ARP - and is the
//! only program that sees them. Everything a machine on a network must
//! do by itself happens here: answering "who has this address?",
//! answering pings, finding the card a packet must be handed to. And
//! it is where programs get the network from (`abi::net`): a ping, a
//! UDP port to send and receive datagrams on, or a TCP connection -
//! made from here, or accepted on a port that is listened on.
//!
//! Startup handles, from init:
//!   1  the request channel (abi::net)
//!   2  the channel to the registry, on which it asks for the one
//!      service it uses: "nic", the card's driver
//!
//! All of the protocols are in the `net` crate, which knows nothing of
//! cards, clocks or channels and is tested on the host. This program
//! is the plumbing around it: frames from the driver in, frames to the
//! driver out, the tick count as the time, and a table of who has
//! which port.
//!
//! A TCP connection is, to its program, a channel (`abi::net`,
//! "streams"): bytes to send arrive on it as messages, bytes that
//! came are sent on it as messages. Neither side may drown the other:
//!
//!   - this service takes a message from a program only when the
//!     connection has room for all of it. Until then the messages wait
//!     in the channel, the channel fills up, and the program's `send`
//!     says "full": it has to wait.
//!   - and when a program does not read, its channel fills up, this
//!     service stops taking bytes out of the connection, the
//!     connection's own buffer fills, and the window it offers the
//!     other machine shrinks to nothing: the sender across the network
//!     has to wait. The program's slowness travels all the way back.
//!
//! Since K210 a connection's bytes go both ways through two rings in
//! memory this service makes and gives the program - offered first on
//! its channel, used once the program says it took them. The channel
//! then carries only doorbells, a failure, and its closing; the same
//! holding back is done by rings that fill instead of channels.
//!
//! The address is asked of the network first (K30, DHCP): what its
//! server gives - address, network, router, name server - is taken. If
//! no server answers in a second and a half, the fixed one: 10.0.2.15
//! in the network 10.0.2.0/24 with its router at 10.0.2.2, what QEMU's
//! own little network gives a machine.
//!
//! When the card's driver is replaced, the frames stop coming (the
//! channel they came on closes): this service asks the new driver for
//! them again. When this service is replaced (K59), its UDP sockets and
//! the ports listened on go on: each is left in its hold (K146) - the
//! channel, the port, how many connections its program will take - and
//! a service started again takes them all back. Its programs never know;
//! datagrams that came meanwhile are lost, as a network may lose any. A
//! connection cannot go on - what was sent and acknowledged went with
//! the old process - and its program is told the network went away:
//! its channel closes without a word (`taaj::net`: ENETDOWN in C).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::collections::VecDeque;
use alloc::sync::Arc;
use core::sync::atomic::{AtomicU64, AtomicU8, Ordering};

use abi::net::{self as protocol, Info, Ping};
use net::ports::Asker;
use net::{dhcp, hotplug, ntp};
use net::stack::{Config, Hint, Offloads, Received, RouteKind, RouteOrigin, RouteRefused, RouteRule, Rule, Sent, Stack, State6, Wire, TCP_CONNECTIONS, TCP_LISTENERS};
use net::tcp::{Failure, State};
use net::wire::ethernet;
use net::{Ip, Ipv4, Ipv6};
use taaj::hold::Hold;
use taaj::nic::{Frames, Listened, Nic, SendRing};
use taaj::services::Services;
use taaj::{println, Error, Handle};

taaj::program!(main);

const ADDRESS: Ipv4 = Ipv4([10, 0, 2, 15]);
const PREFIX: u8 = 24;
const GATEWAY: Ipv4 = Ipv4([10, 0, 2, 2]);

/// The frame types this service takes from the card (IPv6's too, K36).
const TYPES: [u16; 3] = [ethernet::TYPE_IPV4, ethernet::TYPE_ARP, net::wire::ipv6::ETHERTYPE];

/// How many UDP ports, and how many TCP ports listened on, there can
/// be at once: the stack's own limit for the second (K203: 64, was 16),
/// as for the connections (TCP_CONNECTIONS, 256 for the machine, was
/// 64). Each is a channel this service holds - with the card's, the
/// requests' and a few more, everything it waits on.
const SOCKETS: usize = 64;
const LISTENERS: usize = TCP_LISTENERS;
// Every keep this service makes through its hold is of a live socket or
// listener - one name each ("udp.PORT", "listen.PORT", one of each a
// port), one handle each - or of an interface's address: its DHCP lease
// ("dhcp.N") and its address by hand ("manual.N"), one each an interface,
// no handles (net-keep-1). The hold owes one op a name, a newer in
// place of an older, a forget in place of a keep (keeper-leak-1). So the
// keeps owed at once are at most the sockets, listeners and two an
// interface, the handles owed at most the sockets and listeners, and the
// owed list's bounds never refuse one (accept-keep-1: a keep refused was
// said once and forgotten, its record left behind; mak-hand-1 counted
// net-keep-1's two an interface in).
const _: () = assert!(SOCKETS + LISTENERS + 2 * CARDS_MAX <= servicefile::backlog::KEEPS_MAX && SOCKETS + LISTENERS <= servicefile::backlog::HANDLES_OWED_MAX);
/// How often the sockets and listeners whose keeps failed (a channel not
/// copied: this service's handle table full, or memory short) are kept
/// again, in ticks: those pass in moments, and once a second costs
/// nothing while they last (accept-keep-1).
const KEEP_AGAIN_EVERY: u64 = 100;
/// How long this service, asked to end (K59's RESTART), waits for room in
/// init's queue for the keeps and forgets its hold still owes, in ticks
/// (accept-keep-1): two seconds. init serves a hold every pass of its
/// loop unless keeper's queue is full, and then waits 10 ticks a pass for
/// room (KEEPER_ROOM_WAIT) - a full queue is a burst, emptied in ticks.
/// Half the patience of this service's watchdog (`watch net.out net-info
/// 400`, net.service): a ping sent just before the end goes unanswered
/// while it waits, and must not have init stop it as hung.
const END_SETTLE_WAIT: u64 = 2 * abi::TICKS_PER_SECOND;
// Every channel is waited on through one port (K55, TheTaaJ net-1): not
// WAIT_HANDLES_MAX at most, as in one object_wait (10 sockets, 4
// listeners and 16 connections before), but the service's handles -
// each connection's stream, each listener's and each socket's channel,
// and 64 for the rest (cards, requests, the hold, memory while a stream's
// rings are made): 450 of 1024 since K203.
const _: () = assert!(2 + SOCKETS + LISTENERS + TCP_CONNECTIONS + 64 <= abi::HANDLES_MAX);
const PINGS: usize = 8;
/// Where ports given out to programs that asked for "any" begin (the
/// range set aside for that: 49152 to 65535).
const FIRST_FREE_PORT: u16 = net::stack::EPHEMERAL_FIRST;
/// The stack counts in milliseconds; a tick is ten.
const MS_PER_TICK: u64 = 10;
/// How many frames are taken from the driver before anyone else gets a
/// turn: a flood from the wire must not starve the programs here.
/// 64 since K228: a batch is also what data in order is acknowledged
/// once for (`Stack::end_of_batch`), and 64 took TCP in from about 400
/// to about 460 MB/s over a tap; the programs still get a turn every
/// 64 frames, well under a millisecond.
const FRAMES_AT_ONCE: usize = 64;
/// How many items a shard's thread takes from its queue in a round
/// (K203 step 3): the frames of several of the control thread's batches.
const QUEUE_AT_ONCE: usize = 256;

/// A port, and the channel that is its socket.
#[derive(Clone, Copy)]
struct Socket {
    port: u16,
    channel: Handle,
    /// Its messages carry IPv6's addresses (K36: UDP_BIND6), and IPv4's
    /// as ::ffff:a.b.c.d; else IPv4's alone.
    six: bool,
    /// Its last keep failed - its channel could not be copied (no room in
    /// this service's handle table, or no memory): kept again by the
    /// control thread (`keep_again`), as a listener's is (accept-keep-1).
    unkept: bool,
    /// Bound through "net.admin" or "net.ssh" (K305 review B3): the
    /// listener policy `listeners admin` lets datagrams to it in.
    admin: bool,
    /// Bound by its number, not "any free port" (K305 review S12): only
    /// such a port is opened to the firewall's listener policy - a
    /// client's port takes answers through its flows.
    numbered: bool,
}

/// A TCP port that is listened on.
#[derive(Clone, Copy)]
struct Listener {
    port: u16,
    channel: Handle,
    /// How many connections its program has said it will take.
    wanted: u32,
    /// Connections from either kind of machine, handed over with IPv6's
    /// addresses (K36: TCP_LISTEN6); else from IPv4's alone.
    six: bool,
    /// Its last keep failed (its channel could not be copied): the hold's
    /// record may be behind `wanted`, and a restart then would hand over
    /// fewer connections than its program waits for - kept again by the
    /// control thread (`keep_again`, accept-keep-1).
    unkept: bool,
    /// Asked for with TCP_LISTEN_RINGED (net-fast-4): its connections
    /// handed over with their rings, and asked for several at once.
    ringed: bool,
    /// Made through "net.admin" or "net.ssh" (K305 review B3).
    admin: bool,
}

/// A TCP connection's other half: the channel to its program. (Which
/// connection: the one with the same number in the stack.)
#[derive(Clone, Copy)]
struct Stream {
    channel: Handle,
    /// Where to say that the connection is made, or why it is not -
    /// for one made from here, until that is known.
    connecting: Option<Handle>,
    /// The program has said it has no more to send.
    shut: bool,
    /// The program has been told the other side has no more to send.
    end_told: bool,
    /// Whether its bytes go through rings (K210), in `Service::rings`.
    ringed: Ringed,
    /// Asked for with TCP_CONNECT_RINGED (net-fast-4): its rings go in
    /// the answer, taken at once, when it is made.
    rings_in_answer: bool,
}

/// A stream's way (K210).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ringed {
    /// Messages: STREAM_DATA and STREAM_END.
    No,
    /// Rings offered, the program's answer not come: nothing is passed
    /// on until it has.
    Offered,
    /// Through the rings.
    Yes,
}

/// A stream's rings (K210), in memory this service made and gave its
/// program: what arrived, written here, and what is to be sent, read
/// here. Unmapped when dropped (the program's mapping keeps the memory
/// for it).
struct StreamRings {
    base: *mut u8,
    to_program: ring::Producer,
    from_program: ring::Consumer,
    /// A record from the program the connection had no room for all of
    /// yet: `carry[at..end]`.
    /// Made at its first use (net-fast-3): a connection whose records
    /// always fit whole never makes it.
    carry: Option<alloc::boxed::Box<[u8]>>,
    at: usize,
    end: usize,
    /// The program has gone: what its ring holds is still sent, and
    /// then the connection closed. (Its channel is closed.)
    gone: bool,
    /// Bytes through the rings, both ways: at STREAM_GROW_AFTER they
    /// grow (net-fast-2).
    moved: u64,
    /// Grown, given up on, or a program that does not follow grown
    /// rings: never (again).
    grown: bool,
    /// The grown memory's mapping and its ring of what is to be sent,
    /// read once the program's MOVED is read from the first one; then
    /// `base`, the first memory, is unmapped and this becomes it.
    grown_base: Option<*mut u8>,
    grown_from: Option<ring::Consumer>,
}

// SAFETY: the mapping `base` points at is this service's, kept until the
// rings are dropped, and reached only through them: they move to the
// shard's thread that serves their connection (K203 step 3) and are used
// there alone.
unsafe impl Send for StreamRings {}

/// The most a program's records are written into its connection before
/// it is told to send (net-fast-3): a few of the longest segments'
/// worth (net::stack::SEGMENT_LARGE, for a card that takes them), so
/// that a segment is no longer cut at each record's end (STREAM_RECORD_
/// MAX, 32 KiB), and the first goes before the whole buffer is filled.
const SEND_HELD_MAX: usize = 256 * 1024;

impl StreamRings {
    /// New rings, offered on `channel` (abi::net's STREAM_RINGS, the
    /// first message there) - or None, and the stream left to messages,
    /// if there is no memory for them.
    fn offer(channel: Handle) -> Option<StreamRings> {
        let (rings, memory) = StreamRings::make()?;
        if taaj::send(channel, &[protocol::STREAM_RINGS], &[memory]).is_err() {
            // (A failed send closed nothing; the rings unmapped as dropped.)
            let _ = taaj::close(memory);
            return None;
        }
        Some(rings)
    }

    /// New rings, and their memory to give the program: in a message of
    /// their own (`offer`), or with the answer to TCP_CONNECT_RINGED or
    /// the connection handed to a ringed listener (net-fast-4) - whose
    /// program follows grown rings: the caller says so (`grown` false).
    /// None if there is no memory for them.
    fn make() -> Option<(StreamRings, Handle)> {
        let memory = taaj::memory_create(protocol::STREAM_RING_MEMORY as u64).ok()?;
        let Ok(base) = taaj::memory_map(memory, true) else {
            let _ = taaj::close(memory);
            return None;
        };
        // SAFETY: the mapping is STREAM_RING_MEMORY bytes, page-aligned,
        // zeroed (new), and kept until this is dropped. STREAM_RING_IN
        // and STREAM_RING_OUT are 64-aligned and each ring lies inside
        // (abi::net's sums, checked in taaj::net). This service is the
        // one producer of the one and the one consumer of the other; the
        // program, of the others.
        let rings = unsafe {
            ring::Producer::new(base.add(protocol::STREAM_RING_IN), protocol::STREAM_RING_CAPACITY)
                .zip(ring::Consumer::new(base.add(protocol::STREAM_RING_OUT), protocol::STREAM_RING_CAPACITY))
        };
        let Some((to_program, from_program)) = rings else {
            let _ = taaj::close(memory);
            let _ = taaj::memory_unmap(base);
            return None;
        };
        let carry = None;
        // `grown` true until the program says it follows grown rings.
        Some((StreamRings { base, to_program, from_program, carry, at: 0, end: 0, gone: false, moved: 0, grown: true, grown_base: None, grown_from: None }, memory))
    }

    /// Bigger rings for a busy connection (net-fast-2; abi::net's
    /// STREAM_GROW_AFTER): sent on `channel`, then the MOVED record as
    /// the last in the first ring of what arrived, and what arrives
    /// next written in the grown one. Tried when the first ring has
    /// room for MOVED and the channel for the message - looked at
    /// before any memory is made, so that a program that keeps its
    /// channel full costs a look a pass, not memory made and zeroed -
    /// then once: if anything fails, the first rings go on.
    fn grow(&mut self, channel: Handle) {
        if self.to_program.fits(0) != Ok(true) || taaj::wait_writable(channel, Some(0)) != Ok(true) {
            return;
        }
        self.grown = true;
        let Ok(memory) = taaj::memory_create(protocol::STREAM_GROWN_MEMORY as u64) else { return };
        let Ok(base) = taaj::memory_map(memory, true) else {
            let _ = taaj::close(memory);
            return;
        };
        // SAFETY: as `offer`'s, for STREAM_GROWN_MEMORY bytes and the
        // grown rings' places (abi::net's sums, checked in taaj::net).
        let rings = unsafe {
            ring::Producer::new(base.add(protocol::STREAM_GROWN_IN), protocol::STREAM_GROWN_IN_CAPACITY)
                .zip(ring::Consumer::new(base.add(protocol::STREAM_GROWN_OUT), protocol::STREAM_GROWN_OUT_CAPACITY))
        };
        let sent = match rings {
            Some(_) => taaj::send(channel, &[protocol::STREAM_RINGS], &[memory]),
            None => Err(Error::InvalidArgument),
        };
        // (A failed send closed nothing.)
        let Some((to_program, from_program)) = rings.filter(|_| sent.is_ok()) else {
            let _ = taaj::close(memory);
            let _ = taaj::memory_unmap(base);
            return;
        };
        // It fits (looked at above; only this thread writes the ring).
        let _ = self.to_program.push(protocol::STREAM_RECORD_MOVED, &[]);
        let wake = self.to_program.wake_needed();
        self.to_program = to_program;
        self.grown_base = Some(base);
        self.grown_from = Some(from_program);
        if wake {
            let _ = taaj::send(channel, &[protocol::STREAM_READY], &[]);
        }
    }

    /// Passes on what the program wrote, while connection `n` has room
    /// for it - and its end, once read. Ok(true): nothing is left of it
    /// for now. Err: the program's ring is wrong.
    fn send_out(&mut self, stack: &mut Stack, wire: &mut Card<'_>, n: usize, stream: &mut Stream, channel: Handle, ms: u64) -> Result<bool, ()> {
        let mut held = 0;
        let out = self.send_out_held(stack, wire, n, stream, channel, ms, &mut held);
        if held > 0 {
            stack.tcp_flush(n, ms, wire);
        }
        out
    }

    /// `send_out`'s records, written into the connection without being
    /// sent (net-fast-3): flushed every SEND_HELD_MAX bytes, and whenever
    /// the carry's `tcp_write` sends (which sends all that is held too);
    /// `held` counts what waits to be sent, which `send_out` flushes.
    #[allow(clippy::too_many_arguments)]
    fn send_out_held(&mut self, stack: &mut Stack, wire: &mut Card<'_>, n: usize, stream: &mut Stream, channel: Handle, ms: u64, held: &mut usize) -> Result<bool, ()> {
        loop {
            if self.at < self.end {
                let carried = self.carry.as_deref().unwrap_or(&[]);
                self.at += stack.tcp_write(n, &carried[self.at..self.end], ms, wire);
                // (Sent with it: what was held too.)
                *held = 0;
                if self.at < self.end {
                    // No room: more at the next look, after the other
                    // side has acknowledged some (not asleep: the
                    // program need not ring).
                    return Ok(false);
                }
            }
            if stream.shut {
                return Ok(true);
            }
            // Data straight from the program's ring into the connection's
            // buffer when it has room for the whole record (net-fast-1:
            // one copy, not two through `carry`); else, or for what did
            // not go in, into `carry`, as before. Either way the record
            // is copied once from the ring, never read there twice.
            let carry = &mut self.carry;
            let moved = &mut self.moved;
            let next = self.from_program.next_in_place(protocol::STREAM_RECORD_MAX, |tag, record| {
                if tag != protocol::STREAM_RECORD_DATA {
                    return (tag, 0);
                }
                let length = record.len();
                *moved += length as u64;
                let taken = if length <= stack.tcp_writable(n) {
                    stack.tcp_write_held(n, length, &mut |first, second| {
                        record.copy_to(0, first);
                        record.copy_to(first.len(), second);
                    })
                } else {
                    0
                };
                *held += taken;
                if *held >= SEND_HELD_MAX {
                    stack.tcp_flush(n, ms, wire);
                    *held = 0;
                }
                if taken == length {
                    return (tag, 0);
                }
                let carry = carry.get_or_insert_with(|| alloc::vec![0u8; protocol::STREAM_RECORD_MAX].into_boxed_slice());
                (tag, record.copy_to(taken, carry))
            });
            if self.from_program.room_needed_half() && !self.gone {
                let _ = taaj::send(channel, &[protocol::STREAM_ROOM], &[]);
            }
            match next {
                Ok(Some((protocol::STREAM_RECORD_DATA, carried))) => (self.at, self.end) = (0, carried),
                Ok(Some((protocol::STREAM_RECORD_END, _))) => {
                    stream.shut = true;
                    stack.tcp_shutdown(n, ms, wire);
                }
                // The program's last record in the first ring (net-fast-2):
                // on in the grown one, the first memory let go. Without
                // grown rings sent, the program is wrong.
                Ok(Some((protocol::STREAM_RECORD_MOVED, _))) => match (self.grown_from.take(), self.grown_base.take()) {
                    (Some(from_program), Some(base)) => {
                        self.from_program = from_program;
                        let _ = taaj::memory_unmap(core::mem::replace(&mut self.base, base));
                    }
                    _ => return Err(()),
                },
                Ok(Some(_)) => {}
                // All read: the program rings when it writes more - or,
                // if it has gone, nothing more will come.
                Ok(None) if self.gone || self.from_program.sleep() => return Ok(true),
                Ok(None) => {}
                Err(_) => return Err(()),
            }
        }
    }

    /// Passes on to the program what arrived on connection `n`, while
    /// its ring has room - and the end, once all of that has gone. Ok(false)
    /// if the ring is full (the program says when it has read some); Err
    /// if the program's position in it is wrong.
    fn send_in(&mut self, stack: &mut Stack, wire: &mut Card<'_>, n: usize, stream: &mut Stream, channel: Handle, record: &mut [u8], ms: u64) -> Result<bool, ()> {
        // Not once either way has ended: the program would never read
        // the MOVED after its END, nor the service the program's after
        // the program's own END (`send_out` stops at `shut`).
        if !self.grown && self.moved >= protocol::STREAM_GROW_AFTER && !self.gone && !stream.end_told && !stream.shut {
            self.grow(channel);
        }
        let mut pushed = false;
        let mut room = Ok(true);
        loop {
            // Straight from the connection's buffer into the ring, in
            // its two pieces if it wraps (net-fast-1: no copy into
            // `record` first). A record is at most `record`'s length.
            let (first, second) = stack.tcp_peek_parts(n, record.len());
            let count = first.len() + second.len();
            let finished = count == 0 && !stream.end_told && stack.tcp(n).is_some_and(|connection| connection.finished());
            if count == 0 && !finished {
                break;
            }
            let tag = if count > 0 { protocol::STREAM_RECORD_DATA } else { protocol::STREAM_RECORD_END };
            match self.to_program.push(tag, &[first, second]) {
                Ok(()) if count > 0 => {
                    self.moved += count as u64;
                    stack.tcp_consume(n, count, ms, wire)
                }
                Ok(()) => stream.end_told = true,
                // Room came meanwhile: again.
                Err(ring::Error::Full) if !self.to_program.wait_room() => continue,
                Err(ring::Error::Full) => {
                    room = Ok(false);
                    break;
                }
                Err(_) => {
                    room = Err(());
                    break;
                }
            }
            pushed = true;
        }
        if pushed && self.to_program.wake_needed() {
            // A full or closed channel: the program has messages to
            // read, or has gone (`stream` finds out).
            let _ = taaj::send(channel, &[protocol::STREAM_READY], &[]);
        }
        room
    }
}

impl Drop for StreamRings {
    fn drop(&mut self) {
        let _ = taaj::memory_unmap(self.base);
        if let Some(base) = self.grown_base {
            let _ = taaj::memory_unmap(base);
        }
    }
}

/// What is being waited on, besides the card and the requests.
#[derive(Clone, Copy)]
enum Watched {
    Socket(usize),
    Listener(usize),
    Stream(usize),
}

// The port's keys (K55): the card's frames, the requests, then each kind
// of slot in its own range.
const KEY_FRAMES: u64 = 0;
const KEY_REQUESTS: u64 = 1;
/// "net.admin"'s requests (K56): the same, and more allowed.
const KEY_ADMIN: u64 = 2;
/// "net.ssh"'s requests (sshd-k7): "net"'s, and listening on port 22.
/// (3 to 5 are the cards' frames and the USB answer, below.)
const KEY_SSH: u64 = 6;
/// A shard's thread's doorbell (K203 step 3), on its own port.
const KEY_BELL: u64 = 9;
/// A shard's thread's connector (net-fast-4): connections asked of it
/// straight.
const KEY_CONNECTS: u64 = 10;
/// "net.mdns"'s requests (mdns-1): MDNS_BIND, INTERFACES and INFO6
/// only (`ports::may_ask`) - for the machine's mdnsd alone. Its
/// socket's channel, when bound, is KEY_MDNS_SOCKET. (Not 7 and 8:
/// the fourth card's frames and the Wi-Fi station's INFO have them -
/// a clash the compiler only half saw, journal NNN-mdns-1's bug 4. Not
/// 10: net-fast-4's KEY_CONNECTS, on a shard's port; 11 is the
/// WireGuard tunnel's INFO.)
const KEY_MDNS: u64 = 12;
const KEY_MDNS_SOCKET: u64 = 13;
const KEY_SOCKET: u64 = 1 << 16;
const KEY_LISTENER: u64 = 2 << 16;
const KEY_STREAM: u64 = 3 << 16;

impl Watched {
    fn key(self) -> u64 {
        match self {
            Watched::Socket(n) => KEY_SOCKET | n as u64,
            Watched::Listener(n) => KEY_LISTENER | n as u64,
            Watched::Stream(n) => KEY_STREAM | n as u64,
        }
    }

    fn of(key: u64) -> Option<Watched> {
        let n = (key & 0xFFFF) as usize;
        match key & !0xFFFF {
            KEY_SOCKET => Some(Watched::Socket(n)),
            KEY_LISTENER => Some(Watched::Listener(n)),
            KEY_STREAM => Some(Watched::Stream(n)),
            _ => None,
        }
    }
}

/// The port's bindings: each key bound and armed now, with its channel.
/// Each turn of the loop brings them to what is to be waited on: a key
/// handed out, or whose channel changed, is bound again; one no longer
/// waited on is unbound.
struct Bindings {
    port: Handle,
    armed: alloc::collections::BTreeMap<u64, Handle>,
}

impl Bindings {
    fn update(&mut self, wanted: &[(u64, Handle)]) {
        for &(key, channel) in wanted {
            if self.armed.get(&key) != Some(&channel) && taaj::port_bind(self.port, channel, key, abi::wait::READY).is_ok() {
                self.armed.insert(key, channel);
            }
        }
        let gone: alloc::vec::Vec<u64> = self.armed.keys().copied().filter(|key| !wanted.iter().any(|(k, _)| k == key)).collect();
        for key in gone {
            let _ = taaj::port_unbind(self.port, key);
            self.armed.remove(&key);
        }
    }
}

/// A ping on its way: who to tell, and what its answer must look like.
#[derive(Clone, Copy)]
struct Waiting {
    reply: Handle,
    to: Ip,
    /// The machine on this wire it was handed to: if nobody has *that*
    /// address, the ping went nowhere.
    hop: Option<Ip>,
    identifier: u16,
    sequence: u16,
    length: usize,
    deadline: u64,
}

/// The data a ping carries: any bytes would do; these make a packet
/// that came back wrong visible.
fn ping_data(identifier: u16, n: usize) -> u8 {
    (n as u8).wrapping_mul(7).wrapping_add(identifier as u8)
}

/// Frames out: to the card's driver.
///
/// When the driver has no room (all of its buffers are with the card),
/// the frame waits a little for one to come free, as an operating
/// system holds a frame back when its card's queue is full. TCP sends
/// in bursts, and a frame dropped here would cost a connection a
/// timeout and half its speed, for a loss the network never had.
/// But a driver that does not drain at all must not hold this service
/// up frame after frame: after one wait in vain the card counts as
/// stuck, and frames are dropped (and counted) at once until one gets
/// through.
struct Card<'a> {
    /// The cards, by interface (K57).
    cards: &'a Cards,
    lost: &'a mut u64,
    stuck: &'a mut bool,
    /// Frames dropped on purpose, in a hundred, and the dice (K35's test).
    loss: (u8, &'a mut u64),
    /// The shards' threads' doorbells (K203 step 3), and which thread
    /// sends: its shard, or usize::MAX for the control thread.
    bells: &'a [Bell],
    own: usize,
}

/// How long a frame waits for the driver to have room, in ticks.
const CARD_WAIT: u64 = 2;

impl Wire for Card<'_> {
    fn send(&mut self, frame: &[u8]) {
        self.send_with(0, frame, None);
    }

    /// Interface `on`'s card (K57).
    fn send_on(&mut self, on: usize, frame: &[u8]) {
        self.send_with(on, frame, None);
    }

    /// The card finishes the checksum (K58).
    fn send_hinted(&mut self, frame: &[u8], hint: Hint) {
        self.send_hinted_on(0, frame, hint);
    }

    fn send_hinted_on(&mut self, on: usize, frame: &[u8], hint: Hint) {
        let hint = abi::nic::Hint { checksum_start: hint.checksum_start, checksum_offset: hint.checksum_offset, segment: hint.segment };
        self.send_with(on, frame, Some(hint));
    }

    /// Something for another thread's shard is on its queue (K203 step
    /// 3): its doorbell rung. (The control path's queue has none: no
    /// shard ever puts anything there - a segment to this machine goes
    /// to the shard of its connection - and the control thread looks at
    /// its own queue every turn.)
    fn wake(&mut self, queue: usize) {
        if queue != self.own {
            if let Some(bell) = self.bells.get(queue) {
                bell.ring();
            }
        }
    }
}

impl Card<'_> {
    /// Whether this frame is one dropped on purpose (K35's test): as if
    /// lost on the wire.
    fn loses(&mut self) -> bool {
        if self.loss.0 == 0 {
            return false;
        }
        let dice = &mut *self.loss.1;
        *dice ^= *dice << 13;
        *dice ^= *dice >> 7;
        *dice ^= *dice << 17;
        *dice % 100 < u64::from(self.loss.0)
    }

    fn send_with(&mut self, on: usize, frame: &[u8], hint: Option<abi::nic::Hint>) {
        if self.loses() {
            return;
        }
        // The deadline taken only once the ring is found full (net-fast-3:
        // a clock's system call for every frame sent, before).
        let mut deadline = None;
        // (The cards' lock is held for one frame's push into the ring,
        // and given back while the driver is waited for. A shard's thread
        // pushes into its own ring to the card, K203 step 5, under a lock
        // only the control thread ever takes besides - when the card's
        // driver is listened to again.)
        loop {
            let own = self.cards.sends.get(self.own).map(|rings| rings.lock());
            let sent = match own {
                Some(mut rings) if rings.get(on).is_some_and(Option::is_some) => match rings.get_mut(on) {
                    Some(Some(ring)) => ring.send_hinted(frame, hint),
                    _ => Err(Error::InvalidArgument),
                },
                _ => match self.cards.lock().get_mut(on) {
                    Some(card) => card.send_hinted(frame, hint),
                    None => Err(Error::InvalidArgument),
                },
            };
            match sent {
                Ok(()) => {
                    *self.stuck = false;
                    return;
                }
                Err(Error::QueueFull) if !*self.stuck && taaj::ticks() < *deadline.get_or_insert_with(|| taaj::ticks() + CARD_WAIT) => taaj::yield_now(),
                Err(Error::QueueFull) => {
                    *self.stuck = true;
                    break;
                }
                Err(_) => break,
            }
        }
        *self.lost += 1;
    }
}

/// The cards (K57), shared by the service's threads (K203 step 3): the
/// control thread adds, replaces and asks them, and sends through them,
/// one frame at a time under the lock. Each shard's thread sends through
/// a ring of its own to each card (K203 step 5: `sends[shard][card]`),
/// which goes out on the card's queue pair of the shard's number - or,
/// from a driver that took none, through the card's `Nic` as the
/// control thread does.
struct Cards {
    cards: taaj::sync::Mutex<alloc::vec::Vec<Nic>>,
    sends: alloc::vec::Vec<taaj::sync::Mutex<alloc::vec::Vec<Option<SendRing>>>>,
}

impl Cards {
    fn new(cards: alloc::vec::Vec<Nic>) -> Cards {
        Cards { cards: taaj::sync::Mutex::new(cards), sends: (0..SHARDS).map(|_| taaj::sync::Mutex::new(alloc::vec::Vec::new())).collect() }
    }

    fn lock(&self) -> taaj::sync::MutexGuard<'_, alloc::vec::Vec<Nic>> {
        self.cards.lock()
    }

    /// Card `on`'s driver listened to again (or for the first time):
    /// `rings`, as many as it took, the shards' rings to it from now on,
    /// the first shard's first - and the shards past them send through
    /// the card's `Nic`.
    fn set_sends(&self, on: usize, rings: alloc::vec::Vec<SendRing>) {
        let mut rings = rings.into_iter();
        for shard in &self.sends {
            let mut shard = shard.lock();
            if shard.len() <= on {
                shard.resize_with(on + 1, || None);
            }
            shard[on] = rings.next();
        }
    }
}

/// A shard's thread's doorbell (K203 step 3): a channel its thread waits
/// on, rung - one message, until heard (`net::sync::Doorbell`) - when
/// something is put on its queue, or the control thread has an order for
/// it.
struct Bell {
    ring: Handle,
    heard: Handle,
    bell: net::sync::Doorbell,
}

impl Bell {
    fn new() -> Option<Bell> {
        let (ring, heard) = taaj::channel_create().ok()?;
        Some(Bell { ring, heard, bell: net::sync::Doorbell::new() })
    }

    fn ring(&self) {
        self.bell.ring(|| {
            let _ = taaj::send(self.ring, &[0], &[]);
        });
    }

    /// Heard, before the thread looks at its queue and orders: rung again
    /// by whoever puts something there after this.
    fn heard(&self) {
        let mut message = [0u8; 1];
        self.bell.heard(|| matches!(taaj::poll(&[self.heard]), Ok(Some(_))) && taaj::receive(self.heard, &mut message, &mut []).is_ok());
    }
}

/// What the control thread asks of a shard's thread (K203 step 3).
enum Order {
    /// A connection from `port` here (set aside: `Stack::reserve_port`)
    /// to `to_port` on `to`, for the program at the other end of
    /// `channel`, told on `reply` when it is made or why it is not.
    /// `rings`: asked for with TCP_CONNECT_RINGED (net-fast-4).
    Connect { port: u16, to: Ip, to_port: u16, reply: Handle, channel: Handle, rings: bool },
    /// Card `on`'s ring of frames received for this shard (K228,
    /// k228-rest-1) - its TCP segments that came in on the card's queue
    /// pair of the shard's number - from now on: the card was listened
    /// to (again), or has gone (None).
    Receives { on: usize, frames: Option<Frames> },
}

/// What the service's threads share besides the stack's own (K203 step 3).
struct Shared {
    cards: Cards,
    /// The ports listened on: the control thread's to add and drop; a
    /// shard's thread hands its connections to them.
    listeners: taaj::sync::Mutex<[Option<Listener>; LISTENERS]>,
    /// The hold, for the listeners kept again when how many connections
    /// their programs will take changes (under `listeners`' lock, so
    /// that what is kept is in the order it changed).
    hold: Option<Hold>,
    /// Each shard's thread's doorbell and orders.
    bells: alloc::vec::Vec<Bell>,
    orders: alloc::vec::Vec<taaj::sync::Mutex<VecDeque<Order>>>,
    /// Frames the driver had no room for, from each shard's thread.
    lost: alloc::vec::Vec<AtomicU64>,
    /// Frames dropped on purpose, in a hundred, each way (K35's test).
    loss: AtomicU8,
    /// Frames each card handed the shards' threads straight (K228), for
    /// INFO's count of an interface's frames in beside the control
    /// thread's own.
    frames_in: [AtomicU64; CARDS_MAX],
    /// A socket or listener is `unkept`: the control thread keeps it
    /// again (`keep_again`).
    unkept: core::sync::atomic::AtomicBool,
    /// The requests it died serving (K148): one record for every way a
    /// request comes in - the request channels (the control thread) and
    /// each shard's thread's connector (net-fast-4) - each request served
    /// under its lock (`servicefile::crashes::guarded`).
    crashes: taaj::sync::Mutex<Option<servicefile::crashes::Crashes<'static>>>,
}

impl Shared {
    /// Card `on` listened to: each shard's thread given its ring of
    /// frames received, the first `receives` to the first shard and so
    /// on - None for a shard past them (a driver that took fewer, or the
    /// card gone) - and woken to take it.
    fn hand_receives(&self, on: usize, receives: alloc::vec::Vec<Frames>) {
        let mut receives = receives.into_iter();
        for s in 0..SHARDS {
            self.orders[s].lock().push_back(Order::Receives { on, frames: receives.next() });
            self.bells[s].ring();
        }
    }
}

/// How many shards the connections are spread over, each served by a
/// thread of its own (K203 step 4): TAAJ_NET_SHARDS when built, 1 to
/// net::stack::SHARDS_MAX - 1 unless step 4's measured gate says more.
const SHARDS: usize = match option_env!("TAAJ_NET_SHARDS") {
    Some(shards) => match shards.as_bytes() {
        b"2" => 2,
        b"3" => 3,
        b"4" => 4,
        _ => 1,
    },
    None => 1,
};

/// A time server being asked (K156): who, who wants to know (None: the
/// service itself, for DHCP's server), when the question left by this
/// clock, how many times it has, and until when the answer is waited
/// for (ticks).
#[derive(Clone, Copy)]
struct TimeQuery {
    reply: Option<Handle>,
    server: Ipv4,
    port: u16,
    sent: u64,
    tries: u8,
    deadline: u64,
}

/// Where the question to a time server goes from: NTP's own port.
const NTP_FROM: u16 = ntp::PORT;

/// How often the time server that answered is asked again (ntp-slew-1):
/// a PC's clock drifts some seconds a day; asked each hour, it is a few
/// hundred ms off at most, which the kernel slews in.
const TIME_AGAIN: u64 = 3600 * abi::TICKS_PER_SECOND;
/// After a time server did not answer an ask of its own: tried again
/// after this, the gap doubling up to TIME_AGAIN.
const TIME_RETRY_FIRST: u64 = 60 * abi::TICKS_PER_SECOND;

/// The time server kept (ntp-slew-1): the last that answered - DHCP's,
/// or one `timesync` named - asked again when `next` comes.
#[derive(Clone, Copy)]
struct TimeKeep {
    server: Ipv4,
    port: u16,
    next: u64,
    /// The wait after a failed ask; TIME_RETRY_FIRST again after an answer.
    gap: u64,
}

struct Service {
    stack: Stack,
    /// The system with WRITE, to set the clock with (K156); None if init
    /// gave none.
    system: Option<Handle>,
    time: Option<TimeQuery>,
    /// The time server asked again each hour (ntp-slew-1).
    time_keep: Option<TimeKeep>,
    /// The name server DHCP named (K30, for K31's lookups); NONE if none.
    dns: Ipv4,
    /// Each interface's DHCP client (dhcp-renew-1), once a lease was
    /// taken on it: renewing it at T1, rebinding at T2, dropping it at
    /// its end and asking again, INIT-REBOOT when its link comes back.
    /// None for an interface whose address is the fixed one or no
    /// server's.
    dhcp: [Option<dhcp::Client>; CARDS_MAX],
    sockets: [Option<Socket>; SOCKETS],
    /// The Multicast DNS socket's channel (mdns-1, MDNS_BIND): port 5353
    /// on every interface, the groups taken while it is bound.
    mdns: Option<Handle>,
    /// What the threads share (K203 step 3): the cards, the listeners,
    /// the shards' doorbells. The connections' streams are their
    /// shard's thread's (`ShardThread`).
    shared: Arc<Shared>,
    pings: [Option<Waiting>; PINGS],
    /// The next ping's identifier: a new one each, so that an answer
    /// that comes late is not taken for the answer to another.
    identifier: u16,
    /// Where to look first for a free port: UDP's, and TCP's (the two
    /// have nothing to do with each other).
    next_port: u16,
    next_tcp_port: u16,
    /// The end programs are given copies of, of each shard's thread's
    /// connector (net-fast-4: TCP_CONNECTOR), and whose is given next.
    connectors: alloc::vec::Vec<Handle>,
    next_connector: usize,
    no_such_port: u64,
    not_taken: u64,
    /// Frames the driver had no room for.
    lost: u64,
    /// The driver has not taken a frame however long it was waited for.
    stuck: bool,
    /// Whether each card had a link at the last look (K32), and when to
    /// look again.
    link_up: [bool; CARDS_MAX],
    link_look: u64,
    /// What each card's INFO said it does itself (K58's OFFLOAD_ bits):
    /// its offloads told the stack again when its driver is replaced,
    /// as large segments go only through the rings (K228 step 2).
    offered: [u8; CARDS_MAX],
    /// Frames from each card (K209: `netinfo`'s frames in); the frames
    /// out are each Nic's own count.
    frames_in: [u64; CARDS_MAX],
    /// Frames dropped on purpose, in a hundred, each way (K35's test).
    loss: u8,
    /// Its dice.
    dice: u64,
    /// The stack's IPv6 groups as the cards were last told them (K36):
    /// `generation6` then. None: to be told.
    groups_told: Option<u32>,
    /// The IPv6 addresses and router said in the log so far.
    said6: alloc::vec::Vec<Ipv6>,
    /// Its registry, where "files.look" is found when first needed.
    registry: Handle,
    /// The interface of each card that comes and goes - the USB
    /// adapter (net-usb-1), the Wi-Fi station (k218-sim-1) - once it has
    /// had one, by HOTPLUG's order: its link is looked at through its
    /// INFO answers, not by `link`.
    hot_slots: [Option<usize>; HOTPLUGS],
    /// The closed channel the WireGuard tunnel's gone card was swapped
    /// for (wireguard-1): closed when its card comes back.
    wg_placeholder: Option<Handle>,
    /// `/etc/hosts`, read through "files.look" (hosts-1) for programs
    /// given the network and not the files: None until first asked.
    hosts: Option<taaj::net::HostsFile>,
    /// Asked to end (RESTART, K59's test): after this turn.
    ending: bool,
    /// When the sockets and listeners whose keeps failed are next kept
    /// again (`keep_again`).
    keep_again_at: u64,
    /// Each interface's address by hand or DHCP's, its name server, its
    /// last lease, and a trial's timer (settings-net-1: ADDRESS_SET).
    addressing: net::addressing::Table<Before, CARDS_MAX>,
    /// Interfaces whose address was made DHCP's again: DHCP to be asked,
    /// at the loop's next turn (where the cards' frames are).
    dhcp_due: [bool; CARDS_MAX],
    /// `/etc/firewall` (K305): read, or when to try again.
    wall: Wall,
    /// The ports a plain "net" program listens on or binds that the
    /// firewall's rules and policy keep closed, each said once.
    said_closed: alloc::collections::BTreeSet<(u8, u16)>,
    /// `/etc/network` (net-keep-1, docs/design/net-keep.md): where its
    /// reading stands, and what it said when last read.
    keep: net::kept::Reading,
    kept: net::kept::Kept,
    /// Interfaces whose way was taken back from the hold at this start
    /// (K59, `manual.N`): the file read late leaves them alone (the
    /// design's second review, R2a).
    from_hold: [bool; CARDS_MAX],
}

/// What an interface had before a trial of another address
/// (settings-net-1): put back by `put_back` if the trial is not kept.
#[derive(Clone, Copy)]
struct Before {
    /// Its address and prefix, and the router its lease named.
    config: Config,
    /// The router an admin set (`route default`), if one was.
    admin_gateway: Option<Ipv4>,
    /// The machine's name server (the first interface's).
    dns: Ipv4,
}

// The protocol's longest trial is the table's (settings-net-1).
const _: () = assert!(protocol::TRIAL_MAX_SECONDS == net::addressing::TRIAL_MAX_SECONDS && protocol::INTERFACES_MAX == CARDS_MAX);
// ADDRESSING's card: HOTPLUG's first is the USB adapter, its second the
// Wi-Fi station, its third the WireGuard tunnel (wireguard-1; mak-hand-1
// put it in ADDRESSING as CARD_TUNNEL, not as the Wi-Fi station).
const _: () = assert!(HOTPLUGS == 3 && WG == 2);
// The tunnel's card's MAC, as net::kept refuses to keep it (mak-hand-1):
// the card's own.
const _: () = {
    let (a, b) = (net::kept::TUNNEL, wireguard::card::OURS);
    let mut i = 0;
    while i < 6 {
        assert!(a[i] == b[i], "net::kept::TUNNEL must be wireguard::card::OURS");
        i += 1;
    }
};

/// ADDRESS_SET's and ADDRESS_CONFIRM's refusals, as statuses.
fn addressing_status(refused: net::addressing::Refused) -> u8 {
    match refused {
        net::addressing::Refused::NotAllowed => protocol::NOT_ALLOWED,
        net::addressing::Refused::Bad(_) => protocol::BAD_REQUEST,
        net::addressing::Refused::Busy => protocol::IN_USE,
        net::addressing::Refused::NoTrial => protocol::TIMED_OUT,
    }
}

// The firewall's bytes as the protocol says them (K305): `net::firewall`
// writes them, `abi::net` names their sizes.
const _: () = assert!(protocol::FIREWALL_RULE_SIZE == net::firewall::RULE_SIZE);
const _: () = assert!(protocol::FIREWALL_RULES_MAX == net::firewall::RULES_MAX);
const _: () = assert!(protocol::FIREWALL_FLOW_SIZE == net::firewall::FLOW_SIZE);
const _: () = assert!(protocol::FIREWALL_COUNTS == net::firewall::COUNTS);
// (The largest answer, FIREWALL_FLOWS', within a message.)
const _: () = assert!(5 + protocol::FIREWALL_FLOWS_AT_ONCE * protocol::FIREWALL_FLOW_SIZE <= abi::MESSAGE_MAX as usize);

/// Where the firewall's rules stand (K305; docs/design/firewall.md,
/// section 9).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Wall {
    /// `/etc/firewall` not read yet - the file service not there, or
    /// not answering: the built-in rules with `listeners closed` (review
    /// S9) are in force, and the file is looked for again at `next`.
    Waiting { next: u64 },
    /// Read, or found absent: never read again by this process. (The
    /// rules are changed only from here on: `wall_ready`.)
    Settled,
}

/// The firewall's rules file, and the last one the service took, kept by
/// netfilter as the fallback for a damaged one (review S8).
const WALL_FILE: &str = "/etc/firewall";
const WALL_GOOD: &str = "/etc/firewall.good";
/// How long the first read waits for the file service, at start (the
/// design's 3 s), and each read again after that - the loop waits on
/// it, so briefly - every WALL_AGAIN.
const WALL_FIRST_WAIT: u64 = 3 * abi::TICKS_PER_SECOND;
const WALL_WAIT: u64 = abi::TICKS_PER_SECOND / 10;
const WALL_AGAIN: u64 = 10 * abi::TICKS_PER_SECOND;
/// The longest rules file taken.
const WALL_LONGEST: usize = 64 * 1024;

/// What reading one of /etc's files came to (`etc_file`).
enum EtcFile {
    Text(alloc::vec::Vec<u8>),
    /// Longer than the longest taken.
    TooLong,
    Absent,
    /// There, and refused.
    Unreadable,
    /// The file service did not answer.
    Unreachable,
}

/// What reading `/etc/network` or its last good copy came to
/// (net-keep-1).
enum KeptFile {
    Read(net::kept::Kept),
    Absent,
    /// Its line and why.
    Damaged(usize, &'static str),
    Unreachable,
}

/// What reading one rules file came to.
enum WallFile {
    Read(net::firewall::Config),
    Absent,
    /// A line the firewall would not take: its number and why.
    Damaged(usize, &'static str),
    /// The file service did not answer.
    Unreachable,
}

/// Socket `socket` left in the hold (K59): under its port, whether it is
/// IPv6's, who bound it and how (K305: bit 0 through "net.admin" or
/// "net.ssh", bit 1 by number), and its channel. One whose channel could
/// not be copied is `unkept`, and kept again later (accept-keep-1).
fn keep_socket(shared: &Shared, socket: &mut Socket) {
    if let Some(hold) = shared.hold.as_ref() {
        let how = u8::from(socket.admin) | u8::from(socket.numbered) << 1;
        socket.unkept = !hold.keep_checked(&alloc::format!("udp.{}", socket.port), &[u8::from(socket.six), how], &[socket.channel]);
        if socket.unkept {
            shared.unkept.store(true, Ordering::Relaxed);
        }
    }
}

/// Listener `listener` left in the hold (K59): under its port, whether
/// it is IPv6's, how many connections its program will take, whether it
/// is ringed (net-fast-4) and whether it was made through "net.admin" or
/// "net.ssh" (K305), and its channel. Kept again whenever that number
/// changes - under the listeners' lock, so the keeps go in the order the
/// number changed. One whose channel could not be copied is `unkept`, and
/// kept again later (accept-keep-1); one init's queue had no room for is
/// owed by the hold, sent later in order, and before this service ends
/// (`settle_owed`).
fn keep_listener(shared: &Shared, listener: &mut Listener) {
    if let Some(hold) = shared.hold.as_ref() {
        let [a, b, c, d] = listener.wanted.to_le_bytes();
        // Seven bytes since the merge of net-fast-4 and firewall-1
        // (net-keep-1): IPv6's, the count wanted, ringed (net-fast-4's
        // sixth), made through "net.admin" or "net.ssh" (firewall-1's).
        let kept = [u8::from(listener.six), a, b, c, d, u8::from(listener.ringed), u8::from(listener.admin)];
        listener.unkept = !hold.keep_checked(&alloc::format!("listen.{}", listener.port), &kept, &[listener.channel]);
        if listener.unkept {
            shared.unkept.store(true, Ordering::Relaxed);
        }
    }
}

/// A lease's length, as the log says it: "for N s", or "for ever".
fn lasting(seconds: u32) -> alloc::string::String {
    if seconds == dhcp::INFINITE {
        alloc::string::String::from("for ever")
    } else {
        alloc::format!("for {seconds} s")
    }
}

/// What is left of `lease`, taken at `start`, at `now` (ms).
fn left(lease: &dhcp::Lease, start: u64, now: u64) -> alloc::string::String {
    match dhcp::Times::of(lease, start).expiry {
        u64::MAX => alloc::string::String::from("for ever"),
        expiry => alloc::format!("{} s left", expiry.saturating_sub(now) / 1000),
    }
}

fn forget(hold: Option<&Hold>, kind: &str, port: u16) {
    if let Some(hold) = hold {
        hold.forget(&alloc::format!("{kind}.{port}"));
    }
}

impl Service {
    /// Whether this frame is one dropped on purpose (K35's test).
    fn lose(&mut self) -> bool {
        if self.loss == 0 {
            return false;
        }
        self.dice ^= self.dice << 13;
        self.dice ^= self.dice >> 7;
        self.dice ^= self.dice << 17;
        self.dice % 100 < u64::from(self.loss)
    }
}

/// How often the card's link is looked at (K32): a second.
const LINK_LOOK: u64 = 100;
/// Cards at most (K57): "nic", "nic.2", a USB adapter (net-usb-1) and
/// a Wi-Fi station (k218-sim-1) - net::stack's INTERFACES_MAX.
const CARDS_MAX: usize = 4;

// The stack's longest segment for a card and the driver's agree (K228).
const _: () = assert!(net::stack::SEGMENTED_LARGE == abi::nic::SEGMENTED_LARGE && net::stack::SEGMENTED_MAX == abi::nic::SEGMENTED_MAX);

/// What the stack may leave to a card (K58) whose INFO said `offered`:
/// the checksums, segments to cut up, and those of up to 64 KiB only if
/// its frames go through the rings (K228 step 2, `Nic::takes_large`).
fn offloads_of(card: &Nic, offered: u8) -> Offloads {
    let checksum = offered & abi::nic::OFFLOAD_CHECKSUM != 0;
    let segment = checksum && offered & abi::nic::OFFLOAD_SEGMENT != 0;
    Offloads { checksum, segment, large: segment && card.takes_large(offered) }
}
/// The second card's frames, on the port (K57).
const KEY_FRAMES_2: u64 = 3;
/// The third's (net-usb-1).
const KEY_FRAMES_3: u64 = 4;
/// The fourth's (k218-sim-1).
const KEY_FRAMES_4: u64 = 7;
/// Each card's frames' key, by its interface.
const KEY_FRAMES_OF: [u64; CARDS_MAX] = [KEY_FRAMES, KEY_FRAMES_2, KEY_FRAMES_3, KEY_FRAMES_4];
/// The answer to the INFO the USB adapter's driver was asked (net-usb-1),
/// and the Wi-Fi station's (k218-sim-1).
const KEY_USB_INFO: u64 = 5;
const KEY_WLAN_INFO: u64 = 8;
/// And the WireGuard tunnel's (wireguard-1). (11, not wireguard-1's 10:
/// net-fast-4 gave 10 to KEY_CONNECTS. The two were on different ports -
/// the control thread's and each shard's own - so they never met, but
/// that held only while no one moved a wait; mak-hand-1 gave the tunnel
/// a number of its own. Nothing outside this file names it.)
const KEY_WG_INFO: u64 = 11;

// Every fixed key of the control thread's port differs (mdns-1's bug 4:
// KEY_MDNS was given 7, the fourth card's frames' key, and only the
// match on 8 drew a warning). A new key of that port is added to this
// list. KEY_BELL and KEY_CONNECTS are a shard's port's, listed so that
// no control key takes theirs: every fixed key of either port is one of
// its own (mak-hand-1, which added KEY_WG_INFO and KEY_CONNECTS here).
const _: () = {
    let keys = [KEY_FRAMES, KEY_REQUESTS, KEY_ADMIN, KEY_FRAMES_2, KEY_FRAMES_3, KEY_USB_INFO, KEY_SSH, KEY_FRAMES_4, KEY_WLAN_INFO, KEY_BELL, KEY_CONNECTS, KEY_MDNS, KEY_MDNS_SOCKET, KEY_WG_INFO];
    let mut i = 0;
    while i < keys.len() {
        let mut j = i + 1;
        while j < keys.len() {
            assert!(keys[i] != keys[j], "two of net's port keys are the same");
            j += 1;
        }
        assert!(keys[i] < KEY_SOCKET, "a fixed key in the slots' ranges");
        i += 1;
    }
};

/// The cards that come and go: their names, what the log calls them,
/// and the key their INFO's answer comes with. The USB adapter first
/// (net-usb-1); the Wi-Fi station (k218-sim-1) is one too - its card is
/// there from the start, its link up only while it has joined a
/// network, and DHCP asked when it comes up, as for an adapter plugged
/// in.
/// The WireGuard tunnel (wireguard-1) is the third: its card there while
/// the wireguard service runs, its link up while a tunnel is. Unlike the
/// others, its interface is never the first (a tunnel needs a network to
/// run over), and it is kept when the card goes (`hot_changed`).
const HOTPLUG: [(&str, &str, u64); HOTPLUGS] = [("nic.usb", "USB adapter", KEY_USB_INFO), ("nic.wlan", "Wi-Fi station", KEY_WLAN_INFO), ("nic.wg", "WireGuard tunnel", KEY_WG_INFO)];
const HOTPLUGS: usize = 3;
/// The WireGuard tunnel's place in HOTPLUG.
const WG: usize = 2;

/// A card that comes and goes: its driver found and asked without
/// holding up the loop - "nic.usb" answers INFO only once an adapter is
/// plugged in - and what that changes, as `net::hotplug` decides.
struct Hotplug {
    /// Its place in HOTPLUG.
    which: usize,
    /// The driver's requests, once found.
    driver: Option<Handle>,
    /// An INFO asked and not answered yet: the channel its answer comes
    /// on, waited on with the rest (KEY_USB_INFO).
    asked: Option<Handle>,
    /// When to look for the driver, or ask it, again (a tick).
    next: u64,
    plug: hotplug::Plug,
}

impl Hotplug {
    /// At its time: the driver looked for, if it has not been found, and
    /// asked INFO, if nothing is asked - one question at a time, so that
    /// a driver that reads none yet is not sent more.
    fn turn(&mut self, registry: Handle, now: u64) {
        if now < self.next || self.asked.is_some() {
            return;
        }
        self.next = now + self.plug.ask_every() / MS_PER_TICK;
        if self.driver.is_none() {
            self.driver = Services::new(registry).lookup(HOTPLUG[self.which].0).ok();
        }
        if let Some(driver) = self.driver {
            match Nic::new(driver).ask_info() {
                Ok(answer) => self.asked = Some(answer),
                // Not there any more: looked for again.
                Err(_) => self.driver = None,
            }
        }
    }
}

fn answer(reply: Handle, message: &[u8]) {
    let _ = taaj::send(reply, message, &[]);
    let _ = taaj::close(reply);
}

impl Service {
    /// What `/etc/hosts` gives `name`, the file read through "files.look"
    /// - read-only, and patient for a second at most, so that a slow file
    /// service holds this one up no longer than that. Nothing if there is
    /// no file service yet: it is looked for again next time.
    fn hosts_lookup(&mut self, name: &str) -> alloc::vec::Vec<Ip> {
        self.hosts_file().map(|hosts| hosts.lookup(name)).unwrap_or_default()
    }

    /// The file, kept; found through "files.look" the first time there
    /// is a file service to find.
    fn hosts_file(&mut self) -> Option<&mut taaj::net::HostsFile> {
        if self.hosts.is_none() {
            if let Ok(files) = Services::new(self.registry).lookup("files.look") {
                self.hosts = Some(taaj::net::HostsFile::new(Some(taaj::files::Files::with_patience(files, abi::TICKS_PER_SECOND))));
            }
        }
        self.hosts.as_mut()
    }

    fn info(&self) -> Info {
        let config = self.stack.config();
        let counted = self.stack.counters();
        let mut counters = [0u64; protocol::COUNTERS];
        counters[protocol::FRAMES_IN] = counted.frames_in;
        counters[protocol::FRAMES_OUT] = counted.frames_out;
        counters[protocol::ARP_ANSWERED] = counted.arp_answered;
        counters[protocol::ECHOES_ANSWERED] = counted.echoes_answered;
        counters[protocol::DATAGRAMS_IN] = counted.datagrams_in;
        counters[protocol::BAD] = counted.bad;
        counters[protocol::NOT_FOR_US] = counted.not_for_us;
        counters[protocol::UNSUPPORTED] = counted.unsupported;
        // (And the frames the driver had no room for from the shards'
        // threads: K203 step 3.)
        let lost: u64 = self.shared.lost.iter().map(|lost| lost.load(Ordering::Relaxed)).sum();
        counters[protocol::UNDELIVERED] = counted.undelivered + self.lost + lost;
        counters[protocol::NO_SUCH_PORT] = self.no_such_port;
        counters[protocol::NOT_TAKEN] = self.not_taken;
        counters[protocol::SEGMENTS_IN] = counted.segments_in;
        counters[protocol::SEGMENTS_AGAIN] = counted.segments_again;
        counters[protocol::SEGMENTS_REFUSED] = counted.refused;
        counters[protocol::REASSEMBLED] = counted.reassembled;
        counters[protocol::PIECES_DROPPED] = counted.pieces_dropped;
        counters[protocol::ICMP_ERRORS] = counted.icmp_errors;
        counters[protocol::FILTERED] = counted.filtered;
        Info { mac: config.mac, address: config.address.0, prefix: config.prefix, gateway: config.gateway.0, counters, dns: self.dns.0 }
    }

    /// IPv6's side of `info` (K36): the first card's router, the name
    /// server a router named, and every card's addresses.
    fn info6(&self) -> protocol::Info6 {
        let mut info = protocol::Info6 { router: self.stack.router6(0).unwrap_or_default().0, dns: self.stack.dns6().unwrap_or_default().0, ..protocol::Info6::default() };
        for on in 0..self.stack.interfaces().len() {
            for address in self.stack.addresses6(on) {
                if info.count == protocol::INFO6_ADDRESSES_MAX {
                    return info;
                }
                let state = match address.state {
                    State6::Tentative { .. } => protocol::ADDRESS_TENTATIVE,
                    State6::Preferred => protocol::ADDRESS_PREFERRED,
                    State6::Duplicate => protocol::ADDRESS_DUPLICATE,
                };
                info.addresses[info.count] = (address.address.0, address.prefix, state);
                info.count += 1;
            }
        }
        info
    }

    /// The cards told the IPv6 groups the stack wants frames for, when
    /// they have changed (K36); and each address said in the log once
    /// it is this machine's, or someone else's.
    fn sync6(&mut self, card: &Cards) {
        let generation = self.stack.generation6();
        if self.groups_told != Some(generation) {
            self.groups_told = Some(generation);
            for (on, nic) in card.lock().iter_mut().enumerate() {
                // IPv6's, and the mDNS group's over IPv4 while it is taken
                // (mdns-1): `set_mdns` moves the generation on too.
                let mut groups = self.stack.groups6(on);
                groups.extend(self.stack.groups4(on));
                if nic.groups(&groups).is_err() {
                    println!("[net] the card's driver takes no groups: IPv6 cannot find its neighbours, nor Multicast DNS its group");
                }
            }
        }
        for on in 0..self.stack.interfaces().len() {
            for address in self.stack.addresses6(on) {
                if self.said6.contains(&address.address) {
                    continue;
                }
                match address.state {
                    State6::Preferred if address.address.is_link_local() => println!("[net] IPv6: {} on the wire", address.address),
                    State6::Preferred => println!("[net] IPv6: this machine is {}/{}, from a router's prefix", address.address, address.prefix),
                    State6::Duplicate => println!("[net] IPv6: {} is someone else's on the wire: not used", address.address),
                    State6::Tentative { .. } => continue,
                }
                self.said6.push(address.address);
            }
        }
        if let Some(router) = self.stack.router6(0).filter(|router| !self.said6.contains(router)) {
            println!("[net] IPv6: the router is {router}{}", self.stack.dns6().map_or(alloc::string::String::new(), |dns| alloc::format!("; the name server is {dns}")));
            self.said6.push(router);
        }
    }

    /// The sockets and listeners whose keeps failed (`unkept`) kept
    /// again, every KEEP_AGAIN_EVERY ticks while any is (accept-keep-1).
    /// Before, the failure was said and forgotten: the hold's record of a
    /// listener stayed behind its count until the count changed again,
    /// and a restart meanwhile handed its program fewer connections than
    /// it waited for; a socket's was not kept at all.
    fn keep_again(&mut self, now: u64) {
        if now < self.keep_again_at || !self.shared.unkept.swap(false, Ordering::Relaxed) {
            return;
        }
        self.keep_again_at = now + KEEP_AGAIN_EVERY;
        for socket in self.sockets.iter_mut().flatten().filter(|socket| socket.unkept) {
            keep_socket(&self.shared, socket);
        }
        for listener in self.shared.listeners.lock().iter_mut().flatten().filter(|listener| listener.unkept) {
            keep_listener(&self.shared, listener);
        }
    }

    /// When `keep_again` is next due, if a keep failed.
    fn keep_again_due(&self) -> u64 {
        if self.shared.unkept.load(Ordering::Relaxed) {
            self.keep_again_at
        } else {
            u64::MAX
        }
    }

    /// The firewall on (K305), before the first frame is taken: the
    /// built-in rules with `listeners closed` until `/etc/firewall` is
    /// read (review S9), then what it says.
    fn wall_start(&mut self, now: u64) {
        let mut waiting = net::firewall::Config::default_config();
        waiting.policy.listeners = net::firewall::Listeners::Closed;
        let _ = self.stack.set_firewall(waiting);
        self.wall = Wall::Waiting { next: now };
        self.wall_read(WALL_FIRST_WAIT, now);
    }

    /// `/etc/firewall` read, if it is time, waiting at most `patience`
    /// for the file service.
    fn wall_read(&mut self, patience: u64, now: u64) {
        let Wall::Waiting { next } = self.wall else { return };
        if now < next {
            return;
        }
        let first = self.wall_file(WALL_FILE, patience);
        let (config, said) = match first {
            WallFile::Unreachable => {
                if patience == WALL_FIRST_WAIT {
                    println!("[net] firewall: the file service is not answering: the built-in rules, no listeners reachable from outside, until {WALL_FILE} is read");
                }
                self.wall = Wall::Waiting { next: now + WALL_AGAIN };
                return;
            }
            WallFile::Read(config) => (config, alloc::format!("the rules of {WALL_FILE}")),
            WallFile::Absent => (net::firewall::Config::default_config(), alloc::string::String::from("the built-in rules (no rules file)")),
            // Damaged: the last good one netfilter kept, or closed (S8).
            WallFile::Damaged(line, why) => {
                println!("[net] firewall: {WALL_FILE}, line {line}: {why}");
                match self.wall_file(WALL_GOOD, patience) {
                    WallFile::Read(config) => (config, alloc::format!("the last good rules, {WALL_GOOD}")),
                    _ => (net::firewall::Config::closed(), alloc::string::String::from("nothing let in but answers (fail closed)")),
                }
            }
        };
        let rules = config.rules.len();
        match self.stack.set_firewall(config) {
            Ok(()) => println!("[net] firewall: {said}, {rules} rule{}", if rules == 1 { "" } else { "s" }),
            Err(why) => {
                println!("[net] firewall: {why}: fail closed");
                let _ = self.stack.set_firewall(net::firewall::Config::closed());
            }
        }
        self.wall = Wall::Settled;
        self.said_closed.clear();
    }

    /// Whether `/etc/firewall` had been read (or found absent) before
    /// this request (K305); if not, it is tried once more now, briefly.
    /// A change asked while it was waited for was made from the rules a
    /// FirewallGet gave before it was read - the built-in ones - and
    /// netfilter would then write those over the administrator's file
    /// (the second and third code reviews): refused, TIMED_OUT, nothing
    /// changed and nothing written, even when this very try reads the
    /// file - the client reads the rules again and asks again. The Gets
    /// try first too, so that what they answer is the file's.
    fn wall_ready(&mut self) -> bool {
        if let Wall::Waiting { .. } = self.wall {
            self.wall = Wall::Waiting { next: 0 };
            self.wall_read(WALL_WAIT, taaj::ticks());
            return false;
        }
        true
    }

    /// One of /etc's files the service reads (`/etc/firewall`,
    /// `/etc/network`: firewall-1's reading, shared since net-keep-1),
    /// through "files.look", waiting at most `patience` for the file
    /// service; at most `longest` bytes kept.
    fn etc_file(&self, name: &str, patience: u64, longest: usize) -> EtcFile {
        let Ok(files) = Services::new(self.registry).lookup("files.look") else { return EtcFile::Unreachable };
        let mut text = alloc::vec::Vec::new();
        let mut too_long = false;
        let read = taaj::files::Files::with_patience(files, patience).read(name, |piece| {
            // (More than the longest file taken is not kept - and the
            // file is damaged, not read up to a line cut in the middle,
            // `port 2` of `port 22`: firewall-1's second code review.)
            if text.len() + piece.len() <= longest {
                text.extend_from_slice(piece);
            } else {
                too_long = true;
            }
        });
        let _ = taaj::close(files);
        match read {
            Ok(_) if too_long => EtcFile::TooLong,
            Ok(_) => EtcFile::Text(text),
            Err(taaj::files::FileError::Refused(taaj::files::Status::NotFound)) => EtcFile::Absent,
            Err(taaj::files::FileError::Refused(_)) => EtcFile::Unreadable,
            Err(taaj::files::FileError::Unreachable(_)) => EtcFile::Unreachable,
        }
    }

    /// One rules file read and parsed.
    fn wall_file(&self, name: &str, patience: u64) -> WallFile {
        match self.etc_file(name, patience, WALL_LONGEST) {
            EtcFile::TooLong => WallFile::Damaged(1, "longer than 64 KiB"),
            EtcFile::Text(text) => match core::str::from_utf8(&text).map_err(|_| (1, "not text")).and_then(net::firewall::text::parse_file) {
                Ok(config) => WallFile::Read(config),
                Err((line, why)) => WallFile::Damaged(line, why),
            },
            EtcFile::Absent => WallFile::Absent,
            EtcFile::Unreadable => WallFile::Damaged(0, "it cannot be read"),
            EtcFile::Unreachable => WallFile::Unreachable,
        }
    }

    /// A port opened by a plain "net" program (K305 review B3) that the
    /// firewall keeps closed from outside: said once, with the words
    /// that open it. A program through "net.admin" or "net.ssh" is let
    /// in by the listener policy, and a rule that lets the port in says
    /// nothing either.
    fn said_plain(&mut self, protocol: u8, port: u16, admin: bool) {
        use net::firewall::{Action, Direction, Listeners, Net};
        let Some((config, _)) = self.stack.firewall() else { return };
        let open = match config.policy.listeners {
            Listeners::All => true,
            Listeners::Admin => admin,
            Listeners::Closed => false,
        };
        let ruled = config.rules.iter().any(|rule| {
            rule.direction == Direction::In
                && rule.action == Action::Accept
                && (rule.protocol == 0 || rule.protocol == protocol)
                && rule.from == Net::Any
                && rule.port.is_none_or(|(low, high)| (low..=high).contains(&port))
        });
        if open || ruled || !self.said_closed.insert((protocol, port)) {
            return;
        }
        let name = if protocol == net::firewall::TCP { "tcp" } else { "udp" };
        println!("[net] firewall: {name} port {port} is opened through \"net\": nothing from outside reaches it until `netfilter in accept {name} port {port}`");
    }

    /// The firewall's log lines waiting, printed (K305: at most its
    /// limit's, the rest counted).
    fn wall_log(&self) {
        for line in self.stack.take_firewall_log() {
            println!("[net] firewall: {line}");
        }
    }

    /// `/etc/network` or its last good copy read and parsed (net-keep-1).
    fn kept_file(&self, name: &str, patience: u64) -> KeptFile {
        match self.etc_file(name, patience, net::kept::FILE_MOST) {
            EtcFile::TooLong => KeptFile::Damaged(1, "longer than 8 KiB"),
            EtcFile::Text(text) => match core::str::from_utf8(&text).map_err(|_| (1, "not text")).and_then(net::kept::parse) {
                Ok(kept) => KeptFile::Read(kept),
                Err((line, why)) => KeptFile::Damaged(line, why),
            },
            EtcFile::Absent => KeptFile::Absent,
            EtcFile::Unreadable => KeptFile::Damaged(0, "it cannot be read"),
            EtcFile::Unreachable => KeptFile::Unreachable,
        }
    }

    /// What is kept, as the file says it now: `/etc/network`; damaged,
    /// its last good copy (said, with the line); that not reading either,
    /// nothing - every card DHCP's, never no network (the design's
    /// "Damage"). None: the file service did not answer.
    fn kept_load(&self, patience: u64) -> Option<(net::kept::Kept, alloc::string::String)> {
        use net::kept::{FILE, FILE_GOOD};
        match self.kept_file(FILE, patience) {
            KeptFile::Unreachable => None,
            KeptFile::Read(kept) => Some((kept, alloc::string::String::from(FILE))),
            KeptFile::Absent => Some((net::kept::Kept::default(), alloc::format!("no {FILE}"))),
            KeptFile::Damaged(line, why) => {
                let good = self.kept_file(FILE_GOOD, patience);
                // The file service stopped answering between the two: not
                // read - tried again, as a file never answered (the first
                // code review's first should-fix); the damage said then,
                // once (its second review).
                if let KeptFile::Unreachable = good {
                    return None;
                }
                println!("[net] {FILE}, line {line}: {why}: damaged");
                Some(match good {
                    KeptFile::Read(kept) => (kept, alloc::format!("the last good copy, {FILE_GOOD}")),
                    _ => (net::kept::Kept::default(), alloc::format!("nothing: {FILE_GOOD} does not read either, so every card is DHCP's")),
                })
            }
        }
    }

    /// The file tried, if it is due (`Reading`), waiting at most
    /// `patience`: whether it was read just now.
    fn kept_try(&mut self, patience: u64, now: u64) -> bool {
        let ms = now * MS_PER_TICK;
        match self.keep.due(ms) {
            net::kept::Due::Nothing => false,
            net::kept::Due::GiveUp => {
                println!("[net] {} not read in {} minutes: nothing kept is applied until the network service starts again", net::kept::FILE, net::kept::GIVE_UP / 60_000);
                false
            }
            net::kept::Due::Try => match self.kept_load(patience) {
                None => {
                    self.keep.tried(false, ms);
                    false
                }
                Some((kept, said)) => {
                    self.keep.tried(true, ms);
                    let cards = kept.entries.len();
                    println!("[net] kept interfaces: {said}, {cards} card{}", if cards == 1 { "" } else { "s" });
                    self.kept = kept;
                    true
                }
            },
        }
    }

    /// At start: `/etc/network` read, waiting up to 3 s for the file
    /// service - or only briefly when the firewall's read has just found
    /// it not answering (the design's first review, S7: one start does
    /// not wait twice).
    fn kept_start(&mut self, now: u64) {
        self.keep = net::kept::Reading::start(now * MS_PER_TICK);
        let patience = if matches!(self.wall, Wall::Waiting { .. }) { WALL_WAIT } else { WALL_FIRST_WAIT };
        if !self.kept_try(patience, now) {
            println!("[net] {}: the file service is not answering: DHCP for every card until it is read; address and route changes wait for it", net::kept::FILE);
        }
    }

    /// Whether `/etc/network` had been read (or given up on) before this
    /// request: an address or route change made before it would be
    /// overwritten by the late read (the design's first review, S4), so
    /// it is refused - TIMED_OUT - and the file tried once more, briefly
    /// (as `wall_ready`). Asked only on "net.admin", after the right:
    /// the try waits.
    fn kept_ready(&mut self) -> bool {
        if self.keep.ready() {
            return true;
        }
        let now = taaj::ticks();
        self.keep.now(now * MS_PER_TICK);
        if self.kept_try(WALL_WAIT, now) {
            self.kept_late();
        }
        // Read by this very try (and applied), or given up on: the change
        // is taken - nothing the file says can come over it now.
        self.keep.ready()
    }

    /// The file read late (the file service answered after the start):
    /// each interface still DHCP's, not taken from the hold, with a line
    /// - set by hand now, over its lease.
    fn kept_late(&mut self) {
        for on in 0..self.stack.interfaces().len() {
            let mac = self.stack.interfaces()[on].mac;
            // (An empty hot slot's interface has no card.)
            if mac == [0; 6] || self.addressing.describe(on, 0).trial_left > 0 {
                continue;
            }
            if self.from_hold.get(on).copied().unwrap_or(false) {
                // Taken back from the hold by hand while the file was
                // unread: its kept routes, which the start could not add
                // (the code review's third should-fix).
                if self.addressing.manual(on) {
                    let routes = self.kept_routes_for(on, mac);
                    if !routes.is_empty() {
                        let set = self.add_kept_routes(on, &routes);
                        println!("[net] interface {on}: {set} kept route{}, {} read late", if set == 1 { "" } else { "s" }, net::kept::FILE);
                    }
                }
            } else if !self.addressing.manual(on) {
                self.apply_kept(on);
            }
        }
    }

    /// The routes card `mac`'s line keeps, for interface `on` as it is now
    /// set by hand: if the line is usable and names the same network
    /// (address and prefix - a router or name server changed since,
    /// `route default`, leaves the routes as good: the code review's
    /// second should-fix).
    fn kept_routes_for(&self, on: usize, mac: [u8; 6]) -> alloc::vec::Vec<net::kept::Route> {
        let Some(&config) = self.stack.interfaces().get(on) else { return alloc::vec::Vec::new() };
        match net::kept::usable_entry(&self.kept, mac) {
            Some(Ok(entry)) if entry.manual.address == config.address && entry.manual.prefix == config.prefix => entry.routes.clone(),
            _ => alloc::vec::Vec::new(),
        }
    }

    /// Whether interface `on` is the Wi-Fi station's (HOTPLUG's second).
    fn wifi(&self, on: usize) -> bool {
        self.hot_slots[1] == Some(on)
    }

    /// Interface `on` set by hand for good (net-keep-1: from the file or
    /// the hold): as AddressSet with no trial. False if the table
    /// refused it (never for a setting `Manual::check` took).
    fn set_for_good(&mut self, on: usize, manual: net::addressing::Manual) -> bool {
        let interfaces = self.stack.interfaces().len();
        let before = self.before(on);
        if self.addressing.set(true, on, interfaces, net::addressing::Wanted::Manual(manual), 0, taaj::ticks() * MS_PER_TICK, before).is_err() {
            return false;
        }
        self.set_by_hand(on, manual);
        // A lease the last process kept for it is not gone on with.
        self.forget_lease(on);
        self.hold_way(on);
        true
    }

    /// Interface `on`'s card's line in `/etc/network`, if it has a usable
    /// one, applied: set by hand, its routes set (the admin's), said.
    /// Whether it was. A line that is not a setting a machine can have is
    /// said and skipped - the card gets DHCP; so is the Wi-Fi station's
    /// (the design's first review, S1: one address for every network it
    /// joins).
    fn apply_kept(&mut self, on: usize) -> bool {
        let Some(&config) = self.stack.interfaces().get(on) else { return false };
        let mac = config.mac;
        let card = net::kept::mac_text(&mac);
        let entry = match net::kept::usable_entry(&self.kept, mac) {
            None => return false,
            Some(_) if self.wifi(on) => {
                println!("[net] interface {on} ({card}): its line in {} is skipped: the Wi-Fi station's address is not kept (one for every network it joins); DHCP for it", net::kept::FILE);
                return false;
            }
            Some(Err(why)) => {
                println!("[net] interface {on} ({card}): its line in {} is skipped: {}; DHCP for it", net::kept::FILE, why.describe());
                return false;
            }
            Some(Ok(entry)) => entry.clone(),
        };
        if !self.set_for_good(on, entry.manual) {
            return false;
        }
        let routes = self.add_kept_routes(on, &entry.routes);
        let manual = entry.manual;
        println!(
            "[net] interface {on} ({card}): by hand from {}: {}/{}, router {}, name server {}, {routes} route{}",
            net::kept::FILE,
            manual.address,
            manual.prefix,
            manual.router,
            manual.name_server,
            if routes == 1 { "" } else { "s" }
        );
        true
    }

    /// A kept line's routes set out of interface `on`: how many were. One
    /// the stack refuses (no room) is said and left out - the address
    /// stands, as it is what reaches the network.
    fn add_kept_routes(&mut self, on: usize, routes: &[net::kept::Route]) -> usize {
        let mut set = 0;
        for route in routes {
            match self.stack.add_route(net::stack::RouteRule { network: route.network, prefix: route.prefix, via: route.via, interface: on }) {
                Ok(()) => set += 1,
                Err(why) => println!("[net] interface {on}: the kept route to {}/{} is left out: {why:?}", route.network, route.prefix),
            }
        }
        set
    }

    /// Interface `on`'s way for good, left in the hold for a restart
    /// (K59: `manual.N`, the design's first review, S3): by hand with its
    /// setting, or DHCP's. Not for a card that comes and goes - found
    /// again after a restart, the file applies (as `keep_lease`).
    fn hold_way(&self, on: usize) {
        let Some(hold) = self.shared.hold.as_ref() else { return };
        if self.hot_slots.contains(&Some(on)) {
            return;
        }
        let Some(&config) = self.stack.interfaces().get(on) else { return };
        let held = if self.addressing.manual(on) {
            net::kept::Held::Manual(net::addressing::Manual { address: config.address, prefix: config.prefix, router: config.gateway, name_server: self.addressing.name_server(on) })
        } else {
            net::kept::Held::Dhcp
        };
        hold.keep(&alloc::format!("manual.{on}"), &net::kept::hold_bytes(config.mac, &held), &[]);
    }

    /// The way the last process left for interface `on` (K59), if it was
    /// card `mac`'s; another card's, or one that does not read, is let go.
    fn held_way(&self, on: usize, mac: [u8; 6]) -> Option<net::kept::Held> {
        let hold = self.shared.hold.as_ref()?;
        let name = alloc::format!("manual.{on}");
        let (bytes, handles) = hold.take(&name)?;
        for handle in handles {
            let _ = taaj::close(handle);
        }
        match net::kept::from_hold(&bytes) {
            Some((card, held)) if card == mac => Some(held),
            _ => {
                hold.forget(&name);
                None
            }
        }
    }

    /// How a fixed card found at start gets its address (net-keep-1):
    /// as the last process had it, if it left its way in the hold (the
    /// same card); else its line in `/etc/network`. True: set by hand -
    /// DHCP is not asked. (A restart is meant to be invisible: the live
    /// way comes back whatever the file says - by hand, or DHCP's over a
    /// kept line: the design's second review, R2b.)
    fn start_way(&mut self, on: usize, mac: [u8; 6]) -> bool {
        let card = net::kept::mac_text(&mac);
        match self.held_way(on, mac) {
            Some(net::kept::Held::Manual(manual)) => {
                self.from_hold[on] = true;
                if !self.set_for_good(on, manual) {
                    return false;
                }
                // Its kept routes too, if the file keeps the same network
                // for it (the routes set live are not in the hold, K209).
                let routes = self.kept_routes_for(on, mac);
                let routes = self.add_kept_routes(on, &routes);
                println!("[net] interface {on} ({card}): by hand as before the restart: {}/{}, router {}, name server {}, {routes} kept route{}", manual.address, manual.prefix, manual.router, manual.name_server, if routes == 1 { "" } else { "s" });
                true
            }
            Some(net::kept::Held::Dhcp) => {
                self.from_hold[on] = true;
                if self.kept.find(mac).is_some() {
                    println!("[net] interface {on} ({card}): DHCP's as before the restart, its line in {} not applied", net::kept::FILE);
                }
                false
            }
            None => self.apply_kept(on),
        }
    }

    /// The mDNS socket closed (its program gone): the groups let go.
    fn close_mdns(&mut self) {
        if let Some(channel) = self.mdns.take() {
            let _ = taaj::close(channel);
            self.stack.set_mdns(false);
            println!("[net] Multicast DNS: the groups let go");
        }
    }

    fn close_socket(&mut self, n: usize) {
        if let Some(socket) = self.sockets[n].take() {
            forget(self.shared.hold.as_ref(), "udp", socket.port);
            if socket.numbered {
                self.stack.set_opened(net::firewall::UDP, socket.port, socket.admin, false);
            }
            let _ = taaj::close(socket.channel);
        }
    }

    /// What the last process left in the hold (K59), taken back: each
    /// socket and listener served again under its port - and kept anew,
    /// for the next. One that cannot be (its port taken meanwhile, no
    /// room, what was kept not understood) is let go: its program finds
    /// its channel closed.
    fn take_back(&mut self) {
        let shared = Arc::clone(&self.shared);
        let Some(hold) = shared.hold.as_ref() else { return };
        let (mut sockets, mut listeners, mut lost) = (0, 0, 0);
        // A copy: what is kept stays kept, as it is, for the next. Taken,
        // forgotten and kept again, it was 24 keeps at once while init
        // started this service; init's queue filled, the keeps were
        // refused, and the sockets were gone after the next crash
        // (e1000-64-tcp-test, the full test of 2026-12-16). Only what is
        // not served again is forgotten, below.
        let taken = |name: &str| hold.take(name);
        let mut held = alloc::vec::Vec::new();
        for name in hold.list("udp.") {
            held.extend(taken(&name).map(|kept| (true, name, kept)));
        }
        for name in hold.list("listen.") {
            held.extend(taken(&name).map(|kept| (false, name, kept)));
        }
        for (udp, name, (data, handles)) in held {
            let port = name.split_once('.').and_then(|(_, port)| port.parse::<u16>().ok()).filter(|&port| port != 0);
            let back = match (port, &data[..], &handles[..]) {
                // (A record without who bound it is a service's from
                // before K305: as if through "net", by number - or
                // "net.admin", below 1024.)
                (Some(port), &[six @ (0 | 1), ref how @ ..], &[channel]) if udp && how.len() <= 1 => {
                    let free = !self.sockets.iter().flatten().any(|socket| socket.port == port);
                    // (Below 1024 only through "net.admin" - K56.)
                    let how = how.first().copied().unwrap_or(if port < 1024 { 3 } else { 2 });
                    match self.sockets.iter().position(Option::is_none).filter(|_| free) {
                        Some(slot) => {
                            let socket = Socket { port, channel, six: six == 1, admin: how & 1 != 0, numbered: how & 2 != 0, unkept: false };
                            if socket.numbered {
                                self.stack.set_opened(net::firewall::UDP, port, socket.admin, true);
                            }
                            self.sockets[slot] = Some(socket);
                            sockets += 1;
                            true
                        }
                        None => false,
                    }
                }
                // Five bytes: a record from before net-fast-4; six: net-fast-4's
                // (ringed, merged before firewall-1); seven: ringed and who
                // made it (net-keep-1's merge of the two).
                (Some(port), &[six @ (0 | 1), a, b, c, d, ref more @ ..], &[channel]) if !udp && more.len() <= 2 && more.iter().all(|&flag| flag <= 1) => {
                    let mut kept = self.shared.listeners.lock();
                    let slot = kept.iter().position(Option::is_none);
                    match slot.filter(|_| self.stack.tcp_port_free(port) && self.stack.tcp_listen(port)) {
                        Some(slot) => {
                            // A record from before K305: a port below 1024
                            // was listened on through "net.admin" or, 22,
                            // "net.ssh" - reachable as before the restart.
                            let ringed = more.first() == Some(&1);
                            let admin = more.get(1).map_or(port < 1024, |&admin| admin == 1);
                            self.stack.set_opened(net::firewall::TCP, port, admin, true);
                            let listener = Listener { port, channel, wanted: u32::from_le_bytes([a, b, c, d]), six: six == 1, ringed, admin, unkept: false };
                            kept[slot] = Some(listener);
                            listeners += 1;
                            true
                        }
                        None => false,
                    }
                }
                _ => false,
            };
            if !back {
                for handle in handles {
                    let _ = taaj::close(handle);
                }
                hold.forget(&name);
                lost += 1;
            }
        }
        if sockets + listeners + lost > 0 {
            println!("[net] taken back from the last one: sockets {sockets}, listeners {listeners}; gone {lost}");
        }
    }

    /// Asks the network for an address (K30): DISCOVER, up to three
    /// times half a second apart, until a server offers one; REQUEST it,
    /// and its ACK is the lease - with when its REQUEST first went (in
    /// ms), which its times count from (dhcp-renew-1). None if no server
    /// answered, or the driver went.
    /// DHCP on interface `on`'s card, its frames from `frames`.
    fn ask_dhcp(&mut self, card: &Cards, on: usize, frames: &mut Frames) -> Option<(dhcp::Lease, u64)> {
        let mac = self.stack.interfaces().get(on)?.mac;
        // Random (K29), so that another machine cannot answer first with
        // a lease of its own; else the clock and the card.
        let mut random = [0u8; 4];
        let xid = match taaj::random(&mut random) {
            Ok(()) => u32::from_le_bytes(random),
            Err(_) => (taaj::ticks() as u32).wrapping_mul(0x9E37_79B9) ^ u32::from_le_bytes([mac[2], mac[3], mac[4], mac[5]]),
        };
        let mut out = [0u8; dhcp::MESSAGE_MAX];
        // Room for a joined segment (K228 step 3), on the heap.
        let mut frame = alloc::vec![0u8; abi::nic::JOINED_MAX];
        let mut offered: Option<(Ipv4, Ipv4)> = None;
        let mut requested: Option<u64> = None;
        let mut discovers = 0;
        for _ in 0..6 {
            let length = match offered {
                None => {
                    if discovers == 3 {
                        return None;
                    }
                    discovers += 1;
                    dhcp::discover(&mut out, mac, xid)
                }
                Some((address, server)) => dhcp::request(&mut out, mac, xid, address, server),
            };
            let now = taaj::ticks();
            if offered.is_some() {
                requested.get_or_insert(now * MS_PER_TICK);
            }
            {
                let mut wire = Card { cards: card, lost: &mut self.lost, stuck: &mut self.stuck, loss: (self.loss, &mut self.dice), bells: &self.shared.bells, own: usize::MAX };
                self.stack.send_udp_on(on, dhcp::CLIENT_PORT, Ipv4::BROADCAST, dhcp::SERVER_PORT, &out[..length], now * MS_PER_TICK, &mut wire);
            }
            let until = now + 500 / MS_PER_TICK;
            loop {
                let (length, checked) = match frames.next_checked_until(&mut frame, until) {
                    Ok(Some(arrived)) => arrived,
                    Ok(None) => break,
                    Err(_) => return None,
                };
                self.frames_in[on] += 1;
                let mut wire = Card { cards: card, lost: &mut self.lost, stuck: &mut self.stuck, loss: (self.loss, &mut self.dice), bells: &self.shared.bells, own: usize::MAX };
                let Received::Udp { to_port: dhcp::CLIENT_PORT, payload, .. } = self.stack.receive_on(on, &frame[..length], checked, taaj::ticks() * MS_PER_TICK, &mut wire) else {
                    continue;
                };
                match (dhcp::parse(payload, mac, xid), offered) {
                    (Some(dhcp::Reply::Offer { address, server }), None) => {
                        offered = Some((address, server));
                        break;
                    }
                    (Some(dhcp::Reply::Ack(lease)), Some(_)) => return Some((lease, requested.unwrap_or(now * MS_PER_TICK))),
                    (Some(dhcp::Reply::Nak), Some(_)) => {
                        offered = None;
                        requested = None;
                        break;
                    }
                    _ => {}
                }
            }
        }
        None
    }

    /// A lease taken on interface `on` at `start` (ms) - by `ask_dhcp`,
    /// or kept from the last process (dhcp-renew-1): its address,
    /// network and router the interface's (the router an admin chose
    /// stays: K209), its name server the machine's if it is the first
    /// interface's, and a client for it to keep it.
    fn lease_taken(&mut self, on: usize, lease: dhcp::Lease, start: u64) {
        let Some(&config) = self.stack.interfaces().get(on) else { return };
        self.apply_lease(on, &lease);
        // What the Network page and `netinfo` show (settings-net-1).
        self.addressing.leased(on, net::addressing::Lease { server: lease.server, seconds: lease.seconds }, lease.dns);
        let mut random = [0u8; 8];
        let seed = match taaj::random(&mut random) {
            Ok(()) => u64::from_le_bytes(random),
            Err(_) => taaj::ticks().wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ u64::from_le_bytes([config.mac[0], config.mac[1], config.mac[2], config.mac[3], config.mac[4], config.mac[5], 0, 0]),
        };
        self.dhcp[on] = Some(dhcp::Client::bound(config.mac, seed, lease, start));
        self.keep_lease(on);
    }

    /// `lease`'s address, network and router on interface `on`, and its
    /// name server the machine's if it is the first's; each address
    /// that went with it is no longer this machine's - its connections'
    /// shards looked at at once (`Stack::tick`: dhcp-renew-1).
    fn apply_lease(&mut self, on: usize, lease: &dhcp::Lease) {
        let Some(&config) = self.stack.interfaces().get(on) else { return };
        let router = lease.router.unwrap_or(Ipv4::NONE);
        if config.address != lease.address || config.prefix != lease.prefix || self.stack.learned_gateway(on) != router {
            self.stack.set_interface(on, Config { mac: config.mac, address: lease.address, prefix: lease.prefix, gateway: router });
        }
        if let Some(dns) = lease.dns.filter(|_| on == 0) {
            self.dns = dns;
        }
        // (Rung only for an address that was one: at the first lease the
        // shards' threads are not there yet, and their next turn looks
        // anyway.)
        if config.address != lease.address && config.address != Ipv4::NONE {
            self.shared.bells.iter().for_each(Bell::ring);
        }
    }

    /// Interface `on`'s lease as its client has it, in the hold (dhcp-
    /// renew-1): a service started again goes on with it (`kept_lease`).
    /// Not the cards that come and go: their interfaces are given out
    /// again when they come back. Kept again at each change - the owed
    /// list keeps only the last of a name (`Hold::keep`).
    fn keep_lease(&self, on: usize) {
        let (Some(hold), Some(client)) = (self.shared.hold.as_ref(), self.dhcp.get(on).and_then(Option::as_ref)) else { return };
        if self.hot_slots.contains(&Some(on)) {
            return;
        }
        let Some(lease) = client.lease() else { return };
        let mac = self.stack.interfaces()[on].mac;
        hold.keep(&alloc::format!("dhcp.{on}"), &dhcp::keep(mac, lease, client.start()), &[]);
    }

    /// Interface `on`'s DHCP client let go, and its lease in the hold
    /// (net-keep-1's merge of settings-net-1 and dhcp-renew-1): for an
    /// address set by hand.
    fn drop_client(&mut self, on: usize) {
        if self.dhcp.get_mut(on).and_then(Option::take).is_some() {
            self.forget_lease(on);
        }
    }

    fn forget_lease(&self, on: usize) {
        if let Some(hold) = self.shared.hold.as_ref() {
            hold.forget(&alloc::format!("dhcp.{on}"));
        }
    }

    /// The lease the last process kept for interface `on` (dhcp-renew-1),
    /// if it is card `mac`'s and has time left: the lease and its start.
    /// One whose time is over, or another card's, is let go.
    fn kept_lease(&self, on: usize, mac: [u8; 6]) -> Option<(dhcp::Lease, u64)> {
        let hold = self.shared.hold.as_ref()?;
        let name = alloc::format!("dhcp.{on}");
        let (bytes, handles) = hold.take(&name)?;
        for handle in handles {
            let _ = taaj::close(handle);
        }
        let now = taaj::ticks() * MS_PER_TICK;
        match dhcp::kept(&bytes) {
            Some((card, lease, start)) if card == mac && now < dhcp::Times::of(&lease, start).expiry => Some((lease, start)),
            _ => {
                hold.forget(&name);
                None
            }
        }
    }

    /// Each lease's clock (dhcp-renew-1): what its client has to send,
    /// and what it says has happened - a few rounds for each, so that a
    /// lease over and the DISCOVER after it go together.
    fn dhcp_tick(&mut self, card: &Cards, now: u64) {
        let ms = now * MS_PER_TICK;
        let mut out = [0u8; dhcp::MESSAGE_MAX];
        for on in 0..CARDS_MAX {
            for _ in 0..4 {
                let Some(client) = self.dhcp[on].as_mut().filter(|client| client.deadline() <= ms) else { break };
                let state = client.state();
                let poll = client.poll(ms, &mut out);
                if let Some(event) = poll.event {
                    self.dhcp_event(on, state, event);
                }
                if let Some(send) = poll.send {
                    let mut wire = Card { cards: card, lost: &mut self.lost, stuck: &mut self.stuck, loss: (self.loss, &mut self.dice), bells: &self.shared.bells, own: usize::MAX };
                    self.stack.send_udp_on(on, dhcp::CLIENT_PORT, send.to, dhcp::SERVER_PORT, &out[..send.length], ms, &mut wire);
                }
                if poll.event.is_none() && poll.send.is_none() {
                    break;
                }
            }
        }
    }

    /// A DHCP server's datagram for interface `on`'s client: what it
    /// changes done, and what the client sends on it (the REQUEST for an
    /// OFFER) sent at once.
    fn dhcp_received(&mut self, on: usize, payload: &[u8], card: &Cards, now: u64) {
        let Some(client) = self.dhcp.get_mut(on).and_then(Option::as_mut) else { return };
        let state = client.state();
        if let Some(event) = client.received(payload, now * MS_PER_TICK) {
            self.dhcp_event(on, state, event);
        }
        self.dhcp_tick(card, now);
    }

    /// What interface `on`'s client said, in `state` (dhcp-renew-1): a
    /// lease taken (renewed, rebound, kept over the link's coming back,
    /// or a new one after the last was lost), lost, or kept unanswered.
    fn dhcp_event(&mut self, on: usize, state: dhcp::State, event: dhcp::Event) {
        let which = if self.stack.interfaces().len() > 1 { alloc::format!(" (card {})", on + 1) } else { alloc::string::String::new() };
        match event {
            dhcp::Event::Bound { lease, before } => {
                self.apply_lease(on, &lease);
                // A renewal's lease goes through the table too
                // (settings-net-1's Dependencies): the page's lease.
                self.addressing.leased(on, net::addressing::Lease { server: lease.server, seconds: lease.seconds }, lease.dns);
                let renewed = matches!(state, dhcp::State::Renewing | dhcp::State::Rebinding);
                match before {
                    // Another address: the old one's connections are over.
                    Some(before) if before.address != lease.address => println!(
                        "[net] the lease gave another address{which}: {}/{} in place of {}, from {}, {}; connections on {} are over",
                        lease.address,
                        lease.prefix,
                        before.address,
                        lease.server,
                        lasting(lease.seconds),
                        before.address
                    ),
                    Some(_) if renewed => println!(
                        "[net] the lease of {}{which} {} by {}: {}",
                        lease.address,
                        if state == dhcp::State::Renewing { "renewed" } else { "rebound" },
                        lease.server,
                        lasting(lease.seconds)
                    ),
                    // Kept over the link's coming back (K32), or taken
                    // again after one was lost.
                    _ => println!("[net] this machine is {}/{} again{which}, from {}, {}", lease.address, lease.prefix, lease.server, lasting(lease.seconds)),
                }
                if self.stack.gateway_origin(on) == RouteOrigin::Admin && !renewed {
                    println!("[net] the router an admin set, {}, is kept over the lease's ({})", self.stack.interfaces()[on].gateway, lease.router.unwrap_or(Ipv4::NONE));
                }
                self.keep_lease(on);
            }
            dhcp::Event::Lost { lease, why } => {
                // No address, so no network and no way out by its router
                // (an admin's router is kept for the next lease, unused
                // meanwhile); the name server was the lease's.
                let mac = self.stack.interfaces()[on].mac;
                self.stack.set_interface(on, Config { mac, address: Ipv4::NONE, prefix: 0, gateway: Ipv4::NONE });
                if on == 0 {
                    self.dns = Ipv4::NONE;
                }
                self.shared.bells.iter().for_each(Bell::ring);
                self.forget_lease(on);
                let how = match why {
                    dhcp::Why::Expired => "ran out, no server having answered",
                    dhcp::Why::Refused => "was refused by the server (a NAK)",
                };
                println!("[net] the lease of {}{which} {how}: its address, routes and name server dropped; asking for another", lease.address);
            }
            dhcp::Event::Kept(lease) => println!("[net] no DHCP server answered: still {}/{}", lease.address, lease.prefix),
        }
    }

    /// A batch of frames is over (K228): the connections that took data
    /// in it and were not answered yet are; batching is off until the
    /// next `begin_batch`, so that no other receive (DHCP's) holds an
    /// acknowledgment back.
    fn end_of_batch(&mut self, card: &Cards, now: u64) {
        let mut wire = Card { cards: card, lost: &mut self.lost, stuck: &mut self.stuck, loss: (self.loss, &mut self.dice), bells: &self.shared.bells, own: usize::MAX };
        self.stack.end_of_batch(now * MS_PER_TICK, &mut wire);
    }

    /// One frame from the card, through the stack; what comes out for
    /// a program is passed on.
    /// `checked`: the card checked its checksums (K58).
    /// From interface `on`'s card (K57).
    fn frame(&mut self, on: usize, frame: &[u8], checked: bool, card: &Cards, now: u64) {
        self.frame_as(on, on, frame, checked, false, card, now);
    }

    /// A frame received on interface `on`, counted as card `counted`'s
    /// (a looped frame as the first's, as before K305); `own`: this
    /// machine's to itself, never judged by the firewall.
    #[allow(clippy::too_many_arguments)]
    fn frame_as(&mut self, counted: usize, on: usize, frame: &[u8], checked: bool, own: bool, card: &Cards, now: u64) {
        if let Some(count) = self.frames_in.get_mut(counted) {
            *count += 1;
        }
        if self.lose() {
            return;
        }
        let mut wire = Card { cards: card, lost: &mut self.lost, stuck: &mut self.stuck, loss: (self.loss, &mut self.dice), bells: &self.shared.bells, own: usize::MAX };
        match self.stack.receive_as(on, frame, checked, own, now * MS_PER_TICK, &mut wire) {
            // A DHCP server's answer to this interface's client
            // (dhcp-renew-1): to it, not to a program - and never "port
            // unreachable". (With no client there, as before: a program
            // net.admin let have port 68 gets it.)
            Received::Udp { from: Ip::V4(_), from_port: dhcp::SERVER_PORT, to_port: dhcp::CLIENT_PORT, payload, .. } if self.dhcp.get(on).is_some_and(Option::is_some) => {
                self.dhcp_received(on, payload, card, now);
            }
            // The time server's answer (K156): the clock set, and whoever
            // asked told.
            Received::Udp { from, from_port, to_port: NTP_FROM, payload, .. }
                if self.time.is_some_and(|query| Ip::V4(query.server) == from && query.port == from_port) =>
            {
                let Some(query) = self.time else { return };
                let Some(said) = ntp::answer(payload, query.sent) else { return };
                let back = taaj::realtime_ns();
                let offset = said.offset(query.sent, back);
                // Moved, not set (ntp-slew-1): a small offset is slewed by
                // the kernel - the clock never goes back under a program -
                // and a large one (the first ask after boot, as a rule)
                // stepped.
                let set = self.system.map(|system| taaj::clock_adjust(system, offset));
                self.time = None;
                // Kept, and asked again in an hour.
                self.time_keep = Some(TimeKeep { server: query.server, port: query.port, next: now + TIME_AGAIN, gap: TIME_RETRY_FIRST });
                let mut message = [0u8; protocol::TIME_SYNC_REPLY];
                message[0] = if matches!(set, Some(Ok(_))) { protocol::OK } else { protocol::NOT_ALLOWED };
                message[1..9].copy_from_slice(&taaj::realtime_ns().to_le_bytes());
                message[9..17].copy_from_slice(&offset.to_le_bytes());
                message[17] = said.stratum;
                let how = if matches!(set, Some(Ok(true))) { "slewed" } else { "stepped" };
                println!("[net] the time from {}:{} (stratum {}): the clock moved {} ms ({how})", query.server, query.port, said.stratum, offset / 1_000_000);
                if let Some(reply) = query.reply {
                    answer(reply, &message);
                }
            }
            // Multicast DNS (mdns-1): port 5353 is the mDNS socket's alone,
            // and what comes to its group is for nothing else. Sent to
            // everyone (255.255.255.255 or a network's broadcast) it is
            // dropped: mDNS never sends so, and answering it would let one
            // machine make every other shout.
            Received::Udp { from, from_port, to, to_port, hops, on, payload, .. } if to_port == net::MDNS_PORT || to == Ip::V4(Ipv4::MDNS) || to == Ip::V6(Ipv6::MDNS) => {
                let group = to == Ip::V4(Ipv4::MDNS) || to == Ip::V6(Ipv6::MDNS);
                let Some(channel) = self.mdns.filter(|_| to_port == net::MDNS_PORT && (group || self.stack.is_mine_ip(to))) else {
                    self.not_taken += 1;
                    return;
                };
                let mut message = [0u8; abi::MESSAGE_MAX as usize];
                let datagram = protocol::MdnsDatagram { interface: on as u8, group, hops, address: from.to_ipv6().0, port: from_port, data: payload };
                let Some(length) = protocol::mdns_datagram_encode(&mut message, &datagram) else {
                    self.not_taken += 1;
                    return;
                };
                match taaj::send(channel, &message[..length], &[]) {
                    Ok(()) => {}
                    Err(Error::QueueFull) => self.not_taken += 1,
                    Err(_) => {
                        self.not_taken += 1;
                        self.close_mdns();
                    }
                }
            }
            Received::Udp { from, from_port, to_port, payload, packet, .. } => {
                // (An IPv4 socket has no way to say an IPv6 address: to
                // it, that datagram is for a port nobody has.)
                let takes = |socket: &Socket| socket.port == to_port && (socket.six || matches!(from, Ip::V4(_)));
                let Some(n) = self.sockets.iter().position(|socket| socket.as_ref().is_some_and(takes)) else {
                    self.no_such_port += 1;
                    self.stack.refuse_udp(packet, now * MS_PER_TICK, &mut wire);
                    return;
                };
                let mut message = [0u8; abi::MESSAGE_MAX as usize];
                let encoded = match (self.sockets[n].is_some_and(|socket| socket.six), from) {
                    (true, from) => protocol::datagram6_encode(&mut message, from.to_ipv6().0, from_port, payload),
                    (false, Ip::V4(from)) => protocol::datagram_encode(&mut message, from.0, from_port, payload),
                    (false, Ip::V6(_)) => None,
                };
                let Some(length) = encoded else {
                    self.not_taken += 1; // more than a message carries
                    return;
                };
                let channel = self.sockets[n].map_or(0, |socket| socket.channel);
                match taaj::send(channel, &message[..length], &[]) {
                    Ok(()) => {}
                    // The program is not reading: its loss, and nobody
                    // else's wait.
                    Err(Error::QueueFull) => self.not_taken += 1,
                    Err(_) => {
                        self.not_taken += 1;
                        self.close_socket(n);
                    }
                }
            }
            Received::EchoReply { from, identifier, sequence, ttl, data } => {
                let matches = |ping: &Waiting| {
                    ping.identifier == identifier
                        && ping.sequence == sequence
                        && ping.to == from
                        && data.len() == ping.length
                        && data.iter().enumerate().all(|(n, &byte)| byte == ping_data(identifier, n))
                };
                if let Some(slot) = self.pings.iter_mut().find(|slot| slot.as_ref().is_some_and(matches)) {
                    if let Some(ping) = slot.take() {
                        match from {
                            Ip::V4(from) => answer(ping.reply, &[protocol::OK, from.0[0], from.0[1], from.0[2], from.0[3], ttl]),
                            Ip::V6(from) => {
                                let mut message = [0u8; 1 + protocol::PING6_REPLY_SIZE];
                                message[0] = protocol::OK;
                                message[1..17].copy_from_slice(&from.0);
                                message[17] = ttl;
                                answer(ping.reply, &message);
                            }
                        }
                    }
                }
            }
            // An ICMP error about a datagram (K34): its program is told,
            // on its socket's channel. Not a datagram, so not counted as
            // one if it cannot be taken.
            Received::UdpError { from_port, to, to_port, refused } => {
                if let Some(socket) = self.sockets.iter().flatten().find(|socket| socket.port == from_port) {
                    let status = if refused { protocol::REFUSED } else { protocol::UNREACHABLE };
                    let _ = match (socket.six, to) {
                        (true, to) => taaj::send(socket.channel, &protocol::datagram6_error_encode(status, to.to_ipv6().0, to_port), &[]),
                        (false, Ip::V4(to)) => taaj::send(socket.channel, &protocol::datagram_error_encode(status, to.0, to_port), &[]),
                        (false, Ip::V6(_)) => Ok(()),
                    };
                }
            }
            // (`Passed`: never said outside the stack.)
            Received::Handled | Received::Piece | Received::Dropped(_) | Received::Passed(_) => {}
        }
    }

    /// The clock: questions asked again or given up, pings waited for
    /// long enough.
    fn tick(&mut self, card: &Cards, now: u64) {
        self.wall_read(WALL_WAIT, now);
        self.wall_log();
        // /etc/network, if it is still waited for (net-keep-1).
        if self.kept_try(WALL_WAIT, now) {
            self.kept_late();
        }
        let mut gone = [None; 4];
        let mut count = 0;
        self.stack.tick(now * MS_PER_TICK, &mut Card { cards: card, lost: &mut self.lost, stuck: &mut self.stuck, loss: (self.loss, &mut self.dice), bells: &self.shared.bells, own: usize::MAX }, &mut |hop| {
            if count < gone.len() {
                gone[count] = Some(hop);
                count += 1;
            }
        });
        for slot in &mut self.pings {
            let Some(ping) = *slot else { continue };
            // Nobody has the address it was to be handed to: given up
            // on, or - when the wait is over first - not heard of yet.
            let nobody = |hop: Ip| self.stack.neighbour(hop, now * MS_PER_TICK).is_none();
            let status = if ping.hop.is_some() && gone[..count].contains(&ping.hop) {
                protocol::UNREACHABLE
            } else if now >= ping.deadline {
                if ping.hop.is_some_and(nobody) { protocol::UNREACHABLE } else { protocol::TIMED_OUT }
            } else {
                continue;
            };
            answer(ping.reply, &[status]);
            *slot = None;
        }
    }

    /// When `tick` next has something to do, in ticks.
    fn next_timer(&self) -> u64 {
        let stack = self.stack.next_timer().map(|ms| ms.div_ceil(MS_PER_TICK));
        let pings = self.pings.iter().flatten().map(|ping| ping.deadline).min();
        let time = self.time.map(|query| query.deadline).or(self.time_keep.map(|keep| keep.next));
        // A trial's end (settings-net-1), in the table's milliseconds; and
        // DHCP to ask at once.
        let trial = self.addressing.next_end().map(|ms| ms.div_ceil(MS_PER_TICK));
        let dhcp = self.dhcp_due.contains(&true).then_some(0);
        let wall = match self.wall {
            Wall::Waiting { next } => Some(next),
            Wall::Settled => None,
        };
        // (/etc/network's next try, net-keep-1.)
        let wall = wall.into_iter().chain(self.keep.next().map(|ms| ms.div_ceil(MS_PER_TICK))).min();
        // Each lease's next step (dhcp-renew-1), in ticks.
        let leases = self.dhcp.iter().flatten().map(|client| client.deadline().div_ceil(MS_PER_TICK)).min();
        stack.into_iter().chain(pings).chain(time).chain(trial).chain(dhcp).chain(leases).chain(wall).chain([self.link_look]).min().unwrap_or(u64::MAX)
    }

    /// Each card's link, looked at once a second (K32): said when it
    /// goes down - a cable pulled, a switch off - and when it comes back;
    /// and then DHCP asked again, since the network at the other end may
    /// be another one. Without an answer the address stays as it was.
    fn link(&mut self, card: &Cards, frames: &mut [Option<Frames>], now: u64) {
        if now < self.link_look {
            return;
        }
        self.link_look = now + LINK_LOOK;
        let cards = card.lock().len();
        for on in 0..cards.min(frames.len()) {
            if self.hot_slots.contains(&Some(on)) || frames[on].is_none() {
                continue;
            }
            // (Under the cards' lock: a shard's thread sending meanwhile
            // waits for the driver's answer - once a second.)
            let Some(Ok(info)) = card.lock().get(on).map(Nic::info) else { continue };
            if info.link_up == self.link_up[on] {
                continue;
            }
            self.link_up[on] = info.link_up;
            let which = if cards > 1 { alloc::format!(" (card {})", on + 1) } else { alloc::string::String::new() };
            if !info.link_up {
                println!("[net] the link is down{which}: nothing reaches the network until it is back");
                continue;
            }
            // An address set by hand (settings-net-1) is the admin's: no
            // lease in its place.
            if self.addressing.manual(on) {
                println!("[net] the link is back{which}: its address is set by hand, no DHCP asked");
                continue;
            }
            println!("[net] the link is back{which}: asking DHCP again");
            // A lease: asked to be kept (INIT-REBOOT, dhcp-renew-1) - or,
            // with none left, asked for anew - by its client, without
            // holding the loop up; `dhcp_event` says how it went.
            if let Some(client) = self.dhcp[on].as_mut() {
                client.link_up(now * MS_PER_TICK);
                continue;
            }
            // The fixed address: a server may have come meanwhile.
            let config = self.stack.interfaces()[on];
            let Some(listened) = frames[on].as_mut() else { continue };
            match self.ask_dhcp(card, on, listened) {
                Some((lease, start)) => {
                    self.lease_taken(on, lease, start);
                    println!("[net] this machine is {}/{} again{which}, from {}, {}", lease.address, lease.prefix, lease.server, lasting(lease.seconds));
                    if self.stack.gateway_origin(on) == RouteOrigin::Admin {
                        println!("[net] the router an admin set, {}, is kept over the lease's ({})", self.stack.interfaces()[on].gateway, lease.router.unwrap_or(Ipv4::NONE));
                    }
                }
                None => println!("[net] no DHCP server answered: still {}/{}", config.address, config.prefix),
            }
        }
    }

    /// What interface `on` has now (settings-net-1), to put back if a
    /// trial of another address is not kept. (An interface there is not:
    /// the first's, never used - `set` refuses it.)
    fn before(&self, on: usize) -> Before {
        let interfaces = self.stack.interfaces();
        let config = interfaces.get(on).copied().unwrap_or(Config { mac: [0; 6], address: Ipv4::NONE, prefix: 0, gateway: Ipv4::NONE });
        let admin_gateway = (self.stack.gateway_origin(on) == RouteOrigin::Admin).then_some(config.gateway);
        Before { config: Config { gateway: self.stack.learned_gateway(on), ..config }, admin_gateway, dns: self.dns }
    }

    /// Interface `on`'s address set by hand: an admin's `route default`
    /// let go - the router set here is the admin's choice now.
    /// Connections from the old address end by themselves.
    fn set_by_hand(&mut self, on: usize, manual: net::addressing::Manual) {
        let mac = self.stack.interfaces()[on].mac;
        let _ = self.stack.forget_gateway(on);
        self.stack.set_interface(on, Config { mac, address: manual.address, prefix: manual.prefix, gateway: manual.router });
        self.dhcp_due[on] = false;
        // Its DHCP client let go (the merge of dhcp-renew-1): an address
        // set by hand is never renewed, rebound or dropped at a lease's
        // end, and no lease of it is kept over a restart.
        self.drop_client(on);
        if on == 0 {
            self.dns = manual.name_server;
        }
    }

    /// What interface `on` had before a trial, put back: its address,
    /// its lease's router and an admin's, the name server.
    fn put_back(&mut self, on: usize, before: Before) {
        let _ = self.stack.forget_gateway(on);
        self.stack.set_interface(on, before.config);
        if let Some(gateway) = before.admin_gateway {
            let _ = self.stack.set_gateway(on, gateway);
        }
        self.dhcp_due[on] = false;
        if on == 0 {
            self.dns = before.dns;
        }
    }

    /// Interface `on`'s card gone, or another (or the same) in its
    /// place: nothing of what was set by hand kept - nor the machine's
    /// name server (the first interface's, on a machine whose network is
    /// the hot card alone): set by hand or a lease's, it was the gone
    /// card's network's. A new lease names the next.
    fn forget_addressing(&mut self, on: usize) {
        if on == 0 {
            self.dns = Ipv4::NONE;
        }
        self.addressing.forget(on);
        self.dhcp_due[on] = false;
    }

    /// After a trial undone (run out, or "undo"), back to DHCP's: DHCP is
    /// asked again. Its lease was not renewed while the trial ran, and the
    /// link may have gone and come back on another network meanwhile -
    /// `link` and `hot_dhcp` ask nothing for an interface set by hand.
    /// Until it answers the old lease's address stands, so nothing is cut.
    fn undone(&mut self, on: usize, before: Before, why: &str) {
        self.put_back(on, before);
        let manual = self.addressing.manual(on);
        // Back to by hand from a trial of DHCP's: the trial's lease and its
        // client let go, as `set_by_hand` does.
        if manual {
            self.drop_client(on);
        }
        println!("[net] interface {on}'s new address {why}: back to {}/{} ({})", before.config.address, before.config.prefix, if manual { "by hand" } else { "DHCP's" });
        if !manual {
            self.dhcp_due[on] = true;
        }
    }

    /// Trials that ran out unconfirmed, undone; and DHCP asked for
    /// interfaces made DHCP's again (settings-net-1).
    fn addressing_tick(&mut self, card: &Cards, frames: &mut alloc::vec::Vec<Option<Frames>>, now: u64) {
        while let Some((on, before)) = self.addressing.due(now * MS_PER_TICK) {
            self.undone(on, before, "was not kept in time");
        }
        for on in 0..CARDS_MAX {
            if !core::mem::take(&mut self.dhcp_due[on]) || on >= self.stack.interfaces().len() {
                continue;
            }
            // A link down asks when it comes back (`link`, `hot_changed`);
            // a card that comes and goes asks as it does.
            if !self.link_up[on] {
                println!("[net] interface {on}'s link is down: DHCP asked when it is back");
                continue;
            }
            if let Some(which) = self.hot_slots.iter().position(|slot| *slot == Some(on)) {
                self.hot_dhcp(which, on, card, frames);
                continue;
            }
            let config = self.stack.interfaces()[on];
            let Some(listened) = frames.get_mut(on).and_then(Option::as_mut) else { continue };
            match self.ask_dhcp(card, on, listened) {
                Some((lease, start)) => {
                    // As `link` and `hot_dhcp` (a lease naming none leaves
                    // the name server as it was), with a client that
                    // renews it (dhcp-renew-1).
                    self.lease_taken(on, lease, start);
                    println!("[net] interface {on} is {}/{} from DHCP again, from {}, {}", lease.address, lease.prefix, lease.server, lasting(lease.seconds));
                }
                None => println!("[net] no DHCP server answered on interface {on}: still {}/{}", config.address, config.prefix),
            }
        }
    }

    /// What a card that comes and goes said, or its going - the USB
    /// adapter's driver (net-usb-1), the Wi-Fi station (k218-sim-1):
    /// `which` in HOTPLUG - made so: `change` is `net::hotplug`'s. An adapter gets the interface it
    /// had before, else the first if no other card has it (a machine
    /// whose network is the adapter alone), else a new one; it is
    /// listened to, its IPv6 started, and DHCP asked if its link is up.
    /// Another adapter in its place, or its driver gone: the interface
    /// dropped - everything of the old one's - and, for another, given to
    /// the new.
    fn hot_changed(&mut self, which: usize, change: hotplug::Change, driver: Handle, card: &Cards, frames: &mut alloc::vec::Vec<Option<Frames>>, now: u64) {
        let ms = now * MS_PER_TICK;
        let what = HOTPLUG[which].1;
        let empty = |mac| Config { mac, address: Ipv4::NONE, prefix: 0, gateway: Ipv4::NONE };
        let (mac, link_up) = match change {
            hotplug::Change::Nothing => return,
            hotplug::Change::Attach { mac, link_up } | hotplug::Change::Replace { mac, link_up } => (mac, link_up),
            hotplug::Change::LinkDown | hotplug::Change::LinkUp | hotplug::Change::Gone => {
                let Some(on) = self.hot_slots[which] else { return };
                match change {
                    hotplug::Change::LinkDown => {
                        self.link_up[on] = false;
                        println!("[net] the {what}'s link is down: nothing reaches its network until it is back");
                    }
                    // The WireGuard tunnel's card gone (its service ended
                    // or was stopped - wireguard-1): its interface kept,
                    // its address and the routes through it with it, so
                    // that what was to go through the tunnel goes nowhere
                    // rather than around it, until `wg down` takes the
                    // routes away - the kill switch. Frames to it are
                    // dropped meanwhile (no card listens).
                    hotplug::Change::Gone if which == WG => {
                        self.link_up[on] = false;
                        frames[on] = None;
                        card.set_sends(on, alloc::vec::Vec::new());
                        self.shared.hand_receives(on, alloc::vec::Vec::new());
                        // Its card swapped for one that answers nothing at
                        // once: the gone driver's channel is init's, kept
                        // for the service's next start, so a question to it
                        // (the IPv6 groups, told again below) would wait
                        // for ever - net stopped by init's watchdog, and
                        // its routes, the kill switch, lost with it
                        // (wireguard-1's boot test found this).
                        if let Ok((ours, theirs)) = taaj::channel_create() {
                            let _ = taaj::close(theirs);
                            if let Some(slot) = card.lock().get_mut(on) {
                                *slot = Nic::new(ours);
                            }
                            if let Some(old) = self.wg_placeholder.replace(ours) {
                                let _ = taaj::close(old);
                            }
                        }
                        self.groups_told = None;
                        println!("[net] the {what}'s card has gone: its interface and routes kept - nothing through it goes anywhere until it is back or `wg down`");
                    }
                    hotplug::Change::Gone => {
                        self.link_up[on] = false;
                        frames[on] = None;
                        card.set_sends(on, alloc::vec::Vec::new());
                        self.shared.hand_receives(on, alloc::vec::Vec::new());
                        self.stack.reset_interface(on, empty([0; 6]));
                        // Nothing of the old card's kept: nor its address
                        // set by hand, nor a trial (settings-net-1).
                        self.forget_addressing(on);
                        self.dhcp[on] = None;
                        self.groups_told = None;
                        println!("[net] the {what} has gone: its interface dropped");
                    }
                    _ => {
                        self.link_up[on] = true;
                        println!("[net] the {what}'s link is back: asking DHCP again");
                        self.hot_dhcp(which, on, card, frames);
                    }
                }
                return;
            }
        };
        // Its interface: the one it had; the first, kept for it on a
        // machine with no other card; or a new one.
        let on = match self.hot_slots[which] {
            Some(on) => on,
            // A tunnel needs a network to run over (wireguard-1): never
            // the first interface, the one DHCP's name server and a
            // machine's own traffic are on.
            None if which == WG && card.lock().is_empty() => {
                println!("[net] a {what}, and no network card to carry it: not taken");
                return;
            }
            None if card.lock().is_empty() => 0,
            None => match self.stack.add_interface(empty(mac)) {
                Some(on) if on == card.lock().len() && on < CARDS_MAX => on,
                _ => {
                    println!("[net] a {what}, and no room for another interface");
                    return;
                }
            },
        };
        // The WireGuard tunnel's card back after it went (wireguard-1): its
        // interface as it was kept - address, routes - not dropped, and
        // what was set for it kept too. Any other adapter, or the same one
        // plugged in again: reset, and what was set by hand for it is not
        // kept (settings-net-1's Not done). (mak-hand-1: both.)
        let kept = which == WG && self.stack.interfaces().get(on).is_some_and(|config| config.mac == mac && config.address != Ipv4::NONE);
        if !kept {
            self.stack.reset_interface(on, empty(mac));
            self.forget_addressing(on);
            self.dhcp[on] = None;
        }
        let mut cards = card.lock();
        if on == cards.len() {
            cards.push(Nic::new(driver));
            frames.push(None);
        } else {
            cards[on] = Nic::new(driver);
        }
        drop(cards);
        if which == WG {
            if let Some(placeholder) = self.wg_placeholder.take() {
                let _ = taaj::close(placeholder);
            }
        }
        self.hot_slots[which] = Some(on);
        self.link_up[on] = link_up;
        self.groups_told = None;
        // The driver answered: it takes LISTEN now. Once; if it does not,
        // it is gone again, which its INFO's answer will say.
        let key = self.stack.rss_key();
        let listened = card.lock()[on].listen_rings(&TYPES, SHARDS, SHARDS, (SHARDS > 1).then_some(&key), true).ok();
        let (listened, sends, receives) = listened.map_or((None, alloc::vec::Vec::new(), alloc::vec::Vec::new()), |l| (Some(l.frames), l.sends, l.receives));
        frames[on] = listened;
        card.set_sends(on, sends);
        self.shared.hand_receives(on, receives);
        self.stack.enable_ipv6(on, ms);
        let replaced = matches!(change, hotplug::Change::Replace { .. });
        println!(
            "[net] {} {what} {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}{}",
            if replaced { "another" } else { "a" },
            mac[0],
            mac[1],
            mac[2],
            mac[3],
            mac[4],
            mac[5],
            if link_up { "" } else { " - its link is down" }
        );
        // Its line in /etc/network (net-keep-1), the file read again: a
        // keep made while it was plugged in is newer than the start's
        // copy. (Not answering within 100 ms: the last copy read.) Set by
        // hand, `hot_dhcp` asks nothing. (The Wi-Fi station's address is
        // never kept: its line, if one was written by hand, is only said
        // to be skipped - the file not read again for it.)
        // (A late read in `kept_again` has applied it already.)
        let late = !self.wifi(on) && self.kept_again(now);
        if !late && !self.addressing.manual(on) {
            self.apply_kept(on);
        }
        if link_up {
            self.hot_dhcp(which, on, card, frames);
        }
    }

    /// `/etc/network` read again for a card that comes (net-keep-1): if
    /// it was read before, now - briefly; if it is still waited for, a
    /// try now (and, read, applied to every interface: true); given up,
    /// not.
    fn kept_again(&mut self, now: u64) -> bool {
        match self.keep {
            net::kept::Reading::Read => {
                match self.kept_load(WALL_WAIT) {
                    Some((kept, _)) => self.kept = kept,
                    None => println!("[net] {}: the file service is not answering: the copy read last is used", net::kept::FILE),
                }
                false
            }
            net::kept::Reading::Waiting { .. } => {
                self.keep.now(now * MS_PER_TICK);
                let read = self.kept_try(WALL_WAIT, now);
                if read {
                    self.kept_late();
                }
                read
            }
            net::kept::Reading::GivenUp => false,
        }
    }

    /// DHCP on the interface `on` of a card that comes and goes (`which`
    /// in HOTPLUG: net-usb-1, k218-sim-1), as for a second card: its
    /// address, network and router if a server answers.
    fn hot_dhcp(&mut self, which: usize, on: usize, card: &Cards, frames: &mut alloc::vec::Vec<Option<Frames>>) {
        let what = HOTPLUG[which].1;
        // An address set by hand (settings-net-1): kept, no DHCP asked.
        if self.addressing.manual(on) {
            println!("[net] the {what}'s address is set by hand: no DHCP asked");
            return;
        }
        let Some(listened) = frames.get_mut(on).and_then(Option::as_mut) else { return };
        let mac = self.stack.interfaces()[on].mac;
        match self.ask_dhcp(card, on, listened) {
            Some((lease, start)) => {
                // (The first interface's name server, as for the first
                // card; the lease renewed as any other, dhcp-renew-1.)
                self.lease_taken(on, lease, start);
                println!(
                    "[net] the {what} {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x} is {}/{}, from {}, {}, with its router at {}",
                    mac[0],
                    mac[1],
                    mac[2],
                    mac[3],
                    mac[4],
                    mac[5],
                    lease.address,
                    lease.prefix,
                    lease.server,
                    lasting(lease.seconds),
                    lease.router.unwrap_or(Ipv4::NONE)
                );
            }
            None => {
                // A card that comes and goes asks afresh when its link is
                // back (DISCOVER, not INIT-REBOOT): a Wi-Fi station may
                // have joined another network. Unanswered, a lease it had
                // is left to its client, which still renews it and drops
                // it at its end (the second review of dhcp-renew-1); a
                // card just come has no client (hot_changed).
                println!("[net] no DHCP server answered on the {what}: it has no address");
            }
        }
    }

    /// Asks the time server at `port` on `server` (K156); `reply` is told
    /// when the clock is set, or why not.
    fn time_sync(&mut self, server: Ipv4, port: u16, reply: Option<Handle>, card: &Cards, now: u64) {
        let refuse = |status: u8| {
            if let Some(reply) = reply {
                answer(reply, &[status]);
            }
        };
        if self.system.is_none() {
            return refuse(protocol::NOT_ALLOWED);
        }
        if self.time.is_some() {
            return refuse(protocol::NO_ROOM);
        }
        if self.sockets.iter().flatten().any(|socket| socket.port == NTP_FROM) {
            return refuse(protocol::IN_USE);
        }
        self.time = Some(TimeQuery { reply, server, port, sent: 0, tries: 0, deadline: 0 });
        self.ask_time(card, now);
    }

    /// The question to the time server, once more.
    fn ask_time(&mut self, card: &Cards, now: u64) {
        let Some(query) = self.time.as_mut() else { return };
        query.tries += 1;
        query.sent = taaj::realtime_ns();
        query.deadline = now + abi::TICKS_PER_SECOND;
        let (server, port, question) = (query.server, query.port, ntp::question(query.sent));
        let mut wire = Card { cards: card, lost: &mut self.lost, stuck: &mut self.stuck, loss: (self.loss, &mut self.dice), bells: &self.shared.bells, own: usize::MAX };
        self.stack.send_udp(NTP_FROM, server, port, &question, now * MS_PER_TICK, &mut wire);
    }

    /// No answer from the time server in time: asked again, once, then
    /// given up on.
    fn time_tick(&mut self, card: &Cards, now: u64) {
        // The kept server's hourly ask (ntp-slew-1), when nothing else is
        // being asked. Refused (a program holds NTP's port): tried again
        // after the gap.
        if self.time.is_none() {
            if let Some(keep) = self.time_keep.filter(|keep| now >= keep.next) {
                if self.system.is_some() && !self.sockets.iter().flatten().any(|socket| socket.port == NTP_FROM) {
                    self.time_sync(keep.server, keep.port, None, card, now);
                }
                if let Some(keep) = self.time_keep.as_mut() {
                    keep.next = now + keep.gap;
                    keep.gap = (keep.gap * 2).min(TIME_AGAIN);
                }
            }
        }
        let Some(query) = self.time else { return };
        if now < query.deadline {
            return;
        }
        if query.tries < 2 {
            return self.ask_time(card, now);
        }
        self.time = None;
        println!("[net] the time server {}:{} did not answer", query.server, query.port);
        if let Some(reply) = query.reply {
            answer(reply, &[protocol::TIMED_OUT]);
        }
    }

    /// A ping to `to` (PING, or PING6 for an IPv6 address: K36).
    fn ping(&mut self, to: Ip, sequence: u16, length: u16, wait: u32, reply: Handle, card: &Cards, now: u64) {
        let Some(slot) = self.pings.iter().position(|slot| slot.is_none()) else {
            return answer(reply, &[protocol::NO_ROOM]);
        };
        self.identifier = self.identifier.wrapping_add(1);
        let identifier = self.identifier;
        let mut data = [0u8; protocol::PING_DATA_MAX as usize];
        let length = usize::from(length);
        for (n, byte) in data[..length].iter_mut().enumerate() {
            *byte = ping_data(identifier, n);
        }
        let mut wire = Card { cards: card, lost: &mut self.lost, stuck: &mut self.stuck, loss: (self.loss, &mut self.dice), bells: &self.shared.bells, own: usize::MAX };
        match self.stack.send_echo(to, identifier, sequence, &data[..length], now * MS_PER_TICK, &mut wire) {
            Sent::Sent | Sent::Waiting => {
                self.pings[slot] = Some(Waiting { reply, to, hop: self.stack.next_hop(to), identifier, sequence, length, deadline: now + u64::from(wait) });
            }
            Sent::NoRoom => answer(reply, &[protocol::NO_ROOM]),
            Sent::TooBig => answer(reply, &[protocol::TOO_BIG]),
            Sent::NoRoute => answer(reply, &[protocol::NO_ROUTE]),
        }
    }

    /// A port for a connection made from here, or for a listener that
    /// asked for any: the next one nothing uses. (There are far more
    /// ports than connections: one is always free.)
    /// The next port from `next_tcp_port` on that nothing on this
    /// machine uses, `next_tcp_port` moved past it; None if every
    /// dynamic port is taken (Stack::free_tcp_port: a bounded scan).
    fn free_tcp_port(&mut self) -> Option<u16> {
        self.stack.free_tcp_port(&mut self.next_tcp_port)
    }

    /// A connection from here: made by the thread of the shard it lands
    /// on (K203 step 3), which answers the program.
    fn connect(&mut self, to: Ip, to_port: u16, reply: Handle, channel: Handle, rings: bool) {
        // A free port whose connection lands on the stack's emptiest shard
        // (K203; with one shard, the next free port, as before) - set
        // aside, as it is chosen, until that thread has made it (net-fast-4:
        // the shards' threads choose ports too).
        let port = self.stack.claim_tcp_port(None, to, to_port, &mut self.next_tcp_port);
        // Every dynamic port in use (or held for a TIME-WAIT): refused at
        // once, as a full table is (k203-threads-2's review: the scan
        // never ended).
        let Some(port) = port else {
            let _ = taaj::close(channel);
            return answer(reply, &[protocol::NO_ROOM]);
        };
        let s = self.stack.shard_of(port, to, to_port);
        self.shared.orders[s].lock().push_back(Order::Connect { port, to, to_port, reply, channel, rings });
        self.shared.bells[s].ring();
    }

    fn listen(&mut self, asked: u16, reply: Handle, channel: Handle, asker: Asker, six: bool) {
        self.listen_as(asked, reply, channel, asker, six, false);
    }

    /// As `listen`, for TCP_LISTEN_RINGED (net-fast-4).
    fn listen_ringed(&mut self, asked: u16, reply: Handle, channel: Handle, asker: Asker, six: bool) {
        self.listen_as(asked, reply, channel, asker, six, true);
    }

    fn listen_as(&mut self, asked: u16, reply: Handle, channel: Handle, asker: Asker, six: bool, ringed: bool) {
        let refuse = |status: u8| {
            let _ = taaj::close(channel);
            answer(reply, &[status]);
        };
        if !net::ports::may_listen(asked, asker) {
            return refuse(protocol::NOT_ALLOWED);
        }
        let Some(slot) = self.shared.listeners.lock().iter().position(|listener| listener.is_none()) else {
            return refuse(protocol::NO_ROOM);
        };
        let port = match asked {
            0 => match self.free_tcp_port() {
                Some(port) => port,
                None => return refuse(protocol::NO_ROOM),
            },
            asked => asked,
        };
        if !self.stack.tcp_port_free(port) {
            return refuse(protocol::IN_USE);
        }
        if !self.stack.tcp_listen(port) {
            return refuse(protocol::NO_ROOM);
        }
        // Who made it, for the firewall's listener policy (K305 review B3):
        // "net.admin", or "net.ssh" on SSH's port only (S12) - it may
        // listen on any port of 1024 or more, as "net" may.
        let admin = asker == Asker::Admin || (asker == Asker::Ssh && port == 22);
        self.stack.set_opened(net::firewall::TCP, port, admin, true);
        self.said_plain(net::firewall::TCP, port, admin);
        let mut listeners = self.shared.listeners.lock();
        let listener = listeners[slot].insert(Listener { port, channel, wanted: 0, six, unkept: false, ringed, admin });
        keep_listener(&self.shared, listener);
        drop(listeners);
        let [low, high] = port.to_le_bytes();
        answer(reply, &[protocol::OK, low, high]);
    }

    /// Listener `n` has something: its program will take one more
    /// connection, or has gone.
    fn listener(&mut self, n: usize, card: &Cards, now: u64) {
        let mut listeners = self.shared.listeners.lock();
        let Some(listener) = listeners[n].as_mut() else { return };
        let mut message = [0u8; 8];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        match taaj::receive(listener.channel, &mut message, &mut handles) {
            Ok((length, count)) => {
                for &handle in &handles[..count] {
                    let _ = taaj::close(handle);
                }
                // One more; or, on a ringed listener (net-fast-4), `count`
                // more, at most ACCEPT_AHEAD_MAX asked for at a time.
                let more = match message[..length] {
                    [protocol::LISTENER_ACCEPT] => Some(1),
                    [protocol::LISTENER_ACCEPT, count @ 1..=protocol::ACCEPT_AHEAD_MAX] if listener.ringed => Some(count),
                    _ => None,
                };
                if let Some(more) = more {
                    listener.wanted = listener.wanted.saturating_add(u32::from(more));
                    if listener.ringed {
                        listener.wanted = listener.wanted.min(u32::from(protocol::ACCEPT_AHEAD_MAX));
                    }
                    keep_listener(&self.shared, listener);
                    drop(listeners);
                    // A connection may wait on any shard for it.
                    for bell in &self.shared.bells {
                        bell.ring();
                    }
                }
            }
            Err(_) => {
                let _ = taaj::close(listener.channel);
                let port = listener.port;
                self.stack.set_opened(net::firewall::TCP, port, listener.admin, false);
                forget(self.shared.hold.as_ref(), "listen", port);
                listeners[n] = None;
                drop(listeners);
                self.stack.tcp_unlisten(port, now * MS_PER_TICK, &mut Card { cards: card, lost: &mut self.lost, stuck: &mut self.stuck, loss: (self.loss, &mut self.dice), bells: &self.shared.bells, own: usize::MAX });
            }
        }
    }

    /// What to wait on besides the card and the requests: written to
    /// `handles` and `which`, the count returned. A stream's channel
    /// is among them only while its connection has room for a whole
    /// message (or expects none: then it is watched for its program
    /// going away) - that is what makes a program wait when the
    /// network is slower than it is.
    fn watched(&self, wanted: &mut alloc::vec::Vec<(u64, Handle)>) {
        let sockets = self.sockets.iter().enumerate().filter_map(|(n, socket)| Some((socket.as_ref()?.channel, Watched::Socket(n))));
        let listeners = self.shared.listeners.lock();
        let listeners = listeners.iter().enumerate().filter_map(|(n, listener)| Some((listener.as_ref()?.channel, Watched::Listener(n))));
        wanted.extend(sockets.chain(listeners).map(|(handle, what)| (what.key(), handle)));
        if let Some(mdns) = self.mdns {
            wanted.push((KEY_MDNS_SOCKET, mdns));
        }
    }
}

/// A shard's thread (K203 step 3): its connections - their streams to
/// their programs, rings and doorbells, bound on a port of its own - its
/// queue (segments the control thread handed on, and this machine's to
/// itself), its connections' clocks, and the connections it hands to
/// the listeners. The stack it serves is its shard's alone (`split`).
struct ShardThread {
    s: usize,
    stack: Stack,
    /// Each card's ring of frames received for this shard (K228,
    /// k228-rest-1): its TCP segments, straight from the driver - not
    /// parsed, copied and handed on by the control thread.
    receives: alloc::vec::Vec<Option<Frames>>,
    /// A frame from one: up to JOINED_MAX (K228 step 3), on the heap.
    frame: alloc::boxed::Box<[u8]>,
    /// Which of them rang since: its doorbell to take off the channel
    /// (`Frames::ready`) - the only system call on that way, so that a
    /// busy ring is read with none (K228 step 6).
    rung: [bool; CARDS_MAX],
    shared: Arc<Shared>,
    streams: alloc::vec::Vec<Option<Stream>>,
    /// Each stream's rings, if it has them (K210).
    rings: alloc::vec::Vec<Option<StreamRings>>,
    /// A record's bytes on their way to a stream's ring.
    record: alloc::boxed::Box<[u8]>,
    /// A program's channel was full: try again at this tick.
    retry: Option<u64>,
    /// Its own: frames the driver had no room for, whether the driver
    /// seemed stuck, frames dropped on purpose (K35's test) and the dice.
    lost: u64,
    stuck: bool,
    loss: u8,
    dice: u64,
    /// Its connector (net-fast-4): TCP_CONNECT_RINGED asked of it
    /// straight, by programs given the other end's copies; and where it
    /// looks for a free port next.
    connects: Handle,
    next_port: u16,
}

/// The most connections taken off a connector at one turn (net-fast-4):
/// the rest at the next, which is then no wait.
const CONNECTS_AT_ONCE: usize = 16;

/// A request the service died serving `deaths` times (K148): answered
/// BAD_REQUEST if it came with somewhere to answer, the rest of what came
/// with it closed.
fn refuse_deadly(deaths: u64, handles: &[Handle]) {
    println!("[net] a request it died serving {deaths} times: refused");
    if let Some(&reply) = handles.first() {
        answer(reply, &[protocol::BAD_REQUEST]);
    }
    for &extra in handles.iter().skip(1) {
        let _ = taaj::close(extra);
    }
}

/// TCP_CONNECT_RINGED's or TCP_CONNECT6_RINGED's address and port.
fn connect_ringed_decode(request: &[u8]) -> Option<(Ip, u16)> {
    let (to, length, port) = protocol::connect_ringed_decode(request)?;
    let to = if length == 4 { Ip::V4(Ipv4([to[0], to[1], to[2], to[3]])) } else { Ip::from_ipv6(Ipv6(to)) };
    Some((to, port))
}

/// A shard thread's frames from the cards (K228, k228-rest-1): up to
/// FRAMES_AT_ONCE from each card's ring of its own, each received by its
/// stack - a segment for a connection on another shard handed on to
/// that shard's queue there, as the control thread hands on a card's
/// (`Stack::receive_on`), so that where a card put a frame never decides
/// where it is served. Whether any came. A driver gone: its ring let go
/// (the control thread listens to the next, and hands its rings on).
/// Only TCP segments come here (`abi::nic::is_tcp_segment`, the
/// driver's choice); anything else is dropped, as not this thread's.
/// A ring that `rung` (its channel woke the thread): its doorbells taken
/// off the channel once it is empty, and its driver's going seen.
fn take_from_cards(receives: &mut [Option<Frames>], rung: &mut [bool; CARDS_MAX], stack: &mut Stack, frame: &mut [u8], counted: &[AtomicU64; CARDS_MAX], wire: &mut Card<'_>, ms: u64) -> bool {
    let mut any = false;
    for (on, slot) in receives.iter_mut().enumerate() {
        let Some(frames) = slot else { continue };
        for _ in 0..FRAMES_AT_ONCE {
            if !frames.pending() && !(core::mem::take(&mut rung[on]) && frames.ready()) {
                break;
            }
            // Ready with nothing in the ring: its doorbell channel closed -
            // the driver let this ring go (a failed doorbell) or is gone.
            // The ring let go here too, or its closed channel would wake
            // this thread for ever; its frames come through the control
            // thread now.
            if !frames.pending() {
                *slot = None;
                break;
            }
            match frames.next_checked_until(frame, 0) {
                Ok(Some((length, checked))) => {
                    any = true;
                    if let Some(count) = counted.get(on) {
                        count.fetch_add(1, Ordering::Relaxed);
                    }
                    // Dropped on purpose (K35's test), as the control
                    // thread drops a card's frames.
                    if wire.loses() || !abi::nic::is_tcp_segment(&frame[..length]) {
                        continue;
                    }
                    let _ = stack.receive_on(on, &frame[..length], checked, ms, wire);
                }
                Ok(None) => break,
                Err(_) => {
                    *slot = None;
                    break;
                }
            }
        }
    }
    any
}

impl ShardThread {
    /// The thread: its turns, for as long as the service runs (it ends
    /// with the process).
    fn run(mut self) {
        let Ok(port) = taaj::port_create() else {
            println!("[net] shard {}: no port to wait on", self.s);
            return;
        };
        let mut bindings = Bindings { port, armed: alloc::collections::BTreeMap::new() };
        let mut wanted: alloc::vec::Vec<(u64, Handle)> = alloc::vec::Vec::new();
        let shared = Arc::clone(&self.shared);
        let card = &shared.cards;
        loop {
            let now = taaj::ticks();
            let ms = now * MS_PER_TICK;
            self.loss = shared.loss.load(Ordering::Relaxed);
            // The control thread's tables, if changed (a route, a lease).
            self.stack.refresh();
            self.orders(card, now);
            // Its queue: the segments for its connections - from a card,
            // handed on, and this machine's to itself - in batches (K228),
            // and its programs given what came, which may send more to
            // itself: a few rounds, and the rest after the next wait,
            // which is then no wait.
            // And the segments the cards handed it straight (K228), in
            // the same batches.
            for _ in 0..8 {
                let mut wire = Card { cards: card, lost: &mut self.lost, stuck: &mut self.stuck, loss: (self.loss, &mut self.dice), bells: &shared.bells, own: self.s };
                self.stack.begin_batch();
                let any = self.stack.serve(QUEUE_AT_ONCE, ms, &mut wire);
                let from_cards = take_from_cards(&mut self.receives, &mut self.rung, &mut self.stack, &mut self.frame, &shared.frames_in, &mut wire, ms);
                self.stack.end_of_batch(ms, &mut wire);
                if !any && !from_cards {
                    break;
                }
                self.pump(card, now);
            }
            {
                let mut wire = Card { cards: card, lost: &mut self.lost, stuck: &mut self.stuck, loss: (self.loss, &mut self.dice), bells: &shared.bells, own: self.s };
                self.stack.tick(ms, &mut wire, &mut |_| {});
            }
            self.pump(card, now);
            // For INFO, on the control thread.
            self.stack.publish();
            shared.lost[self.s].store(self.lost, Ordering::Relaxed);

            wanted.clear();
            self.watched(&mut wanted);
            bindings.update(&wanted);
            let timer = self.stack.next_timer().map(|ms| ms.div_ceil(MS_PER_TICK));
            // Frames already in a ring of its own come without a doorbell
            // while it is awake (as the control thread's): no wait then.
            let ringed = self.receives.iter().flatten().any(Frames::pending);
            let asleep = !ringed && self.receives.iter().flatten().fold(true, |all, f| f.sleep() && all);
            let deadline = if self.stack.has_looped() || !asleep { now } else { timer.into_iter().chain(self.retry).min().unwrap_or(u64::MAX) };
            let mut keys = [0u64; 1];
            let waited = taaj::port_wait(port, &mut keys, Some(deadline));
            for f in self.receives.iter().flatten() {
                f.awake();
            }
            let key = match waited {
                Ok(Some(_)) => {
                    bindings.armed.remove(&keys[0]);
                    keys[0]
                }
                Ok(None) => continue,
                Err(error) => {
                    println!("[net] shard {}: cannot wait: {error:?}", self.s);
                    return;
                }
            };
            let now = taaj::ticks();
            match key {
                // (What was put on its queue, or ordered: the next turn
                // looks.)
                KEY_BELL => shared.bells[self.s].heard(),
                KEY_CONNECTS => self.connects(card, now),
                // (Frames in a ring of its own: the next turn takes them,
                // and the doorbell with them.)
                key if KEY_FRAMES_OF.contains(&key) => {
                    if let Some(on) = KEY_FRAMES_OF.iter().position(|&k| k == key) {
                        self.rung[on] = true;
                    }
                }
                key => {
                    if let Some(Watched::Stream(n)) = Watched::of(key) {
                        self.stream(n, card, now);
                    }
                }
            }
        }
    }

    /// What the control thread ordered: connections to make.
    fn orders(&mut self, card: &Cards, now: u64) {
        loop {
            let Some(order) = self.shared.orders[self.s].lock().pop_front() else { return };
            match order {
                Order::Connect { port, to, to_port, reply, channel, rings } => self.make(card, now, port, to, to_port, reply, channel, rings),
                Order::Receives { on, frames } => {
                    if self.receives.len() <= on {
                        self.receives.resize_with(on + 1, || None);
                    }
                    self.receives[on] = frames;
                }
            }
        }
    }

    /// A connection from `port` here (set aside: `Stack::claim_tcp_port`)
    /// to `to_port` on `to`, for the program at the other end of
    /// `channel`, told on `reply` when it is made or why it is not.
    #[allow(clippy::too_many_arguments)]
    fn make(&mut self, card: &Cards, now: u64, port: u16, to: Ip, to_port: u16, reply: Handle, channel: Handle, rings: bool) {
        let mut wire = Card { cards: card, lost: &mut self.lost, stuck: &mut self.stuck, loss: (self.loss, &mut self.dice), bells: &self.shared.bells, own: self.s };
        let made = self.stack.tcp_connect(port, to, to_port, now * MS_PER_TICK, &mut wire);
        // (Counted by the connection itself now, if made.)
        self.stack.unreserve_port(port);
        match made {
            // The answer comes when the connection is made, or is known
            // not to be (`pump`).
            Ok(n) => self.streams[n] = Some(Stream { channel, connecting: Some(reply), shut: false, end_told: false, ringed: Ringed::No, rings_in_answer: rings }),
            Err(why) => {
                let _ = taaj::close(channel);
                answer(reply, &[if why == Sent::NoRoute { protocol::NO_ROUTE } else { protocol::NO_ROOM }]);
            }
        }
    }

    /// Connections asked of it straight (net-fast-4: its connector), up
    /// to CONNECTS_AT_ONCE: each on a port whose connection is its own -
    /// one that lands on another shard (one in 10,000 with four) ordered
    /// of that shard's thread, as the control thread orders it.
    fn connects(&mut self, card: &Cards, now: u64) {
        // The tables as they are now (a route, a lease): ports are hashed
        // by the address the routes send from.
        self.stack.refresh();
        // Any message whole (a longer one would stay first on the channel,
        // refused each time, and the connector would serve nothing more).
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        for _ in 0..CONNECTS_AT_ONCE {
            // Only what is there: a receive waits.
            if !matches!(taaj::poll(&[self.connects]), Ok(Some(_))) {
                return;
            }
            let Ok((length, count)) = taaj::receive(self.connects, &mut message, &mut handles) else { return };
            let (asked, given) = (&message[..length.min(message.len())], &handles[..count.min(handles.len())]);
            // Under K148's record, as the control thread's requests: one
            // this service died serving twice is refused, on either way.
            let shared = Arc::clone(&self.shared);
            let mut record = shared.crashes.lock();
            if let Err(deaths) = servicefile::crashes::guarded(record.as_mut(), asked, || self.connect_asked(asked, given, card, now)) {
                refuse_deadly(deaths, given);
            }
        }
    }

    /// One request on its connector (net-fast-4): a connection made, or
    /// refused.
    fn connect_asked(&mut self, asked: &[u8], given: &[Handle], card: &Cards, now: u64) {
        let (Some((to, to_port)), &[reply, channel]) = (connect_ringed_decode(asked), given) else {
            // Not a request: answered if there is somewhere to answer.
            for &handle in given.iter().skip(1) {
                let _ = taaj::close(handle);
            }
            if let Some(&reply) = given.first() {
                answer(reply, &[protocol::BAD_REQUEST]);
            }
            return;
        };
        let Some(port) = self.stack.claim_tcp_port(Some(self.s), to, to_port, &mut self.next_port) else {
            let _ = taaj::close(channel);
            answer(reply, &[protocol::NO_ROOM]);
            return;
        };
        let s = self.stack.shard_of(port, to, to_port);
        if s == self.s {
            self.make(card, now, port, to, to_port, reply, channel, true);
        } else {
            self.shared.orders[s].lock().push_back(Order::Connect { port, to, to_port, reply, channel, rings: true });
            self.shared.bells[s].ring();
        }
    }

    /// What to wait on: its streams (as `Service::watched` says of the
    /// rest), and its doorbell.
    fn watched(&self, wanted: &mut alloc::vec::Vec<(u64, Handle)>) {
        let streams = self.streams.iter().enumerate().filter_map(|(n, stream)| {
            let stream = stream.as_ref()?;
            let room = self.stack.tcp(n).map_or(0, |connection| connection.writable());
            let watched = match stream.ringed {
                // Its answer, then its doorbells and its going - never
                // its bytes, which are in the ring (K210). Once it has
                // gone, nothing: the channel is closed.
                Ringed::Offered => true,
                Ringed::Yes => self.rings[n].as_ref().is_some_and(|rings| !rings.gone),
                Ringed::No => stream.shut || room >= protocol::STREAM_DATA_MAX,
            };
            // A connection being made: its channel watched too, for its
            // program's going (k203-threads-2's review: unwatched, a
            // connect given up held its place until the SYN's 31 s of
            // tries were over). Nothing is taken from it until it is made
            // (`stream`).
            (stream.connecting.is_some() || watched).then_some((stream.channel, Watched::Stream(n)))
        });
        wanted.extend(streams.map(|(handle, what)| (what.key(), handle)));
        wanted.push((KEY_BELL, self.shared.bells[self.s].heard));
        wanted.push((KEY_CONNECTS, self.connects));
        // Its rings of frames received, each card's (K228).
        for (on, frames) in self.receives.iter().enumerate() {
            if let (Some(frames), Some(&key)) = (frames, KEY_FRAMES_OF.get(on)) {
                wanted.push((key, frames.channel()));
            }
        }
    }

    /// Stream `n`'s program has sent something - bytes to send, or "no
    /// more" - or has gone. Bytes up to MESSAGES_AT_ONCE messages
    /// (net-drain-1), each only while the connection has room for a
    /// whole one - the rule that makes a program wait for the network
    /// (`watched`) holds for each, not only the first.
    fn stream(&mut self, n: usize, card: &Cards, now: u64) {
        if let Some(stream) = self.streams[n].as_ref().filter(|stream| stream.connecting.is_some()) {
            // Being made: only its program's going is looked for, nothing
            // taken (a receive into no room takes no message: a message
            // there says BufferTooSmall). Gone - the connect given up,
            // the program ended - the connection is cut off and its place
            // given back at once, its answer channel closed.
            // (Looked at first: with nothing there, a receive would wait.)
            if !waiting(stream.channel) || !matches!(taaj::receive(stream.channel, &mut [], &mut []), Err(Error::PeerClosed)) {
                return;
            }
            let (channel, reply) = (stream.channel, stream.connecting);
            let mut wire = Card { cards: card, lost: &mut self.lost, stuck: &mut self.stuck, loss: (self.loss, &mut self.dice), bells: &self.shared.bells, own: self.s };
            let _ = taaj::close(channel);
            if let Some(reply) = reply {
                let _ = taaj::close(reply);
            }
            self.streams[n] = None;
            self.rings[n] = None;
            self.stack.tcp_abort(n, now * MS_PER_TICK, &mut wire);
            return;
        }
        for taken in 0..MESSAGES_AT_ONCE {
            if taken > 0 {
                let Some(stream) = self.streams[n].as_ref() else { return };
                let room = self.stack.tcp(n).map_or(0, |connection| connection.writable());
                // (Rings: the bytes are there, not in messages - a
                // doorbell a turn is enough.)
                let more = stream.ringed == Ringed::No && !stream.shut && room >= protocol::STREAM_DATA_MAX;
                if !more || !waiting(stream.channel) {
                    return;
                }
            }
            self.stream_message(n, card, now);
        }
    }

    /// One message of stream `n`'s, or its program's going.
    fn stream_message(&mut self, n: usize, card: &Cards, now: u64) {
        let Some(stream) = self.streams[n].as_mut() else { return };
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let mut wire = Card { cards: card, lost: &mut self.lost, stuck: &mut self.stuck, loss: (self.loss, &mut self.dice), bells: &self.shared.bells, own: self.s };
        match taaj::receive(stream.channel, &mut message, &mut handles) {
            Ok((length, count)) => {
                for &handle in &handles[..count] {
                    let _ = taaj::close(handle);
                }
                match (&message[..length], stream.ringed) {
                    // (It is only taken from the channel when the
                    // connection has room for a whole message.)
                    ([protocol::STREAM_DATA, data @ ..], Ringed::No) if !stream.shut => {
                        self.stack.tcp_write(n, data, now * MS_PER_TICK, &mut wire);
                    }
                    ([protocol::STREAM_END], Ringed::No) if !stream.shut => {
                        stream.shut = true;
                        self.stack.tcp_shutdown(n, now * MS_PER_TICK, &mut wire);
                    }
                    // The program's answer to the rings (K210).
                    ([protocol::STREAM_RINGS, taken @ (1 | 2)], Ringed::Offered) => {
                        stream.ringed = Ringed::Yes;
                        // 2: it follows grown rings (net-fast-2); one
                        // that says 1 keeps the first for good.
                        if let Some(rings) = self.rings[n].as_mut() {
                            rings.grown = *taken == 1;
                        }
                    }
                    ([protocol::STREAM_RINGS, _], Ringed::Offered) => {
                        stream.ringed = Ringed::No;
                        self.rings[n] = None;
                    }
                    // A doorbell: `pump`, next, looks at the rings.
                    _ => {}
                }
            }
            // The program has gone, with its rings: what it wrote in
            // them is still sent (`pump`), then the connection closed.
            Err(_) if stream.ringed == Ringed::Yes && self.rings[n].is_some() => {
                let _ = taaj::close(stream.channel);
                if let Some(rings) = self.rings[n].as_mut() {
                    rings.gone = true;
                }
            }
            // The program has gone: what it wrote is still sent, and
            // the connection closed in order - by the stack alone.
            Err(_) => {
                let _ = taaj::close(stream.channel);
                self.streams[n] = None;
                self.rings[n] = None;
                self.stack.tcp_close(n, now * MS_PER_TICK, &mut wire);
            }
        }
    }

    /// Passes on what the connections have for their programs: that a
    /// connection is made, the bytes that arrived, that the other side
    /// is done, that it is over. Called after anything that may have
    /// changed a connection - a frame, the clock, a program's message.
    fn pump(&mut self, card: &Cards, now: u64) {
        let ms = now * MS_PER_TICK;
        let mut wire = Card { cards: card, lost: &mut self.lost, stuck: &mut self.stuck, loss: (self.loss, &mut self.dice), bells: &self.shared.bells, own: self.s };
        self.retry = None;

        // New connections, to the listeners that will take them - those
        // of its shard's (K203 step 3), under the listeners' lock.
        let shared = Arc::clone(&self.shared);
        let mut listeners = shared.listeners.lock();
        for listener in listeners.iter_mut().flatten() {
            let wanted = listener.wanted;
            while listener.wanted > 0 {
                let Some((n, from, from_port)) = self.stack.tcp_accept(listener.port) else { break };
                // From an IPv6 machine, to a program listening for
                // IPv4's alone: nobody here for it.
                let message = match (listener.six, from) {
                    (true, from) => {
                        let mut message = [0u8; protocol::DATAGRAM6_HEADER];
                        let _ = protocol::datagram6_encode(&mut message, from.to_ipv6().0, from_port, &[]);
                        message.to_vec()
                    }
                    (false, Ip::V4(from)) => {
                        let mut message = [0u8; protocol::DATAGRAM_HEADER];
                        let _ = protocol::datagram_encode(&mut message, from.0, from_port, &[]);
                        message.to_vec()
                    }
                    (false, Ip::V6(_)) => {
                        self.stack.tcp_abort(n, ms, &mut wire);
                        continue;
                    }
                };
                listener.wanted -= 1;
                // The rings first on the channel (K210), before the
                // program has it - or, to a ringed listener (net-fast-4),
                // with it, taken as given.
                let mut offered = None;
                let mut ringed = Ringed::No;
                let handed = taaj::channel_create().and_then(|(ours, theirs)| {
                    let sent = if listener.ringed {
                        match StreamRings::make() {
                            Some((mut rings, memory)) => {
                                rings.grown = false;
                                let sent = taaj::send(listener.channel, &message, &[theirs, memory]);
                                if sent.is_ok() {
                                    (offered, ringed) = (Some(rings), Ringed::Yes);
                                } else {
                                    let _ = taaj::close(memory);
                                }
                                sent
                            }
                            None => taaj::send(listener.channel, &message, &[theirs]),
                        }
                    } else {
                        offered = StreamRings::offer(ours);
                        if offered.is_some() {
                            ringed = Ringed::Offered;
                        }
                        taaj::send(listener.channel, &message, &[theirs])
                    };
                    sent.map(|()| ours).inspect_err(|_| {
                        let _ = taaj::close(ours);
                        let _ = taaj::close(theirs);
                    })
                });
                match handed {
                    Ok(ours) => {
                        self.rings[n] = offered;
                        self.streams[n] = Some(Stream { channel: ours, connecting: None, shut: false, end_told: false, ringed, rings_in_answer: false });
                    }
                    // Its program is not reading, or has gone (which
                    // `listener` will notice): nobody to give it to.
                    Err(_) => self.stack.tcp_abort(n, ms, &mut wire),
                }
            }
            if listener.wanted != wanted {
                keep_listener(&shared, listener);
            }
        }

        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        for n in 0..TCP_CONNECTIONS {
            let Some(mut stream) = self.streams[n] else { continue };
            let Some((state, failure)) = self.stack.tcp(n).map(|connection| (connection.state(), connection.failure())) else {
                continue;
            };
            // Over: the program is told why (if it was not by both
            // sides saying so), its channel closed, and the stack may
            // forget the connection.
            let over = |stack: &mut Stack, wire: &mut Card<'_>, stream: &Stream, status: Option<u8>| {
                if let Some(status) = status {
                    let _ = taaj::send(stream.channel, &[protocol::STREAM_FAILED, status], &[]);
                }
                let _ = taaj::close(stream.channel);
                stack.tcp_close(n, ms, wire);
            };
            let status = failure.map(|failure| match failure {
                Failure::Refused => protocol::REFUSED,
                Failure::Reset => protocol::RESET,
                Failure::TimedOut => protocol::TIMED_OUT,
                Failure::Unreachable => protocol::UNREACHABLE,
                Failure::AddressGone => protocol::ADDRESS_GONE,
            });
            if let Some(reply) = stream.connecting {
                match state {
                    State::SynSent | State::SynReceived => continue,
                    State::Closed => {
                        answer(reply, &[status.unwrap_or(protocol::RESET)]);
                        over(&mut self.stack, &mut wire, &stream, None);
                        self.streams[n] = None;
                        continue;
                    }
                    _ if stream.rings_in_answer => {
                        // The rings in the answer (net-fast-4), taken as
                        // given: no message for them on the channel, and
                        // no answer to wait for. No memory for them: the
                        // answer alone, and the stream in messages.
                        let [low, high] = self.stack.tcp_local_port(n).unwrap_or(0).to_le_bytes();
                        stream.ringed = Ringed::No;
                        match StreamRings::make() {
                            Some((mut rings, memory)) => {
                                rings.grown = false;
                                if taaj::send(reply, &[protocol::OK, low, high], &[memory]).is_ok() {
                                    stream.ringed = Ringed::Yes;
                                    self.rings[n] = Some(rings);
                                } else {
                                    // Its program gone: its channel says so next.
                                    let _ = taaj::close(memory);
                                }
                                let _ = taaj::close(reply);
                            }
                            None => answer(reply, &[protocol::OK, low, high]),
                        }
                        stream.connecting = None;
                    }
                    _ => {
                        // The rings first on the channel (K210), before
                        // the program knows the connection is made.
                        let offered = StreamRings::offer(stream.channel);
                        stream.ringed = if offered.is_some() { Ringed::Offered } else { Ringed::No };
                        self.rings[n] = offered;
                        let [low, high] = self.stack.tcp_local_port(n).unwrap_or(0).to_le_bytes();
                        answer(reply, &[protocol::OK, low, high]);
                        stream.connecting = None;
                    }
                }
            }
            match stream.ringed {
                // Nothing passed on until the program has answered.
                Ringed::Offered => {
                    if state == State::Closed {
                        over(&mut self.stack, &mut wire, &stream, status);
                        self.rings[n] = None;
                        self.streams[n] = None;
                    } else {
                        self.streams[n] = Some(stream);
                    }
                    continue;
                }
                Ringed::Yes => {
                    let channel = stream.channel;
                    let Some(rings) = self.rings[n].as_mut() else { continue };
                    let out = rings.send_out(&mut self.stack, &mut wire, n, &mut stream, channel, ms);
                    if rings.gone {
                        // Its channel closed already: the connection
                        // closed once all the ring held is sent (or
                        // cut off, if the ring was wrong).
                        let sent = out != Ok(false);
                        if out.is_err() {
                            self.stack.tcp_abort(n, ms, &mut wire);
                        } else if sent || state == State::Closed {
                            self.stack.tcp_close(n, ms, &mut wire);
                        }
                        if sent || state == State::Closed {
                            self.rings[n] = None;
                            self.streams[n] = None;
                        } else {
                            self.streams[n] = Some(stream);
                        }
                        continue;
                    }
                    // Over once all that arrived is in the ring, and
                    // the end: if the ring is full, the program says
                    // when it has read some.
                    let room = out.and_then(|_| rings.send_in(&mut self.stack, &mut wire, n, &mut stream, channel, &mut self.record, ms));
                    if room.is_err() {
                        // The program wrote in a ring what cannot be:
                        // cut off.
                        let _ = taaj::send(stream.channel, &[protocol::STREAM_FAILED, protocol::RESET], &[]);
                        let _ = taaj::close(stream.channel);
                        self.stack.tcp_abort(n, ms, &mut wire);
                        self.rings[n] = None;
                        self.streams[n] = None;
                        continue;
                    }
                    if room == Ok(true) && state == State::Closed {
                        over(&mut self.stack, &mut wire, &stream, status);
                        self.rings[n] = None;
                        self.streams[n] = None;
                    } else {
                        self.streams[n] = Some(stream);
                    }
                    continue;
                }
                Ringed::No => {}
            }
            // What arrived, a message at a time, for as long as the
            // program's channel takes it.
            let mut full = false;
            let mut gone = false;
            loop {
                let count = self.stack.tcp_peek(n, &mut message[1..]);
                if count == 0 {
                    break;
                }
                message[0] = protocol::STREAM_DATA;
                match taaj::send(stream.channel, &message[..1 + count], &[]) {
                    Ok(()) => self.stack.tcp_consume(n, count, ms, &mut wire),
                    Err(Error::QueueFull) => full = true,
                    Err(_) => gone = true,
                }
                if full || gone {
                    break;
                }
            }
            let finished = self.stack.tcp(n).is_some_and(|connection| connection.finished());
            if finished && !stream.end_told && !full && !gone {
                match taaj::send(stream.channel, &[protocol::STREAM_END], &[]) {
                    Ok(()) => stream.end_told = true,
                    Err(Error::QueueFull) => full = true,
                    Err(_) => gone = true,
                }
            }
            if gone {
                over(&mut self.stack, &mut wire, &stream, None);
                self.streams[n] = None;
            } else if full {
                // Nothing says when a channel has room again: look
                // again at the next tick.
                self.retry = Some(now + 1);
                self.streams[n] = Some(stream);
            } else if state == State::Closed {
                over(&mut self.stack, &mut wire, &stream, status);
                self.streams[n] = None;
            } else {
                self.streams[n] = Some(stream);
            }
        }
    }

}

impl Service {

    /// MDNS_BIND (mdns-1): the mDNS socket, "net.mdns"'s only, one at a
    /// time; the groups taken on every interface from now on. Not kept in
    /// the hold (K59): after a restart mdnsd finds its channel closed and
    /// asks again.
    fn bind_mdns(&mut self, reply: Handle, channel: Handle, asker: Asker) {
        let status = if !net::ports::may_bind_mdns(asker) {
            protocol::NOT_ALLOWED
        } else if self.mdns.is_some() {
            // (One whose program has gone is closed when its channel
            // says so - `mdns_message` - and then another may be made:
            // mdnsd, started again, asks until it is.)
            protocol::IN_USE
        } else {
            protocol::OK
        };
        if status != protocol::OK {
            let _ = taaj::close(channel);
            return answer(reply, &[status]);
        }
        self.mdns = Some(channel);
        self.stack.set_mdns(true);
        println!("[net] Multicast DNS: the groups 224.0.0.251 and ff02::fb taken");
        answer(reply, &[protocol::OK]);
    }

    /// A message on the mDNS socket's channel: an MdnsDatagram to send
    /// out of the interface it names, with TTL 255 - to the group it
    /// names, or to one machine on port 5353's behalf; anything else
    /// dropped. Or its program's going.
    fn mdns_message(&mut self, card: &Cards, now: u64) {
        let Some(channel) = self.mdns else { return };
        for _ in 0..MESSAGES_AT_ONCE {
            if !waiting(channel) {
                return;
            }
            let mut message = [0u8; abi::MESSAGE_MAX as usize];
            let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
            match taaj::receive(channel, &mut message, &mut handles) {
                Ok((length, count)) => {
                    for &handle in &handles[..count] {
                        let _ = taaj::close(handle);
                    }
                    let Some(datagram) = protocol::mdns_datagram_decode(&message[..length]) else { continue };
                    let address = Ip::from_ipv6(Ipv6(datagram.address));
                    // Its flag and its address agree (review 1, finding 10).
                    if datagram.group != (address == Ip::V4(Ipv4::MDNS) || address == Ip::V6(Ipv6::MDNS)) {
                        continue;
                    }
                    let to = match address {
                        // The group it names, or one machine - no other
                        // group, and not everyone.
                        Ip::V4(to) if to == Ipv4::MDNS => Ip::V4(to),
                        Ip::V6(to) if to == Ipv6::MDNS => Ip::V6(to),
                        Ip::V4(to) if to.is_multicast() || to == Ipv4::BROADCAST || to == Ipv4::NONE => continue,
                        Ip::V6(to) if to.is_multicast() || to.is_unspecified() => continue,
                        to => to,
                    };
                    let mut wire = Card { cards: card, lost: &mut self.lost, stuck: &mut self.stuck, loss: (self.loss, &mut self.dice), bells: &self.shared.bells, own: usize::MAX };
                    self.stack.send_udp_as(usize::from(datagram.interface), 255, net::MDNS_PORT, to, datagram.port, datagram.data, now * MS_PER_TICK, &mut wire);
                }
                Err(_) => return self.close_mdns(),
            }
        }
    }

    fn bind(&mut self, asked: u16, reply: Handle, channel: Handle, asker: Asker, six: bool) {
        let admin = asker == Asker::Admin;
        let taken = |sockets: &[Option<Socket>; SOCKETS], port: u16| sockets.iter().flatten().any(|socket| socket.port == port);
        let refuse = |status: u8| {
            let _ = taaj::close(channel);
            answer(reply, &[status]);
        };
        if !net::ports::may_bind(asked, if admin { Asker::Admin } else { Asker::Net }) {
            return refuse(protocol::NOT_ALLOWED);
        }
        let Some(slot) = self.sockets.iter().position(|socket| socket.is_none()) else {
            return refuse(protocol::NO_ROOM);
        };
        let port = if asked != 0 {
            if taken(&self.sockets, asked) {
                return refuse(protocol::IN_USE);
            }
            asked
        } else {
            // Any free one: the next not in use, going round. (There
            // are far more ports than sockets: one is always free.)
            while taken(&self.sockets, self.next_port) {
                self.next_port = self.next_port.checked_add(1).unwrap_or(FIRST_FREE_PORT);
            }
            let port = self.next_port;
            self.next_port = port.checked_add(1).unwrap_or(FIRST_FREE_PORT);
            port
        };
        // Who bound it, and whether by number (K305 review B3, S12):
        // "net.ssh" binds as "net" does. (Opened to the firewall before it
        // is put in its slot: the slot's borrow is kept's, below.)
        let numbered = asked != 0;
        if numbered {
            self.stack.set_opened(net::firewall::UDP, port, admin, true);
            self.said_plain(net::firewall::UDP, port, admin);
        }
        let socket = self.sockets[slot].insert(Socket { port, channel, six, admin, numbered, unkept: false });
        keep_socket(&self.shared, socket);
        let [low, high] = port.to_le_bytes();
        answer(reply, &[protocol::OK, low, high]);
    }

    /// `request`, unless it is one this service died serving twice
    /// (K148): that is refused. (The sockets' and connections' own
    /// channels, and the frames from the wire, are not looked at: a hash
    /// of every byte that comes by would cost more than it gives.)
    fn request_that_lives(&mut self, request: &[u8], handles: &[Handle], card: &Cards, now: u64, asker: Asker) {
        // (The record's lock outermost: nothing else is held here, nor
        // where a shard's thread takes it.)
        let shared = Arc::clone(&self.shared);
        let mut record = shared.crashes.lock();
        if let Err(deaths) = servicefile::crashes::guarded(record.as_mut(), request, || self.request(request, handles, card, now, asker)) {
            refuse_deadly(deaths, handles);
        }
    }

    /// One message on a request channel: "net"'s, "net.ssh"'s (sshd-k7:
    /// "net"'s, and a listener on port 22), or "net.admin"'s (K56).
    fn request(&mut self, request: &[u8], handles: &[Handle], card: &Cards, now: u64, asker: Asker) {
        // "net.mdns" (mdns-1): its socket and the interfaces, nothing
        // else - no TCP, no other port, no ping, no name server.
        if !net::ports::may_ask(asker, request.first().copied().unwrap_or(0), &[protocol::MDNS_BIND, protocol::INTERFACES, protocol::INFO6]) {
            if let Some(&reply) = handles.first() {
                answer(reply, &[protocol::NOT_ALLOWED]);
            }
            for &extra in handles.iter().skip(1) {
                let _ = taaj::close(extra);
            }
            return;
        }
        let admin = asker == Asker::Admin;
        match (request, handles) {
            // Frames dropped on purpose (K35's test of a lossy network).
            (&[protocol::LOSS_SET, percent], &[reply]) => {
                if !admin {
                    answer(reply, &[protocol::NOT_ALLOWED]);
                } else if percent > protocol::LOSS_MAX {
                    answer(reply, &[protocol::BAD_REQUEST]);
                } else {
                    self.loss = percent;
                    self.shared.loss.store(percent, Ordering::Relaxed);
                    println!("[net] {percent} frames in a hundred dropped on purpose from now on, each way");
                    answer(reply, &[protocol::OK]);
                }
            }
            ([protocol::FILTER_GET], &[reply]) => {
                // (An administrator's only: a try waits up to 100 ms.)
                if admin {
                    let _ = self.wall_ready();
                }
                let mut message = [0u8; 1 + protocol::FILTER_RULES_MAX * protocol::FilterRule::SIZE];
                let rules = self.stack.filter();
                for (n, rule) in rules.iter().enumerate() {
                    let rule = protocol::FilterRule { address: rule.from.0, prefix: rule.prefix, protocol: rule.protocol, port: rule.port };
                    message[1 + n * protocol::FilterRule::SIZE..][..protocol::FilterRule::SIZE].copy_from_slice(&rule.to_bytes());
                }
                answer(reply, &message[..1 + rules.len() * protocol::FilterRule::SIZE]);
            }
            ([protocol::FILTER_SET, rules @ ..], &[reply]) => {
                let decoded: Option<alloc::vec::Vec<Rule>> = rules
                    .chunks(protocol::FilterRule::SIZE)
                    .map(|bytes| protocol::FilterRule::from_bytes(bytes).map(|rule| Rule { from: Ipv4(rule.address), prefix: rule.prefix, protocol: rule.protocol, port: rule.port }))
                    .collect();
                let status = match decoded {
                    _ if !admin => protocol::NOT_ALLOWED,
                    None => protocol::BAD_REQUEST,
                    _ if !self.wall_ready() => protocol::TIMED_OUT,
                    Some(rules) if self.stack.set_filter(&rules) => {
                        println!("[net] the filter has {} rules now", rules.len());
                        protocol::OK
                    }
                    Some(_) => protocol::NO_ROOM,
                };
                answer(reply, &[status]);
            }
            // The stateful firewall (K305). Changing it is net.admin's;
            // its flows too (review S10: everyone's connections are not
            // every program's to see).
            (&[protocol::FIREWALL_SET, policy, ref rules @ ..], &[reply]) => {
                let status = if !admin {
                    protocol::NOT_ALLOWED
                } else if rules.len() % protocol::FIREWALL_RULE_SIZE != 0 {
                    protocol::BAD_REQUEST
                } else if rules.len() / protocol::FIREWALL_RULE_SIZE > protocol::FIREWALL_RULES_MAX {
                    protocol::NO_ROOM
                } else if !self.wall_ready() {
                    protocol::TIMED_OUT
                } else {
                    let decoded: Option<alloc::vec::Vec<_>> = rules.as_chunks::<{ protocol::FIREWALL_RULE_SIZE }>().0.iter().map(|bytes| net::firewall::Rule::from_bytes(bytes)).collect();
                    match (net::firewall::Policy::from_byte(policy), decoded) {
                        (Some(policy), Some(rules)) => {
                            let count = rules.len();
                            match self.stack.set_firewall(net::firewall::Config { policy, rules }) {
                                Ok(()) => {
                                    println!("[net] firewall: {count} rule{} now, listeners {}", if count == 1 { "" } else { "s" }, net::firewall::text::listeners_word(policy.listeners));
                                    self.said_closed.clear();
                                    protocol::OK
                                }
                                Err(_) => protocol::BAD_REQUEST,
                            }
                        }
                        _ => protocol::BAD_REQUEST,
                    }
                };
                answer(reply, &[status]);
            }
            ([protocol::FIREWALL_GET], &[reply]) => {
                if admin {
                    let _ = self.wall_ready();
                }
                let mut message = alloc::vec![protocol::OK];
                match self.stack.firewall() {
                    Some((config, hits)) => {
                        // While /etc/firewall is not read yet, the policy in
                        // force is the waiting `listeners closed` (S9); what
                        // an administrator reads back and sets again is the
                        // built-in one, not that.
                        let mut policy = config.policy;
                        if let Wall::Waiting { .. } = self.wall {
                            policy.listeners = net::firewall::Config::default_config().policy.listeners;
                        }
                        message.push(policy.to_byte());
                        message.push(config.rules.len() as u8);
                        for rule in &config.rules {
                            message.extend_from_slice(&rule.to_bytes());
                        }
                        for hit in hits {
                            message.extend_from_slice(&hit.to_le_bytes());
                        }
                    }
                    // (Off: never, once the service has started; as "all
                    // let in", no rules.)
                    None => message.extend_from_slice(&[net::firewall::Policy { listeners: net::firewall::Listeners::All, log: false }.to_byte(), 0]),
                }
                answer(reply, &message);
            }
            ([protocol::FIREWALL_STATUS], &[reply]) => {
                let mut message = alloc::vec![protocol::OK];
                for count in self.stack.firewall_counts().to_array() {
                    message.extend_from_slice(&count.to_le_bytes());
                }
                answer(reply, &message);
            }
            (&[protocol::FIREWALL_FLOWS, a, b, c, d], &[reply]) => {
                if !admin {
                    answer(reply, &[protocol::NOT_ALLOWED]);
                } else {
                    let from = u32::from_le_bytes([a, b, c, d]) as usize;
                    let (flows, next) = self.stack.firewall_flows(from, protocol::FIREWALL_FLOWS_AT_ONCE, taaj::ticks() * MS_PER_TICK);
                    let next = next.and_then(|next| u32::try_from(next).ok()).unwrap_or(0);
                    let mut message = alloc::vec![protocol::OK];
                    message.extend_from_slice(&next.to_le_bytes());
                    for flow in &flows {
                        message.extend_from_slice(&flow.to_bytes());
                    }
                    answer(reply, &message);
                }
            }
            ([protocol::INFO], &[reply]) => {
                // And after the Info, the shards (K203 step 3): how many,
                // and each one's connections, two bytes each
                // (`taaj::net::Net::shards`; a program that knows only the
                // Info reads its bytes alone).
                let mut message = [0u8; 1 + Info::SIZE + taaj::net::SHARDS_INFO];
                message[0] = protocol::OK;
                message[1..=Info::SIZE].copy_from_slice(&self.info().to_bytes());
                let shards = self.stack.shards().min(taaj::net::SHARDS_INFO_MAX);
                message[1 + Info::SIZE] = shards as u8;
                for s in 0..shards {
                    let load = u16::try_from(self.stack.shard_load(s)).unwrap_or(u16::MAX);
                    message[2 + Info::SIZE + 2 * s..][..2].copy_from_slice(&load.to_le_bytes());
                }
                answer(reply, &message[..2 + Info::SIZE + 2 * shards]);
            }
            ([protocol::PING, ..], &[reply]) => match Ping::from_bytes(request) {
                Some(ping) => self.ping(Ip::V4(Ipv4(ping.to)), ping.sequence, ping.length, ping.wait, reply, card, now),
                None => answer(reply, &[protocol::BAD_REQUEST]),
            },
            ([protocol::PING6, ..], &[reply]) => match protocol::Ping6::from_bytes(request) {
                Some(ping) => self.ping(Ip::from_ipv6(Ipv6(ping.to)), ping.sequence, ping.length, ping.wait, reply, card, now),
                None => answer(reply, &[protocol::BAD_REQUEST]),
            },
            // K59's test: answered, then this service ends; init starts
            // another, which takes back the sockets and listeners.
            (&[protocol::RESTART], &[reply]) => {
                if admin {
                    answer(reply, &[protocol::OK]);
                    self.ending = true;
                } else {
                    answer(reply, &[protocol::NOT_ALLOWED]);
                }
            }
            // K148's test: dead, with this request in the record.
            (&[protocol::CRASH], &[reply]) => {
                if admin {
                    panic!("[net] asked to crash (abi::net::CRASH)");
                }
                answer(reply, &[protocol::NOT_ALLOWED]);
            }
            // /etc/hosts (hosts-1): its addresses for the name, if any.
            ([protocol::HOSTS, name @ ..], &[reply]) => match core::str::from_utf8(name) {
                Ok(name) if !name.is_empty() && name.len() <= protocol::HOSTS_NAME_MAX => {
                    let mut message = alloc::vec![protocol::OK];
                    net::hosts::encode(&self.hosts_lookup(name), &mut message);
                    answer(reply, &message);
                }
                _ => answer(reply, &[protocol::BAD_REQUEST]),
            },
            // /etc/hosts's name for an address (dns6-1), if any.
            (&[protocol::HOSTS_NAME, ref address @ ..], &[reply]) if address.len() == 16 => {
                let address = Ip::from_ipv6(Ipv6(address.try_into().unwrap_or([0; 16])));
                let mut message = alloc::vec![protocol::OK];
                if let Some(name) = self.hosts_file().and_then(|hosts| hosts.name_of(address)) {
                    // A name longer than a name can be is no name.
                    if name.len() <= net::dns::NAME_MAX + 1 {
                        message.extend_from_slice(name.as_bytes());
                    }
                }
                answer(reply, &message);
            }
            ([protocol::INTERFACES], &[reply]) => {
                let mut message = alloc::vec![protocol::OK];
                for (on, config) in self.stack.interfaces().iter().enumerate() {
                    let interface = protocol::Interface {
                        mac: config.mac,
                        address: config.address.0,
                        prefix: config.prefix,
                        gateway: config.gateway.0,
                        mtu: (net::stack::FRAME_MAX - 14) as u16,
                        up: self.link_up.get(on).copied().unwrap_or(false),
                        frames_in: self.frames_in.get(on).copied().unwrap_or(0) + self.shared.frames_in.get(on).map_or(0, |n| n.load(Ordering::Relaxed)),
                        frames_out: card.lock().get(on).map_or(0, Nic::sent),
                    };
                    message.extend_from_slice(&interface.to_bytes());
                }
                answer(reply, &message);
            }
            ([protocol::ROUTES], &[reply]) => {
                let mut message = alloc::vec![protocol::OK];
                for line in self.stack.table() {
                    let kind = match line.kind {
                        RouteKind::Default => protocol::ROUTE_DEFAULT,
                        RouteKind::Network => protocol::ROUTE_NETWORK,
                        RouteKind::Set => protocol::ROUTE_SET,
                    };
                    let origin = match line.origin {
                        RouteOrigin::Link => protocol::ORIGIN_LINK,
                        RouteOrigin::Dhcp => protocol::ORIGIN_DHCP,
                        RouteOrigin::Admin => protocol::ORIGIN_ADMIN,
                    };
                    let route = protocol::Route { network: line.network.0, prefix: line.prefix, via: line.via.0, interface: line.interface as u8, kind, origin };
                    message.extend_from_slice(&route.to_bytes());
                }
                answer(reply, &message);
            }
            (&[protocol::ROUTE_ADD, a, b, c, d, prefix, e, f, g, h, interface], &[reply]) => {
                let route = RouteRule { network: Ipv4([a, b, c, d]), prefix, via: Ipv4([e, f, g, h]), interface: usize::from(interface) };
                // The right first: nothing is changed for a channel without it.
                // Then /etc/network read (net-keep-1): its routes would
                // replace this one.
                let status = if !admin {
                    protocol::NOT_ALLOWED
                } else if !self.kept_ready() {
                    protocol::TIMED_OUT
                } else {
                    match self.stack.add_route(route) {
                        Ok(()) => {
                            let via = if route.via == Ipv4::NONE { alloc::string::String::from("straight") } else { alloc::format!("by way of {}", route.via) };
                            println!("[net] a route set: {}/{} {via}, out of interface {interface}", route.network, prefix);
                            protocol::OK
                        }
                        Err(RouteRefused::NoRoom) => protocol::NO_ROOM,
                        Err(_) => protocol::BAD_REQUEST,
                    }
                };
                answer(reply, &[status]);
            }
            (&[protocol::ROUTE_REMOVE, a, b, c, d, prefix], &[reply]) => {
                let network = Ipv4([a, b, c, d]);
                let status = if !admin {
                    protocol::NOT_ALLOWED
                } else if !self.kept_ready() {
                    // (/etc/network first, as ROUTE_ADD: net-keep-1.)
                    protocol::TIMED_OUT
                } else if self.stack.remove_route(network, prefix) {
                    println!("[net] the route to {network}/{prefix} taken away");
                    protocol::OK
                } else {
                    protocol::NO_SUCH_ROUTE
                };
                answer(reply, &[status]);
            }
            (&[protocol::GATEWAY_SET, interface, a, b, c, d], &[reply]) => {
                let gateway = Ipv4([a, b, c, d]);
                let on = usize::from(interface);
                let status = if !admin {
                    protocol::NOT_ALLOWED
                } else if !self.kept_ready() {
                    // (/etc/network first, as ROUTE_ADD: net-keep-1.)
                    protocol::TIMED_OUT
                } else if gateway.0 == protocol::GATEWAY_FROM_DHCP {
                    match self.stack.forget_gateway(on) {
                        Ok(()) => {
                            println!("[net] interface {interface}'s router is its lease's again: {}", self.stack.learned_gateway(on));
                            protocol::OK
                        }
                        Err(_) => protocol::BAD_REQUEST,
                    }
                } else {
                    match self.stack.set_gateway(on, gateway) {
                        Ok(()) if gateway == Ipv4::NONE => {
                            println!("[net] no router on interface {interface} from now on: no default by way of it");
                            protocol::OK
                        }
                        Ok(()) => {
                            println!("[net] interface {interface}'s router is {gateway} from now on");
                            protocol::OK
                        }
                        Err(_) => protocol::BAD_REQUEST,
                    }
                };
                // An interface set by hand for good: its new router in
                // the hold too, so that a restart keeps it (net-keep-1's
                // third design review, nit 2). Not during a trial: the
                // trial's end decides.
                if status == protocol::OK && self.addressing.manual(on) && self.addressing.describe(on, 0).trial_left == 0 {
                    self.hold_way(on);
                }
                answer(reply, &[status]);
            }
            // An interface's address by hand or DHCP's, maybe on trial
            // (settings-net-1): `net::addressing` decides, here it is done.
            (&[protocol::ADDRESS_SET, on, mode, a, b, c, d, prefix, e, f, g, h, i, j, k, l, low, high], &[reply]) => {
                let on = usize::from(on);
                let trial = u16::from_le_bytes([low, high]);
                let wanted = match mode {
                    protocol::ADDRESSING_DHCP => Some(net::addressing::Wanted::Dhcp),
                    protocol::ADDRESSING_MANUAL => Some(net::addressing::Wanted::Manual(net::addressing::Manual { address: Ipv4([a, b, c, d]), prefix, router: Ipv4([e, f, g, h]), name_server: Ipv4([i, j, k, l]) })),
                    _ => None,
                };
                let status = match wanted {
                    // The right first, before anything is looked at.
                    _ if !admin => protocol::NOT_ALLOWED,
                    None => protocol::BAD_REQUEST,
                    // Not before /etc/network is read (net-keep-1): the
                    // late read would set its lines over this.
                    _ if !self.kept_ready() => protocol::TIMED_OUT,
                    Some(wanted) => match self.addressing.set(admin, on, self.stack.interfaces().len(), wanted, trial, now * MS_PER_TICK, self.before(on)) {
                        Ok(()) => {
                            let on_trial = if trial > 0 { alloc::format!(", on trial for {trial} s") } else { alloc::string::String::new() };
                            match wanted {
                                net::addressing::Wanted::Manual(manual) => {
                                    self.set_by_hand(on, manual);
                                    println!("[net] interface {on} is {}/{} by hand, router {}, name server {}{on_trial}", manual.address, manual.prefix, manual.router, manual.name_server);
                                }
                                net::addressing::Wanted::Dhcp => {
                                    // An admin's `route default` let go too:
                                    // the lease's router is the one now (a
                                    // lease on another network would leave
                                    // it unreachable). A trial puts it back.
                                    let _ = self.stack.forget_gateway(on);
                                    self.dhcp_due[on] = true;
                                    println!("[net] interface {on}'s address is DHCP's again: asking{on_trial}");
                                }
                            }
                            // For good: its way left for a restart (K59,
                            // net-keep-1's `manual.N`).
                            if trial == 0 {
                                self.hold_way(on);
                            }
                            protocol::OK
                        }
                        Err(refused) => addressing_status(refused),
                    },
                };
                answer(reply, &[status]);
            }
            (&[protocol::ADDRESS_CONFIRM, on, keep], &[reply]) => {
                let on = usize::from(on);
                // A trial whose end has passed is not kept (TIMED_OUT),
                // though not undone yet: `addressing_tick` undoes it at
                // the loop's next turn, at once (`next_timer`).
                // keep is 1 or 0; anything else is no answer to act on -
                // refused before the trial is touched (the right first).
                let asked = match keep {
                    0 | 1 => self.addressing.confirm(admin, on, self.stack.interfaces().len(), keep == 1, now * MS_PER_TICK),
                    _ if !admin => Err(net::addressing::Refused::NotAllowed),
                    _ => Err(net::addressing::Refused::Bad(None)),
                };
                let status = match asked {
                    Ok(None) => {
                        println!("[net] interface {on}'s new address kept");
                        self.hold_way(on);
                        protocol::OK
                    }
                    Ok(Some(before)) => {
                        self.undone(on, before, "undone");
                        protocol::OK
                    }
                    Err(refused) => addressing_status(refused),
                };
                answer(reply, &[status]);
            }
            // Whether /etc/network has been read (net-keep-1): a program
            // keeping an interface's setting asks first - before, net's
            // view of the interfaces is not yet the file's, and keeping it
            // would write that over the file (the design's first review,
            // B1). "net.admin"'s only, the right first: the try waits up to
            // 100 ms (its second review, R3). Given up on, it is not read
            // in this run: UNREACHABLE (its third review, nit 1), though
            // changes are taken again.
            ([protocol::KEEP_READY], &[reply]) => {
                let status = if !admin {
                    protocol::NOT_ALLOWED
                } else if !self.kept_ready() {
                    protocol::TIMED_OUT
                } else if self.keep == net::kept::Reading::GivenUp {
                    protocol::UNREACHABLE
                } else {
                    protocol::OK
                };
                answer(reply, &[status]);
            }
            ([protocol::ADDRESSING], &[reply]) => {
                let mut message = alloc::vec![protocol::OK];
                for on in 0..self.stack.interfaces().len() {
                    let said = self.addressing.describe(on, now * MS_PER_TICK);
                    let (lease_server, lease_seconds) = said.lease.map_or(([0; 4], 0), |lease| (lease.server.0, lease.seconds));
                    let mode = if said.manual { protocol::ADDRESSING_MANUAL } else { protocol::ADDRESSING_DHCP };
                    // HOTPLUG's order: the USB adapter, the Wi-Fi station,
                    // the WireGuard tunnel.
                    let card = match self.hot_slots.iter().position(|slot| *slot == Some(on)) {
                        Some(0) => protocol::CARD_USB,
                        Some(WG) => protocol::CARD_TUNNEL,
                        Some(_) => protocol::CARD_WIFI,
                        None => protocol::CARD_FIXED,
                    };
                    message.extend_from_slice(&protocol::Addressing { mode, card, trial_left: said.trial_left, name_server: said.name_server.0, lease_server, lease_seconds }.to_bytes());
                }
                answer(reply, &message);
            }
            ([protocol::INFO6], &[reply]) => {
                let mut message = [0u8; 1 + 32 + protocol::INFO6_ADDRESSES_MAX * protocol::INFO6_ADDRESS];
                message[0] = protocol::OK;
                let length = self.info6().write(&mut message[1..]);
                answer(reply, &message[..1 + length]);
            }
            (&[protocol::TIME_SYNC, a, b, c, d, low, high], &[reply]) => {
                if admin {
                    self.time_sync(Ipv4([a, b, c, d]), u16::from_le_bytes([low, high]), Some(reply), card, now);
                } else {
                    answer(reply, &[protocol::NOT_ALLOWED]);
                }
            }
            ([protocol::MDNS_BIND], &[reply, channel]) => self.bind_mdns(reply, channel, asker),
            (&[protocol::UDP_BIND, low, high], &[reply, channel]) => self.bind(u16::from_le_bytes([low, high]), reply, channel, asker, false),
            (&[protocol::UDP_BIND6, low, high], &[reply, channel]) => self.bind(u16::from_le_bytes([low, high]), reply, channel, asker, true),
            (&[protocol::TCP_LISTEN, low, high], &[reply, channel]) => self.listen(u16::from_le_bytes([low, high]), reply, channel, asker, false),
            (&[protocol::TCP_LISTEN6, low, high], &[reply, channel]) => self.listen(u16::from_le_bytes([low, high]), reply, channel, asker, true),
            // net-fast-4's: rings with each connection, several asked at once.
            (&[protocol::TCP_LISTEN_RINGED, low, high], &[reply, channel]) => self.listen_ringed(u16::from_le_bytes([low, high]), reply, channel, asker, false),
            (&[protocol::TCP_LISTEN6_RINGED, low, high], &[reply, channel]) => self.listen_ringed(u16::from_le_bytes([low, high]), reply, channel, asker, true),
            ([protocol::TCP_CONNECT_RINGED | protocol::TCP_CONNECT6_RINGED, ..], &[reply, channel]) => match connect_ringed_decode(request) {
                Some((to, port)) => self.connect(to, port, reply, channel, true),
                None => {
                    let _ = taaj::close(channel);
                    answer(reply, &[protocol::BAD_REQUEST]);
                }
            },
            (&[protocol::TCP_CONNECTOR], &[reply]) => {
                // The shards' threads in turn, one to each program that
                // asks (as SO_REUSEPORT spreads connections over threads).
                let s = self.next_connector % SHARDS;
                self.next_connector = self.next_connector.wrapping_add(1);
                match taaj::duplicate(self.connectors[s], taaj::rights::SEND | taaj::rights::TRANSFER) {
                    Ok(connector) => {
                        if taaj::send(reply, &[protocol::OK], &[connector]).is_err() {
                            let _ = taaj::close(connector);
                        }
                        let _ = taaj::close(reply);
                    }
                    Err(_) => answer(reply, &[protocol::NO_ROOM]),
                }
            }
            ([protocol::TCP_CONNECT | protocol::TCP_CONNECT6, ..], &[reply, channel]) => {
                let to = protocol::connect_decode(request)
                    .map(|(to, port)| (Ip::V4(Ipv4(to)), port))
                    .or_else(|| protocol::connect6_decode(request).map(|(to, port)| (Ip::from_ipv6(Ipv6(to)), port)));
                match to {
                    Some((to, port)) => self.connect(to, port, reply, channel, false),
                    None => {
                        let _ = taaj::close(channel);
                        answer(reply, &[protocol::BAD_REQUEST]);
                    }
                }
            }
            // Not a request: answered if there is somewhere to answer,
            // and whatever else came with it is not kept.
            (_, handles) => {
                for &handle in handles.iter().skip(1) {
                    let _ = taaj::close(handle);
                }
                if let Some(&reply) = handles.first() {
                    answer(reply, &[protocol::BAD_REQUEST]);
                }
            }
        }
    }

    /// Socket `n` has something: datagrams to send, or its program
    /// has gone. Up to MESSAGES_AT_ONCE of them, while more are there
    /// (net-drain-1): one a turn left a fast program's queue to trickle
    /// out after it, its port bound until the last.
    fn socket(&mut self, n: usize, card: &Cards, now: u64) {
        for taken in 0..MESSAGES_AT_ONCE {
            let Some(socket) = self.sockets[n] else { return };
            // (The first is there: the port said so.)
            if taken > 0 && !waiting(socket.channel) {
                return;
            }
            self.socket_message(n, socket, card, now);
        }
    }

    /// One message of socket `n`'s, or its program's going.
    fn socket_message(&mut self, n: usize, socket: Socket, card: &Cards, now: u64) {
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        match taaj::receive(socket.channel, &mut message, &mut handles) {
            Ok((length, count)) => {
                // (Handles are not part of a datagram.)
                for &handle in &handles[..count] {
                    let _ = taaj::close(handle);
                }
                let decoded = if socket.six {
                    protocol::datagram6_decode(&message[..length]).map(|(to, port, data)| (Ip::from_ipv6(Ipv6(to)), port, data))
                } else {
                    protocol::datagram_decode(&message[..length]).map(|(to, port, data)| (Ip::V4(Ipv4(to)), port, data))
                };
                // No group (mdns-1): an ordinary socket speaking for the
                // machine in the mDNS group, or any other, is not let.
                let group = |to: &Ip| match to {
                    Ip::V4(to) => to.is_multicast(),
                    Ip::V6(to) => to.is_multicast(),
                };
                if let Some((to, port, data)) = decoded.filter(|(to, _, _)| !group(to)) {
                    let mut wire = Card { cards: card, lost: &mut self.lost, stuck: &mut self.stuck, loss: (self.loss, &mut self.dice), bells: &self.shared.bells, own: usize::MAX };
                    // What became of it is counted by the stack; the
                    // program is not told, as on any network.
                    self.stack.send_udp(socket.port, to, port, data, now * MS_PER_TICK, &mut wire);
                }
            }
            Err(_) => self.close_socket(n),
        }
    }
}

/// How many messages are taken from one socket's or stream's channel
/// before anyone else gets a turn (net-drain-1), as FRAMES_AT_ONCE for
/// the card: a few, so that a fast program's queue (CHANNEL_QUEUE_MAX,
/// 32) is emptied in four turns, not 32 - and no more, so that a
/// program sending all it can does not keep the others waiting. The
/// port hands its channels out in turn, each re-armed after its turn,
/// so each busy channel gets this many before any gets more.
const MESSAGES_AT_ONCE: usize = 8;

/// Whether a message (or the channel's closing) waits on `channel`: a
/// receive would not wait.
fn waiting(channel: Handle) -> bool {
    matches!(taaj::poll(&[channel]), Ok(Some(_)))
}

// Who may bind or listen on which port is `net::ports`'s (K56; sshd-k7's
// "net.ssh"), host-tested there; its line is abi's.
const _: () = assert!(net::ports::PORTS_FOR_ALL == protocol::PORTS_FOR_ALL);

/// Asks the card's driver for this service's frames, for as long as it
/// takes: a driver being replaced answers when the new one runs. Both
/// ways through shared rings (K54), where the driver takes them.
///
/// With a ring to send through for each shard's thread (K203 step 5),
/// as many as the driver took: for `Cards::set_sends`; and a ring of
/// frames received for each (K228, k228-rest-1): for
/// `Shared::hand_receives` - the card asked to steer each connection to
/// its shard's queue pair by `key` (RSS) when there are several.
fn listen(card: &mut Nic, key: &[u8; net::stack::RSS_KEY]) -> Listened {
    loop {
        if let Ok(listened) = card.listen_rings(&TYPES, SHARDS, SHARDS, (SHARDS > 1).then_some(key), true) {
            if listened.steered {
                println!("[net] the card steers each connection to its shard's queue pair (RSS)");
            }
            return listened;
        }
        taaj::sleep(10);
    }
}

fn main() -> i64 {
    let (Some(requests), Some(registry)) = (taaj::startup_handle(0), taaj::startup_handle(1)) else {
        println!("[net] started without its channels");
        return 1;
    };
    // "net.admin"'s requests (K56), if init gave them.
    let mut admin_requests = taaj::startup_handle(2);
    // "net.ssh"'s (sshd-k7), if init gave them: the 7th grant of
    // net.service, after the crash record and the hold.
    let mut ssh_requests = taaj::startup_handle(6);
    // "net.mdns"'s (mdns-1), if init gave them: the 8th grant, after
    // net.ssh's.
    let mut mdns_requests = taaj::startup_handle(7);
    // The cards (K57): the first, and a second if there is one - or none
    // yet: a machine whose network is a USB adapter alone (net-usb-1)
    // waits for one, its first interface kept for it.
    let mut card: alloc::vec::Vec<Nic> = Services::new(registry).lookup("nic").ok().map(Nic::new).into_iter().collect();
    let described = match card.first().map(Nic::info) {
        Some(Ok(info)) => Some(info),
        // The name there, its channel closed: init has no card for it
        // (and keeps none of its requests) - as no name at all.
        Some(Err(taaj::nic::NicError::Unreachable(Error::PeerClosed))) | None => {
            card.clear();
            println!("[net] no network card's driver: waiting for a USB adapter (nic.usb)");
            None
        }
        Some(Err(error)) => {
            println!("[net] {}", error.describe());
            return 3;
        }
    };
    let mac = described.map_or([0; 6], |described| described.address);
    // Where the connections' numbering starts is a secret (K29): a key
    // from the kernel's random numbers, which nobody on the wire can
    // guess. Without them, the clock and the card - which anyone on the
    // wire can - and it is said. (Before the card is listened to: the
    // key it steers by is made from it, K228.)
    let mut secret = [0u8; net::stack::SECRET];
    if taaj::random(&mut secret).is_err() {
        println!("[net] no random numbers from the kernel: connections' first numbers can be guessed");
        secret[..8].copy_from_slice(&taaj::ticks().to_le_bytes());
        secret[8..14].copy_from_slice(&mac);
    }
    let rss_key = net::stack::rss_key(&secret);
    let mut first_sends = alloc::vec::Vec::new();
    let mut first_receives = alloc::vec::Vec::new();
    let mut frames: alloc::vec::Vec<Option<Frames>> = alloc::vec::Vec::new();
    for first in card.iter_mut() {
        let listened = listen(first, &rss_key);
        frames.push(Some(listened.frames));
        first_sends.push(listened.sends);
        first_receives.push(listened.receives);
    }
    // What the card does itself (K58).
    let offloads = described.map_or(0, |described| described.offloads);
    // What its threads share (K203 step 3).
    let shared = Arc::new(Shared {
        cards: Cards::new(card),
        listeners: taaj::sync::Mutex::new([None; LISTENERS]),
        hold: Hold::find(),
        bells: (0..SHARDS).filter_map(|_| Bell::new()).collect(),
        orders: (0..SHARDS).map(|_| taaj::sync::Mutex::new(VecDeque::new())).collect(),
        lost: (0..SHARDS).map(|_| AtomicU64::new(0)).collect(),
        loss: AtomicU8::new(0),
        frames_in: core::array::from_fn(|_| AtomicU64::new(0)),
        unkept: core::sync::atomic::AtomicBool::new(false),
        crashes: taaj::sync::Mutex::new(taaj::crash_record().map(|(crashes, died)| {
            if let Some((hash, deaths)) = died {
                println!("[net] the last one died serving a request ({hash:016x}), its death number {deaths}");
            }
            crashes
        })),
    });
    if shared.bells.len() < SHARDS {
        println!("[net] no channels for its threads' doorbells");
        return 4;
    }
    let card = &shared.cards;
    for (on, sends) in first_sends.into_iter().enumerate() {
        card.set_sends(on, sends);
    }
    for (on, receives) in first_receives.into_iter().enumerate() {
        shared.hand_receives(on, receives);
    }

    let mut service = Service {
        // No address until DHCP has said (K30): asked from 0.0.0.0.
        stack: Stack::with_shards(Config { mac, address: Ipv4::NONE, prefix: 0, gateway: Ipv4::NONE }, SHARDS),
        dns: Ipv4::NONE,
        dhcp: [None, None, None, None],
        sockets: [None; SOCKETS],
        mdns: None,
        shared: Arc::clone(&shared),
        next_tcp_port: FIRST_FREE_PORT,
        connectors: alloc::vec::Vec::new(),
        next_connector: 0,
        pings: [None; PINGS],
        identifier: taaj::process_id() as u16,
        next_port: FIRST_FREE_PORT,
        no_such_port: 0,
        not_taken: 0,
        lost: 0,
        stuck: false,
        system: taaj::startup_handle(3),
        time: None,
        time_keep: None,
        link_up: [described.is_some_and(|described| described.link_up), false, false, false],
        offered: [described.map_or(0, |described| described.offloads), 0, 0, 0],
        frames_in: [0; CARDS_MAX],
        loss: 0,
        dice: taaj::ticks() | 1,
        link_look: taaj::ticks() + LINK_LOOK,
        groups_told: None,
        said6: alloc::vec::Vec::new(),
        registry,
        hot_slots: [None; HOTPLUGS],
        wg_placeholder: None,
        hosts: None,
        ending: false,
        keep_again_at: 0,
        addressing: net::addressing::Table::default(),
        dhcp_due: [false; CARDS_MAX],
        wall: Wall::Settled,
        said_closed: alloc::collections::BTreeSet::new(),
        keep: net::kept::Reading::Read,
        kept: net::kept::Kept::default(),
        from_hold: [false; CARDS_MAX],
    };

    service.stack.seed(secret);
    // The firewall (K305), before any frame is taken or DHCP asked - and,
    // after a restart, before the sockets and listeners are taken back.
    service.wall_start(taaj::ticks());
    // The interfaces kept by hand (net-keep-1): read now, before any
    // DHCP is asked; each card's line applied at its own addressing
    // below.
    service.kept_start(taaj::ticks());
    // The sockets and listeners the last process had (K59).
    service.take_back();
    // What the card does, the stack leaves to it (K58).
    if let Some(first) = card.lock().first() {
        service.stack.set_offloads(offloads_of(first, offloads));
    }
    if offloads != 0 {
        // (Of up to 64 KiB through the rings, K228 step 2.)
        let large = service.stack.offloads_on(0).large;
        let does = [
            (abi::nic::OFFLOAD_CHECKSUM, "finishes checksums"),
            (abi::nic::OFFLOAD_CHECKED, "checks them"),
            (abi::nic::OFFLOAD_SEGMENT, if large { "cuts segments of up to 64 KiB" } else { "cuts segments" }),
            (abi::nic::OFFLOAD_JOINED, "joins segments coming in"),
        ];
        let said: alloc::vec::Vec<&str> = does.iter().filter(|(bit, _)| offloads & bit != 0).map(|(_, what)| *what).collect();
        println!("[net] the card {}", said.join(", "));
    }

    // An address (K30): the network's, or the fixed one - once there is
    // a card to ask on.
    if let Some(described) = described {
        let Some(first) = frames[0].as_mut() else { return 3 };
        // By hand, as the last one had it or as /etc/network keeps it
        // (net-keep-1): no DHCP asked, no lease's name server or time
        // server.
        let by_hand = service.start_way(0, mac);
        // The last one's lease, if this service was started again and
        // it has time left (dhcp-renew-1): gone on with, as the network
        // knows it is this machine's; else the network asked.
        let kept = if by_hand { None } else { service.kept_lease(0, mac) };
        let taken = match kept {
            Some(kept) => Some(kept),
            None if by_hand => None,
            None => service.ask_dhcp(card, 0, first),
        };
        let lease = taken.map(|(lease, _)| lease);
        match taken {
            Some((lease, start)) => {
                service.lease_taken(0, lease, start);
                // A kept lease is asked to be kept (INIT-REBOOT), as after
                // the link came back: the card may be on another network
                // by now (the review of dhcp-renew-1). Not waited for.
                if let (Some(_), Some(client)) = (kept, service.dhcp[0].as_mut()) {
                    client.link_up(taaj::ticks() * MS_PER_TICK);
                }
            }
            None if by_hand => {}
            None => service.stack.set_config(Config { mac, address: ADDRESS, prefix: PREFIX, gateway: GATEWAY }),
        }
        let (address, prefix, gateway) = (service.stack.config().address, service.stack.config().prefix, service.stack.config().gateway);
        if !by_hand {
            service.dns = lease.and_then(|lease| lease.dns).unwrap_or(Ipv4::NONE);
        }
        // The network's time server, if DHCP named one (K156): the clock set
        // from it now.
        if let Some(server) = lease.and_then(|lease| lease.ntp) {
            let now = taaj::ticks();
            service.time_sync(server, ntp::PORT, None, card, now);
        }
        println!(
            "[net] this machine is {address}/{prefix} on card {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}, with its router at {gateway}{}",
            mac[0],
            mac[1],
            mac[2],
            mac[3],
            mac[4],
            mac[5],
            if described.link_up { "" } else { " - the link is down" }
        );
        match (lease, kept) {
            (Some(lease), Some((_, start))) => println!(
                "[net] the address is DHCP's, kept from the last one: from {}, {}; the name server is {}",
                lease.server,
                left(&lease, start, taaj::ticks() * MS_PER_TICK),
                lease.dns.map_or(alloc::string::String::from("not named"), |dns| alloc::format!("{dns}"))
            ),
            (Some(lease), None) => println!(
                "[net] the address is DHCP's, from {}, {}; the name server is {}",
                lease.server,
                lasting(lease.seconds),
                lease.dns.map_or(alloc::string::String::from("not named"), |dns| alloc::format!("{dns}"))
            ),
            (None, _) if by_hand => println!("[net] the address is set by hand; the name server is {}", service.dns),
            (None, _) => println!("[net] no DHCP server answered: the address is the fixed one"),
        }
    }
    // A second card (K57), if init found one: a second network, its own
    // address from its own DHCP server; the routing table then has both.
    let second = if card.lock().is_empty() { None } else { Services::new(registry).lookup("nic.2").ok() };
    if let Some(second) = second {
        let mut second = Nic::new(second);
        if let Ok(info) = second.info() {
            let Listened { frames: mut listened, sends, receives, .. } = listen(&mut second, &rss_key);
            let offloads = offloads_of(&second, info.offloads);
            let mut cards = card.lock();
            cards.push(second);
            let second_on = cards.len() - 1;
            drop(cards);
            card.set_sends(second_on, sends);
            shared.hand_receives(second_on, receives);
            service.link_up[1] = info.link_up;
            let on = service.stack.add_interface(Config { mac: info.address, address: Ipv4::NONE, prefix: 0, gateway: Ipv4::NONE }).unwrap_or(1);
            // What it does itself (K58): its own, not the first card's.
            service.stack.set_offloads_on(on, offloads);
            if let Some(offered) = service.offered.get_mut(on) {
                *offered = info.offloads;
            }
            // (By hand as for the first card: net-keep-1.)
            let by_hand = service.start_way(on, info.address);
            let kept = if by_hand { None } else { service.kept_lease(on, info.address) };
            let lease = match kept {
                Some(kept) => Some(kept),
                None if by_hand => None,
                None => service.ask_dhcp(card, on, &mut listened),
            };
            frames.push(Some(listened));
            if let Some((lease, start)) = lease {
                service.lease_taken(on, lease, start);
                // (Kept: asked to be kept, as the first card's.)
                if let (Some(_), Some(client)) = (kept, service.dhcp[on].as_mut()) {
                    client.link_up(taaj::ticks() * MS_PER_TICK);
                }
            }
            let config = service.stack.interfaces()[on];
            let mac = info.address;
            println!(
                "[net] and {}/{} on a second card {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}, with its router at {}{}",
                config.address,
                config.prefix,
                mac[0],
                mac[1],
                mac[2],
                mac[3],
                mac[4],
                mac[5],
                config.gateway,
                if lease.is_some() || by_hand { "" } else { " - no DHCP server answered there" }
            );
        }
    }

    // IPv6 (K36), on every card: each checks its link-local address and
    // asks for routers from here on (the stack's clock does it).
    let cards = card.lock().len();
    for on in 0..cards {
        service.stack.enable_ipv6(on, taaj::ticks() * MS_PER_TICK);
    }

    // The connections' threads (K203 step 3): each shard handed to a
    // thread of its own, which serves its queue - the segments the card's
    // frames bring for its connections, handed on by this thread, and this
    // machine's to itself - its connections' clocks and their programs.
    // This thread keeps the rest: the cards, the requests, the sockets,
    // ARP and NDP, the routes. (Its spin locks wait for each other by
    // giving the CPU away.)
    net::sync::set_relax(taaj::yield_now);
    for s in 0..SHARDS {
        let Some(stack) = service.stack.split(s) else {
            println!("[net] shard {s} cannot be split off");
            return 4;
        };
        // Its connector (net-fast-4): the thread keeps one end, programs
        // are given copies of the other.
        let Ok((connects, connector)) = taaj::channel_create() else {
            println!("[net] no connector for shard {s}");
            return 4;
        };
        service.connectors.push(connector);
        let thread = ShardThread {
            s,
            stack,
            receives: alloc::vec::Vec::new(),
            frame: alloc::vec![0u8; abi::nic::JOINED_MAX].into_boxed_slice(),
            rung: [false; CARDS_MAX],
            shared: Arc::clone(&shared),
            streams: (0..TCP_CONNECTIONS).map(|_| None).collect(),
            rings: (0..TCP_CONNECTIONS).map(|_| None).collect(),
            record: alloc::vec![0u8; protocol::STREAM_RECORD_MAX].into_boxed_slice(),
            retry: None,
            lost: 0,
            stuck: false,
            loss: 0,
            dice: (taaj::ticks() | 1).wrapping_mul(s as u64 + 7),
            connects,
            // From the first free port, as the control thread: a port is
            // chosen and set aside under one lock (`claim_tcp_port`), so
            // threads starting at one place never share a port.
            next_port: FIRST_FREE_PORT,
        };
        if taaj::thread::spawn(move || thread.run()).is_err() {
            println!("[net] no thread for shard {s}");
            return 4;
        }
    }
    if SHARDS > 1 {
        println!("[net] connections spread over {SHARDS} shards, each on a thread of its own");
    }

    // A frame from a card: up to JOINED_MAX from one that joins
    // segments (K228 step 3) - on the heap, not the stack.
    let mut frame = alloc::vec![0u8; abi::nic::JOINED_MAX];
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let Ok(port) = taaj::port_create() else {
        println!("[net] no port to wait on");
        return 4;
    };
    let mut bindings = Bindings { port, armed: alloc::collections::BTreeMap::new() };
    // The USB adapter (net-usb-1): looked for at once, then as
    // `net::hotplug` says.
    // And the Wi-Fi station (k218-sim-1), the same way.
    let mut hot: [Hotplug; HOTPLUGS] = core::array::from_fn(|which| Hotplug { which, driver: None, asked: None, next: 0, plug: hotplug::Plug::new() });
    let mut wanted: alloc::vec::Vec<(u64, Handle)> = alloc::vec::Vec::new();
    loop {
        let now = taaj::ticks();
        service.link(card, &mut frames, now);
        service.addressing_tick(card, &mut frames, now);
        service.dhcp_tick(card, now);
        service.tick(card, now);
        service.sync6(card);
        service.time_tick(card, now);
        // What this machine sent itself (K33) that is not a connection's
        // (theirs go to their shards' threads): received as from the
        // card - a few rounds of it, and the rest after the next wait,
        // which is then no wait.
        for _ in 0..8 {
            let mut any = false;
            // A batch (K228): data in order acknowledged at its end, or
            // every second segment. A segment it wrote for itself comes
            // back as checked: its sum was never made (K203).
            service.stack.begin_batch();
            // (With where each came from, K305: a packet put together
            // from a card's pieces is judged as that card's.)
            while let Some(looped) = service.stack.take_looped_from() {
                service.frame_as(0, looped.on, &looped.frame, looped.checked, looped.own, card, now);
                any = true;
            }
            service.end_of_batch(card, now);
            if !any {
                break;
            }
        }

        // The USB adapter's driver, looked for or asked, at its time.
        for one in hot.iter_mut() {
            one.turn(registry, now);
        }

        // The card, a request, a socket, a listener or a stream - or
        // the clock: through the port (K55).
        wanted.clear();
        for (on, listened) in frames.iter().enumerate() {
            if let Some(listened) = listened {
                wanted.push((KEY_FRAMES_OF[on], listened.channel()));
            }
        }
        for one in &hot {
            if let Some(answer) = one.asked {
                wanted.push((HOTPLUG[one.which].2, answer));
            }
        }
        wanted.push((KEY_REQUESTS, requests));
        if let Some(admin) = admin_requests {
            wanted.push((KEY_ADMIN, admin));
        }
        if let Some(ssh) = ssh_requests {
            wanted.push((KEY_SSH, ssh));
        }
        if let Some(mdns) = mdns_requests {
            wanted.push((KEY_MDNS, mdns));
        }
        service.watched(&mut wanted);
        bindings.update(&wanted);
        let mut keys = [0u64; 1];
        // Frames already in a card's ring (K54) come without a doorbell
        // while this service is awake: then only what is ready now is
        // taken from the port, and else those frames. (Looked at in the
        // rings' memory: the port says what came on the channels.)
        let ringed = frames.iter().flatten().any(Frames::pending);
        let asleep = !ringed && frames.iter().flatten().fold(true, |all, f| f.sleep() && all);
        // (The USB adapter's next look, unless an answer is awaited: that
        // comes through the port.)
        let usb_next = hot.iter().map(|one| if one.asked.is_some() { u64::MAX } else { one.next }).min().unwrap_or(u64::MAX);
        // And the keeps and forgets init had no room for (keeper-leak-1).
        if let Some(hold) = service.shared.hold.as_ref().filter(|hold| hold.owed_deadline().is_some_and(|when| now >= when)) {
            hold.flush_owed();
        }
        let forgets = service.shared.hold.as_ref().and_then(Hold::owed_deadline).unwrap_or(u64::MAX);
        // And the keeps that failed (accept-keep-1).
        service.keep_again(now);
        let deadline = if service.stack.has_looped() || !asleep { now } else { service.next_timer().min(usb_next).min(forgets).min(service.keep_again_due()) };
        let waited = taaj::port_wait(port, &mut keys, Some(deadline));
        for f in frames.iter().flatten() {
            f.awake();
        }
        let key = match waited {
            Ok(Some(_)) => {
                // Handed out: asleep until bound again, next turn.
                bindings.armed.remove(&keys[0]);
                keys[0]
            }
            // (Not from the port: its binding stays armed.)
            Ok(None) => match frames.iter().position(|f| f.as_ref().is_some_and(Frames::pending)) {
                Some(on) => KEY_FRAMES_OF[on],
                None => continue,
            },
            Err(error) => {
                println!("[net] cannot wait: {error:?}");
                return 4;
            }
        };
        let now = taaj::ticks();
        match key {
            KEY_USB_INFO | KEY_WLAN_INFO | KEY_WG_INFO => {
                let which = HOTPLUG.iter().position(|&(_, _, k)| k == key).unwrap_or(0);
                let one = &mut hot[which];
                let Some(answer) = one.asked else { continue };
                let change = match Nic::info_answer(answer) {
                    Ok(None) => continue,
                    Ok(Some(info)) => one.plug.answered(info.address, info.link_up),
                    // Dropped unanswered: the driver went, the adapter
                    // with it; another is looked for.
                    Err(_) => one.plug.lost(),
                };
                one.asked = None;
                one.next = now + one.plug.ask_every() / MS_PER_TICK;
                if let Some(driver) = one.driver {
                    service.hot_changed(which, change, driver, card, &mut frames, now);
                }
            }
            key if KEY_FRAMES_OF.contains(&key) => {
                let on = KEY_FRAMES_OF.iter().position(|&k| k == key).unwrap_or(0);
                // A batch (K228), ended below whatever happens in it.
                service.stack.begin_batch();
                for _ in 0..FRAMES_AT_ONCE {
                    let Some(listened) = frames.get_mut(on).and_then(Option::as_mut) else { break };
                    if !listened.ready() {
                        break;
                    }
                    // (A long frame is two messages: the second is on
                    // its way if it is not there yet.)
                    match listened.next_checked_until(&mut frame, now + 2) {
                        Ok(Some((length, checked))) => service.frame(on, &frame[..length], checked, card, now),
                        Ok(None) => {}
                        // The USB adapter's driver has gone (net-usb-1):
                        // it ends when another adapter comes, and answers
                        // nothing until one has - so not waited for here;
                        // its INFO's answer brings the next.
                        Err(_) if service.hot_slots.contains(&Some(on)) => {
                            // (The batch ends first: `hot_changed` may ask
                            // DHCP, which receives, and must not hold an
                            // acknowledgment back while it waits.)
                            service.end_of_batch(card, now);
                            let which = service.hot_slots.iter().position(|&slot| slot == Some(on)).unwrap_or(0);
                            let change = hot[which].plug.lost();
                            if let Some(driver) = hot[which].driver {
                                service.hot_changed(which, change, driver, card, &mut frames, now);
                            }
                            break;
                        }
                        // The driver has gone, and init is starting
                        // another: ask that one.
                        Err(_) => {
                            let listened = listen(&mut card.lock()[on], &rss_key);
                            frames[on] = Some(listened.frames);
                            card.set_sends(on, listened.sends);
                            shared.hand_receives(on, listened.receives);
                            // Its offloads again: large segments only if
                            // the new driver took the rings (K228 step 2).
                            let offered = service.offered.get(on).copied().unwrap_or(0);
                            service.stack.set_offloads_on(on, offloads_of(&card.lock()[on], offered));
                            println!("[net] the card's driver was replaced: listening to the new one");
                            // (Which knows none of the groups.)
                            service.groups_told = None;
                            break;
                        }
                    }
                }
                service.end_of_batch(card, now);
            }
            KEY_REQUESTS => {
                let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
                match taaj::receive(requests, &mut message, &mut handles) {
                    Ok((length, handed)) => service.request_that_lives(&message[..length], &handles[..handed], card, now, Asker::Net),
                    Err(Error::PeerClosed) => return 0, // no clients left, and none can come
                    Err(error) => {
                        println!("[net] cannot receive: {error:?}");
                        return 4;
                    }
                }
            }
            KEY_ADMIN => {
                let Some(admin) = admin_requests else { continue };
                let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
                match taaj::receive(admin, &mut message, &mut handles) {
                    Ok((length, handed)) => service.request_that_lives(&message[..length], &handles[..handed], card, now, Asker::Admin),
                    // Nobody can send on it any more: not waited on.
                    Err(Error::PeerClosed) => admin_requests = None,
                    Err(error) => {
                        println!("[net] cannot receive: {error:?}");
                        return 4;
                    }
                }
            }
            KEY_SSH => {
                let Some(ssh) = ssh_requests else { continue };
                let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
                match taaj::receive(ssh, &mut message, &mut handles) {
                    Ok((length, handed)) => service.request_that_lives(&message[..length], &handles[..handed], card, now, Asker::Ssh),
                    Err(Error::PeerClosed) => ssh_requests = None,
                    Err(error) => {
                        println!("[net] cannot receive: {error:?}");
                        return 4;
                    }
                }
            }
            KEY_MDNS => {
                let Some(mdns) = mdns_requests else { continue };
                let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
                match taaj::receive(mdns, &mut message, &mut handles) {
                    Ok((length, handed)) => service.request_that_lives(&message[..length], &handles[..handed], card, now, Asker::Mdns),
                    Err(Error::PeerClosed) => mdns_requests = None,
                    Err(error) => {
                        println!("[net] cannot receive: {error:?}");
                        return 4;
                    }
                }
            }
            KEY_MDNS_SOCKET => service.mdns_message(card, now),
            key => match Watched::of(key) {
                Some(Watched::Socket(n)) => service.socket(n, card, now),
                Some(Watched::Listener(n)) => service.listener(n, card, now),
                Some(Watched::Stream(_)) | None => {}
            },
        }
        if service.ending {
            // What init's queue had no room for sent first (accept-keep-1):
            // owed, it ended with this process, and the next took back a
            // listener's count from before it - lower than its program's,
            // which then waited in accept for a connection never handed
            // over. The keeps that failed tried once more first (a handle
            // table full, or memory short, may have passed); and the owed
            // list left locked, so a shard's thread lowering a count after
            // the settle waits for the exit rather than owing a keep that
            // ends with it (the review). Only this end: a crash, or a
            // kill by the watchdog, still loses what is owed then.
            service.keep_again_at = 0;
            service.keep_again(taaj::ticks());
            if let Some(hold) = service.shared.hold.as_ref() {
                let left = hold.settle_owed(taaj::ticks() + END_SETTLE_WAIT, true);
                if left > 0 {
                    println!("[net] {left} of its hold's keeps and forgets still found no room in init's queue at its end: they end with this service");
                }
            }
            println!("[net] asked to end (K59's test): its sockets and listeners are in its hold");
            return 5;
        }
    }
}
