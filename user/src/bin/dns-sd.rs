//! dns-sd (mdns-1): the services and `.local` names on the link, through
//! mdnsd - in the words of Apple's `dns-sd`.
//!
//!   dns-sd -B TYPE [-t SECONDS]          the instances of TYPE (_ipp._tcp)
//!   dns-sd -L INSTANCE TYPE              one instance: host, port, TXT
//!   dns-sd -G v4|v6|v4v6 NAME            a .local name's addresses
//!   dns-sd -R INSTANCE TYPE PORT [K=V..] announce a service while running
//!                                        (an administrator's: mdns.publish)
//!   dns-sd -S                            mdnsd's own account
//!
//! TYPE may leave out `.local`. Everything shown came from the link -
//! from any machine on it - and is escaped: a control character is
//! `\DDD`, never sent to the terminal.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use taaj::mdns::{escape, Mdns, FAMILY_BOTH, FAMILY_V4, FAMILY_V6, WAIT_MAX_MS};
use taaj::{eprintln, println};

taaj::program!(main);

const USAGE: &str = "usage: dns-sd -B TYPE [-t SECONDS] | -L INSTANCE TYPE | -G v4|v6|v4v6 NAME | -R INSTANCE TYPE PORT [KEY=VALUE...] | -S";

/// `_ipp._tcp` as `_ipp._tcp.local`.
fn full_type(kind: &str) -> String {
    let kind = kind.trim_end_matches('.');
    if taaj::net::is_local(kind) {
        String::from(kind)
    } else {
        format!("{kind}.local")
    }
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let mdns = match words.first() {
        Some(&"-R") => Mdns::find_publish(),
        _ => Mdns::find(),
    };
    let Some(mdns) = mdns else {
        match words.first() {
            Some(&"-R") => eprintln!("dns-sd: announcing a service is an administrator's (mdns.publish)"),
            _ => eprintln!("dns-sd: no mdnsd for this program (\"mdns\")"),
        }
        return 1;
    };
    match words.as_slice() {
        ["-B", kind] => browse(&mdns, kind, 3),
        ["-B", kind, "-t", seconds] => match seconds.parse::<u16>() {
            Ok(seconds @ 1..=5) => browse(&mdns, kind, seconds),
            _ => {
                eprintln!("dns-sd: -t takes 1 to 5 seconds");
                2
            }
        },
        ["-L", instance, kind] => lookup(&mdns, instance, kind),
        ["-G", family, name] => {
            let family = match *family {
                "v4" => FAMILY_V4,
                "v6" => FAMILY_V6,
                "v4v6" => FAMILY_BOTH,
                _ => {
                    eprintln!("{USAGE}");
                    return 2;
                }
            };
            addresses(&mdns, name, family)
        }
        ["-R", instance, kind, port, txt @ ..] => match port.parse::<u16>() {
            Ok(port) if port != 0 => register(&mdns, instance, kind, port, txt),
            _ => {
                eprintln!("dns-sd: PORT is 1 to 65535");
                2
            }
        },
        ["-S"] => match mdns.status() {
            Ok(text) => {
                taaj::print!("{text}");
                0
            }
            Err(error) => {
                eprintln!("dns-sd: {}", error.describe());
                1
            }
        },
        _ => {
            eprintln!("{USAGE}");
            2
        }
    }
}

fn browse(mdns: &Mdns, kind: &str, seconds: u16) -> i64 {
    let kind = full_type(kind);
    match mdns.browse(&kind, (seconds * 1000).min(WAIT_MAX_MS)) {
        Ok(found) => {
            for instance in &found {
                println!("{}  {kind}", escape(instance));
            }
            println!("{} found of {kind}", found.len());
            i64::from(found.is_empty())
        }
        Err(error) => {
            eprintln!("dns-sd: {}", error.describe());
            1
        }
    }
}

fn lookup(mdns: &Mdns, instance: &str, kind: &str) -> i64 {
    let kind = full_type(kind);
    match mdns.lookup(instance.as_bytes(), &kind, 4000) {
        Ok(found) => {
            println!("{} can be reached at {}:{}", escape(instance.as_bytes()), escape(&found.host), found.port);
            for address in &found.addresses {
                println!("  address {address}");
            }
            for entry in &found.txt {
                println!("  txt {}", escape(entry));
            }
            0
        }
        Err(error) => {
            eprintln!("dns-sd: {}: {}", escape(instance.as_bytes()), error.describe());
            1
        }
    }
}

fn addresses(mdns: &Mdns, name: &str, family: u8) -> i64 {
    if !taaj::net::is_local(name) {
        eprintln!("dns-sd: {name} is not a .local name");
        return 2;
    }
    match mdns.resolve(name.trim_end_matches('.'), family, 4000) {
        Ok(found) => {
            for address in &found {
                println!("{name}  {address}");
            }
            i64::from(found.is_empty())
        }
        Err(error) => {
            eprintln!("dns-sd: {name}: {}", error.describe());
            1
        }
    }
}

fn register(mdns: &Mdns, instance: &str, kind: &str, port: u16, txt: &[&str]) -> i64 {
    let kind = full_type(kind);
    let txt: Vec<Vec<u8>> = txt.iter().map(|entry| entry.as_bytes().to_vec()).collect();
    match mdns.publish(instance, &kind, port, &txt) {
        Ok(published) => {
            if published.status == taaj::mdns::HELD {
                println!("held: announcing is off (mdns.announce=yes turns it on) - \"{}\" waits", escape(published.instance.as_bytes()));
            } else {
                println!("announced: \"{}\" ({kind}, port {port}) - until this program is stopped", escape(published.instance.as_bytes()));
            }
            // Until stopped (Ctrl+C): the service lives while `published` does.
            loop {
                taaj::sleep(60 * abi::TICKS_PER_SECOND);
            }
        }
        Err(error) => {
            eprintln!("dns-sd: {}", error.describe());
            1
        }
    }
}
