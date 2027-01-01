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
//!   5. a request that the service dies serving (net.admin's CRASH,
//!      K148): after the second time it is refused, and the service
//!      stays - also for the same question twice with the service asked
//!      to end in between, which is nobody's death (crash-count-1);
//!   6. two connections after that, made at once: the shard's connector
//!      (net-fast-4) gone with the service, and asked for again;
//!   7. the service asked to end while connections are made and taken
//!      as fast as they go on a port's two shared, deferred listeners:
//!      after it, each connection made is taken in time, by both.
//!
//! Needs "net.admin" as its "net" (its manifest).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::sync::Arc;
use core::sync::atomic::{AtomicBool, Ordering};
use taaj::net::{Ip, Ipv4, Net, NetError, TcpListener, TcpStream};
use taaj::sync::Mutex;
use taaj::{println, Error};

taaj::program!(main);

const LOOPBACK: Ipv4 = Ipv4([127, 0, 0, 1]);
/// How long anything here is waited for: two seconds.
const WAIT: u64 = 200;
/// How long the network service may take to come back: twenty.
const BACK_WAIT: u64 = 2000;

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

/// How long step 7's load runs before the restart, and after it: a
/// second each.
const LOAD: u64 = 100;

/// At most this many of step 7's connections a tick (at most 1000 a
/// second): each made from here holds its port until its TIME-WAIT would
/// have ended (10 s). Unpaced, 8700 in two seconds used up the ports, and
/// the connections that check the listeners after were refused
/// (NO_ROOM).
const LOAD_PER_TICK: u32 = 10;

/// Step 7's load: connections made to `port`, a byte written on each,
/// and taken on whichever of `listeners` has it, until `stop` - through
/// the restart too (what fails then is tried again). Gives back the
/// listeners, and how many were taken.
fn load(port: u16, mut listeners: [TcpListener; 2], stop: &AtomicBool) -> ([TcpListener; 2], u32) {
    let mut taken = 0;
    let Some(net) = Net::find() else { return (listeners, taken) };
    let (mut tick, mut this_tick) = (taaj::ticks(), 0);
    while !stop.load(Ordering::Relaxed) {
        if taaj::ticks() != tick {
            (tick, this_tick) = (taaj::ticks(), 0);
        } else if this_tick >= LOAD_PER_TICK {
            taaj::sleep(1);
            continue;
        }
        this_tick += 1;
        let Ok(mut out) = net.tcp_connect(LOOPBACK, port) else {
            taaj::sleep(1);
            continue;
        };
        // Its first byte: a deferred listener hands it over with it.
        let _ = out.write(b"x");
        let deadline = taaj::ticks() + WAIT / 4;
        'taking: while taaj::ticks() < deadline {
            for listener in listeners.iter_mut() {
                // Asks for one if none is asked for, and takes one come.
                if let Ok(Some(_)) = listener.accept_until(taaj::ticks()) {
                    taken += 1;
                    break 'taking;
                }
            }
            let channels = [listeners[0].channel(), listeners[1].channel()];
            if taaj::object_wait_until(&channels, deadline).is_err() {
                taaj::sleep(1);
            }
        }
    }
    (listeners, taken)
}

/// 7 (net-fast-5, with keeper-leak-1's owed keeps): the service asked
/// to end while connections are made and taken as fast as they go on a
/// port's two listeners (LISTENER_SHARE, deferred). Each take is two
/// keeps of its listener (the ask, and the hand-over), and init's queue
/// fills; a keep lost - or owed and lost with the service - leaves the
/// next service fewer connections asked for than the program has asked,
/// and an accept waits for ever. After: every connection made is taken,
/// on both listeners.
fn under_load(net: &Net, checks: &mut Checks) {
    let Ok(first) = net.tcp_listen(0) else {
        checks.check(false, "a port to listen on, for the load");
        return;
    };
    let port = first.port();
    let _ = first.defer();
    let Ok(second) = first.share() else {
        checks.check(false, "a second listener of the port, shared");
        return;
    };
    let stop = Arc::new(AtomicBool::new(false));
    let done: Arc<Mutex<Option<([TcpListener; 2], u32)>>> = Arc::new(Mutex::new(None));
    let thread = {
        let (stop, done) = (Arc::clone(&stop), Arc::clone(&done));
        taaj::thread::spawn(move || {
            let back = load(port, [first, second], &stop);
            *done.lock() = Some(back);
        })
    };
    let Ok(thread) = thread else {
        checks.check(false, "a thread for the load");
        return;
    };
    taaj::sleep(LOAD);
    checks.check(net.restart().is_ok(), "the network service asked to end, under load");
    let deadline = taaj::ticks() + BACK_WAIT;
    while net.info().is_err() && taaj::ticks() < deadline {
        taaj::sleep(10);
    }
    checks.check(net.info().is_ok(), "the network service was started again, under load");
    taaj::sleep(LOAD);
    stop.store(true, Ordering::Relaxed);
    thread.join();
    let Some((mut listeners, taken)) = done.lock().take() else {
        checks.check(false, "the load's listeners back");
        return;
    };
    println!("[netsurvive] {taken} connections made and taken under load, the service restarted among them");
    checks.check(taken > 0, "connections taken under load");
    // What was handed over already is taken (a connection from before
    // the restart is gone: it is only let go). Each listener has then
    // asked for one more, as the service should know.
    for listener in listeners.iter_mut() {
        while let Ok(Some(_)) = listener.accept_until(taaj::ticks()) {}
    }
    // Then each takes one in time, the first, then the second. A
    // connection goes only to a listener that has asked for one: made
    // for the first, it may go to the second (which then has none asked
    // for), and the next goes to the first; the first has none asked for
    // when the second's turn comes. So two connections at most each -
    // unless the service has a listener asking for fewer than it did.
    for (n, which) in ["first", "second"].into_iter().enumerate() {
        let mut got = false;
        for _ in 0..2 {
            if let Ok(Some(_)) = listeners[n].accept_until(taaj::ticks()) {
                got = true;
                break;
            }
            let mut out = match net.tcp_connect(LOOPBACK, port) {
                Ok(out) => out,
                Err(error) => {
                    println!("[netsurvive] after the restart under load, a connection for the {which} listener not made: {error:?}");
                    break;
                }
            };
            let _ = out.write(b"x");
            if let Ok(Some(_)) = listeners[n].accept_until(taaj::ticks() + WAIT) {
                got = true;
                break;
            }
        }
        checks.check(got, "a connection taken in time by each listener after the restart under load");
        println!("[netsurvive] after the restart under load, the {which} listener took a connection: {got}");
    }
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

    // 5: a request that kills.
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

    under_load(&net, &mut checks);

    if checks.failed == 0 {
        println!("[netsurvive] {} checks, all passed: the sockets and the listener were kept", checks.done);
        0
    } else {
        println!("[netsurvive] {} of {} checks failed", checks.failed, checks.done);
        1
    }
}
