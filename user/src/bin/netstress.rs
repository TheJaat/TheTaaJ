//! netstress: many connections at once, on threads of their own, through
//! the network service's threads (K203 step 3) - a program on the disk.
//!
//!   netstress HOST PORT [THREADS [ROUNDS]]
//!
//! THREADS threads (default 8), each ROUNDS connections (default 40) one
//! after another, every other one through loopback - to an echo server of
//! its own in this program, on port 7300 + its number - and the rest to
//! the echo server on HOST:PORT, through the card. Each sends a pattern of
//! its own of up to 256 KiB while it reads, then its end; every byte that
//! comes back is checked, and then the end. One in eight is dropped half
//! sent instead (its program gone: the connection is closed under it).
//!
//! Then, once every thread is done: no connection is left over once the
//! last ones' TIME-WAIT has passed - the shards INFO says (`netinfo`) are
//! all empty again. "netstress: passed" and exit code 0, or each failure
//! and 1. A thread stuck (a lost wake-up, a lock never given back) is a
//! test that never ends: its script's timeout says so.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};

use taaj::net::{Ip, Ipv4, Net, NetError, TcpListener, TcpStream};
use taaj::{eprintln, println};

taaj::program!(main);

/// The first loopback echo server's port: thread `i`'s is this plus `i`.
const ECHO_PORT: u16 = 7300;
/// The most bytes one connection sends.
const SIZE_MAX: u64 = 256 << 10;
/// How long one connection may take, in ticks, before it is called stuck.
const CONNECTION_WAIT: u64 = 60 * abi::TICKS_PER_SECOND;
/// How long the last connections may take to be gone (TIME-WAIT is ten
/// seconds: `net::tcp::TIME_WAIT_MS`).
const LEFT_WAIT: u64 = 40 * abi::TICKS_PER_SECOND;

/// Byte `n` of connection `seed`'s pattern.
fn pattern(seed: u64, n: u64) -> u8 {
    let x = (seed << 32 ^ n).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    (x >> 56) as u8
}

/// What the threads count together.
#[derive(Default)]
struct Counts {
    connections: AtomicU64,
    bytes: AtomicU64,
    aborted: AtomicU64,
    failed: AtomicU64,
}

/// Thread `i`'s loopback echo server: one connection at a time (its
/// thread makes one at a time), every byte sent back, then the end.
fn echo(mut listener: TcpListener, rounds: u32) -> Result<(), NetError> {
    let mut data = [0u8; 16 << 10];
    for _ in 0..rounds {
        let Some(mut stream) = listener.accept_until(u64::MAX)? else { continue };
        loop {
            match stream.read_until(&mut data, u64::MAX) {
                Ok(Some(0)) => {
                    let _ = stream.shutdown();
                    break;
                }
                Ok(Some(n)) => {
                    if stream.write(&data[..n]).is_err() {
                        break;
                    }
                }
                // Dropped by its client (K203's test drops one in
                // eight): the next.
                Ok(None) | Err(_) => break,
            }
        }
    }
    Ok(())
}

/// A connection, retried while the service has no room (the connections
/// before it may still be in TIME-WAIT).
fn connect(net: &Net, to: Ip, port: u16) -> Result<TcpStream, NetError> {
    let deadline = taaj::ticks() + CONNECTION_WAIT;
    loop {
        match net.tcp_connect(to, port) {
            Err(NetError::Refused(abi::net::NO_ROOM)) if taaj::ticks() < deadline => taaj::sleep(5),
            other => return other,
        }
    }
}

/// One connection: `size` bytes of `seed`'s pattern sent while what
/// comes back is read and checked - or, if `abort`, dropped half sent.
fn one(net: &Net, to: Ip, port: u16, seed: u64, size: u64, abort: bool, counts: &Counts) -> Result<(), &'static str> {
    let mut stream = connect(net, to, port).map_err(NetError::describe)?;
    let deadline = taaj::ticks() + CONNECTION_WAIT;
    let (mut sent, mut got, mut shut) = (0u64, 0u64, false);
    let mut piece = [0u8; 16 << 10];
    let mut data = [0u8; 16 << 10];
    loop {
        if taaj::ticks() > deadline {
            return Err("stuck: no end in a minute");
        }
        let mut moved = false;
        if sent < size {
            let count = (size - sent).min(piece.len() as u64) as usize;
            for (k, byte) in piece[..count].iter_mut().enumerate() {
                *byte = pattern(seed, sent + k as u64);
            }
            let wrote = stream.try_write(&piece[..count]).map_err(|_| "the connection broke while sending")?;
            sent += wrote as u64;
            moved = wrote > 0;
        }
        if abort && sent >= size / 2 {
            // Its program gone, the connection with it.
            drop(stream);
            counts.aborted.fetch_add(1, Ordering::Relaxed);
            return Ok(());
        }
        if sent == size && !shut {
            stream.shutdown().map_err(|_| "the end could not be said")?;
            shut = true;
        }
        let wait = if moved { taaj::ticks() } else { taaj::ticks() + 1 };
        match stream.read_until(&mut data, wait).map_err(|_| "the connection broke while reading")? {
            Some(0) if got == size => break,
            Some(0) => return Err("the end before every byte came back"),
            Some(n) => {
                if got + n as u64 > size {
                    return Err("more came back than was sent");
                }
                if data[..n].iter().enumerate().any(|(k, &byte)| byte != pattern(seed, got + k as u64)) {
                    return Err("a byte came back wrong");
                }
                got += n as u64;
            }
            None => {}
        }
    }
    counts.connections.fetch_add(1, Ordering::Relaxed);
    counts.bytes.fetch_add(2 * size, Ordering::Relaxed);
    Ok(())
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let (Some(host), Some(port)) = (
        arguments.first().and_then(|text| Ipv4::parse(text)),
        arguments.get(1).and_then(|text| text.parse::<u16>().ok()).filter(|&port| port != 0),
    ) else {
        eprintln!("usage: netstress HOST PORT [THREADS [ROUNDS]]");
        return 2;
    };
    let threads = arguments.get(2).and_then(|n| n.parse::<u16>().ok()).unwrap_or(8).clamp(1, 32);
    let rounds = arguments.get(3).and_then(|n| n.parse::<u32>().ok()).unwrap_or(40).max(1);
    let Some(net) = Net::find() else {
        eprintln!("netstress: no network for this program");
        return 1;
    };
    println!("netstress: {threads} threads, {rounds} connections each, half through loopback, half to {host}:{port}");
    let started = taaj::ticks();
    let counts = Arc::new(Counts::default());
    let mut handles = Vec::new();
    for i in 0..threads {
        let echo_port = ECHO_PORT + i;
        // Its echo server first, listening before its first connection,
        // on a thread of its own: one connection for each of its thread's
        // through loopback.
        let listener = match net.tcp_listen(echo_port) {
            Ok(listener) => listener,
            Err(error) => {
                eprintln!("netstress: no echo server on {echo_port}: {}", error.describe());
                return 1;
            }
        };
        let serves = rounds.div_ceil(2);
        if taaj::thread::spawn(move || {
            if let Err(error) = echo(listener, serves) {
                eprintln!("netstress: the echo server on {echo_port}: {}", error.describe());
            }
        })
        .is_err()
        {
            eprintln!("netstress: no thread for an echo server");
            return 1;
        }
        let counts = Arc::clone(&counts);
        let Some(net) = Net::find() else { return 1 };
        match taaj::thread::spawn(move || {
            let mut dice = 0x2545_f491_4f6c_dd1d_u64 ^ (u64::from(i) + 1).wrapping_mul(0x9e37_79b9);
            for round in 0..rounds {
                dice ^= dice << 13;
                dice ^= dice >> 7;
                dice ^= dice << 17;
                let seed = u64::from(i) << 20 | u64::from(round);
                // Now and then nothing at all: a connection that only ends.
                let size = if dice % 16 == 0 { 0 } else { dice % SIZE_MAX };
                let abort = size > 0 && (dice >> 20) % 8 == 0;
                let (to, to_port) = if round % 2 == 0 { (Ip::V4(Ipv4([127, 0, 0, 1])), echo_port) } else { (Ip::V4(host), port) };
                if let Err(why) = one(&net, to, to_port, seed, size, abort, &counts) {
                    counts.failed.fetch_add(1, Ordering::Relaxed);
                    let place = if round % 2 == 0 { "through loopback" } else { "to the host" };
                    println!("netstress: FAILED thread {i} connection {round} ({size} bytes {place}): {why}");
                    // (Its echo server waits for this one: the rest of
                    // its loopback ones are not made.)
                    if round % 2 == 0 {
                        return;
                    }
                }
            }
        }) {
            Ok(handle) => handles.push(handle),
            Err(_) => {
                eprintln!("netstress: no thread for connections");
                return 1;
            }
        }
    }
    handles.into_iter().for_each(taaj::thread::JoinHandle::join);
    let seconds = (taaj::ticks() - started) / abi::TICKS_PER_SECOND;
    let (connections, bytes, aborted, failed) = (
        counts.connections.load(Ordering::Relaxed),
        counts.bytes.load(Ordering::Relaxed),
        counts.aborted.load(Ordering::Relaxed),
        counts.failed.load(Ordering::Relaxed),
    );
    println!("netstress: {connections} connections whole, {bytes} bytes checked, {aborted} dropped half sent, {failed} failed, in {seconds} s");
    // Nothing left over: every connection gone once TIME-WAIT has passed.
    let deadline = taaj::ticks() + LEFT_WAIT;
    let mut left = net.shards().unwrap_or_default();
    while left.iter().any(|&load| load > 0) && taaj::ticks() < deadline {
        taaj::sleep(abi::TICKS_PER_SECOND / 2);
        left = net.shards().unwrap_or_default();
    }
    println!("netstress: shards {}, connections left {:?}", left.len(), left);
    let expected = u64::from(threads) * u64::from(rounds);
    if failed == 0 && connections + aborted == expected && !left.is_empty() && left.iter().all(|&load| load == 0) {
        println!("netstress: passed");
        0
    } else {
        println!("netstress: FAILED ({} of {expected} connections accounted for)", connections + aborted);
        1
    }
}
