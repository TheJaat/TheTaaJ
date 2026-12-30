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
//!
//!   netbench -p STREAMS [-l] HOST SINK SOURCE CLOSE [MIB]
//!
//! measures instead several connections at once (K203): STREAMS of them
//! to SINK, from SOURCE, and STREAMS pairs through loopback, each with
//! MIB, every connection on a thread of its own - the total, each
//! connection's, and the CPU each of the busiest processes used while
//! they ran (the network service's above all: one thread, it can use
//! one CPU at most, 100%), with the whole machine's busy share (all its
//! CPUs: 100% each). With 1, the same done one at a time, to compare.
//! -l: through loopback alone - the service with no card, long enough
//! for `profile` (started meanwhile) to say where its time goes.
//!
//!   netbench -i HOST SINK SOURCE CLOSE [MIB]
//!
//! measures TCP in alone, MIB from SOURCE (net-fast-2): long enough,
//! with a large MIB, for `profile` to say where receiving's time goes.
//!
//!   netbench -o HOST SINK SOURCE CLOSE [MIB]
//!
//! measures TCP out alone, MIB to SINK (net-fast-3), as -i does in.
//!
//!   netbench -c HOST SINK SOURCE CLOSE [COUNT]
//!
//! measures connections a second alone (net-fast-3): COUNT (default
//! 200) to CLOSE, each made and ended - for `profile` with a large one.
//!
//!   netbench -e HOST EXCHANGE PULL [COUNT]
//!
//! measures short exchanges (net-fast-5), as a small HTTP/1.0 one: a new
//! connection each, a 64-byte request, a 256-byte answer, the server
//! closing. COUNT (default 1000) made from here to EXCHANGE, on one
//! thread and on four; then as many taken here - netbench-peer's PULL
//! asked to make them to this program's port - on one thread and on
//! four, each with a listener of its own on one port (SO_REUSEPORT's
//! sharing). Each line: a second, and the median exchange's time.

#![no_std]
#![no_main]

extern crate alloc;

use abi::ProcessEntry;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};
use taaj::net::{Ipv4, Net, NetError, TcpStream};
use taaj::{eprintln, println};

taaj::program!(main);

const CONNECTIONS: usize = 200;
/// Short exchanges (-e): their count, the request's and the answer's
/// sizes (netbench-peer's REQUEST and ANSWER), the threads of the
/// second run, and the first port the peer is asked to connect to.
const EXCHANGES: u32 = 1000;
const REQUEST: usize = 64;
const ANSWER: usize = 256;
const EXCHANGE_THREADS: u16 = 4;
const PULLED_PORT: u16 = 9300;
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

fn connections(net: &Net, host: Ipv4, port: u16, count: usize) -> Result<u64, NetError> {
    connections_timed(net, host, port, count).map(|(rate, _)| rate)
}

/// As `connections`, with where each connection's time went on average
/// (net-fast-3): in the connect, waiting for the other side's end, and
/// in the close - in us.
fn connections_timed(net: &Net, host: Ipv4, port: u16, count: usize) -> Result<(u64, [u64; 3]), NetError> {
    let start = taaj::monotonic_ns();
    let mut spent = [0u64; 3];
    for _ in 0..count {
        let before = taaj::monotonic_ns();
        let mut stream = net.tcp_connect(host, port)?;
        let made = taaj::monotonic_ns();
        // Until the other side has closed: the connection whole.
        let _ = read_all(&mut stream);
        let ended = taaj::monotonic_ns();
        drop(stream);
        let closed = taaj::monotonic_ns();
        spent[0] += made - before;
        spent[1] += ended - made;
        spent[2] += closed - ended;
    }
    let ns = taaj::monotonic_ns() - start;
    let each = spent.map(|total| total / count.max(1) as u64 / 1000);
    Ok((count as u64 * 1_000_000_000 / ns.max(1), each))
}

/// One exchange made from here: its time in ns.
fn exchange(net: &Net, host: Ipv4, port: u16) -> Result<u64, NetError> {
    let start = taaj::monotonic_ns();
    // The request with the connect (net-fast-5: TCP_CONNECT_FIRST).
    let mut stream = net.tcp_connect_first(host, port, &[0x5a; REQUEST])?;
    let got = read_all(&mut stream)?;
    drop(stream);
    if got != ANSWER as u64 {
        return Err(NetError::Refused(abi::net::BAD_REQUEST));
    }
    Ok(taaj::monotonic_ns() - start)
}

/// `count` exchanges on `threads` threads at once, by `one` (given each
/// thread's number): the total ns and the median exchange's.
fn exchanges(count: u32, threads: u16, one: impl Fn(u16) -> Result<u64, NetError> + Send + Sync + 'static) -> Result<(u64, u64), NetError> {
    let one = Arc::new(one);
    let start = taaj::monotonic_ns();
    let mut running = Vec::new();
    for k in 0..threads {
        let n = count / u32::from(threads) + u32::from(u32::from(k) < count % u32::from(threads));
        let one = Arc::clone(&one);
        let times = Arc::new(taaj::sync::Mutex::new(Ok(Vec::new())));
        let kept = Arc::clone(&times);
        let thread = taaj::thread::spawn(move || {
            let mut done = Vec::new();
            for _ in 0..n {
                match one(k) {
                    Ok(ns) => done.push(ns),
                    Err(error) => {
                        *kept.lock() = Err(error);
                        return;
                    }
                }
            }
            *kept.lock() = Ok(done);
        })
        .map_err(NetError::Unreachable)?;
        running.push((thread, times));
    }
    let mut all = Vec::new();
    let mut failed = None;
    for (thread, times) in running {
        thread.join();
        match core::mem::replace(&mut *times.lock(), Ok(Vec::new())) {
            Ok(done) => all.extend(done),
            Err(error) => failed = Some(error),
        }
    }
    let ns = taaj::monotonic_ns() - start;
    if let Some(error) = failed {
        return Err(error);
    }
    all.sort_unstable();
    Ok((ns.max(1), all.get(all.len() / 2).copied().unwrap_or(0)))
}

/// Exchanges taken here: `threads` listeners on `port` (one each, shared
/// as SO_REUSEPORT shares), each served on a thread of its own, while
/// the peer's PULL makes `count` exchanges to them; the peer's total ns
/// and median.
fn taken(net: &Arc<Net>, host: Ipv4, pull: u16, port: u16, count: u32, threads: u16) -> Result<(u64, u64), NetError> {
    let first = net.tcp_listen(port)?;
    // The request comes first: each connection handed over with it.
    first.defer()?;
    let mut listeners = Vec::new();
    for _ in 1..threads {
        listeners.push(first.share()?);
    }
    listeners.push(first);
    let stop = Arc::new(core::sync::atomic::AtomicBool::new(false));
    let mut serving = Vec::new();
    for mut listener in listeners {
        let stop = Arc::clone(&stop);
        serving.push(
            taaj::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let mut stream = match listener.accept_until(taaj::ticks() + 10) {
                        Ok(Some(stream)) => stream,
                        Ok(None) => continue,
                        Err(_) => break,
                    };
                    let mut request = [0u8; REQUEST];
                    let mut got = 0;
                    while got < REQUEST {
                        match stream.read(&mut request[got..]) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => got += n,
                        }
                    }
                    if got == REQUEST {
                        let _ = stream.write(&[0x5a; ANSWER]);
                    }
                }
            })
            .map_err(NetError::Unreachable)?,
        );
    }
    let asked = net.tcp_connect(host, pull).and_then(|mut peer| {
        let mut ask = [0u8; 8];
        ask[..4].copy_from_slice(&count.to_le_bytes());
        ask[4..6].copy_from_slice(&port.to_le_bytes());
        ask[6..].copy_from_slice(&threads.to_le_bytes());
        peer.write(&ask)?;
        let mut answer = [0u8; 16];
        let mut got = 0;
        while got < answer.len() {
            match peer.read(&mut answer[got..])? {
                0 => return Err(NetError::Refused(abi::net::RESET)),
                n => got += n,
            }
        }
        let ns = u64::from_le_bytes(answer[..8].try_into().unwrap_or_default());
        let median = u64::from_le_bytes(answer[8..].try_into().unwrap_or_default());
        if ns == 0 { Err(NetError::Refused(abi::net::RESET)) } else { Ok((ns, median)) }
    });
    stop.store(true, Ordering::Relaxed);
    serving.into_iter().for_each(taaj::thread::JoinHandle::join);
    asked
}

fn exchanges_said(what: &str, count: u32, threads: u16, result: Result<(u64, u64), NetError>) {
    match result {
        Ok((ns, median)) => println!("netbench: {what}, {count} on {threads} threads: {} a second, median {} us", u64::from(count) * 1_000_000_000 / ns, median / 1000),
        Err(error) => println!("netbench: {what}, {count} on {threads} threads FAILED - {}", error.describe()),
    }
}

/// -e: the four short-exchange lines.
fn short_exchanges(net: Net, host: Ipv4, exchange_port: u16, pull: u16, count: u32) {
    let net = Arc::new(net);
    for threads in [1, EXCHANGE_THREADS] {
        let made = {
            let net = Arc::clone(&net);
            exchanges(count, threads, move |_| exchange(&net, host, exchange_port))
        };
        exchanges_said("made", count, threads, made);
    }
    for (k, threads) in [1, EXCHANGE_THREADS].into_iter().enumerate() {
        exchanges_said("taken", count, threads, taken(&net, host, pull, PULLED_PORT + k as u16, count, threads));
    }
    println!("netbench: exchanges done");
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

/// The first port of the pairs through loopback, one each (-p).
const PARALLEL_PORT: u16 = 9200;
/// The most connections at once (-p): each direction's, and loopback's
/// pairs, are two each in the service's 64.
const STREAMS_MAX: u16 = 16;

/// What the processes and the CPUs have done so far: the processes'
/// CPU time by pid (with the name), and the machine's busy ticks.
struct Usage {
    processes: Vec<(u64, [u8; 16], u64)>,
    busy_ticks: u64,
    ticks: u64,
    cpus: u64,
}

fn usage_now(system: Option<taaj::Handle>) -> Option<Usage> {
    let system = system?;
    let mut entries = [ProcessEntry::default(); 32];
    let total = taaj::process_list(system, &mut entries).ok()?;
    let info = taaj::system_info(system).ok()?;
    let processes = entries[..total.min(entries.len())].iter().filter(|e| e.exit_code.is_none()).map(|e| (e.pid, e.name, e.cpu_ns)).collect();
    Some(Usage { processes, busy_ticks: info.busy_ticks, ticks: info.ticks, cpus: info.cpus })
}

/// "net 97%, virtio-net 40%, netbench 120%; the machine 61% of 4 CPUs":
/// the three busiest processes over `ns`, in percent of one CPU, and
/// the machine's busy share.
fn usage_said(before: &Option<Usage>, after: &Option<Usage>, ns: u64) -> alloc::string::String {
    let (Some(before), Some(after)) = (before, after) else {
        return alloc::string::String::from("CPU not known (no system handle)");
    };
    let mut used: Vec<(u64, &str)> = after
        .processes
        .iter()
        .map(|(pid, name, cpu)| {
            let earlier = before.processes.iter().find(|(p, _, _)| p == pid).map_or(0, |(_, _, c)| *c);
            let end = name.iter().position(|&b| b == 0).unwrap_or(16);
            (cpu.saturating_sub(earlier) * 100 / ns.max(1), core::str::from_utf8(&name[..end]).unwrap_or("?"))
        })
        .collect();
    used.sort_by(|a, b| b.0.cmp(&a.0));
    let mut said = alloc::string::String::new();
    let net = used.iter().find(|(_, name)| *name == "net").map_or(0, |(p, _)| *p);
    said.push_str(&alloc::format!("net {net}%"));
    for (percent, name) in used.iter().filter(|(_, name)| *name != "net").take(3) {
        said.push_str(&alloc::format!(", {name} {percent}%"));
    }
    let ticks = after.ticks.saturating_sub(before.ticks).max(1) * after.cpus.max(1);
    said.push_str(&alloc::format!("; the machine {}% of {} CPUs", after.busy_ticks.saturating_sub(before.busy_ticks) * 100 / ticks, after.cpus));
    said
}

/// Each connection's (start, end) in nanoseconds, 0 if it failed.
type Times = Arc<Vec<(AtomicU64, AtomicU64)>>;

fn times(n: usize) -> Times {
    Arc::new((0..n).map(|_| (AtomicU64::new(0), AtomicU64::new(0))).collect())
}

/// One line: the total, from the first start to the last end, and each
/// connection's own rate - or what failed.
fn parallel_said(what: &str, streams: usize, mib: u64, times: &Times, system: Option<taaj::Handle>, before: &Option<Usage>) {
    let after = usage_now(system);
    let done: Vec<(u64, u64)> = times.iter().map(|(s, e)| (s.load(Ordering::Relaxed), e.load(Ordering::Relaxed))).filter(|&(s, e)| s != 0 && e != 0).collect();
    if done.len() != streams {
        println!("netbench: {what}, {streams} at once: FAILED - {} of {streams} connections finished", done.len());
        return;
    }
    let first = done.iter().map(|d| d.0).min().unwrap_or(0);
    let last = done.iter().map(|d| d.1).max().unwrap_or(0);
    let each: Vec<alloc::string::String> = done.iter().map(|&(s, e)| alloc::format!("{}", megabytes_per_second(mib << 20, e - s))).collect();
    println!(
        "netbench: {what}, {streams} at once of {mib} MiB: {} MB/s in all; each {} MB/s; {}",
        megabytes_per_second(streams as u64 * (mib << 20), last - first),
        each.join(" "),
        usage_said(before, &after, last - first)
    );
}

fn stamp(times: &Times, i: usize, start: u64, ok: bool) {
    if ok {
        times[i].0.store(start, Ordering::Relaxed);
        times[i].1.store(taaj::monotonic_ns(), Ordering::Relaxed);
    }
}

/// `streams` connections at once to SINK, then as many from SOURCE.
fn to_and_from(host: Ipv4, sink: u16, source: u16, mib: u64, streams: usize, system: Option<taaj::Handle>) {
    let bulk = mib << 20;
    // Out.
    let out = times(streams);
    let before = usage_now(system);
    let threads: Vec<_> = (0..streams)
        .filter_map(|i| {
            let out = Arc::clone(&out);
            taaj::thread::spawn(move || {
                let Some(net) = Net::find() else { return };
                let start = taaj::monotonic_ns();
                stamp(&out, i, start, to_sink(&net, host, sink, bulk).is_ok());
            })
            .ok()
        })
        .collect();
    threads.into_iter().for_each(taaj::thread::JoinHandle::join);
    parallel_said("TCP out", streams, mib, &out, system, &before);
    // In.
    let into = times(streams);
    let before = usage_now(system);
    let threads: Vec<_> = (0..streams)
        .filter_map(|i| {
            let into = Arc::clone(&into);
            taaj::thread::spawn(move || {
                let Some(net) = Net::find() else { return };
                let start = taaj::monotonic_ns();
                stamp(&into, i, start, from_source(&net, host, source, bulk).is_ok());
            })
            .ok()
        })
        .collect();
    threads.into_iter().for_each(taaj::thread::JoinHandle::join);
    parallel_said("TCP in", streams, mib, &into, system, &before);
}

/// `streams` connections at once (K203): out to SINK, in from SOURCE,
/// and pairs through loopback, each `mib` MiB on threads of their own.
fn parallel(net: &Net, host: Ipv4, sink: u16, source: u16, mib: u64, streams: usize, loopback_only: bool) {
    let system = taaj::services().and_then(|s| s.lookup("system").ok());
    let bulk = mib << 20;
    if !loopback_only {
        to_and_from(host, sink, source, mib, streams, system);
    }
    // Through loopback: a reader and a writer for each pair, timed by
    // the reader (from the writer's start to all read).
    let pairs = times(streams);
    let before = usage_now(system);
    let mut threads = Vec::new();
    for i in 0..streams {
        let port = PARALLEL_PORT + i as u16;
        let Ok(mut listener) = net.tcp_listen(port) else { continue };
        let started = Arc::new(AtomicU64::new(0));
        let (pairs, theirs) = (Arc::clone(&pairs), Arc::clone(&started));
        threads.extend(
            taaj::thread::spawn(move || {
                if let Ok(Some(mut stream)) = listener.accept_until(u64::MAX) {
                    let ok = matches!(read_all(&mut stream), Ok(n) if n == bulk);
                    stamp(&pairs, i, theirs.load(Ordering::Relaxed), ok);
                }
            })
            .ok(),
        );
        threads.extend(
            taaj::thread::spawn(move || {
                let Some(net) = Net::find() else { return };
                started.store(taaj::monotonic_ns(), Ordering::Relaxed);
                if let Ok(mut stream) = net.tcp_connect(Ipv4([127, 0, 0, 1]), port) {
                    let _ = send_all(&mut stream, bulk).and_then(|()| stream.shutdown());
                }
            })
            .ok(),
        );
    }
    threads.into_iter().for_each(taaj::thread::JoinHandle::join);
    parallel_said("TCP through loopback", streams, mib, &pairs, system, &before);
}

fn main() -> i64 {
    let mut arguments = taaj::arguments();
    // -p STREAMS (K203): several connections at once; -l with it, only
    // through loopback (the service alone, for `profile` to look at).
    let mut streams = None;
    let mut loopback_only = false;
    // -i: TCP in alone (net-fast-2), for `profile` to look at receiving.
    let mut in_only = false;
    // -c: connections alone (net-fast-3), for `profile` to look at them.
    let mut connections_only = false;
    // -o: TCP out alone (net-fast-3).
    let mut out_only = false;
    if arguments.first().is_some_and(|flag| flag == "-e") {
        let numbers: Vec<u32> = arguments.iter().skip(2).filter_map(|a| a.parse().ok()).collect();
        let host = arguments.get(1).and_then(|a| Ipv4::parse(a));
        let (Some(host), [exchange_port @ 1..=65535, pull @ 1..=65535, rest @ ..]) = (host, numbers.as_slice()) else {
            eprintln!("usage: netbench -e HOST EXCHANGE PULL [COUNT]");
            return 2;
        };
        let count = match rest {
            [] => EXCHANGES,
            [count @ 1..=1_000_000] => *count,
            _ => {
                eprintln!("usage: netbench -e HOST EXCHANGE PULL [COUNT]");
                return 2;
            }
        };
        let Some(net) = Net::find() else {
            eprintln!("netbench: no network for this program");
            return 1;
        };
        short_exchanges(net, host, *exchange_port as u16, *pull as u16, count);
        return 0;
    }
    loop {
        match arguments.as_slice() {
            [flag, count, ..] if flag == "-p" => match count.parse::<u16>() {
                Ok(n) if (1..=STREAMS_MAX).contains(&n) => {
                    arguments.drain(..2);
                    streams = Some(usize::from(n));
                }
                _ => {
                    eprintln!("usage: netbench [-i | -o | -c] [-p STREAMS [-l]] HOST SINK SOURCE CLOSE [MIB]  (STREAMS 1 to {STREAMS_MAX})");
                    return 2;
                }
            },
            [flag, ..] if flag == "-l" => {
                arguments.remove(0);
                loopback_only = true;
            }
            [flag, ..] if flag == "-i" => {
                arguments.remove(0);
                in_only = true;
            }
            [flag, ..] if flag == "-c" => {
                arguments.remove(0);
                connections_only = true;
            }
            [flag, ..] if flag == "-o" => {
                arguments.remove(0);
                out_only = true;
            }
            _ => break,
        }
    }
    if in_only && streams.is_some() {
        eprintln!("netbench: -i measures one connection: not with -p");
        return 2;
    }
    if [in_only, connections_only, out_only].iter().filter(|&&on| on).count() > 1 || ((connections_only || out_only) && streams.is_some()) {
        eprintln!("netbench: -i, -o and -c measure one thing alone: one of them, and not with -p");
        return 2;
    }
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
    if let Some(streams) = streams {
        parallel(&net, host, *sink, *source, mib, streams, loopback_only);
        println!("netbench: done");
        return 0;
    }
    if connections_only {
        // MIB, here: how many connections.
        let count = if rest.is_empty() { CONNECTIONS } else { mib as usize };
        match connections_timed(&net, host, *close, count) {
            Ok((rate, [made, ended, closed])) => {
                println!("netbench: connections, {count} made and ended: {rate} a second");
                println!("netbench: each, on average: {made} us to make, {ended} us until the other side ended, {closed} us to close");
            }
            Err(error) => println!("netbench: connections: FAILED - {}", error.describe()),
        }
        println!("netbench: done");
        return 0;
    }
    if out_only {
        match to_sink(&net, host, *sink, bulk) {
            Ok((rate, way)) => println!("netbench: TCP out, {mib} MiB: {rate} MB/s ({way})"),
            Err(error) => println!("netbench: TCP out: FAILED - {}", error.describe()),
        }
        println!("netbench: done");
        return 0;
    }
    if in_only {
        match from_source(&net, host, *source, bulk) {
            Ok(rate) => println!("netbench: TCP in, {mib} MiB: {rate} MB/s"),
            Err(error) => println!("netbench: TCP in: FAILED - {}", error.describe()),
        }
        println!("netbench: done");
        return 0;
    }
    match to_sink(&net, host, *sink, bulk) {
        Ok((rate, way)) => println!("netbench: TCP out, {mib} MiB: {rate} MB/s ({way})"),
        Err(error) => println!("netbench: TCP out: FAILED - {}", error.describe()),
    }
    match from_source(&net, host, *source, bulk) {
        Ok(rate) => println!("netbench: TCP in, {mib} MiB: {rate} MB/s"),
        Err(error) => println!("netbench: TCP in: FAILED - {}", error.describe()),
    }
    match connections(&net, host, *close, CONNECTIONS) {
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
