//! udpdrain: how the network service empties programs' sockets
//! (net-drain-1) - three measurements through this machine itself
//! (127.0.0.1), the service and its stack alone, no card.
//!
//!   udpdrain [DATAGRAMS]
//!
//! - **rate**: DATAGRAMS (default 4000) of 64 bytes from one socket to
//!   another of this program's, sent as fast as the service takes them
//!   (a full queue waited out), read as they come: datagrams a second
//!   sent and delivered.
//! - **fair**: two sockets sending to the same third for a second, in
//!   turns of BURST each (as much as the service takes), the third read
//!   after each round: how many of each came. Neither may be starved: the
//!   one with fewer must have at least a third of the other's. (A round
//!   is two bursts, less than the third's own queue: else what the
//!   service had of the first filled it, and the second's were dropped
//!   there, whatever the service's order - as on AArch64, where the
//!   service passes each datagram on as it is sent.)
//! - **drain**: a socket's queue filled (32, CHANNEL_QUEUE_MAX) and the
//!   socket closed at once, as a program sending fast and ending does,
//!   while another socket keeps the service busy: how long until its
//!   port can be bound again - the service has taken every message and
//!   seen it closed. One message a turn (before) left 32 turns of it.
//!
//! All the while a **quiet** socket is open that sent one datagram and
//! nothing more: the service must not wait on it for a second (a turn
//! takes more only while more is there) - else every part stops.
//!
//! The last line is "udpdrain: done" if every part could be measured
//! and none was starved; else "udpdrain: FAILED ...".

#![no_std]
#![no_main]

extern crate alloc;

use taaj::net::{Ipv4, Net, NetError, UdpSocket};
use taaj::{println, Error};

taaj::program!(main);

const LOOPBACK: Ipv4 = Ipv4([127, 0, 0, 1]);
const PAYLOAD: [u8; 64] = [0x44; 64];
/// How long the fairness part floods, and the drain part may wait.
const FAIR_TICKS: u64 = 100;
const DRAIN_TICKS: u64 = 500;
/// A socket channel's queue at the service (the kernel's
/// CHANNEL_QUEUE_MAX).
const QUEUE: usize = 32;
/// What each of the fair part's sockets sends a round: two of them fit
/// the receiving socket's queue.
const BURST: usize = QUEUE / 4;

/// Everything waiting on `socket`, without waiting: how many from each
/// of `ports` (any other counted nowhere).
fn read_all(socket: &UdpSocket, ports: &[u16], counts: &mut [u64]) {
    let mut data = [0u8; abi::net::DATAGRAM_MAX];
    while let Ok(Some((_, port, _))) = socket.receive_until(&mut data, 0) {
        if let Some(i) = ports.iter().position(|&p| p == port) {
            counts[i] += 1;
        }
    }
}

fn rate(net: &Net, count: u64) -> Result<(), &'static str> {
    let receiver = net.udp_bind(0).map_err(|_| "no socket")?;
    let sender = net.udp_bind(0).map_err(|_| "no socket")?;
    let mut counts = [0u64];
    let (mut sent, mut full) = (0u64, 0u64);
    let start = taaj::monotonic_ns();
    while sent < count {
        match sender.send_to(LOOPBACK, receiver.port(), &PAYLOAD) {
            Ok(()) => sent += 1,
            Err(Error::QueueFull) => {
                full += 1;
                read_all(&receiver, &[sender.port()], &mut counts);
                let _ = taaj::wait_writable(sender.channel(), Some(taaj::ticks() + 1));
            }
            Err(_) => return Err("a send failed"),
        }
        if sent % 8 == 0 {
            read_all(&receiver, &[sender.port()], &mut counts);
        }
    }
    let sending = taaj::monotonic_ns() - start;
    // The last ones: until none has come for two ticks (not counted in
    // the time: delivered by the last one's coming).
    let mut data = [0u8; abi::net::DATAGRAM_MAX];
    let mut last = taaj::monotonic_ns();
    while let Ok(Some(_)) = receiver.receive_until(&mut data, taaj::ticks() + 2) {
        counts[0] += 1;
        last = taaj::monotonic_ns();
    }
    let ns = (last - start).max(1);
    println!(
        "udpdrain: rate - {sent} sent in {} us ({} a second, the queue full {full} times), {} delivered ({} a second)",
        sending / 1000,
        sent * 1_000_000_000 / sending.max(1),
        counts[0],
        counts[0] * 1_000_000_000 / ns
    );
    if counts[0] == 0 {
        return Err("nothing delivered");
    }
    Ok(())
}

fn fair(net: &Net) -> Result<(), &'static str> {
    let receiver = net.udp_bind(0).map_err(|_| "no socket")?;
    let senders = [net.udp_bind(0).map_err(|_| "no socket")?, net.udp_bind(0).map_err(|_| "no socket")?];
    let ports = [senders[0].port(), senders[1].port()];
    let mut counts = [0u64; 2];
    let mut sent = [0u64; 2];
    let end = taaj::ticks() + FAIR_TICKS;
    while taaj::ticks() < end {
        // Each its burst, or until the service's queue is full.
        for (i, sender) in senders.iter().enumerate() {
            for _ in 0..BURST {
                if sender.send_to(LOOPBACK, receiver.port(), &PAYLOAD).is_err() {
                    break;
                }
                sent[i] += 1;
            }
        }
        read_all(&receiver, &ports, &mut counts);
    }
    let mut data = [0u8; abi::net::DATAGRAM_MAX];
    while let Ok(Some((_, port, _))) = receiver.receive_until(&mut data, taaj::ticks() + 2) {
        if let Some(i) = ports.iter().position(|&p| p == port) {
            counts[i] += 1;
        }
    }
    println!("udpdrain: fair - two sockets sending {FAIR_TICKS} ticks: {} and {} sent, {} and {} delivered", sent[0], sent[1], counts[0], counts[1]);
    let (low, high) = (counts[0].min(counts[1]), counts[0].max(counts[1]));
    if high == 0 {
        return Err("nothing delivered");
    }
    if low * 3 < high {
        return Err("a socket starved");
    }
    Ok(())
}

fn drain(net: &Net) -> Result<(), &'static str> {
    let receiver = net.udp_bind(0).map_err(|_| "no socket")?;
    let busy = net.udp_bind(0).map_err(|_| "no socket")?;
    let parting = net.udp_bind(0).map_err(|_| "no socket")?;
    let port = parting.port();
    // Some on the busy one first, then the parting one full, which then
    // goes. (The receiver takes 32: the busy one's few and the parting
    // one's whole queue may be dropped there in part.)
    let fill = |socket: &UdpSocket, most: usize| {
        let mut n = 0;
        while n < most && socket.send_to(LOOPBACK, receiver.port(), &PAYLOAD).is_ok() {
            n += 1;
        }
        n
    };
    fill(&busy, BURST);
    let queued = fill(&parting, QUEUE);
    let start = taaj::monotonic_ns();
    drop(parting);
    let end = taaj::ticks() + DRAIN_TICKS;
    let mut counts = [0u64; 2];
    let mut refused = 0u64;
    let again = loop {
        // The service kept busy meanwhile, and the receiver read.
        fill(&busy, BURST);
        read_all(&receiver, &[busy.port(), port], &mut counts);
        match net.udp_bind(port) {
            Ok(socket) => break socket,
            Err(NetError::Refused(abi::net::IN_USE)) if taaj::ticks() < end => refused += 1,
            Err(_) => {
                println!("udpdrain: drain - port {port} still bound {DRAIN_TICKS} ticks after its socket closed");
                return Err("the port stayed bound");
            }
        }
    };
    let us = (taaj::monotonic_ns() - start) / 1000;
    drop(again);
    println!(
        "udpdrain: drain - {queued} queued, the socket closed: its port free again after {us} us ({refused} binds refused meanwhile), {} of its datagrams read by then",
        counts[1]
    );
    Ok(())
}

fn main() -> i64 {
    let count = taaj::arguments().first().and_then(|text| text.parse::<u64>().ok()).unwrap_or(4000).max(1);
    let Some(net) = Net::find() else {
        println!("udpdrain: FAILED - no network for this program");
        return 1;
    };
    // One datagram, to itself, and the socket kept open, quiet.
    let Ok(quiet) = net.udp_bind(0) else {
        println!("udpdrain: FAILED - no socket");
        return 1;
    };
    if quiet.send_to(LOOPBACK, quiet.port(), b"quiet").is_err() {
        println!("udpdrain: FAILED - the quiet socket could not send");
        return 1;
    }
    let mut failed = None;
    for (name, part) in [("rate", &(|net: &Net| rate(net, count)) as &dyn Fn(&Net) -> Result<(), &'static str>), ("fair", &fair), ("drain", &drain)] {
        if let Err(why) = part(&net) {
            println!("udpdrain: {name}: {why}");
            failed.get_or_insert(why);
        }
    }
    drop(quiet);
    match failed {
        None => {
            println!("udpdrain: done");
            0
        }
        Some(why) => {
            println!("udpdrain: FAILED - {why}");
            1
        }
    }
}
