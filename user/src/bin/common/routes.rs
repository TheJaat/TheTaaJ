//! The interfaces and the routing table (K209), for `netinfo` and
//! `route`: shown, and changed.
//!
//!   PROGRAM route add NETWORK/PREFIX [via ADDRESS] [on N]
//!   PROGRAM route del NETWORK/PREFIX
//!   PROGRAM route default ADDRESS|none|dhcp [on N]
//!
//! A default set (ADDRESS or none) is kept over each new lease's; "dhcp"
//! lets it go, for the lease's again. The table says where each line
//! came from: link (an interface's network), dhcp, or admin.
//!
//! Changing them is the network service's to allow: only a program given
//! "net.admin" may (`route`'s manifest); `netinfo`, given "net", is
//! refused NOT_ALLOWED by the service - nothing here decides it.

use alloc::string::String;

use abi::net as protocol;
use taaj::net::{Ipv4, Net};
use taaj::{eprintln, println};

/// Each interface, a line each.
pub fn show_interfaces(net: &Net) -> Result<(), String> {
    let interfaces = net.interfaces().map_err(|error| String::from(error.describe()))?;
    for (n, card) in interfaces.iter().enumerate() {
        let mac = card.mac;
        let router = if card.gateway == [0; 4] { String::from("no router") } else { alloc::format!("router {}", Ipv4(card.gateway)) };
        println!(
            "interface {n} {} {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x} {}/{} {router}, mtu {}, frames {} in, {} out",
            if card.up { "up" } else { "down" },
            mac[0],
            mac[1],
            mac[2],
            mac[3],
            mac[4],
            mac[5],
            Ipv4(card.address),
            card.prefix,
            card.mtu,
            card.frames_in,
            card.frames_out
        );
    }
    Ok(())
}

/// The routing table, in the order a lookup prefers its lines.
pub fn show_routes(net: &Net) -> Result<(), String> {
    let routes = net.routes().map_err(|error| String::from(error.describe()))?;
    if routes.is_empty() {
        println!("route    none: nothing can be reached");
    }
    for line in routes {
        let to = if line.kind == protocol::ROUTE_DEFAULT { String::from("default") } else { alloc::format!("{}/{}", Ipv4(line.network), line.prefix) };
        let way = if line.via == [0; 4] { String::from("straight") } else { alloc::format!("by way of {}", Ipv4(line.via)) };
        let origin = match line.origin {
            protocol::ORIGIN_LINK => "link",
            protocol::ORIGIN_DHCP => "dhcp",
            _ => "admin",
        };
        println!("route    {to:<18} {way} on {}, {origin}", line.interface);
    }
    Ok(())
}

/// "NETWORK/PREFIX".
fn network(text: &str) -> Option<(Ipv4, u8)> {
    let (address, prefix) = text.split_once('/')?;
    let prefix: u8 = prefix.parse().ok().filter(|prefix| *prefix <= 32)?;
    Some((Ipv4::parse(address)?, prefix))
}

/// "[via ADDRESS] [on N]", in either order: the router and interface.
fn way(words: &[&str]) -> Option<(Ipv4, u8)> {
    let (mut via, mut on) = (Ipv4::NONE, 0u8);
    let mut rest = words;
    while let [word, value, after @ ..] = rest {
        match *word {
            "via" => via = Ipv4::parse(value)?,
            "on" => on = value.parse().ok()?,
            _ => return None,
        }
        rest = after;
    }
    rest.is_empty().then_some((via, on))
}

/// `words`: what came after "route". Ends the program's way: 0, 1 if the
/// service refused, 2 if not understood.
pub fn change(program: &str, net: &Net, words: &[&str]) -> i64 {
    let usage = || {
        eprintln!("usage: {program} route add NETWORK/PREFIX [via ADDRESS] [on N] | route del NETWORK/PREFIX | route default ADDRESS|none|dhcp [on N]");
        2
    };
    let (done, said) = match words {
        ["add", to, rest @ ..] => {
            let (Some((to, prefix)), Some((via, on))) = (network(to), way(rest)) else { return usage() };
            let way = if via == Ipv4::NONE { String::from("straight") } else { alloc::format!("by way of {via}") };
            (net.route_add(to, prefix, via, on), alloc::format!("{to}/{prefix} {way} on {on}, set"))
        }
        ["del", to] => {
            let Some((to, prefix)) = network(to) else { return usage() };
            (net.route_remove(to, prefix), alloc::format!("{to}/{prefix} taken away"))
        }
        ["default", router, rest @ ..] => {
            let router = match *router {
                "none" => Some(Ipv4::NONE),
                "dhcp" => Some(Ipv4(protocol::GATEWAY_FROM_DHCP)),
                router => Ipv4::parse(router).filter(|router| router.0 != protocol::GATEWAY_FROM_DHCP),
            };
            let (Some(router), Some((Ipv4::NONE, on))) = (router, way(rest)) else { return usage() };
            let said = match router {
                Ipv4::NONE => alloc::format!("no default on {on}"),
                Ipv4(protocol::GATEWAY_FROM_DHCP) => alloc::format!("the default on {on} is its lease's again"),
                router => alloc::format!("default by way of {router} on {on}"),
            };
            (net.set_gateway(on, router), said)
        }
        _ => return usage(),
    };
    match done {
        Ok(()) => {
            println!("{program}: {said}");
            0
        }
        Err(error) => {
            eprintln!("{program}: refused: {}", error.describe());
            1
        }
    }
}
