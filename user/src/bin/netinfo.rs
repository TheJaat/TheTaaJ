//! netinfo: who this machine is on its network, and what its network
//! service has counted - a program on the disk. Then each interface, how
//! each came by its IPv4 (settings-net-1: `ipv4` lines) and the routing
//! table (K209).
//!
//!   netinfo                 all of it
//!   netinfo route ...       a route changed (common/routes.rs): refused,
//!                           as netinfo is given "net", not "net.admin" -
//!                           `route` is the program that may

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

use abi::net as protocol;
use taaj::net::{Ipv4, Ipv6, Net};
use taaj::{eprintln, println};

// The interfaces and routes, shown and changed (K209).
#[path = "common/routes.rs"]
mod routes;

taaj::program!(main);

fn main() -> i64 {
    let Some(net) = Net::find() else {
        eprintln!("netinfo: no network for this program");
        return 1;
    };
    let arguments = taaj::arguments();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match words[..] {
        [] => {}
        ["route", ref rest @ ..] => return routes::change("netinfo", &net, rest),
        _ => {
            eprintln!("usage: netinfo [route ...]");
            return 2;
        }
    }
    let info = match net.info() {
        Ok(info) => info,
        Err(error) => {
            eprintln!("netinfo: {}", error.describe());
            return 1;
        }
    };
    let (mac, counted) = (info.mac, info.counters);
    println!("address  {}/{}", Ipv4(info.address), info.prefix);
    println!("router   {}", Ipv4(info.gateway));
    println!("dns      {}", Ipv4(info.dns));
    println!("card     {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}", mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]);
    println!("frames   {} in, {} out", counted[protocol::FRAMES_IN], counted[protocol::FRAMES_OUT]);
    println!(
        "answered {} questions for this address, {} pings",
        counted[protocol::ARP_ANSWERED],
        counted[protocol::ECHOES_ANSWERED]
    );
    println!(
        "datagrams {} in; {} for a port no program has, {} a program did not take",
        counted[protocol::DATAGRAMS_IN],
        counted[protocol::NO_SUCH_PORT],
        counted[protocol::NOT_TAKEN]
    );
    println!(
        "dropped  {} damaged, {} for others, {} of a kind not spoken here; {} not sent",
        counted[protocol::BAD],
        counted[protocol::NOT_FOR_US],
        counted[protocol::UNSUPPORTED],
        counted[protocol::UNDELIVERED]
    );
    println!(
        "tcp      {} segments in, {} sent again, {} answered \"no such connection\"",
        counted[protocol::SEGMENTS_IN],
        counted[protocol::SEGMENTS_AGAIN],
        counted[protocol::SEGMENTS_REFUSED]
    );
    println!(
        "pieces   {} packets put together, {} dropped; {} ICMP errors about what was sent",
        counted[protocol::REASSEMBLED],
        counted[protocol::PIECES_DROPPED],
        counted[protocol::ICMP_ERRORS]
    );
    println!("filtered {} packets dropped by the filter's rules", counted[protocol::FILTERED]);
    // The connections' shards (K203 step 3), each served by a thread of
    // its own: how many connections each has.
    if let Some(shards) = net.shards().ok().filter(|shards| !shards.is_empty()) {
        let each: Vec<String> = shards.iter().map(|load| alloc::format!("{load}")).collect();
        println!("shards   {}, a thread each; connections {}", shards.len(), each.join(", "));
    }
    // IPv6 (K36): each address, and the router a router said it is.
    if let Ok(six) = net.info6() {
        for &(address, prefix, state) in &six.addresses[..six.count] {
            let state = match state {
                protocol::ADDRESS_PREFERRED => "",
                protocol::ADDRESS_TENTATIVE => " (being checked)",
                _ => " (someone else's: not used)",
            };
            println!("ipv6     {}/{prefix}{state}", Ipv6(address));
        }
        if six.router != [0; 16] {
            println!("router6  {}", Ipv6(six.router));
        }
        if six.dns != [0; 16] {
            println!("dns6     {}", Ipv6(six.dns));
        }
    }
    // How each came by its address (settings-net-1): a service before
    // ADDRESSING answers BAD_REQUEST, and nothing is said.
    if let Err(why) = routes::show_interfaces(&net).and_then(|()| {
        let _ = routes::show_addressing(&net);
        routes::show_routes(&net)
    }) {
        eprintln!("netinfo: {why}");
        return 1;
    }
    0
}
