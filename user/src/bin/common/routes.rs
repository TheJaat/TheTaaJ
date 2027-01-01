//! The interfaces and the routing table (K209), for `netinfo` and
//! `route`: shown, and changed.
//!
//!   PROGRAM route add NETWORK/PREFIX [via ADDRESS] [on N]
//!   PROGRAM route del NETWORK/PREFIX
//!   PROGRAM route default ADDRESS|none|dhcp [on N]
//!   PROGRAM route address N ADDRESS/PREFIX [via ROUTER] [dns SERVER] [trial S]
//!   PROGRAM route address N dhcp [trial S]
//!   PROGRAM route address N keep|undo
//!
//! `address` (settings-net-1, as the Settings app's Network page does):
//! interface N's IPv4 set by hand - its router and name server, either
//! left out for none - or DHCP's again. Always on trial unless asked
//! otherwise - for 60 seconds, or `trial S` (1 to 300): the network
//! service puts back what was there unless `keep` comes in time, so a
//! mistyped address cannot cut the machine off (typed over SSH or a
//! network terminal, the `keep` would never come). `undo` puts it back
//! at once; `trial 0` changes it for good at once (a script's). A set
//! address is not kept across a restart of the service or a boot.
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
use net::addressing::{parse_address, parse_optional, parse_prefix, Field, Manual};
use taaj::net::{address_refusal, Ipv4, Net};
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

/// How each interface has its IPv4 (settings-net-1): by hand or DHCP's,
/// its name server, its last lease, a trial running.
pub fn show_addressing(net: &Net) -> Result<(), String> {
    let all = net.addressing().map_err(|error| String::from(error.describe()))?;
    for (n, one) in all.iter().enumerate() {
        let how = if one.mode == protocol::ADDRESSING_MANUAL {
            String::from("set by hand")
        } else if one.lease_seconds == 0 && one.lease_server == [0; 4] {
            String::from("DHCP's, no lease")
        } else {
            alloc::format!("DHCP's, lease from {} for {}", Ipv4(one.lease_server), net::page::duration(one.lease_seconds))
        };
        let dns = if one.name_server == [0; 4] { String::from("no name server") } else { alloc::format!("name server {}", Ipv4(one.name_server)) };
        let trial = if one.trial_left > 0 { alloc::format!(", on trial: {}", net::page::trial_text(one.trial_left)) } else { String::new() };
        println!("ipv4     interface {n} {how}, {dns}{trial}");
    }
    Ok(())
}

/// A change's trial when none is asked (settings-net-1).
const TRIAL_SECONDS: u16 = 60;

/// `address N ...`'s words after N: the setting, or DHCP's (None), and
/// the trial's seconds (0: for good).
fn address_words(words: &[&str]) -> Result<(Option<Manual>, u16), String> {
    let (wanted, mut rest) = match words {
        ["dhcp", rest @ ..] => (None, rest),
        [setting, rest @ ..] => {
            let (address, prefix) = setting.split_once('/').ok_or_else(|| String::from("ADDRESS/PREFIX, as 10.0.2.50/24"))?;
            let address = parse_address(address, Field::Address).map_err(|problem| problem.describe())?;
            let prefix = parse_prefix(prefix).map_err(|problem| problem.describe())?;
            (Some(Manual { address, prefix, router: Ipv4::NONE, name_server: Ipv4::NONE }), rest)
        }
        [] => return Err(String::from("ADDRESS/PREFIX or dhcp")),
    };
    let (mut manual, mut trial) = (wanted, TRIAL_SECONDS);
    while let [word, value, after @ ..] = rest {
        match (*word, manual.as_mut()) {
            ("via", Some(manual)) => manual.router = parse_optional(value, Field::Router).map_err(|problem| problem.describe())?,
            ("dns", Some(manual)) => manual.name_server = parse_optional(value, Field::NameServer).map_err(|problem| problem.describe())?,
            ("trial", _) => trial = value.parse().ok().filter(|s| *s <= protocol::TRIAL_MAX_SECONDS).ok_or_else(|| alloc::format!("a trial of 0 (none: for good) to {} seconds", protocol::TRIAL_MAX_SECONDS))?,
            _ => return Err(alloc::format!("not understood: {word}")),
        }
        rest = after;
    }
    if let Some(word) = rest.first() {
        return Err(alloc::format!("not understood: {word}"));
    }
    if let Some(manual) = manual {
        manual.check().map_err(|problem| problem.describe())?;
    }
    Ok((manual, trial))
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
        eprintln!("usage: {program} route add NETWORK/PREFIX [via ADDRESS] [on N] | route del NETWORK/PREFIX | route default ADDRESS|none|dhcp [on N] | route address N ADDRESS/PREFIX [via ROUTER] [dns SERVER] [trial S] | route address N dhcp [trial S] | route address N keep|undo");
        2
    };
    // An interface's address (settings-net-1): its own refusals' words.
    if let ["address", on, rest @ ..] = words {
        let Ok(on) = on.parse::<u8>() else { return usage() };
        let (done, said) = match rest {
            ["keep"] => (net.confirm_address(on, true), alloc::format!("interface {on}'s new address kept")),
            ["undo"] => (net.confirm_address(on, false), alloc::format!("interface {on}'s new address undone")),
            _ => match address_words(rest) {
                Ok((manual, trial)) => {
                    let what = match manual {
                        Some(manual) => alloc::format!("interface {on} is {}/{} by hand", manual.address, manual.prefix),
                        None => alloc::format!("interface {on}'s address is DHCP's again"),
                    };
                    // `route`'s words come after "route"; netinfo's with it.
                    let command = if program == "route" { String::from("route") } else { alloc::format!("{program} route") };
                    let what = if trial > 0 { alloc::format!("{what}, on trial for {trial} s ({command} address {on} keep)") } else { what };
                    (net.set_address(on, manual, trial), what)
                }
                Err(why) => {
                    eprintln!("{program}: {why}");
                    return usage();
                }
            },
        };
        return match done {
            Ok(()) => {
                println!("{program}: {said}");
                0
            }
            Err(error) => {
                eprintln!("{program}: refused: {}", address_refusal(error));
                1
            }
        };
    }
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
