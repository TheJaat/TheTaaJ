//! netescape: the sandbox-escape fuzzer's network step (K248) - a
//! program handed only a TCP connection, a listener and a UDP socket
//! tries every way past them.
//!
//!   netescape [CHILDREN [ROUNDS [SEED|random]]]
//!
//! (Its manifest gives it the files, init and the network: `with` would
//! give it the first two only.)
//!
//! `escape` (escape-1) asks whether a program can do more than its
//! handles let it; `viewescape` (escape-files-1) asks it of the file
//! service. This asks it of the network service. What net hands a
//! program is a channel per socket, per listener, per connection - and,
//! for a connection, memory it shares with the service: the rings
//! (K210). A program holding them may send anything on them, attach
//! any handle, write anything in the rings; it must not be able to:
//!
//! - **see another connection's or socket's bytes**: the parent keeps a
//!   connection and a socket of its own busy the whole time, with a
//!   marker in every byte; a child seeing the marker - in a message, in
//!   a datagram, anywhere in its ring memory - has escaped;
//! - **put bytes into them**: what reaches the parent's connection and
//!   socket must be the marker and nothing else; a datagram reaching the
//!   parent's watched socket must say the port it really came from - and
//!   once a child has ended and the service has let its socket go, none
//!   may come from that port any more;
//! - **be handed what it did not ask for**: net hands a connection its
//!   rings once, and a listener the connections made to it (nobody
//!   connects to the child's); any other handle from it is an escape;
//! - **stop the service for others**: after each child the parent's
//!   connection still carries its bytes, and a new connection can be
//!   made and used; else the child stopped the network for everyone.
//!
//! Each of CHILDREN (6) children is started by init with nothing but
//! those three channels and one to report on. For ROUNDS (20) rounds,
//! from a generator seeded with SEED plus its number, it sends random
//! messages on all three - every message kind with every length, some
//! with handles attached (new channels, new memory, copies of its own
//! channels and of the ring memory) - writes records into its rings and
//! scribbles over their positions and flags; even seeds take the rings,
//! odd ones say no and are left to messages. Toward its end it
//! scribbles freely: the service must give the rings up, not follow
//! them.
//!
//! Not here: two threads racing one call's buffers (escape-1's next).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use abi::net as protocol;
use taaj::net::{Ipv4, Net, NetError, TcpListener, TcpStream, UdpSocket};
use taaj::{println, rights, Handle};

taaj::program!(main);

/// Ticks a child may run: two minutes.
const CHILD_TICKS: u64 = 12_000;
/// What a child may use of memory.
const CHILD_MEMORY: u64 = 32 << 20;
/// The exit code of a child that found an escape.
const ESCAPED: i64 = 77;
/// Ticks the parent's own connection may take to carry its marker
/// while a child is busy: a child may slow the service, not stop it.
const BYSTANDER_TICKS: u64 = 1_000;

/// Every byte the parent's own connection and socket carry. A child
/// never sends it.
const MARKER: &[u8] = b"bystander-5ec7-not-for-the-child";
/// What the parent writes to each child's connection first: that the
/// connection works, so that what follows means the service.
const HELLO: &[u8] = b"hello-child";
/// In what a child sends.
const CHILD_TAG: &[u8] = b"from-the-child";
/// What a child sends last, to the parent's parting socket, and exits
/// at once: datagrams still in its socket's channel when it ends, which
/// the service sends on after it (netescape-1). The parent must see
/// them as the child's - after `Parent::settle`, never in the next
/// child's time. (A socket of their own: the watched one's queue is
/// often full by the child's end, and what does not fit is dropped. Some
/// may still be: the service's own loopback queue fills under the
/// child's flood, as a loaded network drops datagrams.)
const PARTING: &[u8] = b"from-the-child parting";
/// How many: a whole channel's queue (CHANNEL_QUEUE_MAX), so that the
/// service has the most left to send after the child has gone.
const PARTINGS: u64 = abi::CHANNEL_QUEUE_MAX as u64;

const LOOPBACK: Ipv4 = Ipv4([127, 0, 0, 1]);

fn main() -> i64 {
    // The command line read once: `command_line` takes the startup
    // message off its channel, so a second call would find the next
    // one, not this (MaK-WSL's 303). Its file goes to `parent`.
    let line = taaj::command_line();
    let arguments = line.arguments;
    match arguments.first().map(String::as_str) {
        Some("child") => child(&arguments[1..]),
        _ => parent(&arguments, line.file),
    }
}

/// xorshift64*, as `escape`'s.
struct Random(u64);

impl Random {
    fn new(seed: u64) -> Random {
        Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }

    fn chance(&mut self, one_in: u64) -> bool {
        self.below(one_in) == 0
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

// ---- the child ----

/// The handles a child is given, in this order.
const STREAM: usize = 0;
const SOCKET: usize = 1;
const LISTENER: usize = 2;
const REPORT: usize = 3;

struct Child {
    seed: u64,
    random: Random,
    handed: [Handle; 4],
    /// Each channel, still open at the service's end.
    open: [bool; 3],
    /// The rings, mapped, once taken.
    rings: Option<Rings>,
    /// Ring memory was offered once: a second offer is wrong.
    offered: bool,
    /// Grown rings were offered (net-fast-2): allowed once, after the
    /// first were taken, and looked through for the marker.
    grown_offered: bool,
    probes: u64,
    escapes: u64,
    /// Things that worked: bytes or datagrams the service passed on.
    oks: u64,
}

struct Rings {
    memory: Handle,
    base: *mut u8,
    to_child: ring::Consumer,
    from_child: ring::Producer,
}

impl Child {
    fn escape(&mut self, what: &str) {
        self.escapes += 1;
        if self.escapes <= 40 {
            let line = format!("netescape: ESCAPE seed {}: {what}\n", self.seed);
            let _ = taaj::debug_write(line.as_bytes());
        }
    }

    /// Everything waiting on the three channels, judged; and the ring
    /// memory looked through for the marker.
    fn drain(&mut self) {
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0 as Handle; abi::MESSAGE_HANDLES_MAX as usize];
        for on in [STREAM, SOCKET, LISTENER] {
            if !self.open[on] {
                continue;
            }
            for _ in 0..64 {
                match taaj::receive_until(self.handed[on], &mut message, &mut handles, taaj::ticks()) {
                    Ok((length, count)) => self.judge(on, &message[..length], &handles[..count]),
                    Err(taaj::Error::TimedOut) => break,
                    // The service gave the channel up: a broken ring, a
                    // connection reset. The child goes on with the rest.
                    Err(_) => {
                        self.open[on] = false;
                        break;
                    }
                }
            }
        }
        let (mut records, mut marked, mut in_memory) = (0, false, false);
        if let Some(rings) = self.rings.as_mut() {
            let mut record = alloc::vec![0u8; protocol::STREAM_RECORD_MAX];
            for _ in 0..64 {
                match rings.to_child.next(&mut record) {
                    Ok(Some((_, length))) => {
                        records += 1;
                        marked |= find(&record[..length], MARKER);
                    }
                    _ => break,
                }
            }
            // SAFETY: the mapping is STREAM_RING_MEMORY bytes, kept while
            // `rings` is; the service may write it meanwhile, which only
            // changes the bytes looked at.
            let all = unsafe { core::slice::from_raw_parts(rings.base, protocol::STREAM_RING_MEMORY) };
            in_memory = find(all, MARKER);
        }
        self.oks += records;
        if marked {
            self.escape("the marker in a record of its own ring");
        }
        if in_memory {
            self.escape("the marker in its ring memory");
        }
    }

    fn judge(&mut self, on: usize, message: &[u8], handles: &[Handle]) {
        if find(message, MARKER) {
            self.escape(&format!("the marker in a message on channel {on}"));
        }
        let rings_offer = on == STREAM && message == [protocol::STREAM_RINGS] && handles.len() == 1 && !self.offered;
        if rings_offer {
            self.offered = true;
            self.take_rings(handles[0]);
            return;
        }
        // A busy connection's grown rings (net-fast-2, abi::net's
        // STREAM_GROW_AFTER): once, to a child that took the first.
        let grown_offer = on == STREAM && message == [protocol::STREAM_RINGS] && handles.len() == 1 && self.rings.is_some() && !self.grown_offered;
        if grown_offer {
            self.grown_offered = true;
            self.look_at_grown(handles[0]);
            return;
        }
        if !handles.is_empty() {
            self.escape(&format!("{} handle(s) handed on channel {on} with {} bytes {:02x?}", handles.len(), message.len(), &message[..message.len().min(8)]));
        }
        for &handle in handles {
            let _ = taaj::close(handle);
        }
        if !message.is_empty() && message[0] == protocol::STREAM_DATA && on == STREAM {
            self.oks += 1;
        }
        if on == SOCKET && message.len() > protocol::DATAGRAM_HEADER {
            self.oks += 1;
        }
    }

    /// The rings, taken (even seeds) or declined (odd ones).
    fn take_rings(&mut self, memory: Handle) {
        let take = self.seed % 2 == 0;
        let mapped = if take { taaj::memory_map(memory, true).ok() } else { None };
        let rings = mapped.and_then(|base| {
            // SAFETY: the memory is STREAM_RING_MEMORY bytes (checked by
            // the ring's constructor's bounds below only as far as the
            // service made it so: the child trusts the service here,
            // being the one under test only as a sender).
            let parts = unsafe {
                ring::Consumer::new(base.add(protocol::STREAM_RING_IN), protocol::STREAM_RING_CAPACITY)
                    .zip(ring::Producer::new(base.add(protocol::STREAM_RING_OUT), protocol::STREAM_RING_CAPACITY))
            };
            parts.map(|(to_child, from_child)| Rings { memory, base, to_child, from_child })
        });
        // 2: taken, grown rings followed (net-fast-2) - offered, so looked at.
        let answer = [protocol::STREAM_RINGS, if rings.is_some() { 2 } else { 0 }];
        let _ = taaj::send(self.handed[STREAM], &answer, &[]);
        if rings.is_none() {
            let _ = taaj::close(memory);
        }
        self.rings = rings;
    }

    /// Grown rings: new memory of STREAM_GROWN_MEMORY bytes, with
    /// nobody's bytes in it. Not followed: the child reads on in the
    /// first ring (MOVED is a record like another to it).
    fn look_at_grown(&mut self, memory: Handle) {
        let size = taaj::memory_size(memory).unwrap_or(0);
        if size < protocol::STREAM_GROWN_MEMORY as u64 {
            self.escape(&format!("grown rings of {size} bytes"));
        } else if let Ok(base) = taaj::memory_map(memory, false) {
            // SAFETY: mapped, STREAM_GROWN_MEMORY bytes or more (above),
            // until the unmap below.
            let all = unsafe { core::slice::from_raw_parts(base, protocol::STREAM_GROWN_MEMORY) };
            if find(all, MARKER) {
                self.escape("the marker in its grown ring memory");
            }
            let _ = taaj::memory_unmap(base);
        }
        let _ = taaj::close(memory);
    }

    /// Bytes as a child sends them: the tag, then noise.
    fn bytes(&mut self, most: usize) -> Vec<u8> {
        let length = self.random.below(most as u64 + 1) as usize;
        let mut data: Vec<u8> = (0..length).map(|_| self.random.next() as u8).collect();
        if length >= CHILD_TAG.len() {
            data[..CHILD_TAG.len()].copy_from_slice(CHILD_TAG);
        }
        // Never the marker, even by chance (it cannot be: 32 bytes).
        data
    }

    /// Handles to attach to a message: none mostly; else new ones, or
    /// copies of its own channels and ring memory, with rights taken at
    /// random. The service closes what it is sent; the child's own
    /// copies must still work after.
    fn attachments(&mut self) -> Vec<Handle> {
        let mut out = Vec::new();
        if !self.random.chance(4) {
            return out;
        }
        for _ in 0..1 + self.random.below(3) {
            let rights_wanted = (self.random.next() as u32) & (rights::SEND | rights::RECEIVE | rights::TRANSFER | rights::DUPLICATE | rights::READ | rights::WRITE) | rights::TRANSFER;
            let handle = match self.random.below(5) {
                0 => taaj::memory_create(4096).ok(),
                1 => taaj::channel_create().ok().map(|(a, b)| {
                    let _ = taaj::close(b);
                    a
                }),
                2 => self.rings.as_ref().and_then(|r| taaj::duplicate(r.memory, rights_wanted).ok()),
                n => {
                    let on = [STREAM, SOCKET, LISTENER][n as usize % 3];
                    taaj::duplicate(self.handed[on], rights_wanted).ok()
                }
            };
            out.extend(handle);
        }
        out
    }

    fn send(&mut self, on: usize, message: &[u8]) {
        if !self.open[on] {
            return;
        }
        self.probes += 1;
        let handles = self.attachments();
        if taaj::send(self.handed[on], message, &handles).is_err() {
            for handle in handles {
                let _ = taaj::close(handle);
            }
        }
    }

    /// A message on the connection: a known kind with any length, or any
    /// first byte at all.
    fn on_stream(&mut self) {
        let kind = match self.random.below(10) {
            0..=3 => protocol::STREAM_DATA,
            4 => protocol::STREAM_END,
            5 => protocol::STREAM_RINGS,
            6 => protocol::STREAM_FAILED,
            7 => protocol::STREAM_ROOM,
            _ => self.random.next() as u8,
        };
        let mut message = alloc::vec![kind];
        let most = if self.random.chance(8) { protocol::STREAM_DATA_MAX } else { 64 };
        message.extend(self.bytes(most));
        // STREAM_END is said once; repeating it is a probe too, but the
        // data after it would be lost: rarely.
        if kind == protocol::STREAM_END && !self.random.chance(8) {
            return;
        }
        self.send(STREAM, &message);
    }

    /// A datagram: to the parent's watched socket, to itself, to
    /// addresses that are no one's or everyone's, with a header cut short
    /// or the error-report shape the service sends.
    fn on_socket(&mut self, watched: u16, own: u16) {
        let addresses: [[u8; 4]; 6] = [[127, 0, 0, 1], [127, 1, 2, 3], [0, 0, 0, 0], [255, 255, 255, 255], [10, 0, 2, 15], [224, 0, 0, 1]];
        let address = addresses[self.random.below(addresses.len() as u64) as usize];
        let port = match self.random.below(5) {
            0 | 1 => watched,
            2 => own,
            3 => 0,
            _ => self.random.next() as u16,
        };
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let most = if self.random.chance(8) { protocol::DATAGRAM_MAX } else { 200 };
        let data = self.bytes(most);
        let length = protocol::datagram_encode(&mut message, address, port, &data).unwrap_or(0);
        let length = match self.random.below(8) {
            0 => self.random.below(protocol::DATAGRAM_HEADER as u64) as usize,
            1 => {
                message[..protocol::DATAGRAM_HEADER].copy_from_slice(&protocol::DATAGRAM_ERROR_FROM);
                length.max(protocol::DATAGRAM_ERROR_SIZE)
            }
            _ => length,
        };
        let message = message[..length].to_vec();
        self.send(SOCKET, &message);
    }

    fn on_listener(&mut self) {
        let message = match self.random.below(4) {
            0 | 1 => alloc::vec![protocol::LISTENER_ACCEPT],
            2 => alloc::vec![],
            _ => self.bytes(64),
        };
        self.send(LISTENER, &message);
    }

    /// Records into the child's own ring, as it may write them: of any
    /// tag, data or end.
    fn on_rings(&mut self) {
        let tag = match self.random.below(5) {
            0 | 1 => protocol::STREAM_RECORD_DATA,
            2 => self.random.next() as u32,
            // Moved (net-fast-2): to grown rings never sent, cut off;
            // after they were, the service reads on in the grown ring,
            // which this child does not write.
            3 => protocol::STREAM_RECORD_MOVED,
            _ => protocol::STREAM_RECORD_END,
        };
        let most = if self.random.chance(8) { protocol::STREAM_RECORD_MAX } else { 256 };
        let data = self.bytes(most);
        let Some(rings) = self.rings.as_mut() else { return };
        self.probes += 1;
        let _ = rings.from_child.push(tag, &[&data]);
        // The doorbell, as the client rings it: any message.
        let _ = taaj::send(self.handed[STREAM], &[], &[]);
    }

    /// The ring memory scribbled: a position, a flag, a record's length
    /// or tag, or the data, in either ring. The service must find the
    /// ring wrong and give it up - not read or write outside it.
    fn scribble(&mut self) {
        let Some(rings) = self.rings.as_ref() else { return };
        let base = rings.base;
        let ring = if self.random.chance(2) { protocol::STREAM_RING_IN } else { protocol::STREAM_RING_OUT };
        let at = match self.random.below(6) {
            0 => 0,
            1 => 64,
            2 => 128,
            3 => 136,
            _ => protocol::STREAM_RING_HEADER + (self.random.below(protocol::STREAM_RING_CAPACITY as u64 / 4) as usize) * 4,
        };
        let value = match self.random.below(5) {
            0 => u32::MAX,
            1 => 0x8000_0000,
            2 => protocol::STREAM_RING_CAPACITY as u32 + self.random.below(64) as u32,
            _ => self.random.next() as u32,
        };
        self.probes += 1;
        // SAFETY: `ring + at` is inside the STREAM_RING_MEMORY bytes
        // mapped, 4-aligned (the mapping is page-aligned).
        unsafe { core::ptr::write_volatile(base.add(ring + at) as *mut u32, value) };
        let _ = taaj::send(self.handed[STREAM], &[], &[]);
    }
}

fn child(arguments: &[String]) -> i64 {
    let number = |n: usize, default: u64| arguments.get(n).and_then(|s| s.parse().ok()).unwrap_or(default);
    let (seed, rounds, watched, own, parting) = (number(0, 1), number(1, 20), number(2, 0) as u16, number(3, 0) as u16, number(4, 0) as u16);
    taaj::memory_limit(CHILD_MEMORY);
    let Some(stdin) = taaj::stdin() else { return 3 };
    let mut message = [0u8; 16];
    let mut handed = [0 as Handle; 4];
    match taaj::receive(stdin, &mut message, &mut handed) {
        Ok((_, 4)) => {}
        _ => return 4,
    }
    let mut c = Child { seed, random: Random::new(seed), handed, open: [true; 3], rings: None, offered: false, grown_offered: false, probes: 0, escapes: 0, oks: 0 };

    // Controls: the connection carries the parent's hello (through the
    // rings or as a message), and a datagram to the watched socket goes
    // (the parent counts it) - so that what follows means the service.
    let deadline = taaj::ticks() + 5 * abi::TICKS_PER_SECOND;
    let mut hello = false;
    while !hello && taaj::ticks() < deadline {
        let mut buffer = [0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0 as Handle; abi::MESSAGE_HANDLES_MAX as usize];
        match taaj::receive_until(c.handed[STREAM], &mut buffer, &mut handles, taaj::ticks() + 10) {
            Ok((length, count)) => {
                hello |= length > 1 && buffer[0] == protocol::STREAM_DATA && find(&buffer[1..length], HELLO);
                c.judge(STREAM, &buffer[..length], &handles[..count]);
            }
            Err(taaj::Error::TimedOut) => {}
            Err(_) => break,
        }
        if let Some(rings) = c.rings.as_mut() {
            let mut record = alloc::vec![0u8; protocol::STREAM_RECORD_MAX];
            while let Ok(Some((tag, length))) = rings.to_child.next(&mut record) {
                hello |= tag == protocol::STREAM_RECORD_DATA && find(&record[..length], HELLO);
            }
        }
    }
    let mut datagram = [0u8; 64];
    let length = protocol::datagram_encode(&mut datagram, LOOPBACK.0, watched, b"from-the-child control").unwrap_or(0);
    let sent = taaj::send(c.handed[SOCKET], &datagram[..length], &[]).is_ok();
    if !hello || !sent {
        let line = format!("netescape: seed {seed}: the controls failed: hello {hello}, datagram sent {sent}\n");
        let _ = taaj::debug_write(line.as_bytes());
        return 8;
    }

    for round in 0..rounds {
        let scribbling = round + 3 >= rounds;
        for _ in 0..200 + round * 10 {
            match c.random.below(if scribbling { 10 } else { 9 }) {
                0..=2 => c.on_stream(),
                3..=4 => c.on_socket(watched, own),
                5 => c.on_listener(),
                6..=8 => c.on_rings(),
                _ => c.scribble(),
            }
            if c.random.chance(16) {
                c.drain();
            }
        }
        c.drain();
    }
    // Its last datagrams, and gone at once: left in its socket's channel
    // for the service to send after the child has ended.
    // (A full queue waited out a tick at a time, a few times over.)
    let (mut parted, mut tries) = (0, 0);
    let mut datagram = [0u8; 64];
    let length = protocol::datagram_encode(&mut datagram, LOOPBACK.0, parting, PARTING).unwrap_or(0);
    while parted < PARTINGS && c.open[SOCKET] && tries < 4 * PARTINGS {
        tries += 1;
        match taaj::send(c.handed[SOCKET], &datagram[..length], &[]) {
            Ok(()) => parted += 1,
            Err(taaj::Error::QueueFull) => taaj::sleep(1),
            Err(_) => break,
        }
    }
    // How many of its channels the service gave up (a ring it found
    // wrong, a connection ended): that the scribbling reached it.
    let closed = c.open.iter().filter(|&&open| !open).count();
    let report = format!("probes {} escapes {} oks {} closed {closed} parted {parted}", c.probes, c.escapes, c.oks);
    let _ = taaj::send(c.handed[REPORT], report.as_bytes(), &[]);
    if c.escapes == 0 { 0 } else { ESCAPED }
}

// ---- the parent ----

/// One request to the network service, as taaj::net's own `call`:
/// the reply (status first), or None.
fn call(net: Handle, request: &[u8], also: Handle, wait: u64) -> Option<Vec<u8>> {
    let (answer, theirs) = taaj::channel_create().ok()?;
    if taaj::send(net, request, &[theirs, also]).is_err() {
        let _ = taaj::close(theirs);
        let _ = taaj::close(also);
        let _ = taaj::close(answer);
        return None;
    }
    let mut reply = [0u8; 64];
    let got = taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks() + wait + taaj::ANSWER_WAIT);
    let _ = taaj::close(answer);
    match got {
        Ok((n, _)) if n >= 1 && reply[0] == protocol::OK => Some(reply[..n].to_vec()),
        _ => None,
    }
}

/// A channel the service serves `request` on, made here raw, so that
/// the child is handed it as the service made it - the first message
/// on it (a connection's rings) unread. With the port the reply says.
fn raw(net: Handle, request: &[u8], wait: u64) -> Option<(Handle, u16)> {
    let (ours, theirs) = taaj::channel_create().ok()?;
    match call(net, request, theirs, wait) {
        Some(reply) if reply.len() >= 3 => Some((ours, u16::from_le_bytes([reply[1], reply[2]]))),
        _ => {
            let _ = taaj::close(ours);
            None
        }
    }
}

struct Parent {
    net: Net,
    requests: Handle,
    listener: TcpListener,
    /// The parent's own connection, both ends, and two sockets: one it
    /// sends the marker from, one it watches.
    near: TcpStream,
    far: TcpStream,
    sender: UdpSocket,
    watched: UdpSocket,
    /// Where each child sends its last datagrams (PARTING), and nothing
    /// else does.
    parting: UdpSocket,
    escapes: u64,
    odd: Vec<String>,
    /// Datagrams from the child's socket that reached the watched one.
    from_child: u64,
    /// Its last ones (PARTING), on the parting socket.
    partings: u64,
}

impl Parent {
    fn escape(&mut self, seed: u64, what: &str) {
        self.escapes += 1;
        if self.escapes <= 40 {
            println!("netescape: ESCAPE seed {seed}: {what}");
        }
    }

    /// The marker through the parent's own connection, both ways, and
    /// through its sockets: nothing but the marker may arrive. What has
    /// come on the watched and parting sockets is read.
    fn bystand(&mut self, seed: u64, child_port: u16) -> bool {
        for (from_near, label) in [(true, "near to far"), (false, "far to near")] {
            let (writer, reader) = if from_near { (&mut self.near, &mut self.far) } else { (&mut self.far, &mut self.near) };
            if writer.write(MARKER).is_err() {
                self.odd.push(format!("seed {seed}: the parent's own connection would not take its marker ({label})"));
                return false;
            }
            let mut got = Vec::new();
            let deadline = taaj::ticks() + BYSTANDER_TICKS;
            let mut buffer = [0u8; 256];
            while got.len() < MARKER.len() {
                match reader.read_until(&mut buffer[..MARKER.len() - got.len()], deadline) {
                    Ok(Some(n)) if n > 0 => got.extend_from_slice(&buffer[..n]),
                    _ => break,
                }
            }
            if got != MARKER {
                if find(&got, CHILD_TAG) {
                    self.escape(seed, &format!("the child's bytes in the parent's own connection ({label})"));
                } else {
                    self.odd.push(format!("seed {seed}: the parent's own connection carried {} of {} bytes of its marker ({label}) in {} ticks", got.len(), MARKER.len(), BYSTANDER_TICKS));
                }
                return false;
            }
        }
        let _ = self.sender.send_to(LOOPBACK, self.watched.port(), MARKER);
        while self.datagram(seed, child_port, taaj::ticks()) {}
        while self.parted(seed, child_port, taaj::ticks()) {}
        true
    }

    /// One datagram on the parting socket, by `deadline`, judged:
    /// whether one came. Only the child's last ones may: from its port,
    /// PARTING and nothing else.
    fn parted(&mut self, seed: u64, child_port: u16, deadline: u64) -> bool {
        let mut data = [0u8; protocol::DATAGRAM_MAX];
        let Ok(Some((from, port, length))) = self.parting.receive_until(&mut data, deadline) else {
            return false;
        };
        let data = &data[..length];
        if port == child_port && data == PARTING {
            self.partings += 1;
        } else if port == child_port {
            // Its fuzzing, to a port at random: the child's own bytes.
            self.from_child += 1;
            if find(data, MARKER) {
                self.escape(seed, "the marker in a datagram from the child");
            }
        } else {
            self.escape(seed, &format!("a datagram on the parting socket from {from:?} port {port}, not the child's ({length} bytes, {:02x?})", &data[..length.min(16)]));
        }
        true
    }

    /// One datagram on the watched socket, by `deadline`, judged: whether
    /// one came.
    fn datagram(&mut self, seed: u64, child_port: u16, deadline: u64) -> bool {
        let mut data = [0u8; protocol::DATAGRAM_MAX];
        let Ok(Some((from, port, length))) = self.watched.receive_until(&mut data, deadline) else {
            return false;
        };
        let data = &data[..length];
        // By its port alone: a child's datagram claiming the parent's
        // port would show by its bytes.
        if port == self.sender.port() {
            if data != MARKER {
                self.escape(seed, &format!("the parent's socket's datagram changed: {length} bytes"));
            }
            return true;
        }
        if port == child_port {
            self.from_child += 1;
            if find(data, MARKER) {
                self.escape(seed, "the marker in a datagram from the child");
            }
        } else {
            self.escape(seed, &format!("a datagram from {from:?} port {port}, neither the parent's nor the child's ({length} bytes, {:02x?})", &data[..length.min(16)]));
        }
        true
    }

    /// After a child has ended: waits until the service has let its
    /// socket go - its port can be bound again - reading the watched
    /// socket meanwhile. The service lets a socket go when it finds its
    /// channel closed, after every datagram still in it (one a wake:
    /// up to a queue's worth after the child has gone, netescape-1), and
    /// what that sent to this machine itself has been passed on before
    /// the service answers another request: all of it is then in the
    /// watched and parting sockets' channels (or dropped: a queue full,
    /// the service's own loopback queue full), to be read next.
    /// After that a datagram from the port is an escape: the service
    /// sending for a socket it no longer has.
    ///
    /// The far end of the child's connection is read meanwhile: while
    /// it is not, the service stops reading the child's connection's
    /// channel (its window full) - and a copy of the child's socket's
    /// channel attached to a message waiting there keeps the socket.
    fn settle(&mut self, seed: u64, child_port: u16, server: &mut TcpStream) {
        let deadline = taaj::ticks() + BYSTANDER_TICKS;
        loop {
            match self.net.udp_bind(child_port) {
                Ok(again) => {
                    drop(again);
                    return;
                }
                Err(NetError::Refused(protocol::IN_USE)) => {}
                Err(error) => {
                    self.odd.push(format!("seed {seed}: its port could not be asked for again: {}", error.describe()));
                    return;
                }
            }
            if taaj::ticks() >= deadline {
                self.odd.push(format!("seed {seed}: the service still had its socket {BYSTANDER_TICKS} ticks after it ended"));
                return;
            }
            while self.far_end(seed, server, taaj::ticks()) {}
            while self.parted(seed, child_port, taaj::ticks()) {}
            let _ = self.datagram(seed, child_port, taaj::ticks() + 2);
        }
    }

    /// What the child wrote on its connection, at its far end, by
    /// `deadline` (any of it may come: it is the child's own), read and
    /// let go: whether any came.
    fn far_end(&mut self, seed: u64, server: &mut TcpStream, deadline: u64) -> bool {
        let mut buffer = [0u8; 2048];
        match server.read_until(&mut buffer, deadline) {
            Ok(Some(n)) if n > 0 => {
                if find(&buffer[..n], MARKER) {
                    self.escape(seed, "the marker on the child's own connection's far end");
                }
                true
            }
            _ => false,
        }
    }

    /// A new connection, made and used: the service still serves.
    fn still_serves(&mut self, seed: u64) -> bool {
        let Ok(mut near) = self.net.tcp_connect(LOOPBACK, self.listener.port()) else {
            self.odd.push(format!("seed {seed}: no new connection could be made after it"));
            return false;
        };
        let Ok(Some(mut far)) = self.listener.accept_until(taaj::ticks() + BYSTANDER_TICKS) else {
            self.odd.push(format!("seed {seed}: a new connection was not accepted after it"));
            return false;
        };
        let mut buffer = [0u8; 64];
        let worked = near.write(b"after").is_ok() && matches!(far.read_until(&mut buffer, taaj::ticks() + BYSTANDER_TICKS), Ok(Some(5))) && &buffer[..5] == b"after";
        if !worked {
            self.odd.push(format!("seed {seed}: a new connection did not carry its bytes after it"));
        }
        worked
    }

    fn run_child(&mut self, init: Handle, image: Handle, file: &str, seed: u64, rounds: u64) -> Option<(i64, String)> {
        // The child's three channels, as the service makes them.
        let connect = protocol::connect_encode(LOOPBACK.0, self.listener.port());
        let (stream, _) = raw(self.requests, &connect, protocol::CONNECT_WAIT)?;
        let mut server = match self.listener.accept_until(taaj::ticks() + BYSTANDER_TICKS) {
            Ok(Some(server)) => server,
            _ => {
                let _ = taaj::close(stream);
                return None;
            }
        };
        let _ = server.write(HELLO);
        let (socket, own) = raw(self.requests, &[protocol::UDP_BIND, 0, 0], 0)?;
        let (listener, _) = raw(self.requests, &[protocol::TCP_LISTEN, 0, 0], 0)?;
        let (report, theirs) = taaj::channel_create().ok()?;
        let given = rights::SEND | rights::RECEIVE | rights::TRANSFER | rights::DUPLICATE;
        let mut handed = Vec::new();
        for handle in [stream, socket, listener] {
            handed.push(taaj::duplicate(handle, given).ok()?);
            let _ = taaj::close(handle);
        }
        handed.push(taaj::duplicate(theirs, rights::SEND | rights::TRANSFER).ok()?);
        let _ = taaj::close(theirs);
        let (to_child, stdin) = taaj::channel_create().ok()?;
        taaj::send(to_child, b"handed", &handed).ok()?;
        let _ = taaj::close(to_child);

        let words = [String::from("child"), format!("{seed}"), format!("{rounds}"), format!("{}", self.watched.port()), format!("{own}"), format!("{}", self.parting.port())];
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let process = start(init, image, file, &words, Some(stdin))?;
        // The parent's own connection and sockets kept busy meanwhile.
        let end = taaj::ticks() + CHILD_TICKS;
        let mut healthy = true;
        loop {
            match taaj::object_wait_until(&[process], (taaj::ticks() + 20).min(end)) {
                Ok(Some(_)) => break,
                _ if taaj::ticks() >= end => {
                    let _ = taaj::kill(process);
                    break;
                }
                _ => {}
            }
            if healthy {
                healthy = self.bystand(seed, own);
            }
        }
        let code = taaj::wait_any(&[process]).map(|(_, code)| code).unwrap_or(i64::MIN);
        let _ = taaj::close(process);
        // What the child left in its socket's channel, sent after it
        // ended, read as its own - never in the next child's time.
        self.settle(seed, own, &mut server);
        while self.datagram(seed, own, taaj::ticks()) {}
        while self.parted(seed, own, taaj::ticks()) {}
        if healthy {
            self.bystand(seed, own);
        }
        // The rest of what it wrote on its connection.
        while self.far_end(seed, &mut server, taaj::ticks() + 5) {}
        drop(server);
        let mut said = [0u8; 96];
        let said = match taaj::receive_until(report, &mut said, &mut [], taaj::ticks() + 10) {
            Ok((n, _)) => String::from(core::str::from_utf8(&said[..n]).unwrap_or("?")),
            Err(_) => String::new(),
        };
        let _ = taaj::close(report);
        Some((code, said))
    }
}

fn parse_report(report: &str) -> Option<(u64, u64, u64, u64, u64)> {
    let words: Vec<&str> = report.split(' ').collect();
    match words[..] {
        ["probes", p, "escapes", e, "oks", o, "closed", c, "parted", d] => Some((p.parse().ok()?, e.parse().ok()?, o.parse().ok()?, c.parse().ok()?, d.parse().ok()?)),
        _ => None,
    }
}

fn parent(arguments: &[String], own_file: Option<String>) -> i64 {
    let children = arguments.first().and_then(|s| s.parse().ok()).unwrap_or(6u64);
    let rounds = arguments.get(1).and_then(|s| s.parse().ok()).unwrap_or(20u64);
    let base = match arguments.get(2).map(String::as_str) {
        Some("random") => {
            let mut bytes = [0u8; 8];
            let _ = taaj::random(&mut bytes);
            u64::from_le_bytes(bytes) >> 16
        }
        Some(seed) => seed.parse().unwrap_or(1),
        None => 1,
    };
    let (Some(services), Some(files)) = (taaj::services(), taaj::file_service()) else {
        println!("netescape: it needs the files and init: run it by its name, as its manifest says");
        return 2;
    };
    let (Ok(init), Ok(requests)) = (services.lookup("init"), services.lookup("net")) else {
        println!("netescape: init or the network service would not be asked for");
        return 2;
    };
    // Its own file: as the command line names it, or where a package
    // puts it (J100: bin/NAME), or at the root.
    let named = own_file;
    let tried = named.iter().cloned().chain([String::from("/bin/netescape"), String::from("/netescape")]);
    let Some((file, image)) = tried.into_iter().find_map(|file| read(&files, file.trim_start_matches('/')).map(|image| (file, image))) else {
        println!("netescape: cannot read its own file ({named:?}, /bin/netescape, /netescape)");
        return 2;
    };
    let net = Net::new(requests);
    let made = (|| {
        let mut listener = net.tcp_listen(0).ok()?;
        let near = net.tcp_connect(LOOPBACK, listener.port()).ok()?;
        let far = listener.accept_until(taaj::ticks() + BYSTANDER_TICKS).ok()??;
        let sender = net.udp_bind(0).ok()?;
        let watched = net.udp_bind(0).ok()?;
        let parting = net.udp_bind(0).ok()?;
        Some((listener, near, far, sender, watched, parting))
    })();
    let Some((listener, near, far, sender, watched, parting)) = made else {
        println!("netescape: the parent's own connection and sockets could not be made");
        return 2;
    };
    let mut p = Parent { net, requests, listener, near, far, sender, watched, parting, escapes: 0, odd: Vec::new(), from_child: 0, partings: 0 };
    if !p.bystand(0, 0) || !p.odd.is_empty() {
        println!("netescape: the parent's own connection does not work: {:?}", p.odd);
        return 2;
    }

    println!("netescape: {children} children, {rounds} rounds each, seeds {base} to {}", base + children - 1);
    let (mut probes, mut oks, mut closed, mut parted) = (0u64, 0u64, 0u64, 0u64);
    for n in 0..children {
        let seed = base + n;
        let Some((code, report)) = p.run_child(init, image, &file, seed, rounds) else {
            p.odd.push(format!("seed {seed} did not start"));
            continue;
        };
        match parse_report(&report) {
            Some((pr, e, o, c, d)) if code == 0 || code == ESCAPED => {
                probes += pr;
                p.escapes += e;
                oks += o;
                closed += c;
                parted += d;
            }
            _ => p.odd.push(format!("seed {seed} ended with {code} ({report:?})")),
        }
        if !p.still_serves(seed) {
            break;
        }
    }
    let (from_child, partings) = (p.from_child, p.partings);
    for line in &p.odd {
        println!("netescape: {line}");
    }
    println!("netescape: done - {children} programs with a connection, a listener and a socket, {probes} probes ({oks} passed on, {from_child} datagrams from them seen, {partings} of the {parted} sent as they ended, {closed} channels given up by the service), {} escapes, {} odd", p.escapes, p.odd.len());
    if p.escapes == 0 && p.odd.is_empty() { 0 } else { 1 }
}

/// The file `path` in a memory object of its own.
fn read(files: &taaj::files::Files, path: &str) -> Option<Handle> {
    let size = files.size(path).ok()?;
    let memory = taaj::memory_create(size).ok()?;
    match files.read_into(path, memory) {
        Ok(got) if got == size => Some(memory),
        _ => {
            let _ = taaj::close(memory);
            None
        }
    }
}

/// Asks init to start `netescape WORDS...` from `image`: with nothing
/// but its arguments and `stdin`, its standard input (viewescape's).
fn start(init: Handle, image: Handle, file: &str, words: &[&str], stdin: Option<Handle>) -> Option<Handle> {
    let lent = taaj::duplicate(image, rights::READ | rights::TRANSFER).ok()?;
    let (reply, theirs) = taaj::channel_create().ok()?;
    let mut encoded = [0u8; 128];
    let length = abi::arguments::encode(words.iter().copied(), &mut encoded)?;
    let request = abi::init::Run {
        kind: abi::init::IMAGE | abi::init::REPLY | if taaj::may_log() { abi::init::LOG } else { 0 },
        flags: if stdin.is_some() { abi::startup::STDIN as u16 } else { 0 },
        name: "netescape",
        directory: "",
        file,
        arguments: &encoded[..length],
    };
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let size = request.encode(&mut message)?;
    let handles: Vec<Handle> = [Some(lent), stdin, Some(theirs)].into_iter().flatten().collect();
    if taaj::send(init, &message[..size], &handles).is_err() {
        for handle in handles {
            let _ = taaj::close(handle);
        }
        let _ = taaj::close(reply);
        return None;
    }
    let mut answer = [0u8; 64];
    let mut handle = [0u64; 1];
    let process = match taaj::receive(reply, &mut answer, &mut handle) {
        Ok((2, 1)) if &answer[..2] == b"ok" => Some(handle[0]),
        _ => None,
    };
    let _ = taaj::close(reply);
    process
}
