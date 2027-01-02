//! wg - WireGuard tunnels (wireguard-1), asked of the wireguard service:
//!
//!   wg genkey > FILE         a private key (never shown on the screen:
//!                            what the screen shows is kept in the log)
//!   wg pubkey < FILE         its public key
//!   wg import NAME FILE      a wg-quick file kept as the tunnel NAME,
//!                            its keys sealed by the keyring
//!   wg up NAME               the tunnel up, and its routes set
//!   wg down NAME             its routes taken away, the tunnel down
//!   wg show                  the tunnel, its peers, the tunnels kept
//!   wg set rekey-after SECONDS   REKEY_AFTER_TIME shortened (tests)
//!
//! The routes (K209's table, net.admin - this program's "net"): each
//! IPv4 AllowedIP by way of the tunnel's gateway (`wireguard::card`). An
//! AllowedIP of 0.0.0.0/0 is "route everything": 0.0.0.0/1 and
//! 128.0.0.0/1 through the tunnel - longer than any default, so they win
//! over it without it being changed - and each peer's endpoint by way of
//! the router it was reached by before. Those routes stay while the
//! tunnel's card is gone or its link down: nothing leaks around the
//! tunnel then (net keeps the card's interface and routes, and sends
//! nothing on it) - until `wg down` takes them away. All or nothing: a
//! route that cannot be set takes the ones set before it away again, and
//! the tunnel down.
//!
//! Not done (docs/design/wireguard.md): IPv6 through the tunnel, the DNS
//! of the file applied, a tunnel up at boot.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use abi::net as protocol;
use protocols::wireguard::{Answer, Down, Import, Set, Show, Up};
use taaj::net::{Ipv4, Net};
use taaj::{eprintln, print, println, Handle};
use wireguard::config;

taaj::program!(main);

const OK: u8 = 0;
/// How long `wg up` waits for net to take the tunnel's address (its
/// INFO asked each second, then DHCP).
const ADDRESS_WAIT: u64 = 10 * abi::TICKS_PER_SECOND;
/// The routes an administrator may set at once (net's table).
const ROUTES_MAX: usize = ::net::stack::ROUTES_MAX;

fn usage() -> i64 {
    eprintln!("usage: wg genkey | pubkey | import NAME FILE | up NAME | down NAME | show | set rekey-after SECONDS");
    2
}

fn service() -> Option<Handle> {
    taaj::services().and_then(|services| services.lookup("wireguard").ok())
}

/// One request; its answer's status and text.
fn ask(service: Handle, request: &[u8], wait: u64) -> Result<(u8, String), String> {
    let (ours, theirs) = taaj::channel_create().map_err(|error| format!("{error:?}"))?;
    if taaj::send(service, request, &[theirs]).is_err() {
        let _ = taaj::close(theirs);
        let _ = taaj::close(ours);
        return Err(String::from("the wireguard service does not take requests: `service start wireguard` first"));
    }
    let mut reply = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let got = taaj::receive_until(ours, &mut reply, &mut [], taaj::ticks() + wait);
    let _ = taaj::close(ours);
    let (n, _) = got.map_err(|_| String::from("the wireguard service did not answer: is it started? (`service start wireguard`)"))?;
    let answer = Answer::decode(&reply[..n]).ok_or_else(|| String::from("the wireguard service's answer is not one"))?;
    Ok((answer.status, String::from(answer.text)))
}

fn said(program_said: Result<(u8, String), String>) -> Option<String> {
    match program_said {
        Ok((OK, text)) => Some(text),
        Ok((_, text)) => {
            eprint(&text);
            None
        }
        Err(why) => {
            eprintln!("wg: {why}");
            None
        }
    }
}

fn eprint(text: &str) {
    for line in text.lines() {
        eprintln!("wg: {line}");
    }
}

fn read_all(input: &mut taaj::Input, out: &mut Vec<u8>, most: usize) -> bool {
    let mut piece = [0u8; 512];
    loop {
        let got = input.read(&mut piece);
        if got == 0 {
            return true;
        }
        if out.len() + got > most {
            crypto::ct::wipe(&mut piece);
            return false;
        }
        out.extend_from_slice(&piece[..got]);
        crypto::ct::wipe(&mut piece);
    }
}

fn genkey() -> i64 {
    if taaj::output_is_screen() {
        eprintln!("wg: a private key shown on the screen would be kept in the system log with the screen's lines: `wg genkey > FILE`");
        return 2;
    }
    let mut key = [0u8; 32];
    if taaj::random(&mut key).is_err() {
        eprintln!("wg: no random numbers: no key made");
        return 1;
    }
    let mut key = wireguard::primitives::clamp(key);
    let text = config::key_to_base64(&key);
    println!("{text}");
    // (Its bytes wiped before they go.)
    let mut bytes = text.into_bytes();
    crypto::ct::wipe(&mut bytes);
    crypto::ct::wipe(&mut key);
    0
}

fn pubkey() -> i64 {
    let mut input = taaj::input();
    if !input.is_given() {
        eprintln!("wg: pubkey reads a private key from standard input: `wg pubkey < FILE`");
        return 2;
    }
    let mut bytes = Vec::new();
    if !read_all(&mut input, &mut bytes, 256) {
        eprintln!("wg: that is longer than a key");
        crypto::ct::wipe(&mut bytes);
        return 2;
    }
    let text = core::str::from_utf8(&bytes).unwrap_or("").trim();
    let key = config::key_from_base64(text);
    crypto::ct::wipe(&mut bytes);
    match key {
        Some(mut key) => {
            println!("{}", config::key_to_base64(&wireguard::primitives::public(&wireguard::primitives::clamp(key))));
            crypto::ct::wipe(&mut key);
            0
        }
        None => {
            eprintln!("wg: not a key (44 characters of base64)");
            2
        }
    }
}

fn import(service: Handle, name: &str, path: &str) -> i64 {
    let Some(files) = taaj::file_service() else {
        eprintln!("wg: no files for this program");
        return 1;
    };
    let mut text = Vec::new();
    let mut long = false;
    let read = files.read(path, |piece| {
        if text.len() + piece.len() > 12 << 10 {
            long = true;
        } else {
            text.extend_from_slice(piece);
        }
    });
    if read.is_err() || long {
        eprintln!("wg: {path}: {}", if long { "longer than 12 KiB" } else { "cannot be read" });
        crypto::ct::wipe(&mut text);
        return 1;
    }
    let mut request = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let encoded = Import { name, config: &text }.encode(&mut request);
    crypto::ct::wipe(&mut text);
    let Some(n) = encoded else {
        eprintln!("wg: the file does not fit in a request");
        return 1;
    };
    // (keyd may be slow: someone's unlock runs Argon2id meanwhile.)
    let answer = ask(service, &request[..n], 30 * abi::TICKS_PER_SECOND);
    crypto::ct::wipe(&mut request);
    match said(answer) {
        Some(text) => {
            print!("{text}");
            println!("wg: {path} can be removed now: its keys are sealed in the keyring's care");
            0
        }
        None => 1,
    }
}

/// What Up and Down answer, read.
struct Plan {
    address: Ipv4,
    gateway: Ipv4,
    routes: Vec<(Ipv4, u8)>,
    all: bool,
    endpoints: Vec<Ipv4>,
}

fn network(text: &str) -> Option<(Ipv4, u8)> {
    let (address, prefix) = text.split_once('/')?;
    Some((Ipv4::parse(address)?, prefix.parse().ok().filter(|p| *p <= 32)?))
}

fn plan(text: &str) -> Option<Plan> {
    let mut plan = Plan { address: Ipv4::NONE, gateway: Ipv4::NONE, routes: Vec::new(), all: false, endpoints: Vec::new() };
    for line in text.lines() {
        match line.split_whitespace().collect::<Vec<_>>()[..] {
            ["lease", address, gateway] => {
                plan.address = network(address)?.0;
                plan.gateway = Ipv4::parse(gateway)?;
            }
            ["route", to] => plan.routes.push(network(to)?),
            ["all"] => plan.all = true,
            ["endpoint", at] => plan.endpoints.push(Ipv4::parse(at)?),
            ["warning:", ..] => println!("{line}"),
            _ => {}
        }
    }
    (plan.gateway != Ipv4::NONE).then_some(plan)
}

/// The tunnel's interface in net's table, once it has its address.
fn tunnel_interface(net: &Net, address: Ipv4) -> Option<u8> {
    let deadline = taaj::ticks() + ADDRESS_WAIT;
    loop {
        if let Ok(interfaces) = net.interfaces() {
            if let Some(n) = interfaces.iter().position(|card| card.mac == wireguard::card::OURS && card.address == address.0) {
                return u8::try_from(n).ok();
            }
        }
        if taaj::ticks() >= deadline {
            return None;
        }
        taaj::sleep(abi::TICKS_PER_SECOND / 4);
    }
}

fn up(service: Handle, name: &str) -> i64 {
    let Some(net) = Net::find() else {
        eprintln!("wg: no network for this program");
        return 1;
    };
    let mut request = [0u8; 64];
    let Some(n) = (Up { name }).encode(&mut request) else { return usage() };
    let Some(text) = said(ask(service, &request[..n], 15 * abi::TICKS_PER_SECOND)) else { return 1 };
    let Some(plan) = plan(&text) else {
        eprintln!("wg: the service's answer has no lease");
        return 1;
    };
    let fail = |why: String, set: &[(Ipv4, u8)]| {
        eprintln!("wg: {why}");
        for (to, prefix) in set {
            let _ = net.route_remove(*to, *prefix);
        }
        let mut request = [0u8; 64];
        if let Some(n) = (Down { name }).encode(&mut request) {
            let _ = ask(service, &request[..n], 5 * abi::TICKS_PER_SECOND);
        }
        1
    };
    let Some(on) = tunnel_interface(&net, plan.address) else {
        return fail(format!("the network service did not take the tunnel's address {} in 10 s", plan.address), &[]);
    };
    // The tunnel's network must not cover another card's (review 2,
    // finding 6): a /32 widened to a /30 beside a LAN of the same
    // numbers would take the LAN's hosts - its router, perhaps - into
    // the tunnel, the longer prefix winning.
    if let Ok(interfaces) = net.interfaces() {
        let mask = |prefix: u8| if prefix == 0 { 0 } else { u32::MAX << (32 - prefix.min(32)) };
        let ours = interfaces.get(usize::from(on)).map(|card| (u32::from_be_bytes(card.address), card.prefix));
        if let Some((address, prefix)) = ours {
            let clash = interfaces.iter().enumerate().find(|(n, card)| {
                let wider = prefix.min(card.prefix);
                *n != usize::from(on) && card.address != [0; 4] && u32::from_be_bytes(card.address) & mask(wider) == address & mask(wider)
            });
            if let Some((n, card)) = clash {
                return fail(format!("the tunnel's network {}/{} overlaps interface {n}'s ({}/{}): a tunnel address in another range is needed", plan.address, prefix, Ipv4(card.address), card.prefix), &[]);
            }
        }
    }
    // What to set: (network, prefix, router, interface).
    let mut wanted: Vec<(Ipv4, u8, Ipv4, u8)> = Vec::new();
    if !plan.endpoints.is_empty() {
        // Each endpoint the tunnel would take (the service lists those
        // alone) by way of the router it is reached by now - found
        // before the tunnel's routes take it.
        let Ok(table) = net.routes() else { return fail(String::from("the routing table cannot be read"), &[]) };
        let Some(default) = table.iter().find(|line| line.kind == protocol::ROUTE_DEFAULT && line.interface != on) else {
            return fail(String::from("no default route to reach the peers by, outside the tunnel"), &[]);
        };
        for endpoint in &plan.endpoints {
            wanted.push((*endpoint, 32, Ipv4(default.via), default.interface));
        }
    }
    if plan.all {
        wanted.push((Ipv4([0, 0, 0, 0]), 1, plan.gateway, on));
        wanted.push((Ipv4([128, 0, 0, 0]), 1, plan.gateway, on));
    }
    for (to, prefix) in &plan.routes {
        wanted.push((*to, *prefix, plan.gateway, on));
    }
    // A route someone set already for the same network is theirs: not
    // replaced - the tunnel is not brought up over it. The same route
    // (by way of the tunnel's gateway, on its interface) is the tunnel's
    // own, kept from before its service was started again (the kill
    // switch): set again, not refused.
    // The kept ones are remembered: a failure below takes away only what
    // this `wg up` added - never the kill switch's routes (review 2,
    // finding 4).
    let mut kept: Vec<(Ipv4, u8)> = Vec::new();
    if let Ok(table) = net.routes() {
        let same = |line: &protocol::Route, (to, prefix, via, on): &(Ipv4, u8, Ipv4, u8)| line.kind == protocol::ROUTE_SET && line.network == to.0 && line.prefix == *prefix && line.via == via.0 && line.interface == *on;
        kept = wanted.iter().filter(|want| table.iter().any(|line| same(line, want))).map(|want| (want.0, want.1)).collect();
        let clash = wanted.iter().find(|want| table.iter().any(|line| line.kind == protocol::ROUTE_SET && line.network == want.0 .0 && line.prefix == want.1 && !same(line, want)));
        if let Some(clash) = clash {
            return fail(format!("a route for {}/{} is set already: `route del {}/{}` first, if the tunnel is to take it", clash.0, clash.1, clash.0, clash.1), &[]);
        }
        let set_already = table.iter().filter(|line| line.kind == protocol::ROUTE_SET && !wanted.iter().any(|want| same(line, want))).count();
        if set_already + wanted.len() > ROUTES_MAX {
            return fail(format!("the tunnel needs {} routes, and the table has room for {} more (of {}): fewer AllowedIPs (a wider network) fit", wanted.len(), ROUTES_MAX.saturating_sub(set_already), ROUTES_MAX), &[]);
        }
    }
    let mut set = Vec::new();
    for (to, prefix, via, interface) in &wanted {
        if let Err(error) = net.route_add(*to, *prefix, *via, *interface) {
            return fail(format!("the route {to}/{prefix} was refused: {}", error.describe()), &set);
        }
        if !kept.contains(&(*to, *prefix)) {
            set.push((*to, *prefix));
        }
    }
    let count = wanted.len();
    println!("wg: {name} up on interface {on} as {}; {count} route{} set{}", plan.address, if count == 1 { "" } else { "s" }, if plan.all { ": everything goes through the tunnel" } else { "" });
    0
}

fn down(service: Handle, name: &str) -> i64 {
    let Some(net) = Net::find() else {
        eprintln!("wg: no network for this program");
        return 1;
    };
    let mut request = [0u8; 64];
    let Some(n) = (Down { name }).encode(&mut request) else { return usage() };
    let Some(text) = said(ask(service, &request[..n], 5 * abi::TICKS_PER_SECOND)) else { return 1 };
    let Some(plan) = plan(&text) else {
        eprintln!("wg: the service's answer has no lease");
        return 1;
    };
    // The routes first go: then nothing is sent to the tunnel's card any
    // more, and the rest goes the usual way again. Only the tunnel's own
    // (review 2, finding 8): a route for the same network that is not by
    // way of the tunnel's gateway - an administrator's, which `wg up`
    // refused to replace - stays; and an endpoint's host route only if it
    // is outside the tunnel, as `wg up` set it.
    let tunnel = net.interfaces().ok().and_then(|interfaces| interfaces.iter().position(|card| card.mac == wireguard::card::OURS)).and_then(|n| u8::try_from(n).ok());
    let mut routes: Vec<(Ipv4, u8, bool)> = plan.routes.iter().map(|(to, prefix)| (*to, *prefix, true)).collect();
    if plan.all {
        routes.push((Ipv4([0, 0, 0, 0]), 1, true));
        routes.push((Ipv4([128, 0, 0, 0]), 1, true));
    }
    routes.extend(plan.endpoints.iter().map(|e| (*e, 32, false)));
    let Ok(table) = net.routes() else {
        eprintln!("wg: the routing table cannot be read: no route taken away");
        return 1;
    };
    let mut taken = 0;
    for (to, prefix, through) in routes {
        let ours = table.iter().any(|line| {
            line.kind == protocol::ROUTE_SET && line.network == to.0 && line.prefix == prefix && if through { line.via == plan.gateway.0 && Some(line.interface) == tunnel } else { Some(line.interface) != tunnel }
        });
        if ours && net.route_remove(to, prefix).is_ok() {
            taken += 1;
        }
    }
    println!("wg: {name} down; {taken} route{} taken away", if taken == 1 { "" } else { "s" });
    0
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match words[..] {
        ["genkey"] => return genkey(),
        ["pubkey"] => return pubkey(),
        [] | ["import" | "up" | "down" | "show" | "set", ..] => {}
        _ => return usage(),
    }
    let Some(service) = service() else {
        eprintln!("wg: no WireGuard: this program was not given \"wireguard\"");
        return 1;
    };
    match words[..] {
        ["import", name, path] => import(service, name, path),
        ["up", name] => up(service, name),
        ["down", name] => down(service, name),
        [] | ["show"] => {
            let mut request = [0u8; 16];
            let Some(n) = Show.encode(&mut request) else { return usage() };
            match said(ask(service, &request[..n], 5 * abi::TICKS_PER_SECOND)) {
                Some(text) => {
                    print!("{text}");
                    0
                }
                None => 1,
            }
        }
        ["set", "rekey-after", seconds] => {
            let words = format!("rekey-after {seconds}");
            let mut request = [0u8; 64];
            let Some(n) = (Set { words: &words }).encode(&mut request) else { return usage() };
            match said(ask(service, &request[..n], 5 * abi::TICKS_PER_SECOND)) {
                Some(text) => {
                    print!("wg: {text}");
                    0
                }
                None => 1,
            }
        }
        _ => usage(),
    }
}
