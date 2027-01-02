//! netfilter: the network service's firewall (K305; K56's packet filter
//! before it) - a program on the disk, given "net.admin" (only such a
//! program may change it). docs/design/firewall.md says what the rules
//! mean; `net::firewall::text` reads their words, here and in the file.
//!
//!   netfilter                       the rules, one a line, each with
//!                                   the packets it decided
//!   netfilter in|out accept|drop|reject [on N] [tcp|udp|icmp|icmp6]
//!             [from NET] [to NET] [sport P[-Q]] [port P[-Q]]
//!             [limit N/second|minute|hour] [log]
//!                                   one more rule, last
//!   netfilter insert K in|out ...   the same, as rule K (1 is first)
//!   netfilter delete K              rule K taken away
//!   netfilter listeners admin|all|closed
//!                                   which listeners are let in without
//!                                   a rule: those made through
//!                                   net.admin or net.ssh, all, none
//!   netfilter log on|off            the policy's drops logged or not
//!   netfilter default               the built-in rules and policy again
//!   netfilter status                the policy, the counters
//!   netfilter flows                 each flow tracked
//!
//! K56's words keep working, with the same lines:
//!
//!   netfilter drop FROM [tcp|udp|icmp] [PORT]
//!                                   packets from FROM (an address,
//!                                   ADDRESS/PREFIX, or "any"), of that
//!                                   protocol, to PORT here, dropped -
//!                                   among the rules of this shape, which
//!                                   stay first
//!   netfilter clear                 K56's rules (the leading ones of
//!                                   its shape) taken away; the rest and
//!                                   the policy stay
//!   (after these two, `netfilter: N rules` counts K56's rules, as
//!   before; after the new words, every rule)
//!   netfilter loss PERCENT          a lossy network, for tests (K35):
//!                                   that many frames in a hundred
//!                                   dropped, each way
//!
//! Every change is kept (section 9): the rules in force, as the service
//! then says them, written to /etc/firewall (by /etc/firewall.new and a
//! rename), and to /etc/firewall.good - the last the service took, its
//! fallback for a damaged file. The network service reads the file at
//! its start. Where /etc cannot be written, the change holds until the
//! service starts again, and netfilter says so.

#![no_std]
#![no_main]

extern crate alloc;

use abi::net::FilterRule;
use alloc::string::String;
use alloc::vec::Vec;
use net::firewall::{text, Config, Counts, Policy, Rule, RULES_MAX};
use taaj::net::{Ipv4, Net};
use taaj::{eprintln, println};

taaj::program!(main);

const USAGE: &str = "usage: netfilter [status | flows | in|out accept|drop|reject ... | insert K in|out ... | delete K | listeners admin|all|closed | log on|off | default | drop FROM [tcp|udp|icmp] [PORT] | clear | loss PERCENT]";

const FILE: &str = "/etc/firewall";
const FILE_NEW: &str = "/etc/firewall.new";
const FILE_GOOD: &str = "/etc/firewall.good";

/// `drop`'s words (K56): FROM, then a protocol and a port, either or both.
fn parse_old(words: &[String]) -> Option<FilterRule> {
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

/// A rule as `netfilter` lists it: K56's shape in K56's words (tests and
/// people read them so), the rest in the firewall's.
fn listed(rule: &Rule) -> String {
    if rule.is_old() { text::old_words(rule) } else { text::rule_words(rule) }
}

/// A rule's place, as typed: 1 is the first; at most `most`.
fn place(word: &str, most: usize) -> Option<usize> {
    word.parse::<usize>().ok().filter(|&k| (1..=most).contains(&k)).map(|k| k - 1)
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let Some(net) = Net::find() else {
        eprintln!("netfilter: no network for this program");
        return 1;
    };
    let (policy, rules, hits) = match net.firewall() {
        Ok(got) => got,
        Err(error) => {
            eprintln!("netfilter: {}", error.describe());
            return 1;
        }
    };
    let Some(policy) = Policy::from_byte(policy) else {
        eprintln!("netfilter: the service said a policy it does not have");
        return 1;
    };
    let mut config = Config { policy, rules };
    match words.as_slice() {
        [] => {
            println!("netfilter: listeners {}, log {}", text::listeners_word(config.policy.listeners), if config.policy.log { "on" } else { "off" });
            if config.rules.is_empty() {
                println!("netfilter: no rules");
            }
            for (rule, hits) in config.rules.iter().zip(hits.iter().copied().chain(core::iter::repeat(0))) {
                println!("netfilter: {} - {hits} packet{}", listed(rule), if hits == 1 { "" } else { "s" });
            }
            return 0;
        }
        ["status"] => return status(&net, &config),
        ["flows"] => return flows(&net),
        // A lossy network (K35's test): not a rule, said at once.
        ["loss", percent] => {
            let Some(percent) = percent.parse::<u8>().ok().filter(|&percent| percent <= abi::net::LOSS_MAX) else {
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
        // K56's: one more among the rules of its shape, which the
        // service keeps first (FilterSet).
        ["drop", ..] => {
            let Some(rule) = parse_old(&arguments[1..]) else {
                eprintln!("{USAGE}");
                return 2;
            };
            let mut old = match net.filter() {
                Ok(old) => old,
                Err(error) => {
                    eprintln!("netfilter: {}", error.describe());
                    return 1;
                }
            };
            old.push(rule);
            if let Err(error) = net.set_filter(&old) {
                not_set(&error);
                return 1;
            }
            return kept(&net, true);
        }
        // K56's: its rules taken away - the leading ones of its shape
        // (FilterSet), the rest kept; so the built-in `in accept icmp`
        // stays, and pings are still answered.
        ["clear"] => {
            if let Err(error) = net.set_filter(&[]) {
                not_set(&error);
                return 1;
            }
            return kept(&net, true);
        }
        ["default"] => config = Config::default_config(),
        ["listeners", which] => match text::parse_listeners(which) {
            Ok(listeners) => config.policy.listeners = listeners,
            Err(why) => return usage(why),
        },
        ["log", "on"] => config.policy.log = true,
        ["log", "off"] => config.policy.log = false,
        ["delete", k] => match place(k, config.rules.len()) {
            Some(k) => {
                config.rules.remove(k);
            }
            None => return usage("delete: a rule's number, from 1"),
        },
        ["insert", k, rule @ ..] => {
            let Some(k) = place(k, config.rules.len() + 1) else { return usage("insert: a place, from 1 to one past the last rule") };
            match text::parse_rule(rule) {
                Ok(rule) => config.rules.insert(k, rule),
                Err(why) => return usage(why),
            }
        }
        ["in" | "out", ..] => match text::parse_rule(&words) {
            Ok(rule) => config.rules.push(rule),
            Err(why) => return usage(why),
        },
        _ => return usage(""),
    }
    if config.rules.len() > RULES_MAX {
        eprintln!("netfilter: the firewall has room for {RULES_MAX} rules");
        return 1;
    }
    if let Err(error) = net.set_firewall(config.policy.to_byte(), &config.rules) {
        not_set(&error);
        return 1;
    }
    kept(&net, false)
}

/// A change refused. TIMED_OUT: the service has not read /etc/firewall
/// yet (the file service not answering it) - the change would have been
/// made over the built-in rules and then written over the file.
fn not_set(error: &taaj::net::NetError) {
    match error {
        taaj::net::NetError::Refused(abi::net::TIMED_OUT) => eprintln!("netfilter: the network service had not read /etc/firewall yet (it is reading it now, or the file service is not answering it): nothing changed; try again"),
        _ => eprintln!("netfilter: {}", error.describe()),
    }
}

fn usage(why: &str) -> i64 {
    if !why.is_empty() {
        eprintln!("netfilter: {why}");
    }
    eprintln!("{USAGE}");
    2
}

/// After a change: how many rules there are now - K56's words (`old`)
/// count K56's rules, as before K305; the rest every rule - and the rules
/// in force written to /etc/firewall, as the service says them, so that
/// the file is what is in force.
fn kept(net: &Net, old: bool) -> i64 {
    let config = match net.firewall() {
        Ok((policy, rules, _)) => Config { policy: Policy::from_byte(policy).unwrap_or(Config::closed().policy), rules },
        Err(error) => {
            eprintln!("netfilter: {}", error.describe());
            return 1;
        }
    };
    let count = if old { config.rules.iter().take_while(|rule| rule.is_old()).count() } else { config.rules.len() };
    println!("netfilter: {count} rules");
    if let Err(why) = keep(&text::file(&config)) {
        println!("netfilter: in force, but not kept for the next start: {why}");
    }
    0
}

/// `text` written as the rules file and as the last good one.
fn keep(text: &str) -> Result<(), &'static str> {
    let files = taaj::services().and_then(|services| services.lookup("files").ok()).ok_or("no files for this program")?;
    let files = taaj::files::Files::new(files);
    // The good one first: while the file is being replaced, whichever
    // the service finds is one it took.
    for name in [FILE_GOOD, FILE] {
        files.write(FILE_NEW, text.as_bytes()).map_err(|error| error.describe())?;
        files.rename(FILE_NEW, name).map_err(|error| error.describe())?;
    }
    Ok(())
}

/// `netfilter status`.
fn status(net: &Net, config: &Config) -> i64 {
    let counts: Counts = match net.firewall_status() {
        Ok(counts) => counts,
        Err(error) => {
            eprintln!("netfilter: {}", error.describe());
            return 1;
        }
    };
    println!("netfilter: {}", text::policy_words(&config.policy));
    println!("netfilter: {} rules; flows {} ({} opening) of {}", config.rules.len(), counts.flows, counts.opening, net::firewall::FLOWS_MAX);
    println!("netfilter: new in {}, new out {}", counts.new_in, counts.new_out);
    println!(
        "netfilter: dropped by the policy {}, by rules {}, invalid {}, over a limit {}, no room {}; rejected {}; evicted {}",
        counts.policy, counts.rules, counts.invalid, counts.limited, counts.no_room, counts.rejected, counts.evicted
    );
    0
}

/// `netfilter flows`: the whole table, a page of answers at a time.
fn flows(net: &Net) -> i64 {
    let mut from = 0;
    let mut count = 0usize;
    loop {
        let (flows, next) = match net.firewall_flows(from) {
            Ok(got) => got,
            Err(error) => {
                eprintln!("netfilter: {}", error.describe());
                return 1;
            }
        };
        for flow in &flows {
            let protocol = match flow.protocol {
                net::firewall::TCP => "tcp",
                net::firewall::UDP => "udp",
                net::firewall::ICMP => "icmp",
                net::firewall::ICMP6 => "icmp6",
                _ => "?",
            };
            let end = |ip: net::Ip, port: u16| match ip {
                net::Ip::V6(v6) => alloc::format!("[{v6}]:{port}"),
                ip => alloc::format!("{ip}:{port}"),
            };
            let (local, remote) = (end(flow.local, flow.local_port), end(flow.remote, flow.remote_port));
            let way = if flow.from_outside { alloc::format!("{remote} > {local}") } else { alloc::format!("{local} > {remote}") };
            println!("netfilter: {protocol} {} {way} on {}, {} s left, {} packets", flow.state_name(), flow.on, flow.left / 1000, flow.packets);
        }
        count += flows.len();
        match next {
            Some(next) => from = next,
            None => break,
        }
    }
    println!("netfilter: {count} flows");
    0
}
