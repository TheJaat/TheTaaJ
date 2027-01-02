//! DHCP's messages, and the client's state machine by a fake clock
//! (dhcp-renew-1): every move in RFC 2131's figure 5, its waits, and
//! leases of odd lengths.

use super::*;
use alloc::vec::Vec;

const MAC: [u8; 6] = [0x52, 0x54, 0, 0x12, 0x34, 0x56];
const SERVER: Ipv4 = Ipv4([10, 0, 2, 2]);
const OURS: Ipv4 = Ipv4([10, 0, 2, 15]);
const OTHER: Ipv4 = Ipv4([10, 0, 2, 16]);
const SECOND: u64 = 1000;

/// A server's reply, as QEMU's sends it: to exchange `xid`, giving
/// `address`.
fn reply_giving(kind: u8, xid: u32, address: Ipv4, options: &[(u8, &[u8])]) -> Vec<u8> {
    let mut data = alloc::vec![0u8; FIXED + 4];
    data[0] = BOOTREPLY;
    data[1] = ETHERNET;
    data[2] = 6;
    data[4..8].copy_from_slice(&xid.to_be_bytes());
    data[16..20].copy_from_slice(&address.0);
    data[28..34].copy_from_slice(&MAC);
    data[FIXED..].copy_from_slice(&COOKIE);
    data.extend([MESSAGE_TYPE, 1, kind]);
    for (code, value) in options {
        data.push(*code);
        data.push(value.len() as u8);
        data.extend_from_slice(value);
    }
    data.push(END);
    data
}

fn reply(kind: u8, xid: u32, options: &[(u8, &[u8])]) -> Vec<u8> {
    reply_giving(kind, xid, OURS, options)
}

#[test]
fn the_questions_are_bootp_with_the_options() {
    let mut out = [0u8; MESSAGE_MAX];
    let n = discover(&mut out, MAC, 0x1234_5678);
    assert_eq!(n, 300);
    assert_eq!(&out[..4], &[BOOTREQUEST, ETHERNET, 6, 0]);
    assert_eq!(&out[4..8], &[0x12, 0x34, 0x56, 0x78]);
    assert_eq!(&out[10..12], &[0x80, 0], "answers to everyone");
    assert_eq!(&out[12..16], &[0; 4], "no address yet");
    assert_eq!(&out[28..34], &MAC);
    assert_eq!(&out[FIXED..FIXED + 7], &[99, 130, 83, 99, MESSAGE_TYPE, 1, DISCOVER]);
    assert_eq!(&out[FIXED + 7..FIXED + 9], &[PARAMETERS, ASKED.len() as u8]);
    assert!(ASKED.contains(&RENEWAL_TIME) && ASKED.contains(&REBINDING_TIME), "T1 and T2 asked for");
    let n = request(&mut out, MAC, 7, OURS, SERVER);
    let options = &out[FIXED + 4..n];
    assert_eq!(&options[..3], &[MESSAGE_TYPE, 1, REQUEST]);
    assert_eq!(&options[3..9], &[REQUESTED_ADDRESS, 4, 10, 0, 2, 15]);
    assert_eq!(&options[9..15], &[SERVER_ID, 4, 10, 0, 2, 2]);
}

/// The options of a message written here, as (code, value) pairs.
fn options_of(message: &[u8]) -> Vec<(u8, Vec<u8>)> {
    let mut found = Vec::new();
    let mut at = FIXED + 4;
    while at < message.len() && message[at] != END {
        if message[at] == PAD {
            at += 1;
            continue;
        }
        let length = usize::from(message[at + 1]);
        found.push((message[at], message[at + 2..at + 2 + length].to_vec()));
        at += 2 + length;
    }
    found
}

fn has(message: &[u8], code: u8) -> bool {
    options_of(message).iter().any(|(c, _)| *c == code)
}

#[test]
fn a_renewal_is_from_the_address_and_a_reboot_names_it() {
    let mut out = [0u8; MESSAGE_MAX];
    // RENEWING and REBINDING (RFC 2131 4.3.2, table 5): ciaddr is the
    // address, options 50 and 54 must not be there; answered to the
    // address, so no broadcast flag.
    let n = renew(&mut out, MAC, 9, OURS);
    assert_eq!(&out[12..16], &OURS.0, "ciaddr");
    assert_eq!(&out[10..12], &[0, 0], "no broadcast flag");
    assert_eq!(options_of(&out[..n])[0], (MESSAGE_TYPE, alloc::vec![REQUEST]));
    assert!(!has(&out[..n], REQUESTED_ADDRESS) && !has(&out[..n], SERVER_ID));
    // INIT-REBOOT: ciaddr 0, the address in option 50, no server.
    let n = reboot(&mut out, MAC, 9, OURS);
    assert_eq!(&out[12..16], &[0; 4]);
    assert_eq!(&out[10..12], &[0x80, 0]);
    assert!(options_of(&out[..n]).contains(&(REQUESTED_ADDRESS, OURS.0.to_vec())));
    assert!(!has(&out[..n], SERVER_ID));
}

#[test]
fn an_offer_and_an_ack_are_read() {
    let offer = reply(OFFER, 9, &[(SERVER_ID, &[10, 0, 2, 2])]);
    assert_eq!(parse(&offer, MAC, 9), Some(Reply::Offer { address: OURS, server: SERVER }));
    assert_eq!(parse(&offer, MAC, 10), None, "another exchange's");
    assert_eq!(parse(&offer, [0; 6], 9), None, "another card's");
    let ack = reply(ACK, 9, &[(SUBNET_MASK, &[255, 255, 255, 0]), (ROUTER, &[10, 0, 2, 2]), (DNS, &[10, 0, 2, 3]), (LEASE_TIME, &[0, 1, 0x51, 0x80]), (SERVER_ID, &[10, 0, 2, 2])]);
    assert_eq!(
        parse(&ack, MAC, 9),
        Some(Reply::Ack(Lease { address: OURS, prefix: 24, router: Some(SERVER), dns: Some(Ipv4([10, 0, 2, 3])), ntp: None, server: SERVER, seconds: 86400, renew: None, rebind: None }))
    );
    assert_eq!(parse(&reply(NAK, 9, &[]), MAC, 9), Some(Reply::Nak));
    // A server named 0.0.0.0 or everyone: RENEWING could not reach it.
    for named in [[0; 4], [255; 4]] {
        assert_eq!(parse(&reply(OFFER, 9, &[(SERVER_ID, &named)]), MAC, 9), None);
        assert_eq!(parse(&reply(ACK, 9, &[(SERVER_ID, &named)]), MAC, 9), None);
    }
    let bad_mask = reply(ACK, 9, &[(SUBNET_MASK, &[255, 0, 255, 0]), (SERVER_ID, &[10, 0, 2, 2])]);
    assert_eq!(parse(&bad_mask, MAC, 9), None, "a mask that is not one");
    // An option that says it runs past the end: not read.
    let mut cut = ack.clone();
    cut.truncate(FIXED + 4 + 3 + 2);
    assert_eq!(parse(&cut, MAC, 9), None);
}

#[test]
fn t1_t2_and_a_missing_lease_time_are_read() {
    let ack = reply(ACK, 9, &[(SERVER_ID, &[10, 0, 2, 2]), (LEASE_TIME, &[0, 0, 0, 30]), (RENEWAL_TIME, &[0, 0, 0, 10]), (REBINDING_TIME, &[0, 0, 0, 20])]);
    let Some(Reply::Ack(lease)) = parse(&ack, MAC, 9) else { panic!("no ack") };
    assert_eq!((lease.seconds, lease.renew, lease.rebind), (30, Some(10), Some(20)));
    // No lease time: for ever, as dhcpcd takes it. A lease time too short
    // to be a number: as none.
    for options in [&[(SERVER_ID, &[10u8, 0, 2, 2][..])][..], &[(SERVER_ID, &[10, 0, 2, 2][..]), (LEASE_TIME, &[0, 30][..])][..]] {
        let Some(Reply::Ack(lease)) = parse(&reply(ACK, 9, options), MAC, 9) else { panic!("no ack") };
        assert_eq!(lease.seconds, INFINITE);
    }
    // An ACK giving no address, or everyone's, is no lease.
    assert_eq!(parse(&reply_giving(ACK, 9, Ipv4::NONE, &[(SERVER_ID, &[10, 0, 2, 2])]), MAC, 9), None);
    assert_eq!(parse(&reply_giving(ACK, 9, Ipv4::BROADCAST, &[(SERVER_ID, &[10, 0, 2, 2])]), MAC, 9), None);
    // And an ACK without a server's name neither (RFC 2131: it must say).
    assert_eq!(parse(&reply(ACK, 9, &[(LEASE_TIME, &[0, 0, 0, 30])]), MAC, 9), None);
}

fn lease(seconds: u32) -> Lease {
    Lease { address: OURS, prefix: 24, router: Some(SERVER), dns: None, ntp: None, server: SERVER, seconds, renew: None, rebind: None }
}

#[test]
fn t1_and_t2_default_to_a_half_and_seven_eighths() {
    let times = Times::of(&lease(3600), 5 * SECOND);
    assert_eq!(times, Times { renew: 1805 * SECOND, rebind: 3155 * SECOND, expiry: 3605 * SECOND });
    // As the server says, when in order.
    let given = Lease { renew: Some(100), rebind: Some(200), ..lease(3600) };
    assert_eq!(Times::of(&given, 0), Times { renew: 100 * SECOND, rebind: 200 * SECOND, expiry: 3600 * SECOND });
    // Out of order: T1 after T2 - T1's default, as T2 is good.
    let given = Lease { renew: Some(300), rebind: Some(200), ..lease(3600) };
    assert_eq!(Times::of(&given, 0).renew, 200 * SECOND, "never after T2");
    let given = Lease { renew: Some(300), rebind: Some(400), ..lease(360) };
    assert_eq!(Times::of(&given, 0), Times { renew: 300 * SECOND, rebind: 315 * SECOND, expiry: 360 * SECOND }, "T2 past the end: its default, and T1 kept before it (as dhcpcd)");
    let given = Lease { renew: Some(330), rebind: Some(400), ..lease(360) };
    assert_eq!(Times::of(&given, 0).renew, 180 * SECOND, "T1 past the default T2: its default too");
    let given = Lease { renew: Some(3600), rebind: None, ..lease(3600) };
    assert_eq!(Times::of(&given, 0).renew, 1800 * SECOND, "T1 at the end: the default");
    // A T1 or T2 of 0 (or under 10 s): not taken - else each ACK would
    // be followed by a REQUEST at once, a flood at the server's pace.
    for (renew, rebind) in [(None, Some(0)), (Some(0), None), (Some(9), Some(9)), (Some(0), Some(0))] {
        let given = Lease { renew, rebind, ..lease(3600) };
        assert_eq!(Times::of(&given, 0), Times { renew: 1800 * SECOND, rebind: 3150 * SECOND, expiry: 3600 * SECOND }, "{renew:?} {rebind:?}");
    }
    let given = Lease { renew: Some(10), rebind: Some(10), ..lease(3600) };
    assert_eq!(Times::of(&given, 0), Times { renew: 1800 * SECOND, rebind: 10 * SECOND, expiry: 3600 * SECOND }.with_renew(10 * SECOND), "T1 never after T2");
    // And a server saying 0 gets no REQUEST before 10 s after its ACK.
    let mut client = Client::bound(MAC, 1, Lease { renew: Some(0), rebind: Some(0), ..lease(20) }, 0);
    assert_eq!(poll(&mut client, 9_999), (None, None));
    assert!(poll(&mut client, 10 * SECOND).1.is_some());
}

#[test]
fn leases_of_nothing_and_of_a_lifetime() {
    // 0 and 1 s: LEASE_MIN.
    for seconds in [0, 1, LEASE_MIN - 1] {
        assert_eq!(Times::of(&lease(seconds), 0), Times { renew: 10 * SECOND, rebind: 17_500, expiry: 20 * SECOND });
    }
    // The longest that is not for ever: no overflow, in milliseconds.
    let times = Times::of(&lease(INFINITE - 1), 0);
    assert_eq!(times.expiry, u64::from(INFINITE - 1) * 1000);
    assert_eq!(times.renew, times.expiry / 2);
    // For ever: never renewed.
    assert_eq!(Times::of(&lease(INFINITE), 7), Times { renew: u64::MAX, rebind: u64::MAX, expiry: u64::MAX });
    let mut client = Client::bound(MAC, 1, lease(INFINITE), 0);
    let mut out = [0u8; MESSAGE_MAX];
    assert_eq!(client.deadline(), u64::MAX);
    assert_eq!(client.poll(u64::MAX - 1, &mut out), Poll::default());
    assert_eq!(client.state(), State::Bound);
    // A clock near its end saturates, never wraps.
    assert_eq!(Times::of(&lease(3600), u64::MAX - 5).expiry, u64::MAX);
}

/// A server on a fake wire: what the client sent, and the xid of it.
#[derive(Debug, PartialEq)]
struct Sent {
    to: Ipv4,
    message: Vec<u8>,
}

impl Sent {
    fn xid(&self) -> u32 {
        u32::from_be_bytes([self.message[4], self.message[5], self.message[6], self.message[7]])
    }
    fn kind(&self) -> u8 {
        options_of(&self.message).iter().find(|(code, _)| *code == MESSAGE_TYPE).map(|(_, v)| v[0]).unwrap_or(0)
    }
    fn ciaddr(&self) -> Ipv4 {
        Ipv4([self.message[12], self.message[13], self.message[14], self.message[15]])
    }
}

fn poll(client: &mut Client, now: u64) -> (Option<Event>, Option<Sent>) {
    let mut out = [0u8; MESSAGE_MAX];
    let poll = client.poll(now, &mut out);
    (poll.event, poll.send.map(|send| Sent { to: send.to, message: out[..send.length].to_vec() }))
}

fn ack(xid: u32, address: Ipv4, seconds: u32) -> Vec<u8> {
    reply_giving(ACK, xid, address, &[(SERVER_ID, &SERVER.0), (SUBNET_MASK, &[255, 255, 255, 0]), (ROUTER, &SERVER.0), (LEASE_TIME, &seconds.to_be_bytes())])
}

/// A client taken through DISCOVER, OFFER, REQUEST and ACK at `now`:
/// a lease of `seconds`.
fn bound_at(now: u64, seconds: u32) -> Client {
    let mut client = Client::new(MAC, 0x1234_5678_9abc);
    assert_eq!(client.state(), State::Init);
    assert_eq!(client.deadline(), 0, "at once");
    let (event, sent) = poll(&mut client, now);
    let sent = sent.expect("a DISCOVER");
    assert_eq!((event, sent.to, sent.kind(), client.state()), (None, Ipv4::BROADCAST, DISCOVER, State::Selecting));
    let offer = reply(OFFER, sent.xid(), &[(SERVER_ID, &SERVER.0)]);
    assert_eq!(client.received(&offer, now), None);
    assert_eq!(client.state(), State::Requesting);
    let (_, request) = poll(&mut client, now);
    let request = request.expect("a REQUEST");
    assert_eq!((request.to, request.kind(), request.xid()), (Ipv4::BROADCAST, REQUEST, sent.xid()), "the same exchange");
    assert!(options_of(&request.message).contains(&(SERVER_ID, SERVER.0.to_vec())));
    let event = client.received(&ack(request.xid(), OURS, seconds), now);
    let Some(Event::Bound { lease, before: None }) = event else { panic!("{event:?}") };
    assert_eq!((lease.address, lease.seconds, client.state()), (OURS, seconds, State::Bound));
    client
}

#[test]
fn a_lease_is_renewed_at_t1_from_its_server_alone() {
    let mut client = bound_at(100 * SECOND, 30);
    assert_eq!(client.times(), Times { renew: 115 * SECOND, rebind: 126_250, expiry: 130 * SECOND });
    assert_eq!(client.deadline(), 115 * SECOND);
    assert_eq!(poll(&mut client, 114_999), (None, None), "nothing before T1");
    let (event, sent) = poll(&mut client, 115 * SECOND);
    let sent = sent.expect("a REQUEST at T1");
    assert_eq!(event, None);
    assert_eq!((sent.to, sent.kind(), sent.ciaddr(), client.state()), (SERVER, REQUEST, OURS, State::Renewing), "to the server alone, from the address");
    // Its answer: the same lease, counted from when it was asked for.
    let event = client.received(&ack(sent.xid(), OURS, 30), 115_300);
    assert!(matches!(event, Some(Event::Bound { lease, before: Some(before) }) if lease == before), "{event:?}");
    assert_eq!(client.state(), State::Bound);
    assert_eq!(client.times().expiry, 145 * SECOND, "from the REQUEST's time");
    // And again, and again: each at its T1.
    for round in 0..3u64 {
        let t1 = 130 * SECOND + round * 15 * SECOND;
        assert_eq!(client.deadline(), t1);
        let (_, sent) = poll(&mut client, t1);
        let sent = sent.expect("renewed");
        assert_eq!(sent.to, SERVER);
        assert!(matches!(client.received(&ack(sent.xid(), OURS, 30), t1), Some(Event::Bound { .. })));
    }
}

#[test]
fn renewing_waits_half_of_what_is_left_and_at_least_a_minute() {
    let mut client = Client::bound(MAC, 5, lease(3600), 0);
    // T1 1800 s, T2 3150 s, the end 3600 s: each REQUEST at half of what
    // is left until the next of them, a minute at least, never past it.
    let mut now = 1800 * SECOND;
    let (mut renewing, mut rebinding) = (Vec::new(), Vec::new());
    let lost = loop {
        let (event, sent) = poll(&mut client, now);
        if let Some(event) = event {
            break event;
        }
        let sent = sent.expect("each deadline sends");
        assert_eq!((sent.ciaddr(), sent.kind()), (OURS, REQUEST));
        match client.state() {
            State::Renewing => {
                assert_eq!(sent.to, SERVER, "RENEWING: to its server");
                renewing.push(now / SECOND);
            }
            _ => {
                assert_eq!(sent.to, Ipv4::BROADCAST, "REBINDING: to everyone");
                rebinding.push(now / SECOND);
            }
        }
        now = client.deadline();
    };
    assert_eq!(renewing, [1800, 2475, 2812, 2981, 3065, 3125], "half of 1350 s, 675, 337.5, 168.75; a minute; then T2");
    assert_eq!(rebinding, [3150, 3375, 3487, 3547], "half of 450 s, 225; a minute; then the end");
    assert_eq!(now, 3600 * SECOND);
    assert_eq!(lost, Event::Lost { lease: lease(3600), why: Why::Expired });
}

#[test]
fn a_silent_server_means_rebinding_at_t2_then_the_address_gone() {
    let mut client = bound_at(0, 30);
    let (_, renewing) = poll(&mut client, 15 * SECOND);
    let renewing = renewing.expect("renewing");
    assert_eq!(renewing.to, SERVER);
    // RFC 2131's minute is longer than what is left: the next is T2.
    assert_eq!(client.deadline(), 26_250);
    let (_, rebinding) = poll(&mut client, 26_250);
    let rebinding = rebinding.expect("rebinding");
    assert_eq!((rebinding.to, rebinding.ciaddr(), client.state()), (Ipv4::BROADCAST, OURS, State::Rebinding));
    assert_ne!(rebinding.xid(), renewing.xid(), "a new exchange");
    assert_eq!(client.deadline(), 30 * SECOND);
    let (event, sent) = poll(&mut client, 30 * SECOND);
    assert_eq!(event, Some(Event::Lost { lease: client_lease(OURS, 30), why: Why::Expired }));
    // At once, DISCOVER: as a machine that never had one.
    let sent = sent.expect("discovery at once");
    assert_eq!((sent.kind(), sent.to, sent.ciaddr(), client.state()), (DISCOVER, Ipv4::BROADCAST, Ipv4::NONE, State::Selecting));
    assert_eq!(client.lease(), None);
}

fn client_lease(address: Ipv4, seconds: u32) -> Lease {
    Lease { address, prefix: 24, router: Some(SERVER), dns: None, ntp: None, server: SERVER, seconds, renew: None, rebind: None }
}

#[test]
fn an_answer_to_an_exchange_that_is_over_is_passed_over() {
    let mut client = bound_at(0, 30);
    let (_, renewing) = poll(&mut client, 15 * SECOND);
    let old = renewing.unwrap().xid();
    let (_, rebinding) = poll(&mut client, 26_250);
    assert_ne!(rebinding.unwrap().xid(), old, "REBINDING is a new exchange");
    assert_eq!(client.received(&ack(old, OURS, 30), 27 * SECOND), None, "RENEWING's answer, late");
    assert_eq!(client.state(), State::Rebinding);
    // And any answer in BOUND, or an OFFER once bound.
    let mut client = bound_at(0, 30);
    let xid = client.xid;
    assert_eq!(client.received(&ack(xid, OTHER, 30), SECOND), None);
    assert_eq!(client.received(&reply(OFFER, xid, &[(SERVER_ID, &SERVER.0)]), SECOND), None);
    assert_eq!(client.received(&reply(NAK, xid, &[]), SECOND), None, "a NAK to nothing asked");
    assert_eq!((client.state(), client.lease().map(|lease| lease.address)), (State::Bound, Some(OURS)));
}

#[test]
fn a_rebinding_answer_keeps_the_lease() {
    let mut client = bound_at(0, 30);
    let _ = poll(&mut client, 15 * SECOND);
    let (_, rebinding) = poll(&mut client, 27 * SECOND);
    let event = client.received(&ack(rebinding.unwrap().xid(), OURS, 30), 28 * SECOND);
    assert!(matches!(event, Some(Event::Bound { lease, before: Some(_) }) if lease.address == OURS));
    assert_eq!(client.times().expiry, 57 * SECOND, "from the REBINDING's first REQUEST");
}

#[test]
fn a_nak_ends_the_lease_at_once() {
    for when in [15 * SECOND, 27 * SECOND] {
        let mut client = bound_at(0, 30);
        let _ = poll(&mut client, 15 * SECOND);
        let (_, sent) = poll(&mut client, when);
        let xid = sent.map_or(client.xid, |sent| sent.xid());
        let event = client.received(&reply(NAK, xid, &[(SERVER_ID, &SERVER.0)]), when + 1);
        assert_eq!(event, Some(Event::Lost { lease: client_lease(OURS, 30), why: Why::Refused }));
        assert_eq!((client.state(), client.lease()), (State::Init, None));
        assert_eq!(poll(&mut client, when + 1), (None, None), "not at once");
        let (_, sent) = poll(&mut client, when + 1 + SECOND);
        assert_eq!(sent.map(|sent| sent.kind()), Some(DISCOVER), "asking again a second after");
    }
    // A server refusing every REQUEST: DISCOVER 1 s after the first NAK,
    // then 2, 4 ... up to a minute - not round at the server's pace.
    let mut client = Client::new(MAC, 5);
    let mut now = 0;
    let mut waits = Vec::new();
    let mut discover = poll(&mut client, now).1;
    for _ in 0..9 {
        let xid = discover.take().expect("DISCOVER").xid();
        client.received(&reply(OFFER, xid, &[(SERVER_ID, &SERVER.0)]), now);
        let (_, request) = poll(&mut client, now);
        assert_eq!(request.map(|sent| sent.kind()), Some(REQUEST));
        assert_eq!(client.received(&reply(NAK, xid, &[]), now), None);
        let refused = now;
        loop {
            discover = poll(&mut client, now).1;
            if discover.is_some() {
                break;
            }
            now += 500;
        }
        assert_eq!(discover.as_ref().map(|sent| sent.kind()), Some(DISCOVER));
        waits.push(now - refused);
    }
    assert_eq!(waits, [1000, 2000, 4000, 8000, 16000, 32000, 60000, 60000, 60000]);
    // A lease taken starts the count again: the same client, bound, then
    // refused while RENEWING, waits 1 s, not 60.
    let xid = discover.take().expect("DISCOVER").xid();
    client.received(&reply(OFFER, xid, &[(SERVER_ID, &SERVER.0)]), now);
    let (_, request) = poll(&mut client, now);
    assert_eq!(request.map(|sent| sent.kind()), Some(REQUEST));
    assert!(matches!(client.received(&ack(xid, OURS, 30), now), Some(Event::Bound { .. })));
    let (_, renewal) = poll(&mut client, now + 15 * SECOND);
    let refused = now + 15 * SECOND;
    assert!(client.received(&reply(NAK, renewal.expect("RENEWING").xid(), &[]), refused).is_some());
    assert_eq!(poll(&mut client, refused + 999), (None, None));
    assert_eq!(poll(&mut client, refused + SECOND).1.map(|sent| sent.kind()), Some(DISCOVER));
    // In REQUESTING: no lease to lose - discovery again, quietly.
    let mut client = Client::new(MAC, 3);
    let (_, discover) = poll(&mut client, 0);
    let xid = discover.unwrap().xid();
    client.received(&reply(OFFER, xid, &[(SERVER_ID, &SERVER.0)]), 0);
    let _ = poll(&mut client, 0);
    assert_eq!(client.received(&reply(NAK, xid, &[]), SECOND), None);
    assert_eq!(client.state(), State::Init);
}

#[test]
fn a_new_address_on_renewal_says_which_it_replaces() {
    let mut client = bound_at(0, 30);
    let (_, sent) = poll(&mut client, 15 * SECOND);
    let event = client.received(&ack(sent.unwrap().xid(), OTHER, 60), 15 * SECOND);
    let Some(Event::Bound { lease, before: Some(before) }) = event else { panic!("{event:?}") };
    assert_eq!((lease.address, lease.seconds, before.address), (OTHER, 60, OURS));
    assert_eq!(client.lease().map(|lease| lease.address), Some(OTHER));
    // Renewed from the new one from then on.
    let (_, sent) = poll(&mut client, 45 * SECOND);
    assert_eq!(sent.unwrap().ciaddr(), OTHER);
}

#[test]
fn the_link_back_asks_to_keep_the_lease() {
    // ACK: kept, its times from the reboot's REQUEST.
    let mut client = bound_at(0, 3600);
    client.link_up(100 * SECOND);
    assert_eq!(client.state(), State::Rebooting);
    let (_, sent) = poll(&mut client, 100 * SECOND);
    let sent = sent.expect("INIT-REBOOT");
    assert_eq!((sent.to, sent.ciaddr(), sent.kind()), (Ipv4::BROADCAST, Ipv4::NONE, REQUEST));
    assert!(options_of(&sent.message).contains(&(REQUESTED_ADDRESS, OURS.0.to_vec())));
    assert!(!has(&sent.message, SERVER_ID));
    let event = client.received(&ack(sent.xid(), OURS, 3600), 100 * SECOND);
    assert!(matches!(event, Some(Event::Bound { before: Some(_), .. })));
    assert_eq!(client.times().expiry, 3700 * SECOND);
    // NAK: another network - the lease gone, discovery.
    let mut client = bound_at(0, 3600);
    client.link_up(100 * SECOND);
    let (_, sent) = poll(&mut client, 100 * SECOND);
    assert_eq!(client.received(&reply(NAK, sent.unwrap().xid(), &[]), 100 * SECOND), Some(Event::Lost { lease: client_lease(OURS, 3600), why: Why::Refused }));
    // Silence: three REQUESTs, 4 and 8 s apart (give or take one), then
    // the lease kept as it was.
    let mut client = bound_at(0, 3600);
    client.link_up(100 * SECOND);
    let mut now = 100 * SECOND;
    let mut sends = Vec::new();
    let kept = loop {
        let (event, sent) = poll(&mut client, now);
        if let Some(event) = event {
            break event;
        }
        sends.push((now, sent.expect("a REQUEST").xid()));
        now = client.deadline();
    };
    assert_eq!(kept, Event::Kept(client_lease(OURS, 3600)));
    assert_eq!(sends.len() as u32, REQUEST_TRIES);
    assert!(sends.windows(2).all(|pair| pair[0].1 == pair[1].1), "one exchange");
    let gaps: Vec<u64> = sends.windows(2).map(|pair| pair[1].0 - pair[0].0).chain([now - sends[2].0]).collect();
    for (gap, wait) in gaps.iter().zip([4, 8, 16]) {
        assert!((wait * SECOND - SECOND..=wait * SECOND + SECOND).contains(gap), "{gaps:?}");
    }
    assert_eq!((client.state(), client.times().expiry), (State::Bound, 3600 * SECOND), "the old times");
    // A link back after the lease's end: poll drops it and says so.
    let mut client = bound_at(0, 30);
    client.link_up(31 * SECOND);
    assert_eq!(poll(&mut client, 31 * SECOND).0, Some(Event::Lost { lease: client_lease(OURS, 30), why: Why::Expired }));
    // With no lease: discovery again, at once.
    let mut client = Client::new(MAC, 9);
    let _ = poll(&mut client, 0);
    client.link_up(2 * SECOND);
    assert_eq!(client.state(), State::Init);
    assert_eq!(poll(&mut client, 2 * SECOND).1.map(|sent| sent.kind()), Some(DISCOVER));
}

#[test]
fn the_link_back_in_reboot_expires_at_the_end() {
    // A REBOOTING that runs past the lease's end: dropped then.
    let mut client = bound_at(0, 30);
    client.link_up(25 * SECOND);
    let _ = poll(&mut client, 25 * SECOND);
    assert!(client.deadline() <= 30 * SECOND, "its next REQUEST, or the end");
    if client.deadline() < 30 * SECOND {
        let now = client.deadline();
        assert!(poll(&mut client, now).1.is_some(), "asked again");
    }
    assert_eq!(poll(&mut client, 30 * SECOND).0, Some(Event::Lost { lease: client_lease(OURS, 30), why: Why::Expired }));
}

#[test]
fn discovery_asks_again_at_4_8_16_32_then_64_seconds() {
    let mut client = Client::new(MAC, 77);
    let mut now = 0;
    let mut xids = Vec::new();
    let mut times = Vec::new();
    for _ in 0..7 {
        let (_, sent) = poll(&mut client, now);
        let sent = sent.expect("a DISCOVER");
        assert_eq!(sent.kind(), DISCOVER);
        xids.push(sent.xid());
        times.push(now);
        now = client.deadline();
    }
    assert!(xids.windows(2).all(|pair| pair[0] == pair[1]), "one exchange");
    for (gap, wait) in times.windows(2).map(|pair| pair[1] - pair[0]).zip([4u64, 8, 16, 32, 64, 64]) {
        assert!((wait * SECOND - SECOND..=wait * SECOND + SECOND).contains(&gap), "{times:?}");
    }
    // Nothing before its time.
    assert_eq!(poll(&mut client, now - 1), (None, None));
}

#[test]
fn an_offer_never_acknowledged_means_discovery_again() {
    let mut client = Client::new(MAC, 11);
    let (_, discover) = poll(&mut client, 0);
    let first = discover.unwrap().xid();
    client.received(&reply(OFFER, first, &[(SERVER_ID, &SERVER.0)]), 0);
    let mut now = 0;
    for _ in 0..REQUEST_TRIES {
        let (_, sent) = poll(&mut client, now);
        assert_eq!(sent.unwrap().kind(), REQUEST);
        now = client.deadline();
    }
    let (_, sent) = poll(&mut client, now);
    let sent = sent.unwrap();
    assert_eq!((sent.kind(), client.state()), (DISCOVER, State::Selecting));
    assert_ne!(sent.xid(), first, "a new exchange");
    // An offer of no address, or everyone's, is not taken.
    client.received(&reply_giving(OFFER, sent.xid(), Ipv4::NONE, &[(SERVER_ID, &SERVER.0)]), now);
    client.received(&reply_giving(OFFER, sent.xid(), Ipv4::BROADCAST, &[(SERVER_ID, &SERVER.0)]), now);
    assert_eq!(client.state(), State::Selecting);
}

#[test]
fn a_lease_kept_over_a_restart_goes_on_where_it_was() {
    // Taken at 0 for 30 s; the service started again at 20 s: renewing
    // at once; at 27 s: rebinding; at 31 s: gone.
    for (now, state) in [(10 * SECOND, State::Bound), (20 * SECOND, State::Renewing), (27 * SECOND, State::Rebinding)] {
        let mut client = Client::bound(MAC, 1, client_lease(OURS, 30), 0);
        let (event, sent) = poll(&mut client, now);
        assert_eq!((event, client.state()), (None, state));
        assert_eq!(sent.is_some(), state != State::Bound);
    }
    let mut client = Client::bound(MAC, 1, client_lease(OURS, 30), 0);
    assert!(matches!(poll(&mut client, 31 * SECOND).0, Some(Event::Lost { why: Why::Expired, .. })));
    assert_eq!(client.start(), 0);
}

#[test]
fn different_seeds_give_different_xids() {
    let xid = |seed| {
        let mut client = Client::new(MAC, seed);
        poll(&mut client, 0).1.unwrap().xid()
    };
    assert_ne!(xid(1), xid(2));
    assert_ne!(xid(0), 0);
}

#[test]
fn a_lease_kept_in_the_hold_comes_back_as_it_was() {
    let full = Lease { dns: Some(Ipv4([10, 0, 2, 3])), ntp: Some(Ipv4([10, 0, 2, 4])), renew: Some(10), rebind: Some(20), ..lease(30) };
    let bare = Lease { router: None, seconds: INFINITE, ..lease(30) };
    for (lease, start) in [(full, 123_456_789u64), (bare, 0), (lease(0), u64::MAX)] {
        let bytes = keep(MAC, &lease, start);
        assert_eq!(kept(&bytes), Some((MAC, lease, start)));
        // Another length or version, or bits no version has: nothing.
        assert_eq!(kept(&bytes[..KEPT - 1]), None);
        let mut other = bytes;
        other[0] = 2;
        assert_eq!(kept(&other), None);
        let mut other = bytes;
        other[16] |= 0x80;
        assert_eq!(kept(&other), None);
        let mut other = bytes;
        other[15] = 33;
        assert_eq!(kept(&other), None, "a prefix past 32");
        let mut other = bytes;
        other[7..11].fill(0);
        assert_eq!(kept(&other), None, "no address");
    }
}

impl Times {
    fn with_renew(self, renew: u64) -> Times {
        Times { renew, ..self }
    }
}
