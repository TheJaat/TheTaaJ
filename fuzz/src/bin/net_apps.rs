//! The network service's answers from servers (net/src/dns.rs, dhcp.rs,
//! ntp.rs): whoever answers on the network - a DHCP server, a resolver,
//! a time server - or anyone who can put a UDP packet on the wire first.
//! `net_wire` follows frames down to UDP; this target gives each reader
//! its payload. The first byte picks the reader; the reply's id, the
//! DHCP transaction and the client's hardware address are written into
//! it, so the fuzzer gets past the "not ours" checks into the parsing.
#![no_main]
use net::Ip;
use net::{dhcp, dns, hosts, ntp};

const ID: u16 = 0x1234;
const MAC: [u8; 6] = [0x52, 0x54, 0, 0x12, 0x34, 0x56];
const XID: u32 = 0x3903_F326;

fn dns_reply(data: &[u8]) {
    let mut reply = data.to_vec();
    if reply.len() >= 2 {
        reply[..2].copy_from_slice(&ID.to_be_bytes());
    }
    for name in ["example.com", "a.b.c.d.e.f.example.org", "x"] {
        let _ = dns::answer(&reply, ID, name);
        for kind in [1u16, 28, 5] {
            let _ = dns::addresses(&reply, ID, name, kind);
        }
    }
    let _ = dns::pointer(&reply, ID, "4.3.2.1.in-addr.arpa");
    // And as it came: an id not ours is refused, never a panic.
    let _ = dns::answer(data, ID, "example.com");
}

fn dhcp_reply(data: &[u8]) {
    let mut reply = data.to_vec();
    if reply.len() >= 34 {
        reply[4..8].copy_from_slice(&XID.to_be_bytes());
        reply[28..34].copy_from_slice(&MAC);
    }
    let _ = dhcp::parse(&reply, MAC, XID);
    let _ = dhcp::parse(data, MAC, XID);
}

fn ntp_reply(data: &[u8]) {
    for sent in [0u64, 1_700_000_000_000_000_000, u64::MAX] {
        if let Some(answer) = ntp::answer(data, sent) {
            let _ = answer.offset(sent, sent.wrapping_add(5_000_000));
            let _ = answer.offset(sent, 0);
        }
    }
}

fn hosts_file(data: &[u8]) {
    let Ok(text) = core::str::from_utf8(data) else { return };
    let _ = hosts::lookup(text, "localhost");
    let _ = hosts::lookup(text, "example");
    for (address, names) in hosts::entries(text).take(256) {
        let _ = (address, names.count());
    }
    let _ = hosts::name_of(text, Ip::parse("127.0.0.1").unwrap());
}

fuzz::fuzz_target!(|data: &[u8]| {
    let Some((&which, rest)) = data.split_first() else { return 0 };
    match which % 4 {
        0 => dns_reply(rest),
        1 => dhcp_reply(rest),
        2 => ntp_reply(rest),
        _ => hosts_file(rest),
    }
});
