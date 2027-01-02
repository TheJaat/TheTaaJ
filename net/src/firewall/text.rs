//! The firewall's words (the design's sections 9 and 11): one parser
//! and one printer for `netfilter`'s arguments, /etc/firewall and tests,
//! so what is printed reads back the same.
//!
//!   in|out accept|drop|reject [on N] [tcp|udp|icmp|icmp6] [from NET]
//!       [to NET] [sport P[-Q]] [port P[-Q]] [limit N/second|minute|hour]
//!       [log]
//!   listeners admin|all|closed
//!   log on|off
//!
//! NET is `any`, an address (a network of one), or ADDRESS/PREFIX -
//! IPv4 or IPv6; bits past the prefix are dropped, as `ip route` does.
//! Each word at most once; the printer writes them in the order above.

use super::{Action, Config, Direction, Limit, Listeners, Net, Per, Policy, Rule, ICMP, ICMP6, RULES_MAX, TCP, UDP};
use crate::{Ip, Ipv4, Ipv6};
use alloc::string::String;
use alloc::vec::Vec;

/// The first line of /etc/firewall as `netfilter` writes it.
pub const FILE_HEAD: &str = "# The firewall's rules (K305), kept by netfilter; read by the network service at its start.";

/// One line's meaning.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Line {
    Rule(Rule),
    Listeners(Listeners),
    Log(bool),
}

/// A rule's words, after `in`/`out` and the action.
pub fn parse_rule(words: &[&str]) -> Result<Rule, &'static str> {
    let (direction, rest) = words.split_first().ok_or("a rule starts with in or out")?;
    let direction = match *direction {
        "in" => Direction::In,
        "out" => Direction::Out,
        _ => return Err("a rule starts with in or out"),
    };
    let (action, mut rest) = rest.split_first().ok_or("in or out, then accept, drop or reject")?;
    let action = match *action {
        "accept" => Action::Accept,
        "drop" => Action::Drop,
        "reject" => Action::Reject,
        _ => return Err("in or out, then accept, drop or reject"),
    };
    let mut rule = Rule::new(direction, action);
    let (mut seen_protocol, mut seen_from, mut seen_to, mut seen_sport, mut seen_port, mut seen_on, mut seen_limit) = (false, false, false, false, false, false, false);
    while let Some((word, after)) = rest.split_first() {
        rest = after;
        let once = |seen: &mut bool| if core::mem::replace(seen, true) { Err("a word is said twice") } else { Ok(()) };
        match *word {
            "tcp" | "udp" | "icmp" | "icmp6" => {
                once(&mut seen_protocol)?;
                rule.protocol = match *word {
                    "tcp" => TCP,
                    "udp" => UDP,
                    "icmp" => ICMP,
                    _ => ICMP6,
                };
            }
            "log" => {
                if core::mem::replace(&mut rule.log, true) {
                    return Err("a word is said twice");
                }
            }
            "on" | "from" | "to" | "sport" | "port" | "limit" => {
                let (value, after) = rest.split_first().ok_or("a word that needs a value has none")?;
                rest = after;
                match *word {
                    "on" => {
                        once(&mut seen_on)?;
                        rule.interface = Some(value.parse::<u8>().ok().filter(|&n| n < 0xFF).ok_or("on N: an interface's number, from 0")?);
                    }
                    "from" => {
                        once(&mut seen_from)?;
                        rule.from = parse_net(value)?;
                    }
                    "to" => {
                        once(&mut seen_to)?;
                        rule.to = parse_net(value)?;
                    }
                    "sport" => {
                        once(&mut seen_sport)?;
                        rule.sport = Some(parse_ports(value)?);
                    }
                    "port" => {
                        once(&mut seen_port)?;
                        rule.port = Some(parse_ports(value)?);
                    }
                    _ => {
                        once(&mut seen_limit)?;
                        rule.limit = Some(parse_limit(value)?);
                    }
                }
            }
            _ => return Err("a word the firewall does not know"),
        }
    }
    rule.check()?;
    Ok(rule)
}

/// NET's words.
pub fn parse_net(text: &str) -> Result<Net, &'static str> {
    if text == "any" {
        return Ok(Net::Any);
    }
    let (address, prefix) = match text.split_once('/') {
        Some((address, prefix)) => {
            if prefix.is_empty() || prefix.len() > 3 || !prefix.bytes().all(|b| b.is_ascii_digit()) {
                return Err("a prefix is a number of bits");
            }
            (address, Some(prefix.parse::<u8>().map_err(|_| "a prefix is a number of bits")?))
        }
        None => (text, None),
    };
    match Ip::parse(address).ok_or("not an address")? {
        Ip::V4(v4) => {
            let prefix = prefix.unwrap_or(32);
            if prefix > 32 {
                return Err("an IPv4 prefix is 32 bits at most");
            }
            Ok(Net::V4(Ipv4::from_u32(v4.to_u32() & Ipv4::mask(prefix)), prefix))
        }
        Ip::V6(v6) => {
            let prefix = prefix.unwrap_or(128);
            if prefix > 128 {
                return Err("an IPv6 prefix is 128 bits at most");
            }
            let mut bytes = v6.0;
            for (bit_at, byte) in bytes.iter_mut().enumerate() {
                let first = bit_at * 8;
                let keep = usize::from(prefix).saturating_sub(first).min(8);
                *byte &= if keep == 8 { 0xFF } else { !(0xFFu8 >> keep) };
            }
            // (An IPv4-mapped address is IPv4's: said as such.)
            match Ipv6(bytes).to_ipv4_mapped() {
                Some(_) => Err("an IPv4 address is said as IPv4"),
                None => Ok(Net::V6(Ipv6(bytes), prefix)),
            }
        }
    }
}

/// P or P-Q: ports from 1.
pub fn parse_ports(text: &str) -> Result<(u16, u16), &'static str> {
    let number = |text: &str| -> Result<u16, &'static str> {
        if text.is_empty() || text.len() > 5 || !text.bytes().all(|b| b.is_ascii_digit()) {
            return Err("a port is a number from 1 to 65535");
        }
        text.parse::<u16>().ok().filter(|&port| port != 0).ok_or("a port is a number from 1 to 65535")
    };
    let (low, high) = match text.split_once('-') {
        Some((low, high)) => (number(low)?, number(high)?),
        None => {
            let port = number(text)?;
            (port, port)
        }
    };
    if low > high {
        return Err("a port range is LOW-HIGH, the low first");
    }
    Ok((low, high))
}

/// N/second, N/minute or N/hour.
pub fn parse_limit(text: &str) -> Result<Limit, &'static str> {
    let (count, per) = text.split_once('/').ok_or("a limit is N/second, N/minute or N/hour")?;
    if count.is_empty() || count.len() > 5 || !count.bytes().all(|b| b.is_ascii_digit()) {
        return Err("a limit is N/second, N/minute or N/hour, N from 1 to 65535");
    }
    let count = count.parse::<u16>().ok().filter(|&count| count != 0).ok_or("a limit is N/second, N/minute or N/hour, N from 1 to 65535")?;
    let per = match per {
        "second" => Per::Second,
        "minute" => Per::Minute,
        "hour" => Per::Hour,
        _ => return Err("a limit is N/second, N/minute or N/hour"),
    };
    Ok(Limit { count, per })
}

/// A line of /etc/firewall (or `netfilter`'s words): None for a blank
/// line or a comment.
pub fn parse_line(line: &str) -> Result<Option<Line>, &'static str> {
    // (A comment runs to the end of the line, after a rule too - no
    // word has a `#`: a hand-edited `... port 22 # ssh` is not a damaged
    // file; the seventh code review.)
    let line = line.split('#').next().unwrap_or("").trim();
    if line.is_empty() {
        return Ok(None);
    }
    let words: Vec<&str> = line.split_ascii_whitespace().collect();
    match words.as_slice() {
        ["listeners", which] => Ok(Some(Line::Listeners(parse_listeners(which)?))),
        ["log", "on"] => Ok(Some(Line::Log(true))),
        ["log", "off"] => Ok(Some(Line::Log(false))),
        ["in" | "out", ..] => Ok(Some(Line::Rule(parse_rule(&words)?))),
        _ => Err("a line is a rule (in|out ...), listeners, or log"),
    }
}

pub fn parse_listeners(which: &str) -> Result<Listeners, &'static str> {
    match which {
        "admin" => Ok(Listeners::Admin),
        "all" => Ok(Listeners::All),
        "closed" => Ok(Listeners::Closed),
        _ => Err("listeners admin, all or closed"),
    }
}

/// /etc/firewall, whole: the configuration, or the first line (from 1)
/// that is not one, and why. A file without a `listeners` or `log` line
/// has the default's.
pub fn parse_file(text: &str) -> Result<Config, (usize, &'static str)> {
    let mut config = Config { policy: Config::default_config().policy, rules: Vec::new() };
    for (n, line) in text.lines().enumerate() {
        match parse_line(line).map_err(|why| (n + 1, why))? {
            None => {}
            Some(Line::Listeners(listeners)) => config.policy.listeners = listeners,
            Some(Line::Log(log)) => config.policy.log = log,
            Some(Line::Rule(rule)) => {
                if config.rules.len() == RULES_MAX {
                    return Err((n + 1, "more rules than the firewall has room for (64)"));
                }
                config.rules.push(rule);
            }
        }
    }
    Ok(config)
}

/// /etc/firewall's text for `config`.
pub fn file(config: &Config) -> String {
    let mut text = String::from(FILE_HEAD);
    text.push('\n');
    text.push_str(&alloc::format!("listeners {}\n", listeners_word(config.policy.listeners)));
    text.push_str(if config.policy.log { "log on\n" } else { "log off\n" });
    for rule in &config.rules {
        text.push_str(&rule_words(rule));
        text.push('\n');
    }
    text
}

pub fn listeners_word(listeners: Listeners) -> &'static str {
    match listeners {
        Listeners::Admin => "admin",
        Listeners::All => "all",
        Listeners::Closed => "closed",
    }
}

/// NET's words.
pub fn net_words(net: &Net) -> String {
    match *net {
        Net::Any => String::from("any"),
        Net::V4(address, 32) => alloc::format!("{address}"),
        Net::V4(address, prefix) => alloc::format!("{address}/{prefix}"),
        Net::V6(address, 128) => alloc::format!("{address}"),
        Net::V6(address, prefix) => alloc::format!("{address}/{prefix}"),
    }
}

fn ports_words(word: &str, (low, high): (u16, u16)) -> String {
    if low == high {
        alloc::format!(" {word} {low}")
    } else {
        alloc::format!(" {word} {low}-{high}")
    }
}

/// A rule in `netfilter`'s words, as `parse_rule` reads them back.
pub fn rule_words(rule: &Rule) -> String {
    let mut text = String::from(match rule.direction {
        Direction::In => "in",
        Direction::Out => "out",
    });
    text.push_str(match rule.action {
        Action::Accept => " accept",
        Action::Drop => " drop",
        Action::Reject => " reject",
    });
    if let Some(on) = rule.interface {
        text.push_str(&alloc::format!(" on {on}"));
    }
    text.push_str(match rule.protocol {
        TCP => " tcp",
        UDP => " udp",
        ICMP => " icmp",
        ICMP6 => " icmp6",
        _ => "",
    });
    if rule.from != Net::Any {
        text.push_str(" from ");
        text.push_str(&net_words(&rule.from));
    }
    if rule.to != Net::Any {
        text.push_str(" to ");
        text.push_str(&net_words(&rule.to));
    }
    if let Some(range) = rule.sport {
        text.push_str(&ports_words("sport", range));
    }
    if let Some(range) = rule.port {
        text.push_str(&ports_words("port", range));
    }
    if let Some(limit) = rule.limit {
        let per = match limit.per {
            Per::Second => "second",
            Per::Minute => "minute",
            Per::Hour => "hour",
        };
        text.push_str(&alloc::format!(" limit {}/{per}", limit.count));
    }
    if rule.log {
        text.push_str(" log");
    }
    text
}

/// K56's words for a rule `is_old` (netfilter's lines, kept word for
/// word: "drop from 10.0.2.2/32 icmp", "drop from anywhere udp to port
/// 53").
pub fn old_words(rule: &Rule) -> String {
    let (from, prefix, protocol, port) = rule.old();
    let mut text = if prefix == 0 { String::from("drop from anywhere") } else { alloc::format!("drop from {from}/{prefix}") };
    match protocol {
        0 => {}
        ICMP => text.push_str(" icmp"),
        TCP => text.push_str(" tcp"),
        UDP => text.push_str(" udp"),
        other => text.push_str(&alloc::format!(" protocol {other}")),
    }
    if port != 0 {
        text.push_str(&alloc::format!(" to port {port}"));
    }
    text
}

/// The policy in words, for `netfilter status`.
pub fn policy_words(policy: &Policy) -> String {
    let listeners = match policy.listeners {
        Listeners::Admin => "listeners made through net.admin or net.ssh let in (listeners admin)",
        Listeners::All => "every listener let in (listeners all)",
        Listeners::Closed => "no listener let in without a rule (listeners closed)",
    };
    alloc::format!(
        "new connections in dropped unless a rule allows them; {listeners}; out allowed; the policy's drops {}",
        if policy.log { "logged" } else { "not logged" }
    )
}
