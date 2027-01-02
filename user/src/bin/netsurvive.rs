//! netsurvive - K59's check: a program's sockets and listeners outlive
//! the network service, and its connections end with a clear word.
//!
//! On this machine alone (127.0.0.1, K33):
//!
//!   1. two UDP sockets and a port listened on; a datagram from one to
//!      the other, and a connection made and taken - before;
//!   2. the listener says it will take one more connection; the network
//!      service is asked to end (net.admin's RESTART), and init starts
//!      it again;
//!   3. both ends of the connection find it gone: "no network" - not a
//!      read that waits for ever, nor a channel closed and nothing said;
//!   4. a datagram between the same two sockets, and a connection to the
//!      same port, taken by the same listener without asking again (it
//!      had asked before), and a line both ways on it - after.
//!
//!   5. under load (accept-keep-1): LOADED more listeners each say, at
//!      once, that they will take ASKS connections - a keep of each
//!      one's count in the service's hold each time - while LOAD_THREADS
//!      threads make and take connections through loopback, which keeps
//!      the hold busier still (two keeps each); the service is asked to
//!      end meanwhile. Once it is back, every one of those asks is
//!      answered: ASKS connections to each port, each handed over without
//!      asking again. A count the old service had raised but its hold had
//!      not yet been sent (init's queue full) was lost with it, and a
//!      program waiting in accept waited for ever;
//!
//!   6. a request that the service dies serving (net.admin's CRASH,
//!      K148): after the second time it is refused, and the service
//!      stays - also for the same question twice with the service asked
//!      to end in between, which is nobody's death (crash-count-1);
//!   6. two connections after that, made at once: the shard's connector
//!      (net-fast-4) gone with the service, and asked for again.
//!
//! Needs "net.admin" as its "net" (its manifest).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::sync::Arc;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use taaj::net::{Ip, Ipv4, Net, NetError, TcpListener, TcpStream};
use taaj::{println, Error};

taaj::program!(main);

const LOOPBACK: Ipv4 = Ipv4([127, 0, 0, 1]);
/// How long anything here is waited for: two seconds.
const WAIT: u64 = 200;
/// How long the network service may take to come back: twenty.
const BACK_WAIT: u64 = 2000;
/// Step 5's listeners, and how many connections each says it will take,
/// at once: LOADED * ASKS keeps, each listener's channel at most a
/// queue's worth (abi::CHANNEL_QUEUE_MAX) ahead.
const LOADED: usize = 16;
const ASKS: usize = 8;
/// And its threads making and taking connections meanwhile.
const LOAD_THREADS: usize = 4;

struct Checks {
    done: u32,
    failed: u32,
}

impl Checks {
    fn check(&mut self, ok: bool, what: &str) {
        self.done += 1;
        if !ok {
            self.failed += 1;
            println!("[netsurvive] failed: {what}");
        }
    }
}

/// A datagram `text` from `from` to `to`'s port, and whether `to` got
/// it, from `from`'s port.
fn datagram(from: &taaj::net::UdpSocket, to: &taaj::net::UdpSocket, text: &[u8]) -> bool {
    if from.send_to(LOOPBACK, to.port(), text).is_err() {
        return false;
    }
    let mut data = [0u8; abi::net::DATAGRAM_MAX];
    matches!(to.receive_until(&mut data, taaj::ticks() + WAIT),
        Ok(Some((Ip::V4(sender), port, length))) if sender == LOOPBACK && port == from.port() && data[..length] == *text)
}

/// A line from `a` to `b` and an answer back.
fn exchange(a: &mut TcpStream, b: &mut TcpStream) -> bool {
    let mut line = [0u8; 16];
    let deadline = taaj::ticks() + WAIT;
    a.write(b"ping").is_ok()
        && matches!(b.read_until(&mut line, deadline), Ok(Some(4)))
        && line[..4] == *b"ping"
        && b.write(b"pong").is_ok()
        && matches!(a.read_until(&mut line, deadline), Ok(Some(4)))
        && line[..4] == *b"pong"
}

/// Whether reading `stream` says the network went away (K59) - and not
/// "the end", nor nothing for ever.
fn gone(stream: &mut TcpStream) -> bool {
    let mut byte = [0u8; 1];
    matches!(stream.read_until(&mut byte, taaj::ticks() + BACK_WAIT), Err(NetError::Unreachable(Error::PeerClosed)))
}

/// Step 5's loaders: connections made to `listener` and taken from it,
/// through loopback, until `stop` - each one two keeps of the listener's
/// count (asked for, handed over), on the service's threads. How many
/// went both ways, in `made`.
fn load(net: Net, mut listener: TcpListener, stop: Arc<AtomicBool>, made: Arc<AtomicU32>) {
    let port = listener.port();
    while !stop.load(Ordering::Relaxed) {
        // While the service is away, refused or gone at once: tried
        // again a little later.
        let Ok(out) = net.tcp_connect(LOOPBACK, port) else {
            taaj::sleep(5);
            continue;
        };
        match listener.accept_until(taaj::ticks() + WAIT) {
            Ok(Some(taken)) => {
                made.fetch_add(1, Ordering::Relaxed);
                drop(taken);
            }
            _ => taaj::sleep(5),
        }
        drop(out);
    }
}

/// Step 5: asks made just before the service ends are answered by the
/// next (accept-keep-1).
///
/// Its end is the network service's fourth in this program (step 2's,
/// this, step 6's two crashes; the third crash is refused, no end): init
/// gives up on a service at its fifth end in 30 s (net.service keeps the
/// default `restart 5 in 30`), so one more end in these steps, or an
/// unexpected one meanwhile, would leave tcp-test with no network.
fn under_load(net: &Net, checks: &mut Checks) {
    let stop = Arc::new(AtomicBool::new(false));
    let made = Arc::new(AtomicU32::new(0));
    let mut loaders = alloc::vec::Vec::new();
    for _ in 0..LOAD_THREADS {
        let (Some(own), Ok(listener)) = (Net::find(), net.tcp_listen(0)) else {
            checks.check(false, "a loader's listener");
            continue;
        };
        let (stop, made) = (Arc::clone(&stop), Arc::clone(&made));
        match taaj::thread::spawn(move || load(own, listener, stop, made)) {
            Ok(thread) => loaders.push(thread),
            Err(_) => checks.check(false, "a loader's thread"),
        }
    }
    let mut listeners = alloc::vec::Vec::new();
    for _ in 0..LOADED {
        match net.tcp_listen(0) {
            Ok(listener) => listeners.push(listener),
            Err(_) => checks.check(false, "a listener for the load"),
        }
    }
    // The loaders going first, so the hold is busy before the asks.
    let deadline = taaj::ticks() + WAIT;
    while made.load(Ordering::Relaxed) < 20 && taaj::ticks() < deadline {
        taaj::sleep(1);
    }
    // The asks, round by round over the listeners - each a keep - and
    // the service asked to end right behind them. Raw, on the channels:
    // `accept_until` asks once more itself if nothing is outstanding.
    for _ in 0..ASKS {
        for listener in &listeners {
            checks.check(taaj::send(listener.channel(), &[abi::net::LISTENER_ACCEPT], &[]).is_ok(), "an ask sent");
        }
    }
    checks.check(net.restart().is_ok(), "the network service asked to end under load");
    let deadline = taaj::ticks() + BACK_WAIT;
    while net.info().is_err() && taaj::ticks() < deadline {
        taaj::sleep(10);
    }
    stop.store(true, Ordering::Relaxed);
    loaders.into_iter().for_each(taaj::thread::JoinHandle::join);
    println!("[netsurvive] {} connections made and taken by the loaders", made.load(Ordering::Relaxed));

    // Every ask answered: ASKS connections to each port, each handed
    // over on the listener's channel without asking again. One not
    // handed over within WAIT is an ask lost: that listener's rest are
    // not tried.
    let mut answered = 0;
    for listener in &listeners {
        for _ in 0..ASKS {
            let Ok(out) = net.tcp_connect(LOOPBACK, listener.port()) else { break };
            let mut message = [0u8; abi::net::DATAGRAM6_HEADER];
            // Two handles since net-fast-4 (mak-hand-1's merge): a
            // ringed listener - as `tcp_listen` makes - is handed the
            // stream's channel and its rings' memory at once; a buffer
            // for one refused every handover ("0 of 128").
            let mut handles = [0u64; 2];
            let handed = match taaj::receive_until(listener.channel(), &mut message, &mut handles, taaj::ticks() + WAIT) {
                Ok((_, count @ 1..=2)) => {
                    for &handle in &handles[..count] {
                        let _ = taaj::close(handle);
                    }
                    true
                }
                _ => false,
            };
            drop(out);
            if !handed {
                break;
            }
            answered += 1;
        }
    }
    let asked = LOADED * ASKS;
    println!("[netsurvive] {answered} of {asked} connections asked for before the end under load were handed over after it");
    checks.check(answered == asked, "every connection asked for before the end under load handed over after it");
}

fn main() -> i64 {
    let Some(net) = Net::find() else {
        println!("[netsurvive] no network for this program");
        return 1;
    };
    let mut checks = Checks { done: 0, failed: 0 };
    let (Ok(a), Ok(b), Ok(mut listener)) = (net.udp_bind(0), net.udp_bind(0), net.tcp_listen(0)) else {
        println!("[netsurvive] no sockets, or no port to listen on");
        return 1;
    };
    let port = listener.port();
    println!("[netsurvive] sockets on ports {} and {}, listening on {port}", a.port(), b.port());

    // 1: before.
    checks.check(datagram(&a, &b, b"before"), "a datagram before");
    let mut out = net.tcp_connect(LOOPBACK, port);
    let mut taken = listener.accept_until(taaj::ticks() + WAIT);
    let made = matches!((&out, &taken), (Ok(_), Ok(Some(_))));
    checks.check(made, "a connection made and taken before");
    if let (Ok(out), Ok(Some(taken))) = (&mut out, &mut taken) {
        checks.check(exchange(out, taken), "a line both ways on it");
    }

    // 2: one more connection asked for; then the service ends. (Its
    // turn to take the ask comes before the restart's: it is idle.)
    checks.check(matches!(listener.acceptable(), Ok(false)), "one more connection asked for");
    taaj::sleep(20);
    checks.check(net.restart().is_ok(), "the network service asked to end");

    // 3: the connection is gone, at both ends, and says so.
    if let (Ok(out), Ok(Some(taken))) = (&mut out, &mut taken) {
        checks.check(gone(out), "the connection made: the network went away");
        checks.check(gone(taken), "the connection taken: the network went away");
        checks.check(matches!(out.write(b"x"), Err(NetError::Unreachable(Error::PeerClosed))), "a write says so too");
    }

    // The service is back once it answers.
    let deadline = taaj::ticks() + BACK_WAIT;
    while net.info().is_err() && taaj::ticks() < deadline {
        taaj::sleep(10);
    }
    checks.check(net.info().is_ok(), "the network service was started again");
    println!("[netsurvive] the network service ended, and was started again");

    // 4: after.
    checks.check(datagram(&a, &b, b"after"), "a datagram after, between the same sockets");
    checks.check(datagram(&b, &a, b"and back"), "and the other way");
    let mut again = net.tcp_connect(LOOPBACK, port);
    // Asked for before the service ended: not asked again.
    let mut taken_again = listener.accept_until(taaj::ticks() + WAIT);
    checks.check(matches!((&again, &taken_again), (Ok(_), Ok(Some(_)))), "a connection to the same port, taken by the same listener as asked before");
    if let (Ok(again), Ok(Some(taken_again))) = (&mut again, &mut taken_again) {
        checks.check(exchange(again, taken_again), "a line both ways on it");
    }
    // And one more (net-fast-4): the first after the restart found the
    // connector it had gone and asked the old way; this one asks for a
    // new connector, and keeps it - for step 6 to find it gone.
    let mut more = net.tcp_connect(LOOPBACK, port);
    let mut taken_more = listener.accept_until(taaj::ticks() + WAIT);
    checks.check(matches!((&more, &taken_more), (Ok(_), Ok(Some(_)))), "another connection after the restart");
    if let (Ok(more), Ok(Some(taken_more))) = (&mut more, &mut taken_more) {
        checks.check(exchange(more, taken_more), "a line both ways on it");
    }

    // 5: the same under load.
    under_load(&net, &mut checks);

    // 6: a request that kills.
    for time in ["once", "twice"] {
        checks.check(matches!(net.crash(), Err(NetError::Unreachable(Error::PeerClosed))), "the service died serving a request");
        println!("[netsurvive] the network service died serving a request, {time}");
        // The next one answers once it has its address again.
        let deadline = taaj::ticks() + BACK_WAIT;
        while net.info().is_err() && taaj::ticks() < deadline {
            taaj::sleep(10);
        }
    }
    checks.check(matches!(net.crash(), Err(error) if !matches!(error, NetError::Unreachable(_))), "the third time the request is refused");
    checks.check(net.info().is_ok(), "and the service is there for the others");
    checks.check(datagram(&a, &b, b"still"), "a datagram between the same sockets");

    // 6 (net-fast-4): connections after the service died - the shard's
    // connector this program kept (step 4) went with it: the first
    // connect finds it gone and asks the old way, the second asks for a
    // new one and goes through it; neither waits.
    for n in ["first", "second"] {
        let started = taaj::ticks();
        let mut made = net.tcp_connect(LOOPBACK, port);
        let mut taken = listener.accept_until(taaj::ticks() + WAIT);
        let quick = taaj::ticks() - started < WAIT;
        checks.check(quick && matches!((&made, &taken), (Ok(_), Ok(Some(_)))), "a connection after the service died, made at once");
        if let (Ok(made), Ok(Some(taken))) = (&mut made, &mut taken) {
            checks.check(exchange(made, taken), "a line both ways on it");
        }
        println!("[netsurvive] the {n} connection after the deaths");
    }

    if checks.failed == 0 {
        println!("[netsurvive] {} checks, all passed: the sockets and the listener were kept", checks.done);
        0
    } else {
        println!("[netsurvive] {} of {} checks failed", checks.failed, checks.done);
        1
    }
}
