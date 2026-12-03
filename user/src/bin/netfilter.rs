//! netfilter: the network service's packet filter (K56) - a program on
//! the disk, given "net.admin" (only such a program may change it).
//!
//!   netfilter                                 the rules, one a line
//!   netfilter drop FROM [tcp|udp|icmp] [PORT] one more rule: packets
//!                                             from FROM (an address,
//!                                             ADDRESS/PREFIX for a
//!                                             network, or "any"), of
//!                                             that protocol, to PORT
//!                                             here, are dropped
//!   netfilter clear                           no rules
//!   netfilter loss PERCENT                    a lossy network, for tests
//!                                             (K35): that many frames in
//!                                             a hundred dropped, each way
//!
//! The rules hold until the network service restarts: nothing is kept.

#![no_std]
#![no_main]

extern crate alloc;

use abi::net::FilterRule;
use alloc::string::String;
use alloc::vec::Vec;
use taaj::net::{Ipv4, Net};
use taaj::{eprintln, println};

taaj::program!(main);

const USAGE: &str = "usage: netfilter [drop FROM [tcp|udp|icmp] [PORT] | clear | loss PERCENT]";

/// One rule, as `netfilter drop` takes it: "from 10.0.2.0/24 udp to port 53".
fn describe(rule: &FilterRule) -> String {
    let mut text = if rule.prefix == 0 { String::from("from anywhere") } else { alloc::format!("from {}/{}", Ipv4(rule.address), rule.prefix) };
    match rule.protocol {
        0 => {}
        1 => text.push_str(" icmp"),
        6 => text.push_str(" tcp"),
        17 => text.push_str(" udp"),
        other => text.push_str(&alloc::format!(" protocol {other}")),
    }
    if rule.port != 0 {
        text.push_str(&alloc::format!(" to port {}", rule.port));
    }
    text
}

/// `drop`'s words: FROM, then a protocol and a port, either or both.
fn parse(words: &[String]) -> Option<FilterRule> {
    let (from, rest) = words.split_first()?;
    let (address, prefix) = match from.as_str() {
        "any" => (Ipv4::NONE, 0),
        text => match text.split_once('/') {
            Some((address, prefix)) => (Ipv4::parse(address)?, prefix.parse().ok().filter(|&prefix: &u8| (1..=32).contains(&prefix))?),
            None => (Ipv4::parse(text)?, 32),
        },
    };
    let mut rule = FilterRule { address: address.0, prefix, protocol: 0, port: 0 };
    for word in rest {
        match word.as_str() {
            "tcp" if rule.protocol == 0 && rule.port == 0 => rule.protocol = 6,
            "udp" if rule.protocol == 0 && rule.port == 0 => rule.protocol = 17,
            "icmp" if rule.protocol == 0 && rule.port == 0 => rule.protocol = 1,
            number if rule.port == 0 && rule.protocol != 1 => rule.port = number.parse().ok().filter(|&port| port != 0)?,
            _ => return None,
        }
    }
    Some(rule)
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let Some(net) = Net::find() else {
        eprintln!("netfilter: no network for this program");
        return 1;
    };
    let mut rules = match net.filter() {
        Ok(rules) => rules,
        Err(error) => {
            eprintln!("netfilter: {}", error.describe());
            return 1;
        }
    };
    match arguments.first().map(String::as_str) {
        None => {
            if rules.is_empty() {
                println!("netfilter: no rules");
            }
            for rule in &rules {
                println!("netfilter: drop {}", describe(rule));
            }
            return 0;
        }
        Some("clear") if arguments.len() == 1 => rules.clear(),
        // A lossy network (K35's test): not a rule, said at once.
        Some("loss") if arguments.len() == 2 => {
            let Some(percent) = arguments[1].parse::<u8>().ok().filter(|&percent| percent <= abi::net::LOSS_MAX) else {
                eprintln!("netfilter: loss: a number from 0 to {}", abi::net::LOSS_MAX);
                return 2;
            };
            return match net.set_loss(percent) {
                Ok(()) => {
                    println!("netfilter: {percent} frames in a hundred dropped, each way");
                    0
                }
                Err(error) => {
                    eprintln!("netfilter: {}", error.describe());
                    1
                }
            };
        }
        Some("drop") => match parse(&arguments[1..]) {
            Some(rule) => rules.push(rule),
            None => {
                eprintln!("{USAGE}");
                return 2;
            }
        },
        _ => {
            eprintln!("{USAGE}");
            return 2;
        }
    }
    let rules: Vec<FilterRule> = rules;
    match net.set_filter(&rules) {
        Ok(()) => {
            println!("netfilter: {} rules", rules.len());
            0
        }
        Err(error) => {
            eprintln!("netfilter: {}", error.describe());
            1
        }
    }
}
