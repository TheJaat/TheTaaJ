//! netbench: the network benchmark (K53) - what the network costs,
//! measured from a program, so the network lane's speed items have
//! numbers to be measured against.
//!
//!   netbench HOST SINK SOURCE CLOSE [MIB]
//!
//! HOST is the other side (10.0.2.2 on QEMU's own network, where this
//! host's ports are), with three TCP ports there (netbench-host.py):
//!
//!   SINK    takes everything sent to it, then says how much (8 bytes)
//!   SOURCE  sends as many bytes as it is asked (8 bytes), then closes
//!   CLOSE   accepts a connection and closes it at once
//!
//! Measured:
//!   - TCP throughput both ways: MIB (default 16) to SINK, as much from
//!     SOURCE;
//!   - connections a second: 200 to CLOSE, each made and ended;
//!   - a ping's round trip to HOST, 50 of them: median and the worst;
//!   - TCP through loopback (K33): MIB from this program to itself,
//!     the network service and its stack alone, no card.
//!
//! Each TCP measurement says, in brackets, what its streams' bytes went
//! through between this program and the service: shared rings (K210),
//! or messages.
//!
//! Only the numbers are printed, and "netbench: done": whether they are
//! good is for the journal.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
use taaj::net::{Ipv4, Net, NetError, TcpStream};
use taaj::{eprintln, println};

taaj::program!(main);

const CONNECTIONS: usize = 200;
const PINGS: u16 = 50;
const LOOPBACK_PORT: u16 = 9100;

fn megabytes_per_second(bytes: u64, ns: u64) -> u64 {
    bytes * 1000 / ns.max(1)
}

/// `count` bytes on `stream`, in writes of 64 KiB.
fn send_all(stream: &mut TcpStream, count: u64) -> Result<(), NetError> {
    let chunk = [0x5au8; 64 << 10];
    let mut left = count;
    while left > 0 {
        let n = left.min(chunk.len() as u64) as usize;
        stream.write(&chunk[..n])?;
        left -= n as u64;
    }
    Ok(())
}

/// Everything until the end: how many bytes.
fn read_all(stream: &mut TcpStream) -> Result<u64, NetError> {
    // Room for a whole record of the stream's ring (K210): read straight
    // from it.
    let mut buffer = [0u8; 64 << 10];
    let mut total = 0u64;
    loop {
        match stream.read(&mut buffer)? {
            0 => return Ok(total),
            n => total += n as u64,
        }
    }
}

/// What a stream's bytes went through: shared rings (K210), or messages.
fn way(stream: &TcpStream) -> &'static str {
    if stream.ringed() { "rings" } else { "messages" }
}

fn to_sink(net: &Net, host: Ipv4, port: u16, bulk: u64) -> Result<(u64, &'static str), NetError> {
    let mut stream = net.tcp_connect(host, port)?;
    let start = taaj::monotonic_ns();
    send_all(&mut stream, bulk)?;
    stream.shutdown()?;
    let mut count = [0u8; 8];
    let mut got = 0;
    while got < 8 {
        match stream.read(&mut count[got..])? {
            0 => break,
            n => got += n,
        }
    }
    let ns = taaj::monotonic_ns() - start;
    if u64::from_le_bytes(count) != bulk {
        return Err(NetError::Refused(abi::net::BAD_REQUEST));
    }
    Ok((megabytes_per_second(bulk, ns), way(&stream)))
}

fn from_source(net: &Net, host: Ipv4, port: u16, bulk: u64) -> Result<u64, NetError> {
    let mut stream = net.tcp_connect(host, port)?;
    let start = taaj::monotonic_ns();
    stream.write(&bulk.to_le_bytes())?;
    let got = read_all(&mut stream)?;
    let ns = taaj::monotonic_ns() - start;
    if got != bulk {
        return Err(NetError::Refused(abi::net::BAD_REQUEST));
    }
    Ok(megabytes_per_second(bulk, ns))
}

fn connections(net: &Net, host: Ipv4, port: u16) -> Result<u64, NetError> {
    let start = taaj::monotonic_ns();
    for _ in 0..CONNECTIONS {
        let mut stream = net.tcp_connect(host, port)?;
        // Until the other side has closed: the connection whole.
        let _ = read_all(&mut stream);
    }
    let ns = taaj::monotonic_ns() - start;
    Ok(CONNECTIONS as u64 * 1_000_000_000 / ns.max(1))
}

fn pings(net: &Net, host: Ipv4) -> Option<(u64, u64)> {
    let mut times = Vec::new();
    for sequence in 0..PINGS {
        let start = taaj::monotonic_ns();
        if net.ping(host, sequence, 56, 1000).is_ok() {
            times.push(taaj::monotonic_ns() - start);
        }
    }
    times.sort_unstable();
    Some((*times.get(times.len() / 2)?, *times.last()?))
}

/// MB/s, and what each end's bytes went through: the writer's, then the
/// reader's.
fn loopback(net: &Net, bulk: u64) -> Result<(u64, &'static str, &'static str), NetError> {
    let mut listener = net.tcp_listen(LOOPBACK_PORT)?;
    let read_way = alloc::sync::Arc::new(core::sync::atomic::AtomicBool::new(false));
    let reader = taaj::thread::spawn({
        let read_way = alloc::sync::Arc::clone(&read_way);
        move || {
            if let Ok(Some(mut stream)) = listener.accept_until(u64::MAX) {
                read_way.store(stream.ringed(), core::sync::atomic::Ordering::Relaxed);
                let _ = read_all(&mut stream);
            }
        }
    })
    .map_err(NetError::Unreachable)?;
    let mut stream = net.tcp_connect(Ipv4([127, 0, 0, 1]), LOOPBACK_PORT)?;
    let start = taaj::monotonic_ns();
    send_all(&mut stream, bulk)?;
    stream.shutdown()?;
    let write_way = way(&stream);
    drop(stream);
    reader.join();
    let ns = taaj::monotonic_ns() - start;
    let read_way = if read_way.load(core::sync::atomic::Ordering::Relaxed) { "rings" } else { "messages" };
    Ok((megabytes_per_second(bulk, ns), write_way, read_way))
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let numbers: Vec<u16> = arguments.iter().skip(1).filter_map(|a| a.parse().ok()).collect();
    let (Some(host), [sink, source, close, rest @ ..]) = (arguments.first().and_then(|a| Ipv4::parse(a)), numbers.as_slice()) else {
        eprintln!("usage: netbench HOST SINK SOURCE CLOSE [MIB]");
        return 2;
    };
    let Some(net) = Net::find() else {
        eprintln!("netbench: no network for this program");
        return 1;
    };
    let mib = match rest {
        [] => 16,
        [mib] if *mib > 0 => u64::from(*mib),
        _ => {
            eprintln!("usage: netbench HOST SINK SOURCE CLOSE [MIB]");
            return 2;
        }
    };
    let bulk = mib << 20;
    match to_sink(&net, host, *sink, bulk) {
        Ok((rate, way)) => println!("netbench: TCP out, {mib} MiB: {rate} MB/s ({way})"),
        Err(error) => println!("netbench: TCP out: FAILED - {}", error.describe()),
    }
    match from_source(&net, host, *source, bulk) {
        Ok(rate) => println!("netbench: TCP in, {mib} MiB: {rate} MB/s"),
        Err(error) => println!("netbench: TCP in: FAILED - {}", error.describe()),
    }
    match connections(&net, host, *close) {
        Ok(rate) => println!("netbench: connections, {CONNECTIONS} made and ended: {rate} a second"),
        Err(error) => println!("netbench: connections: FAILED - {}", error.describe()),
    }
    match pings(&net, host) {
        Some((median, worst)) => println!("netbench: ping, {PINGS} of 56 bytes: median {} us, worst {} us", median / 1000, worst / 1000),
        None => println!("netbench: ping: FAILED - no answer"),
    }
    match loopback(&net, bulk) {
        Ok((rate, written, read)) => println!("netbench: TCP through loopback, {mib} MiB: {rate} MB/s ({written}, {read})"),
        Err(error) => println!("netbench: loopback: FAILED - {}", error.describe()),
    }
    println!("netbench: done");
    0
}
