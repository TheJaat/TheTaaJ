//! The network service's answers from servers (net/src/dns.rs, dhcp.rs,
//! ntp.rs): whoever answers on the network - a DHCP server, a resolver,
//! a time server - or anyone who can put a UDP packet on the wire first.
//! `net_wire` follows frames down to UDP; this target gives each reader
//! its payload. The first byte picks the reader; the reply's id, the
//! DHCP transaction and the client's hardware address are written into
//! it, so the fuzzer gets past the "not ours" checks into the parsing.
#![no_main]
use net::{Ip, Ipv4};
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
    dhcp_client(&reply);
}

/// The client's state machine (dhcp-renew-1) handed the reply in each
/// state that takes one - its xid written in, so it is read - then its
/// clock run: whatever a server says, no panic, and a deadline.
fn dhcp_client(reply: &[u8]) {
    let lease = dhcp::Lease {
        address: Ipv4([10, 0, 2, 15]),
        prefix: 24,
        router: None,
        dns: None,
        ntp: None,
        server: Ipv4([10, 0, 2, 2]),
        seconds: 30,
        renew: None,
        rebind: None,
    };
    let mut out = [0u8; dhcp::MESSAGE_MAX];
    let mut selecting = dhcp::Client::new(MAC, 1);
    let _ = selecting.poll(0, &mut out);
    // REQUESTING: a well-formed OFFER first.
    let mut requesting = selecting.clone();
    let mut offer = [0u8; 250];
    offer[0] = 2;
    offer[4..8].copy_from_slice(&requesting.xid().to_be_bytes());
    offer[16..20].copy_from_slice(&[10, 0, 2, 15]);
    offer[28..34].copy_from_slice(&MAC);
    offer[236..240].copy_from_slice(&[99, 130, 83, 99]);
    offer[240..250].copy_from_slice(&[53, 1, 2, 54, 4, 10, 0, 2, 2, 255]);
    let _ = requesting.received(&offer, 0);
    let _ = requesting.poll(0, &mut out);
    let mut renewing = dhcp::Client::bound(MAC, 2, lease, 0);
    let _ = renewing.poll(15_000, &mut out);
    let mut rebinding = dhcp::Client::bound(MAC, 3, lease, 0);
    let _ = rebinding.poll(27_000, &mut out);
    let mut rebooting = dhcp::Client::bound(MAC, 4, lease, 0);
    rebooting.link_up(1_000);
    let _ = rebooting.poll(1_000, &mut out);
    for (mut client, now) in [(selecting, 100), (requesting, 100), (renewing, 15_100), (rebinding, 27_100), (rebooting, 1_100)] {
        let mut mine = reply.to_vec();
        if mine.len() >= 8 {
            mine[4..8].copy_from_slice(&client.xid().to_be_bytes());
        }
        let _ = client.received(&mine, now);
        let _ = client.poll(now, &mut out);
        let deadline = client.deadline();
        if deadline != u64::MAX {
            let _ = client.poll(deadline, &mut out);
        }
    }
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
