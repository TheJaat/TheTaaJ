//! K203 step 1's test (k203-split-1): the stack split into `Tables`,
//! `Neighbours` and shards does what the stack before it did, frame for
//! frame. Two worlds run side by side, the same random scenario in each:
//! machine A - the split stack in one, the stack as it was
//! (`stack_before`) in the other - and machine B, a peer on the same wire
//! (the split stack in both). Everything A sends, says and is asked
//! about must be the same in both worlds at every step: its frames and
//! their hints, what it makes of each frame, connections' numbers,
//! states and bytes, its counters and its next timer. Kept for this
//! step only, as `stack_before` is.

use crate::stack::{self, Stack};
use crate::stack_before;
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

impl stack_before::Wire for Rec {
    fn send(&mut self, frame: &[u8]) {
        stack_before::Wire::send_on(self, 0, frame);
    }
    fn send_on(&mut self, interface: usize, frame: &[u8]) {
        self.sent.push((interface, frame.to_vec(), None));
        self.whole.push(frame.to_vec());
    }
    fn send_hinted_on(&mut self, interface: usize, frame: &[u8], hint: stack_before::Hint) {
        self.hinted(interface, frame, stack::Hint { checksum_start: hint.checksum_start, checksum_offset: hint.checksum_offset, segment: hint.segment });
    }
    fn send_hinted(&mut self, frame: &[u8], hint: stack_before::Hint) {
        stack_before::Wire::send_hinted_on(self, 0, frame, hint);
    }
}

/// What the scenario asks of machine A, of either stack.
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
machine!(stack_before::Stack, stack_before);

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
    let mut split: World<Stack> = World::new(seed, six);
    let mut before: World<stack_before::Stack> = World::new(seed, six);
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
                let _ = std::fs::write(format!("{dir}/before.log"), before.log.join("\n"));
            }
        }
        for (n, (a, b)) in split.log.iter().zip(&before.log).enumerate() {
            assert!(a == b, "seed {seed}, step {step}, line {n}:\n split:  {a}\n before: {b}");
        }
        assert_eq!(split.log.len(), before.log.len(), "seed {seed}, step {step}: a different number of things happened");
        split.log.clear();
        before.log.clear();
    }
}

#[test]
fn the_split_stack_sends_what_the_one_before_it_sent() {
    for seed in 1..=24u64 {
        same_in_both(seed, 1500);
    }
}

#[test]
fn the_scenarios_do_something() {
    // (That the comparison is worth something: connections are made,
    // bytes go through, loopback and the wire are both used.)
    let mut world: World<Stack> = World::new(5, false);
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

/// MB/s through loopback on one connection, `mib` MiB, a stack of
/// kind `M`: the stack's own work, with no machine around it.
fn through_loopback<M: Machine>(mib: usize) -> f64 {
    let mut a = M::make(A_MAC, A_IP);
    let mut wire = Rec::default();
    assert!(a.listen(9000));
    let to = Ip::V4(Ipv4([127, 0, 0, 1]));
    let n = a.connect(40000, to, 9000, 0, &mut wire);
    assert_eq!(n, "Ok(0)");
    let data = alloc::vec![0x5Au8; 1 << 20];
    let mut piece = alloc::vec![0u8; 256 * 1024];
    let (mut written, mut got, mut b) = (0usize, 0usize, None);
    let total = mib << 20;
    let start = std::time::Instant::now();
    let mut now = 0;
    while got < total {
        now += 1;
        while let Some((frame, checked)) = a.take_looped() {
            a.receive(&frame, checked, now, &mut wire);
        }
        if written < total {
            let at = written % data.len();
            written += a.write(0, &data[at..], now, &mut wire);
        }
        b = b.or_else(|| a.accept(9000).map(|(n, _, _)| n));
        if let Some(b) = b {
            let count = a.peek(b, &mut piece);
            a.consume(b, count, now, &mut wire);
            got += count;
        }
    }
    total as f64 / start.elapsed().as_secs_f64() / 1e6
}

#[test]
#[ignore]
fn loopback_as_fast_as_before() {
    // cargo test --release -- --ignored --nocapture loopback_as_fast:
    // before and after in turn, so that the host's other work falls on
    // both.
    for round in 0..5 {
        let before = through_loopback::<stack_before::Stack>(512);
        let split = through_loopback::<Stack>(512);
        std::println!("round {round}: before {before:.0} MB/s, split {split:.0} MB/s");
    }
}
