//! net6check: IPv6 from a program (K36), on QEMU's own network - a
//! program on the disk.
//!
//!   net6check TCP UDP
//!
//! QEMU's network (slirp) is a router for IPv6 too: it advertises the
//! network fec0::/64, and fec0::2 is this host - a connection or a
//! datagram to it reaches the host's own ::1. TCP and UDP are ports of
//! the host where ipv6-host.py sends back what it is sent. In order:
//!
//!   - an address in fec0::/64, made from the router's prefix (SLAAC),
//!     and the link-local one, both checked; the router known;
//!   - a ping to fec0::2, and to ::1;
//!   - TCP to [fec0::2]:TCP, a line and then 200000 bytes, back whole;
//!   - UDP to [fec0::2]:UDP and back; and to a port of ::1 nobody has,
//!     which is refused - as is a datagram from IPv6 to a socket of
//!     IPv4's alone;
//!   - a listener for either kind (tcp_listen6), connected to from
//!     127.0.0.1 and from ::1: each connection says who made it.
//!
//! "[net6check] N checks, all passed", or "[net6check] FAILED: ..." and
//! the exit code is the line of the check.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use abi::net as protocol;
use taaj::net::{Arrival, Ip, Ipv4, Ipv6, Net, NetError};
use taaj::println;

taaj::program!(main);

/// How long the router's advertisement is waited for: ten seconds.
const ROUTER_WAIT: u64 = 1000;
/// How long an answer is waited for: three seconds.
const WAIT: u64 = 300;

fn v6(text: &str) -> Ipv6 {
    Ipv6::parse(text).unwrap_or_default()
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let (Some(tcp), Some(udp)) = (arguments.first().and_then(|a| a.parse::<u16>().ok()), arguments.get(1).and_then(|a| a.parse::<u16>().ok())) else {
        println!("usage: net6check TCP UDP");
        return 2;
    };
    let Some(net) = Net::find() else {
        println!("[net6check] FAILED: no network for this program");
        return 1;
    };
    let mut checks = 0;
    macro_rules! check {
        ($cond:expr, $what:literal) => {
            if !$cond {
                println!("[net6check] FAILED: {}", $what);
                return line!() as i64;
            }
            checks += 1;
        };
    }
    let host = v6("fec0::2");

    // Addresses: the link-local one, and one from the router's prefix.
    let deadline = taaj::ticks() + ROUTER_WAIT;
    let made = loop {
        let info = net.info6();
        let found = info.as_ref().ok().and_then(|info| {
            info.addresses[..info.count].iter().find(|(address, _, state)| *state == protocol::ADDRESS_PREFERRED && Ipv6(*address).same_network(host, 64)).map(|(a, _, _)| Ipv6(*a))
        });
        match found {
            Some(address) => break Some((address, info.ok())),
            None if taaj::ticks() >= deadline => break None,
            None => taaj::sleep(10),
        }
    };
    let Some((made, Some(info))) = made else {
        println!("[net6check] FAILED: no address from the router's prefix in ten seconds");
        return line!() as i64;
    };
    check!(made.0[8..] == [0x50, 0x54, 0x00, 0xFF, 0xFE, 0x12, 0x34, 0x56], "the address is the prefix and the card's interface id");
    let link_local = info.addresses[..info.count].iter().any(|(a, _, state)| *state == protocol::ADDRESS_PREFERRED && Ipv6(*a).is_link_local());
    check!(link_local, "and the link-local address is this machine's");
    check!(Ipv6(info.router).is_link_local(), "the router is known, by its link-local address");

    // Pings.
    match net.ping(host, 1, 56, WAIT as u32) {
        Ok(pong) => {
            check!(pong.from == Ip::V6(host), "the host answers a ping, from its address");
        }
        Err(error) => {
            println!("[net6check] FAILED: a ping to {host}: {}", error.describe());
            return line!() as i64;
        }
    }
    check!(net.ping(Ipv6::LOOPBACK, 2, 1000, WAIT as u32).is_ok_and(|pong| pong.from == Ip::V6(Ipv6::LOOPBACK)), "::1 answers too");

    // TCP: a line, then much more, to the host and back.
    let mut stream = match net.tcp_connect(host, tcp) {
        Ok(stream) => stream,
        Err(error) => {
            println!("[net6check] FAILED: a connection to [{host}]:{tcp}: {}", error.describe());
            return line!() as i64;
        }
    };
    check!(stream.peer() == (Ip::V6(host), tcp), "the connection is with the host");
    let mut sent: Vec<u8> = Vec::from(&b"hello over IPv6\n"[..]);
    sent.extend((0..200_000u32).map(|n| (n.wrapping_mul(31) ^ (n >> 9)) as u8));
    check!(stream.write(&sent).is_ok() && stream.shutdown().is_ok(), "the bytes are taken");
    let mut back = Vec::new();
    let mut piece = [0u8; 4096];
    loop {
        match stream.read_until(&mut piece, taaj::ticks() + 10 * WAIT) {
            Ok(Some(0)) => break,
            Ok(Some(count)) => back.extend_from_slice(&piece[..count]),
            Ok(None) => {
                println!("[net6check] FAILED: {} of {} bytes back, then nothing", back.len(), sent.len());
                return line!() as i64;
            }
            Err(error) => {
                println!("[net6check] FAILED: after {} bytes back: {}", back.len(), error.describe());
                return line!() as i64;
            }
        }
    }
    check!(back == sent, "every byte comes back, in order");
    drop(stream);

    // UDP: to the host and back; to nobody; to a socket of IPv4's alone.
    let Ok(socket) = net.udp_bind6(0) else {
        println!("[net6check] FAILED: no IPv6 socket");
        return line!() as i64;
    };
    check!(socket.send_to(host, udp, b"a datagram over IPv6").is_ok(), "a datagram is taken");
    let mut data = [0u8; protocol::DATAGRAM_MAX];
    let answer = socket.receive_until(&mut data, taaj::ticks() + WAIT);
    check!(matches!(answer, Ok(Some((from, port, 20))) if from == Ip::V6(host) && port == udp) && &data[..20] == b"a datagram over IPv6", "it comes back, from the host's port");
    check!(socket.send_to(Ipv6::LOOPBACK, 9, b"nobody").is_ok(), "a datagram to a port nobody has");
    let told = socket.arrival_until(&mut data, taaj::ticks() + WAIT);
    check!(
        matches!(told, Ok(Some(Arrival::Undelivered { to, port: 9, status: protocol::REFUSED })) if to == Ip::V6(Ipv6::LOOPBACK)),
        "is refused, and the socket told"
    );
    let Ok(four) = net.udp_bind(0) else {
        println!("[net6check] FAILED: no IPv4 socket");
        return line!() as i64;
    };
    check!(socket.send_to(Ipv6::LOOPBACK, four.port(), b"to IPv4's").is_ok(), "a datagram to an IPv4 socket's port");
    let told = socket.arrival_until(&mut data, taaj::ticks() + WAIT);
    check!(matches!(told, Ok(Some(Arrival::Undelivered { status: protocol::REFUSED, .. }))), "is refused: that socket has no way to say who sent it");
    check!(four.send_to(Ipv6::LOOPBACK, 9, b"x") == Err(taaj::Error::InvalidArgument), "and an IPv4 socket sends to no IPv6 address");
    // An IPv4 machine through an IPv6 socket: ::ffff:127.0.0.1 is 127.0.0.1.
    check!(socket.send_to(Ipv4([127, 0, 0, 1]), four.port(), b"mapped").is_ok(), "an IPv6 socket sends to an IPv4 address");
    let came = four.receive_until(&mut data, taaj::ticks() + WAIT);
    check!(matches!(came, Ok(Some((Ip::V4(from), port, 6))) if from == Ipv4([127, 0, 0, 1]) && port == socket.port()), "which the IPv4 socket receives");

    // A listener for either kind.
    let Ok(mut listener) = net.tcp_listen6(0) else {
        println!("[net6check] FAILED: cannot listen for both kinds");
        return line!() as i64;
    };
    let port = listener.port();
    for (from, what) in [(Ip::V4(Ipv4([127, 0, 0, 1])), "127.0.0.1"), (Ip::V6(Ipv6::LOOPBACK), "::1")] {
        let made = net.tcp_connect(from, port);
        let taken = listener.accept_until(taaj::ticks() + WAIT);
        match (made, taken) {
            (Ok(mut ours), Ok(Some(mut theirs))) => {
                check!(theirs.peer() == (from, ours.local_port()), "an IPv6 listener's connection says who made it, of either kind");
                check!(ours.write(what.as_bytes()).is_ok() && ours.shutdown().is_ok(), "and carries bytes");
                let mut got = [0u8; 16];
                let count = theirs.read_until(&mut got, taaj::ticks() + WAIT).ok().flatten().unwrap_or(0);
                check!(&got[..count] == what.as_bytes(), "both ways");
            }
            (made, taken) => {
                println!(
                    "[net6check] FAILED: a connection to [::]:{port} from {what}: {:?} / {:?}",
                    made.err().map(NetError::describe),
                    taken.err().map(NetError::describe)
                );
                return line!() as i64;
            }
        }
    }
    println!("[net6check] {checks} checks, all passed: this machine is {made}");
    0
}
