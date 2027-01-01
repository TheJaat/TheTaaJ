//! K203 step 3's tests (k203-threads-1).
//!
//! First, that a stack whose shard is served by another `Stack` (`split`)
//! does what the whole stack does, frame for frame. Two worlds run side
//! by side, the same random scenario in each: machine A - the whole
//! stack in one, a control stack and its shard's stack served in step in
//! the other (`Split`) - and machine B, a peer on the same wire.
//! Everything A sends, says and is asked about must be the same in both
//! worlds at every step: its frames and their hints, what it makes of
//! each frame, connections' numbers, states and bytes, its counters and
//! its next timer. (This is k203-split-1's test, which compared the
//! split stack with the one before it, now comparing the threads' shape
//! with the split stack - which it showed did what the old one did.)
//!
//! Then the threads themselves: a control thread with the cards and
//! machine B, and one to four shard threads, each with its own
//! connections - many, opened and closed in rounds, carrying bytes both
//! ways through loopback and through the card, every byte checked; at
//! the end nothing left - no connection, no port in use, nothing queued
//! or held - and no thread stuck.

use crate::stack::{self, Stack};
use crate::tcp::State;
use crate::{Ip, Ipv4, Ipv6, Mac};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

const A_MAC: Mac = [0x52, 0x54, 0x00, 0x12, 0x34, 0x56];
const B_MAC: Mac = [0x52, 0x54, 0x00, 0xAB, 0xCD, 0xEF];
const A_IP: Ipv4 = Ipv4([10, 0, 2, 15]);
const B_IP: Ipv4 = Ipv4([10, 0, 2, 7]);

/// Frames a machine sent: the interface, the bytes, and the hint (its
/// three numbers), as sent; and the same made whole, as the other
/// machine would get them from a card that finished them.
#[derive(Default)]
struct Rec {
    sent: Vec<(usize, Vec<u8>, Option<(u16, u16, u16)>)>,
    whole: Vec<Vec<u8>>,
}

impl Rec {
    fn hinted(&mut self, interface: usize, frame: &[u8], hint: stack::Hint) {
        self.sent.push((interface, frame.to_vec(), Some((hint.checksum_start, hint.checksum_offset, hint.segment))));
        if hint.segment != 0 {
            self.whole.extend(hint.cut(frame));
        } else {
            let mut copy = frame.to_vec();
            hint.finish(&mut copy);
            self.whole.push(copy);
        }
    }
}

impl stack::Wire for Rec {
    fn send(&mut self, frame: &[u8]) {
        self.send_on(0, frame);
    }
    fn send_on(&mut self, interface: usize, frame: &[u8]) {
        self.sent.push((interface, frame.to_vec(), None));
        self.whole.push(frame.to_vec());
    }
    fn send_hinted_on(&mut self, interface: usize, frame: &[u8], hint: stack::Hint) {
        self.hinted(interface, frame, hint);
    }
    fn send_hinted(&mut self, frame: &[u8], hint: stack::Hint) {
        self.hinted(0, frame, hint);
    }
}

/// What the scenario asks of machine A, of either shape.
trait Machine {
    fn make(mac: Mac, address: Ipv4) -> Self;
    fn seed(&mut self, secret: [u8; 32]);
    fn offloads(&mut self, checksum: bool, segment: bool, large: bool);
    fn ipv6(&mut self, now: u64);
    fn listen(&mut self, port: u16) -> bool;
    fn unlisten(&mut self, port: u16, now: u64, wire: &mut Rec);
    fn port_free(&self, port: u16) -> bool;
    fn connect(&mut self, port: u16, to: Ip, to_port: u16, now: u64, wire: &mut Rec) -> String;
    fn accept(&mut self, port: u16) -> Option<(usize, Ip, u16)>;
    fn write(&mut self, n: usize, data: &[u8], now: u64, wire: &mut Rec) -> usize;
    fn peek(&self, n: usize, out: &mut [u8]) -> usize;
    fn consume(&mut self, n: usize, count: usize, now: u64, wire: &mut Rec);
    fn shutdown(&mut self, n: usize, now: u64, wire: &mut Rec);
    fn close(&mut self, n: usize, now: u64, wire: &mut Rec);
    fn abort(&mut self, n: usize, now: u64, wire: &mut Rec);
    fn state(&self, n: usize) -> Option<(State, String, usize, usize)>;
    fn receive(&mut self, frame: &[u8], checked: bool, now: u64, wire: &mut Rec) -> String;
    fn take_looped(&mut self) -> Option<(Vec<u8>, bool)>;
    fn tick(&mut self, now: u64, wire: &mut Rec) -> Vec<Ip>;
    fn udp(&mut self, from_port: u16, to: Ip, to_port: u16, payload: &[u8], now: u64, wire: &mut Rec) -> String;
    fn echo(&mut self, to: Ip, sequence: u16, now: u64, wire: &mut Rec) -> String;
    fn begin_batch(&mut self);
    fn end_of_batch(&mut self, now: u64, wire: &mut Rec);
    fn counters(&self) -> String;
    fn next_timer(&self) -> Option<u64>;
    fn local_port(&self, n: usize) -> Option<u16>;

    /// How many connections it has: kept under its limit (K203 changed
    /// what happens at the limit - a connection to itself is refused
    /// sooner - and that is tested apart).
    fn count(&self) -> usize {
        (0..stack::TCP_CONNECTIONS).filter(|&n| self.state(n).is_some()).count()
    }
}

macro_rules! machine {
    ($stack:ty, $module:ident) => {
        impl Machine for $stack {
            fn make(mac: Mac, address: Ipv4) -> Self {
                <$stack>::new($module::Config { mac, address, prefix: 24, gateway: Ipv4([10, 0, 2, 2]) })
            }
            fn seed(&mut self, secret: [u8; 32]) {
                <$stack>::seed(self, secret)
            }
            fn offloads(&mut self, checksum: bool, segment: bool, large: bool) {
                self.set_offloads($module::Offloads { checksum, segment, large })
            }
            fn ipv6(&mut self, now: u64) {
                self.enable_ipv6(0, now)
            }
            fn listen(&mut self, port: u16) -> bool {
                self.tcp_listen(port)
            }
            fn unlisten(&mut self, port: u16, now: u64, wire: &mut Rec) {
                self.tcp_unlisten(port, now, wire)
            }
            fn port_free(&self, port: u16) -> bool {
                self.tcp_port_free(port)
            }
            fn connect(&mut self, port: u16, to: Ip, to_port: u16, now: u64, wire: &mut Rec) -> String {
                format!("{:?}", self.tcp_connect(port, to, to_port, now, wire))
            }
            fn accept(&mut self, port: u16) -> Option<(usize, Ip, u16)> {
                self.tcp_accept(port)
            }
            fn write(&mut self, n: usize, data: &[u8], now: u64, wire: &mut Rec) -> usize {
                self.tcp_write(n, data, now, wire)
            }
            fn peek(&self, n: usize, out: &mut [u8]) -> usize {
                self.tcp_peek(n, out)
            }
            fn consume(&mut self, n: usize, count: usize, now: u64, wire: &mut Rec) {
                self.tcp_consume(n, count, now, wire)
            }
            fn shutdown(&mut self, n: usize, now: u64, wire: &mut Rec) {
                self.tcp_shutdown(n, now, wire)
            }
            fn close(&mut self, n: usize, now: u64, wire: &mut Rec) {
                self.tcp_close(n, now, wire)
            }
            fn abort(&mut self, n: usize, now: u64, wire: &mut Rec) {
                self.tcp_abort(n, now, wire)
            }
            fn state(&self, n: usize) -> Option<(State, String, usize, usize)> {
                self.tcp(n).map(|c| (c.state(), format!("{:?}", c.failure()), c.readable(), c.writable()))
            }
            fn receive(&mut self, frame: &[u8], checked: bool, now: u64, wire: &mut Rec) -> String {
                format!("{:?}", self.receive_on(0, frame, checked, now, wire))
            }
            fn take_looped(&mut self) -> Option<(Vec<u8>, bool)> {
                self.take_looped_checked()
            }
            fn tick(&mut self, now: u64, wire: &mut Rec) -> Vec<Ip> {
                let mut gave_up = Vec::new();
                <$stack>::tick(self, now, wire, &mut |ip| gave_up.push(ip));
                gave_up
            }
            fn udp(&mut self, from_port: u16, to: Ip, to_port: u16, payload: &[u8], now: u64, wire: &mut Rec) -> String {
                format!("{:?}", self.send_udp(from_port, to, to_port, payload, now, wire))
            }
            fn echo(&mut self, to: Ip, sequence: u16, now: u64, wire: &mut Rec) -> String {
                format!("{:?}", self.send_echo(to, 7, sequence, b"echo", now, wire))
            }
            fn begin_batch(&mut self) {
                <$stack>::begin_batch(self)
            }
            fn end_of_batch(&mut self, now: u64, wire: &mut Rec) {
                <$stack>::end_of_batch(self, now, wire)
            }
            fn counters(&self) -> String {
                format!("{:?}", <$stack>::counters(self))
            }
            fn next_timer(&self) -> Option<u64> {
                <$stack>::next_timer(self)
            }
            fn local_port(&self, n: usize) -> Option<u16> {
                self.tcp_local_port(n)
            }
        }
    };
}

machine!(Stack, stack);

/// Machine A as two stacks (K203 step 3): the control path's, and its one
/// shard's, served in step - after anything that may have put something
/// on the shard's queue, the shard takes it, as its thread would before
/// the control path's next turn.
struct Split {
    control: Stack,
    shard: Stack,
}

impl Split {
    /// What the control path put on the shard's queue since `mark`,
    /// taken - and only that: what the shard sent itself meanwhile
    /// waits, as it would on the whole stack's queue.
    fn serve(&mut self, mark: u64, now: u64, wire: &mut Rec) {
        let until = self.control.queued_next();
        self.shard.serve_range(mark, until, now, wire);
    }
}

impl Machine for Split {
    fn make(mac: Mac, address: Ipv4) -> Self {
        let mut control = Stack::new(stack::Config { mac, address, prefix: 24, gateway: Ipv4([10, 0, 2, 2]) });
        let shard = control.split(0).unwrap();
        Split { control, shard }
    }
    fn seed(&mut self, secret: [u8; 32]) {
        self.control.seed(secret);
        self.shard.seed(secret);
    }
    fn offloads(&mut self, checksum: bool, segment: bool, large: bool) {
        self.control.set_offloads(stack::Offloads { checksum, segment, large })
    }
    fn ipv6(&mut self, now: u64) {
        self.control.enable_ipv6(0, now)
    }
    fn listen(&mut self, port: u16) -> bool {
        self.control.tcp_listen(port)
    }
    fn unlisten(&mut self, port: u16, now: u64, wire: &mut Rec) {
        let mark = self.control.queued_next();
        self.control.tcp_unlisten(port, now, wire);
        self.serve(mark, now, wire);
    }
    fn port_free(&self, port: u16) -> bool {
        self.control.tcp_port_free(port)
    }
    fn connect(&mut self, port: u16, to: Ip, to_port: u16, now: u64, wire: &mut Rec) -> String {
        self.shard.refresh();
        format!("{:?}", self.shard.tcp_connect(port, to, to_port, now, wire))
    }
    fn accept(&mut self, port: u16) -> Option<(usize, Ip, u16)> {
        self.shard.tcp_accept(port)
    }
    fn write(&mut self, n: usize, data: &[u8], now: u64, wire: &mut Rec) -> usize {
        self.shard.refresh();
        self.shard.tcp_write(n, data, now, wire)
    }
    fn peek(&self, n: usize, out: &mut [u8]) -> usize {
        self.shard.tcp_peek(n, out)
    }
    fn consume(&mut self, n: usize, count: usize, now: u64, wire: &mut Rec) {
        self.shard.refresh();
        self.shard.tcp_consume(n, count, now, wire)
    }
    fn shutdown(&mut self, n: usize, now: u64, wire: &mut Rec) {
        self.shard.refresh();
        self.shard.tcp_shutdown(n, now, wire)
    }
    fn close(&mut self, n: usize, now: u64, wire: &mut Rec) {
        self.shard.refresh();
        self.shard.tcp_close(n, now, wire)
    }
    fn abort(&mut self, n: usize, now: u64, wire: &mut Rec) {
        self.shard.refresh();
        self.shard.tcp_abort(n, now, wire)
    }
    fn state(&self, n: usize) -> Option<(State, String, usize, usize)> {
        self.shard.tcp(n).map(|c| (c.state(), format!("{:?}", c.failure()), c.readable(), c.writable()))
    }
    fn receive(&mut self, frame: &[u8], checked: bool, now: u64, wire: &mut Rec) -> String {
        let mark = self.control.queued_next();
        let said = format!("{:?}", self.control.receive_on(0, frame, checked, now, wire));
        self.serve(mark, now, wire);
        said
    }
    fn take_looped(&mut self) -> Option<(Vec<u8>, bool)> {
        self.control.take_looped_any()
    }
    fn tick(&mut self, now: u64, wire: &mut Rec) -> Vec<Ip> {
        let mut gave_up = Vec::new();
        let mark = self.control.queued_next();
        self.control.tick(now, wire, &mut |ip| gave_up.push(ip));
        self.serve(mark, now, wire);
        self.shard.tick(now, wire, &mut |_| {});
        gave_up
    }
    fn udp(&mut self, from_port: u16, to: Ip, to_port: u16, payload: &[u8], now: u64, wire: &mut Rec) -> String {
        format!("{:?}", self.control.send_udp(from_port, to, to_port, payload, now, wire))
    }
    fn echo(&mut self, to: Ip, sequence: u16, now: u64, wire: &mut Rec) -> String {
        format!("{:?}", self.control.send_echo(to, 7, sequence, b"echo", now, wire))
    }
    fn begin_batch(&mut self) {
        self.control.begin_batch();
        self.shard.begin_batch();
    }
    fn end_of_batch(&mut self, now: u64, wire: &mut Rec) {
        self.control.end_of_batch(now, wire);
        self.shard.end_of_batch(now, wire);
    }
    fn counters(&self) -> String {
        self.shard.publish();
        format!("{:?}", self.control.counters())
    }
    fn next_timer(&self) -> Option<u64> {
        self.control.next_timer().into_iter().chain(self.shard.next_timer()).min()
    }
    fn local_port(&self, n: usize) -> Option<u16> {
        self.shard.tcp_local_port(n)
    }
}

/// A small random number source, the same in both worlds.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// One world: machine A of stack `M`, and B.
struct World<M: Machine> {
    a: M,
    b: Stack,
    a_out: Rec,
    b_out: Rec,
    /// What A did and said, step by step.
    log: Vec<String>,
    now: u64,
    /// B's accepted and made connections.
    b_conns: Vec<usize>,
}

const A_PORTS: [u16; 3] = [80, 81, 9000];
const B_PORTS: [u16; 2] = [7000, 7001];
/// (The places looked at: more than the scenario ever makes.)
const LOOKED_AT: usize = 48;

impl<M: Machine> World<M> {
    fn new(seed: u64, six: bool) -> World<M> {
        let mut a = M::make(A_MAC, A_IP);
        a.seed([seed as u8; 32]);
        let mut b = Stack::new(stack::Config { mac: B_MAC, address: B_IP, prefix: 24, gateway: Ipv4([10, 0, 2, 2]) });
        b.seed([0x42; 32]);
        let mut dice = Dice(seed | 1);
        let kind = dice.below(4);
        a.offloads(kind >= 1, kind >= 2, kind >= 3);
        if six {
            a.ipv6(0);
            b.enable_ipv6(0, 0);
        }
        World { a, b, a_out: Rec::default(), b_out: Rec::default(), log: Vec::new(), now: 0, b_conns: Vec::new() }
    }

    /// What A sent since the last look, into the log; B is given it (or
    /// not: `lose`).
    fn carry(&mut self, dice: &mut Dice, lose: bool) {
        for (on, frame, hint) in self.a_out.sent.drain(..) {
            self.log.push(format!("A sent on {on}: {frame:?} {hint:?}"));
        }
        let whole: Vec<Vec<u8>> = self.a_out.whole.drain(..).collect();
        for frame in whole {
            if lose && dice.below(16) == 0 {
                continue;
            }
            let _ = self.b.receive_on(0, &frame, false, self.now, &mut self.b_out);
        }
        let back: Vec<Vec<u8>> = self.b_out.whole.drain(..).collect();
        self.b_out.sent.clear();
        for frame in back {
            if lose && dice.below(16) == 0 {
                continue;
            }
            let said = self.a.receive(&frame, false, self.now, &mut self.a_out);
            self.log.push(format!("A got a frame: {said}"));
        }
        // What A sent itself (K33).
        let mut looped = 0;
        while let Some((frame, checked)) = self.a.take_looped() {
            let said = self.a.receive(&frame, checked, self.now, &mut self.a_out);
            self.log.push(format!("A looped {frame:?} {checked}: {said}"));
            looped += 1;
            if looped > 400 {
                break;
            }
        }
        for (on, frame, hint) in self.a_out.sent.drain(..) {
            self.log.push(format!("A sent on {on}: {frame:?} {hint:?}"));
        }
        // (A's frames sent while taking B's go to B at the next carry.)
    }

    fn look(&mut self) {
        let mut out = alloc::vec![0u8; 512];
        for n in 0..LOOKED_AT {
            if let Some(state) = self.a.state(n) {
                let peeked = self.a.peek(n, &mut out);
                self.log.push(format!("A {n}: {state:?} port {:?} peeks {:?}", self.a.local_port(n), &out[..peeked]));
            }
        }
        self.log.push(format!("A counted {} next {:?}", self.a.counters(), self.a.next_timer()));
    }

    fn step(&mut self, dice: &mut Dice, six: bool) {
        let now = self.now;
        let b_to = if six { Ip::V6(Ipv6::link_local(B_MAC)) } else { Ip::V4(B_IP) };
        let a_self = match dice.below(3) {
            0 => Ip::V4(Ipv4([127, 0, 0, 1])),
            1 => Ip::V4(A_IP),
            _ if six => Ip::V6(Ipv6::LOOPBACK),
            _ => Ip::V4(A_IP),
        };
        // (Room kept for the connections a step can make: a few.)
        let room = self.a.count() < stack::TCP_CONNECTIONS - 16;
        match dice.below(18) {
            0 => {
                let port = A_PORTS[dice.below(3) as usize];
                let listened = self.a.listen(port);
                self.log.push(format!("A listens on {port}: {listened}"));
            }
            1 => {
                let port = B_PORTS[dice.below(2) as usize];
                let _ = self.b.tcp_listen(port);
            }
            2 | 3 => {
                let port = 40000 + dice.below(2000) as u16;
                let to_port = if dice.below(2) == 0 { B_PORTS[dice.below(2) as usize] } else { 5555 };
                if room && self.a.port_free(port) {
                    let made = self.a.connect(port, b_to, to_port, now, &mut self.a_out);
                    self.log.push(format!("A connects from {port}: {made}"));
                }
            }
            4 => {
                let to_port = A_PORTS[dice.below(3) as usize];
                let port = 41000 + dice.below(2000) as u16;
                let a_at = if six { Ip::V6(Ipv6::link_local(A_MAC)) } else { Ip::V4(A_IP) };
                if room && self.b.tcp_port_free(port) {
                    if let Ok(n) = self.b.tcp_connect(port, a_at, to_port, now, &mut self.b_out) {
                        self.b_conns.push(n);
                    }
                }
            }
            5 | 6 => {
                let to_port = A_PORTS[dice.below(3) as usize];
                let port = 42000 + dice.below(2000) as u16;
                if room && self.a.port_free(port) {
                    let made = self.a.connect(port, a_self, to_port, now, &mut self.a_out);
                    self.log.push(format!("A connects to itself from {port}: {made}"));
                }
            }
            7 | 8 => {
                let n = dice.below(LOOKED_AT as u64) as usize;
                let most = if dice.below(4) == 0 { 70_000 } else { 3000 };
                let length = 1 + dice.below(most) as usize;
                let data: Vec<u8> = (0..length).map(|i| (i as u64 * 7 + n as u64) as u8).collect();
                let taken = self.a.write(n, &data, now, &mut self.a_out);
                self.log.push(format!("A wrote {length} on {n}: {taken}"));
            }
            9 => {
                let n = dice.below(LOOKED_AT as u64) as usize;
                let mut out = alloc::vec![0u8; 1 + dice.below(80_000) as usize];
                let peeked = self.a.peek(n, &mut out);
                let count = if peeked == 0 { 0 } else { 1 + dice.below(peeked as u64) as usize };
                self.a.consume(n, count, now, &mut self.a_out);
                self.log.push(format!("A read {count} of {peeked} on {n}"));
            }
            10 => {
                let n = dice.below(LOOKED_AT as u64) as usize;
                match dice.below(5) {
                    0 => self.a.shutdown(n, now, &mut self.a_out),
                    1 | 2 => self.a.close(n, now, &mut self.a_out),
                    3 => self.a.abort(n, now, &mut self.a_out),
                    _ => self.a.unlisten(A_PORTS[dice.below(3) as usize], now, &mut self.a_out),
                }
                self.log.push(format!("A ended {n}"));
            }
            11 => {
                let port = A_PORTS[dice.below(3) as usize];
                let accepted = self.a.accept(port);
                self.log.push(format!("A accepts on {port}: {accepted:?}"));
            }
            12 => {
                // B's side: what it accepts, writes and reads.
                for port in B_PORTS {
                    while let Some((n, _, _)) = self.b.tcp_accept(port) {
                        self.b_conns.push(n);
                    }
                }
                let mut out = alloc::vec![0u8; 100_000];
                for &n in &self.b_conns {
                    let peeked = self.b.tcp_peek(n, &mut out);
                    self.b.tcp_consume(n, peeked, now, &mut self.b_out);
                    let length = dice.below(5000) as usize;
                    let data = alloc::vec![n as u8; length];
                    self.b.tcp_write(n, &data, now, &mut self.b_out);
                    if dice.below(30) == 0 {
                        self.b.tcp_close(n, now, &mut self.b_out);
                    }
                }
            }
            13 => {
                let most = if dice.below(8) == 0 { 20_000 } else { 400 };
                self.now += 1 + dice.below(most);
                let gave_up = self.a.tick(self.now, &mut self.a_out);
                self.log.push(format!("A ticked at {}: gave up {gave_up:?}", self.now));
                self.b.tick(self.now, &mut self.b_out, &mut |_| {});
            }
            14 => {
                let to = if dice.below(2) == 0 { b_to } else { a_self };
                let length = dice.below(20_000) as usize;
                let sent = self.a.udp(5353, to, 9999, &alloc::vec![3u8; length], now, &mut self.a_out);
                self.log.push(format!("A sent a datagram of {length} to {to:?}: {sent}"));
            }
            15 => {
                let to = if dice.below(2) == 0 { b_to } else { a_self };
                let sent = self.a.echo(to, dice.below(100) as u16, now, &mut self.a_out);
                self.log.push(format!("A pinged {to:?}: {sent}"));
            }
            16 => {
                // A batch (K228).
                self.a.begin_batch();
                self.carry(dice, true);
                self.a.end_of_batch(now, &mut self.a_out);
                self.log.push(String::from("A ended a batch"));
            }
            _ => {}
        }
        self.carry(dice, true);
        self.look();
    }
}

/// Both worlds through one scenario: A's log the same at every step.
fn same_in_both(seed: u64, steps: usize) {
    let six = seed % 3 == 0;
    let mut split: World<Split> = World::new(seed, six);
    let mut before: World<Stack> = World::new(seed, six);
    let (mut dice_split, mut dice_before) = (Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1), Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1));
    if six {
        // Both machines' link-local addresses checked first.
        for world_now in [500, 1100, 1700, 2300] {
            split.now = world_now;
            before.now = world_now;
            let _ = Machine::tick(&mut split.a, world_now, &mut split.a_out);
            split.b.tick(world_now, &mut split.b_out, &mut |_| {});
            let _ = Machine::tick(&mut before.a, world_now, &mut before.a_out);
            before.b.tick(world_now, &mut before.b_out, &mut |_| {});
            split.carry(&mut dice_split, false);
            before.carry(&mut dice_before, false);
        }
    }
    for step in 0..steps {
        split.step(&mut dice_split, six);
        before.step(&mut dice_before, six);
        if split.log != before.log {
            if let Ok(dir) = std::env::var("SPLIT_CHECK_DUMP") {
                let _ = std::fs::write(format!("{dir}/split.log"), split.log.join("\n"));
                let _ = std::fs::write(format!("{dir}/whole.log"), before.log.join("\n"));
            }
        }
        for (n, (a, b)) in split.log.iter().zip(&before.log).enumerate() {
            assert!(a == b, "seed {seed}, step {step}, line {n}:\n split: {a}\n whole: {b}");
        }
        assert_eq!(split.log.len(), before.log.len(), "seed {seed}, step {step}: a different number of things happened");
        split.log.clear();
        before.log.clear();
    }
}

#[test]
fn a_shard_served_apart_sends_what_the_whole_stack_sent() {
    for seed in 1..=24u64 {
        same_in_both(seed, 1500);
    }
}

#[test]
fn the_scenarios_do_something() {
    // (That the comparison is worth something: connections are made,
    // bytes go through, loopback and the wire are both used - by the
    // shard's own stack.)
    let mut world: World<Split> = World::new(5, false);
    let mut dice = Dice(5u64.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut lines = Vec::new();
    for _ in 0..1500 {
        world.step(&mut dice, false);
        lines.append(&mut world.log);
    }
    let has = |what: &str| lines.iter().filter(|line| line.contains(what)).count();
    assert!(has("A connects from") > 10 && has("A connects to itself") > 10, "connections are made");
    assert!(has("A looped") > 100, "frames go through loopback");
    assert!(has("Established") > 100, "connections are made all the way");
    assert!(lines.iter().any(|line| line.starts_with("A wrote") && !line.ends_with(": 0")), "bytes are written");
}

// The threads (K203 step 3).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as Locked};
use std::time::{Duration, Instant};

/// Where B serves (an echo), and where A does - on whichever shard each
/// connection lands.
const B_SERVER: u16 = 7000;
const A_SERVER: u16 = 9000;
/// The IPv4 numbers of A's first frames to B, looked at for repeats.
const IDS_KEPT: usize = 50_000;

/// What the test's threads share besides the stack's `Common`.
struct Shared {
    /// The clock, in ms: the control thread moves it, a millisecond a
    /// turn - fifty once the clients are done, to see time-waits out.
    clock: AtomicU64,
    fast: AtomicBool,
    /// Frames A's card sent, for B.
    to_b: Locked<VecDeque<Vec<u8>>>,
    /// Each queue's thread, to wake: the shards', then the control path's.
    threads: Locked<Vec<Option<std::thread::Thread>>>,
    stop: AtomicBool,
    /// Shard threads whose clients have all finished.
    done: AtomicUsize,
    errors: Locked<Vec<String>>,
    /// Rounds finished (connections made, carried and closed), and bytes
    /// checked on the way back.
    rounds: AtomicUsize,
    bytes: AtomicU64,
    /// What is left on A, as the control thread last counted it:
    /// connections on every shard, ports in use, items queued, frames
    /// held. u64::MAX until counted.
    left: AtomicU64,
    ids: Locked<Vec<u16>>,
}

impl Shared {
    fn error(&self, what: String) {
        let mut errors = self.errors.lock().unwrap();
        if errors.len() < 20 {
            errors.push(what);
        }
    }
}

/// A thread's way out: A's card is a queue the control thread carries
/// to B; a frame for another thread's queue wakes that thread.
struct ThreadWire {
    shared: Arc<Shared>,
    own: usize,
}

impl stack::Wire for ThreadWire {
    fn send(&mut self, frame: &[u8]) {
        if frame.len() >= 34 && frame[12..14] == [0x08, 0x00] {
            let mut ids = self.shared.ids.lock().unwrap();
            if ids.len() < IDS_KEPT {
                ids.push(u16::from_be_bytes([frame[18], frame[19]]));
            }
        }
        self.shared.to_b.lock().unwrap().push_back(frame.to_vec());
    }
    fn wake(&mut self, queue: usize) {
        if queue != self.own {
            let thread = self.shared.threads.lock().unwrap().get(queue).cloned().flatten();
            if let Some(thread) = thread {
                thread.unpark();
            }
        }
    }
}

/// An accepted connection echoing what it gets, closed once the other
/// side is done and all is sent back.
struct Echo {
    n: usize,
    pending: Vec<u8>,
}

/// Every echo a turn: whether anything moved.
fn echo_turn(stack: &mut Stack, port: u16, echoes: &mut Vec<Echo>, buffer: &mut [u8], now: u64, wire: &mut dyn stack::Wire) -> bool {
    let mut moved = false;
    while let Some((n, _, _)) = stack.tcp_accept(port) {
        echoes.push(Echo { n, pending: Vec::new() });
        moved = true;
    }
    echoes.retain_mut(|echo| {
        loop {
            let count = stack.tcp_peek(echo.n, buffer);
            if count == 0 {
                break;
            }
            echo.pending.extend_from_slice(&buffer[..count]);
            stack.tcp_consume(echo.n, count, now, wire);
            moved = true;
        }
        if !echo.pending.is_empty() {
            let taken = stack.tcp_write(echo.n, &echo.pending, now, wire);
            echo.pending.drain(..taken);
            moved |= taken > 0;
        }
        let Some(connection) = stack.tcp(echo.n) else { return false };
        let over = connection.state() == State::Closed || (connection.finished() && echo.pending.is_empty());
        if over {
            stack.tcp_close(echo.n, now, wire);
            moved = true;
        }
        !over
    });
    moved
}

/// A client on a shard's thread: rounds of connect, send, read back the
/// echo and check it, close - or, now and then, cut it off half way.
struct Client {
    to: Ip,
    to_port: u16,
    rounds: usize,
    dice: Dice,
    data: Vec<u8>,
    running: Option<Running>,
}

struct Running {
    n: usize,
    sent: usize,
    got: usize,
    shut: bool,
    /// Cut off once this much has come back (None: carried to the end).
    abort_at: Option<usize>,
}

impl Client {
    /// One turn: whether anything moved.
    #[allow(clippy::too_many_arguments)]
    fn turn(&mut self, stack: &mut Stack, s: usize, ports: &mut core::ops::Range<u16>, buffer: &mut [u8], shared: &Shared, now: u64, wire: &mut dyn stack::Wire) -> bool {
        let Some(running) = self.running.as_mut() else {
            if self.rounds == 0 {
                return false;
            }
            let length = match self.dice.below(10) {
                0 => 0,
                1..=6 => self.dice.below(4000) as usize,
                7 | 8 => self.dice.below(60_000) as usize,
                _ => 100_000 + self.dice.below(200_000) as usize,
            };
            let salt = self.dice.next() as u32;
            self.data = (0..length as u32).map(|i| (i.wrapping_mul(31) ^ salt ^ (i >> 9)) as u8).collect();
            // A port of this shard's: its connection here, and its
            // place this thread's.
            let mut port = None;
            for _ in 0..ports.len() {
                let candidate = ports.next().unwrap_or_else(|| {
                    *ports = (ports.end - 6000)..ports.end;
                    ports.next().unwrap()
                });
                if stack.shard_of(candidate, self.to, self.to_port) == s && stack.tcp_port_free(candidate) {
                    port = Some(candidate);
                    break;
                }
            }
            let Some(port) = port else { return false };
            match stack.tcp_connect(port, self.to, self.to_port, now, wire) {
                Ok(n) => {
                    let abort_at = (self.dice.below(10) == 0).then(|| self.dice.below(self.data.len() as u64 + 1) as usize);
                    self.running = Some(Running { n, sent: 0, got: 0, shut: false, abort_at });
                }
                // The shard full of time-waits: again later.
                Err(stack::Sent::NoRoom) => {}
                Err(why) => shared.error(format!("shard {s}: connect from {port} to {:?}:{}: {why:?}", self.to, self.to_port)),
            }
            return true;
        };
        let n = running.n;
        let mut moved = false;
        // (Nothing sent, nor shut, before the connection is made.)
        if stack.tcp(n).is_some_and(|connection| matches!(connection.state(), State::SynSent | State::SynReceived)) {
            return false;
        }
        if running.sent < self.data.len() {
            let taken = stack.tcp_write(n, &self.data[running.sent..], now, wire);
            running.sent += taken;
            moved |= taken > 0;
        }
        if running.sent == self.data.len() && !running.shut {
            stack.tcp_shutdown(n, now, wire);
            running.shut = true;
            moved = true;
        }
        loop {
            let count = stack.tcp_peek(n, buffer);
            if count == 0 {
                break;
            }
            if running.got + count > self.data.len() || buffer[..count] != self.data[running.got..running.got + count] {
                shared.error(format!("shard {s}: connection {n} to {:?}: bytes {}..{} not what was sent", self.to, running.got, running.got + count));
            }
            running.got += count;
            shared.bytes.fetch_add(count as u64, Ordering::Relaxed);
            stack.tcp_consume(n, count, now, wire);
            moved = true;
        }
        if running.abort_at.is_some_and(|at| running.got >= at) {
            stack.tcp_abort(n, now, wire);
            self.running = None;
            self.rounds -= 1;
            shared.rounds.fetch_add(1, Ordering::Relaxed);
            return true;
        }
        let Some(connection) = stack.tcp(n) else {
            shared.error(format!("shard {s}: connection {n} gone while used"));
            self.running = None;
            self.rounds = 0;
            return true;
        };
        if let Some(failure) = connection.failure() {
            shared.error(format!("shard {s}: connection {n} to {:?}: {failure:?}", self.to));
            stack.tcp_close(n, now, wire);
            self.running = None;
            self.rounds = 0;
            return true;
        }
        if connection.state() == State::Closed && !connection.finished() {
            shared.error(format!("shard {s}: connection {n} to {:?}: closed before its end came", self.to));
            stack.tcp_close(n, now, wire);
            self.running = None;
            self.rounds = 0;
            return true;
        }
        if connection.finished() {
            if running.got != self.data.len() {
                shared.error(format!("shard {s}: connection {n} to {:?}: {} of {} bytes back", self.to, running.got, self.data.len()));
            }
            stack.tcp_close(n, now, wire);
            self.running = None;
            self.rounds -= 1;
            shared.rounds.fetch_add(1, Ordering::Relaxed);
            return true;
        }
        moved
    }
}

/// A shard's thread: its queue, its clock, its echoes and its clients.
fn shard_thread(mut stack: Stack, s: usize, clients: usize, rounds: usize, seed: u64, shared: Arc<Shared>) -> Stack {
    let mut wire = ThreadWire { shared: Arc::clone(&shared), own: s };
    let mut dice = Dice((seed ^ (s as u64 + 1).wrapping_mul(0x9E37_79B9)) | 1);
    let mut clients: Vec<Client> = (0..clients)
        .map(|k| {
            let (to, to_port) = if k % 2 == 0 { (Ip::V4(Ipv4([127, 0, 0, 1])), A_SERVER) } else { (Ip::V4(B_IP), B_SERVER) };
            Client { to, to_port, rounds, dice: Dice(dice.next() | 1), data: Vec::new(), running: None }
        })
        .collect();
    let first = 20_000 + s as u16 * 6000;
    let mut ports = first..first + 6000;
    let mut echoes = Vec::new();
    let mut buffer = alloc::vec![0u8; 70_000];
    let mut reported = false;
    while !shared.stop.load(Ordering::Relaxed) {
        let now = shared.clock.load(Ordering::Relaxed);
        stack.refresh();
        stack.begin_batch();
        let mut moved = stack.serve(512, now, &mut wire);
        stack.end_of_batch(now, &mut wire);
        stack.tick(now, &mut wire, &mut |_| {});
        moved |= echo_turn(&mut stack, A_SERVER, &mut echoes, &mut buffer, now, &mut wire);
        for client in &mut clients {
            moved |= client.turn(&mut stack, s, &mut ports, &mut buffer, &shared, now, &mut wire);
        }
        stack.publish();
        if !reported && clients.iter().all(|client| client.rounds == 0) {
            reported = true;
            shared.done.fetch_add(1, Ordering::Relaxed);
        }
        if !moved {
            std::thread::park_timeout(Duration::from_micros(100));
        }
    }
    stack
}

/// The control thread: the card, machine B on the other end of it (an
/// echo server), and the control path's queue and clock.
fn control_thread(mut a: Stack, mut b: Stack, shards: usize, seed: u64, lose: u64, shared: Arc<Shared>) -> Stack {
    let mut wire = ThreadWire { shared: Arc::clone(&shared), own: shards };
    let mut dice = Dice(seed | 1);
    let mut echoes = Vec::new();
    let mut buffer = alloc::vec![0u8; 70_000];
    let mut to_a: Vec<Vec<u8>> = Vec::new();
    while !shared.stop.load(Ordering::Relaxed) {
        let step = if shared.fast.load(Ordering::Relaxed) { 50 } else { 1 };
        let now = shared.clock.fetch_add(step, Ordering::Relaxed) + step;
        let frames: Vec<Vec<u8>> = shared.to_b.lock().unwrap().drain(..).collect();
        for frame in frames {
            if lose > 0 && dice.below(lose) == 0 {
                continue;
            }
            b.receive(&frame, now, &mut |out: &[u8]| to_a.push(out.to_vec()));
        }
        b.tick(now, &mut |out: &[u8]| to_a.push(out.to_vec()), &mut |_| {});
        echo_turn(&mut b, B_SERVER, &mut echoes, &mut buffer, now, &mut |out: &[u8]| to_a.push(out.to_vec()));
        a.begin_batch();
        for frame in to_a.drain(..) {
            if lose > 0 && dice.below(lose) == 0 {
                continue;
            }
            a.receive_on(0, &frame, false, now, &mut wire);
        }
        a.end_of_batch(now, &mut wire);
        while let Some((frame, checked)) = a.take_looped_checked() {
            a.receive_on(0, &frame, checked, now, &mut wire);
        }
        a.tick(now, &mut wire, &mut |_| {});
        let (_, ports, queued, held) = a.leftovers();
        let connections: usize = (0..shards).map(|s| a.shard_load(s)).sum();
        shared.left.store((connections + ports + queued + held) as u64, Ordering::Relaxed);
        std::thread::park_timeout(Duration::from_micros(20));
    }
    a
}

/// Machine A with `shards` shards, each on a thread of its own, and a
/// control thread; `clients` clients a shard, `rounds` rounds each;
/// one frame in `lose` lost each way on the wire (0: none).
fn threads_carry_everything(shards: usize, clients: usize, rounds: usize, seed: u64, lose: u64) {
    let mut a = Stack::with_shards(stack::Config { mac: A_MAC, address: A_IP, prefix: 24, gateway: Ipv4([10, 0, 2, 2]) }, shards);
    a.seed([seed as u8 ^ 0x5C; 32]);
    assert!(a.tcp_listen(A_SERVER));
    let mut b = Stack::new(stack::Config { mac: B_MAC, address: B_IP, prefix: 24, gateway: Ipv4([10, 0, 2, 2]) });
    b.seed([0x42; 32]);
    assert!(b.tcp_listen(B_SERVER));
    let shard_stacks: Vec<Stack> = (0..shards).map(|s| a.split(s).unwrap()).collect();
    let shared = Arc::new(Shared {
        clock: AtomicU64::new(1),
        fast: AtomicBool::new(false),
        to_b: Locked::new(VecDeque::new()),
        threads: Locked::new(alloc::vec![None; shards + 1]),
        stop: AtomicBool::new(false),
        done: AtomicUsize::new(0),
        errors: Locked::new(Vec::new()),
        rounds: AtomicUsize::new(0),
        bytes: AtomicU64::new(0),
        left: AtomicU64::new(u64::MAX),
        ids: Locked::new(Vec::new()),
    });
    let mut handles = Vec::new();
    for (s, stack) in shard_stacks.into_iter().enumerate() {
        let shared = Arc::clone(&shared);
        let handle = std::thread::spawn(move || shard_thread(stack, s, clients, rounds, seed, shared));
        handles.push(handle);
    }
    let control = {
        let shared = Arc::clone(&shared);
        std::thread::spawn(move || control_thread(a, b, shards, seed, lose, shared))
    };
    {
        let mut threads = shared.threads.lock().unwrap();
        for (s, handle) in handles.iter().enumerate() {
            threads[s] = Some(handle.thread().clone());
        }
        threads[shards] = Some(control.thread().clone());
    }
    // All done, then quiet: nothing left on A for a while. A stuck
    // thread (a lock never let go) shows as a run that never gets there.
    let start = Instant::now();
    let deadline = Duration::from_secs(120);
    let mut quiet_since: Option<Instant> = None;
    let finished = loop {
        std::thread::sleep(Duration::from_millis(5));
        if !shared.errors.lock().unwrap().is_empty() {
            break false;
        }
        if shared.done.load(Ordering::Relaxed) == shards {
            shared.fast.store(true, Ordering::Relaxed);
            if shared.left.load(Ordering::Relaxed) == 0 {
                let since = *quiet_since.get_or_insert_with(Instant::now);
                if since.elapsed() > Duration::from_millis(50) {
                    break true;
                }
            } else {
                quiet_since = None;
            }
        }
        if start.elapsed() > deadline {
            break false;
        }
    };
    let report = format!(
        "{shards} shard(s), seed {seed}: rounds {} of {}, {} bytes back, left {}, done {} of {shards}, errors {:?}",
        shared.rounds.load(Ordering::Relaxed),
        shards * clients * rounds,
        shared.bytes.load(Ordering::Relaxed),
        shared.left.load(Ordering::Relaxed),
        shared.done.load(Ordering::Relaxed),
        shared.errors.lock().unwrap()
    );
    if !finished && shared.errors.lock().unwrap().is_empty() {
        // Stuck or stalled: the threads are not waited for - one may be
        // spinning on a lock for ever.
        panic!("no end in {deadline:?} (a thread stuck?): {report}");
    }
    shared.stop.store(true, Ordering::Relaxed);
    for handle in &handles {
        handle.thread().unpark();
    }
    let stacks: Vec<Stack> = handles.into_iter().map(|handle| handle.join().unwrap()).collect();
    let a = control.join().unwrap();
    assert!(finished, "{report}");
    assert_eq!(shared.rounds.load(Ordering::Relaxed), shards * clients * rounds, "{report}");
    // Nothing left behind: no connection on any shard, no port, nothing
    // queued, nothing held.
    for (s, stack) in stacks.iter().enumerate() {
        assert_eq!(stack.leftovers().0, 0, "shard {s}'s connections: {report}");
    }
    assert_eq!(a.leftovers(), (0, 0, 0, 0), "{report}");
    let counted = a.counters();
    assert!(counted.segments_in > 100 && counted.frames_out > 100, "{counted:?}");
    // Every IPv4 packet to B its own number, whichever thread sent it.
    let ids = shared.ids.lock().unwrap();
    let mut seen = std::collections::HashSet::new();
    let repeats = ids.iter().filter(|id| !seen.insert(**id)).count();
    assert!(ids.len() > 100, "{} frames to B", ids.len());
    assert_eq!(repeats, 0, "of {} IPv4 numbers, {repeats} were given twice", ids.len());
}

#[test]
fn one_shard_thread_carries_every_byte_and_leaves_nothing() {
    for seed in 1..=3 {
        threads_carry_everything(1, 10, 4, seed, 0);
    }
}

#[test]
fn shard_threads_with_a_lossy_wire_carry_every_byte() {
    threads_carry_everything(1, 8, 3, 11, 40);
    threads_carry_everything(2, 8, 3, 12, 40);
}

#[test]
fn four_shard_threads_carry_every_byte_across_each_other() {
    for seed in 21..=23 {
        threads_carry_everything(4, 8, 3, seed, 0);
    }
}

#[test]
fn a_segment_goes_to_the_queue_of_its_shard() {
    // All four shards served apart: the control path keeps none.
    let mut a = Stack::with_shards(stack::Config { mac: A_MAC, address: A_IP, prefix: 24, gateway: Ipv4([10, 0, 2, 2]) }, 4);
    a.seed([7; 32]);
    let mut shards: Vec<Stack> = (0..4).map(|s| a.split(s).unwrap()).collect();
    // Three ports listened on, none of whose connections is taken: each
    // takes TCP_BACKLOG waiting, on every shard together (k228-rest-1),
    // and the 40 connections below are 14 a port at most.
    let server = |port: u16| A_SERVER + port % 3;
    for k in 0..3 {
        assert!(a.tcp_listen(A_SERVER + k));
    }
    let mut b = Stack::new(stack::Config { mac: B_MAC, address: B_IP, prefix: 24, gateway: Ipv4([10, 0, 2, 2]) });
    b.seed([9; 32]);
    let mut wire = Rec::default();
    let mut woken = Vec::new();
    let mut given = 0;
    struct Waker<'a>(&'a mut Rec, &'a mut Vec<usize>);
    impl stack::Wire for Waker<'_> {
        fn send(&mut self, frame: &[u8]) {
            stack::Wire::send(self.0, frame)
        }
        fn wake(&mut self, queue: usize) {
            self.1.push(queue);
        }
    }
    for port in 41000..41040u16 {
        let mut out = Rec::default();
        let _ = b.tcp_connect(port, Ip::V4(A_IP), server(port), 0, &mut out);
        // (B's first question - who has A's address - answered, and its
        // SYN with it.)
        let mut frames: Vec<Vec<u8>> = out.whole.drain(..).collect();
        while frames.first().is_some_and(|frame| frame[12..14] == [0x08, 0x06]) {
            let question = frames.remove(0);
            a.receive_on(0, &question, false, 0, &mut wire);
            given += 1;
            for answer in wire.whole.drain(..) {
                b.receive(&answer, 0, &mut out);
            }
            wire.sent.clear();
            frames.extend(out.whole.drain(..));
        }
        for frame in frames {
            let said = a.receive_on(0, &frame, false, 0, &mut Waker(&mut wire, &mut woken));
            given += 1;
            assert_eq!(said, stack::Received::Handled);
            let s = a.shard_of(server(port), Ip::V4(B_IP), port);
            assert_eq!(woken.pop(), Some(s), "from port {port}");
            // Taken by that shard's stack alone, which answers it.
            for (t, shard) in shards.iter_mut().enumerate() {
                let mut answered = Rec::default();
                assert_eq!(shard.serve(10, 0, &mut answered), t == s, "port {port}: shard {t}, its shard {s}");
                if t == s {
                    assert!(answered.whole.len() + wire.whole.len() > 0, "a SYN-ACK, or a question for B's card");
                }
            }
        }
    }
    assert!((0..4).all(|s| a.shard_load(s) > 3), "{:?}", (0..4).map(|s| a.shard_load(s)).collect::<Vec<_>>());
    // Each frame from the card counted once: by the control path that
    // took it, not again by the shard that served it.
    shards.iter().for_each(Stack::publish);
    assert_eq!(a.counters().frames_in, given);
}

#[test]
fn a_port_set_aside_for_another_thread_is_not_free() {
    let mut a = Stack::new(stack::Config { mac: A_MAC, address: A_IP, prefix: 24, gateway: Ipv4([10, 0, 2, 2]) });
    let mut shard = a.split(0).unwrap();
    assert!(a.tcp_port_free(50000));
    a.reserve_port(50000);
    assert!(!a.tcp_port_free(50000));
    assert!(!a.tcp_listen(50000), "a listener cannot take a port a connection is being made from");
    // Made, and the reservation let go: still not free while the
    // connection lasts, free once it is gone.
    let mut wire = Rec::default();
    let n = shard.tcp_connect(50000, Ip::V4(B_IP), 80, 0, &mut wire).unwrap();
    a.unreserve_port(50000);
    assert!(!a.tcp_port_free(50000));
    shard.tcp_abort(n, 1, &mut wire);
    assert!(a.tcp_port_free(50000));
}

#[test]
fn every_thread_numbers_its_packets_apart() {
    // Four stacks of one machine - the control path's and three shards' -
    // each on its own thread, sending to everyone at once: no number
    // given twice (the identification is one atomic, K203 step 3).
    let mut a = Stack::with_shards(stack::Config { mac: A_MAC, address: A_IP, prefix: 24, gateway: Ipv4([10, 0, 2, 2]) }, 4);
    let mut stacks: Vec<Stack> = (1..4).map(|s| a.split(s).unwrap()).collect();
    stacks.push(a);
    let threads: Vec<_> = stacks
        .into_iter()
        .map(|mut stack| {
            std::thread::spawn(move || {
                let mut ids = Vec::new();
                let mut wire = |frame: &[u8]| ids.push(u16::from_be_bytes([frame[18], frame[19]]));
                for k in 0..12_000u32 {
                    stack.send_udp(68, Ipv4::BROADCAST, 67, &k.to_le_bytes(), 0, &mut wire);
                }
                ids
            })
        })
        .collect();
    let ids: Vec<u16> = threads.into_iter().flat_map(|thread| thread.join().unwrap()).collect();
    assert_eq!(ids.len(), 48_000);
    let mut seen = std::collections::HashSet::new();
    let repeats = ids.iter().filter(|id| !seen.insert(**id)).count();
    assert_eq!(repeats, 0);
}

#[test]
fn one_answer_sends_what_every_shard_held_for_the_address() {
    // Four shards, each its own stack (K203 step 3), all connecting at
    // once to B, whose card nobody knows yet: one question, each SYN on
    // the address's wait list - and B's one answer, taken by the control
    // path, sends every one of them, in the order they were held.
    use crate::wire::{arp, ethernet};
    let mut a = Stack::with_shards(stack::Config { mac: A_MAC, address: A_IP, prefix: 24, gateway: Ipv4([10, 0, 2, 2]) }, 4);
    a.seed([3; 32]);
    let mut shards: Vec<Stack> = (0..4).map(|s| a.split(s).unwrap()).collect();
    let mut wire = Rec::default();
    let mut order = Vec::new();
    for port in 30000..30400u16 {
        let s = a.shard_of(port, Ip::V4(B_IP), 80);
        if order.iter().filter(|&&(t, _)| t == s).count() < 3 {
            let n = shards[s].tcp_connect(port, Ip::V4(B_IP), 80, 0, &mut wire).unwrap();
            assert!(shards[s].tcp(n).is_some());
            order.push((s, port));
        }
        if order.len() == 12 {
            break;
        }
    }
    let questions = wire.whole.iter().filter(|frame| frame[12..14] == [0x08, 0x06]).count();
    assert_eq!((questions, wire.whole.len()), (1, 1), "one question, and nothing else yet");
    assert_eq!(a.leftovers().3, 12, "every SYN held");
    wire.whole.clear();
    let mut answer = alloc::vec![0u8; 60];
    ethernet::write(&mut answer, A_MAC, B_MAC, ethernet::TYPE_ARP);
    arp::Packet { operation: arp::REPLY, sender_mac: B_MAC, sender_ip: B_IP, target_mac: A_MAC, target_ip: A_IP }.write(&mut answer[14..]);
    a.receive_on(0, &answer, false, 1, &mut wire);
    let ports: Vec<u16> = wire.whole.iter().map(|frame| u16::from_be_bytes([frame[34], frame[35]])).collect();
    assert_eq!(ports, order.iter().map(|&(_, port)| port).collect::<Vec<_>>(), "every SYN, in the order held");
    assert!(wire.whole.iter().all(|frame| frame[..6] == B_MAC));
    assert_eq!(a.leftovers().3, 0);
}

#[test]
fn a_shard_hears_that_its_connections_neighbour_never_answered() {
    // The control path asks for B's card three times and gives up; the
    // connection waiting for it is on a shard another thread serves, which
    // is told on its queue (K203 step 3) - and the connection fails as
    // unreachable then, not after its own tries.
    let mut a = Stack::with_shards(stack::Config { mac: A_MAC, address: A_IP, prefix: 24, gateway: Ipv4([10, 0, 2, 2]) }, 1);
    a.seed([5; 32]);
    let mut shard = a.split(0).unwrap();
    let mut wire = Rec::default();
    let n = shard.tcp_connect(41000, Ip::V4(B_IP), 80, 0, &mut wire).unwrap();
    assert_eq!(wire.whole.len(), 1, "the question");
    for now in [1000, 2000, 3000] {
        a.tick(now, &mut wire, &mut |_| {});
    }
    assert_eq!(shard.tcp(n).and_then(|connection| connection.failure()), None, "not yet: its thread has not looked");
    assert!(shard.serve(16, 3000, &mut wire));
    assert_eq!(shard.tcp(n).and_then(|connection| connection.failure()), Some(crate::tcp::Failure::Unreachable));
    assert_eq!(a.leftovers().3, 0, "nothing held");
}
