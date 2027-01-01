//! The firewall on the host (K305): TCP's states, odd ones too, the
//! timeouts on a made-up clock, the table's limits and a SYN flood, UDP,
//! echo, group answers and ICMP errors, the rules against a plain
//! reference (fuzzed), and the words and bytes read back (fuzzed).

use super::text::{file, parse_file, parse_line, parse_rule, rule_words, Line};
use super::*;
use std::cell::Cell;

const HERE: Ipv4 = Ipv4([10, 0, 2, 15]);
const THERE: Ipv4 = Ipv4([10, 0, 2, 2]);
const FAR: Ipv4 = Ipv4([192, 0, 2, 7]);

/// A machine whose listeners tests choose.
struct Machine {
    tcp: Vec<(u16, Opened)>,
    udp: Vec<(u16, Opened)>,
    asked: Cell<usize>,
}

impl Machine {
    fn new() -> Machine {
        Machine { tcp: Vec::new(), udp: Vec::new(), asked: Cell::new(0) }
    }
}

impl Host for Machine {
    fn opened(&self, protocol: u8, port: u16) -> Opened {
        self.asked.set(self.asked.get() + 1);
        let list = if protocol == TCP { &self.tcp } else { &self.udp };
        list.iter().find(|(p, _)| *p == port).map_or(Opened::No, |(_, opened)| *opened)
    }

    fn on_link(&self, _on: usize, remote: Ip) -> bool {
        match remote {
            Ip::V4(v4) => v4.same_network(HERE, 24),
            Ip::V6(v6) => v6.is_link_local(),
        }
    }
}

fn config(rules: Vec<Rule>) -> RuleSet {
    RuleSet::new(Config { policy: Policy { listeners: Listeners::Admin, log: true }, rules })
}

fn no_rules() -> RuleSet {
    config(Vec::new())
}

/// A TCP segment between HERE:local and `remote`:remote_port.
#[allow(clippy::too_many_arguments)]
fn tcp(direction: Direction, remote: Ipv4, local_port: u16, remote_port: u16, flags: u8, sequence: u32, acknowledgment: u32, length: u32) -> Packet {
    let length = length + u32::from(flags & SYN != 0) + u32::from(flags & FIN != 0);
    Packet {
        direction,
        on: 0,
        protocol: TCP,
        local: Ip::V4(HERE),
        remote: Ip::V4(remote),
        local_port,
        remote_port,
        kind: Kind::Tcp(Tcp { flags, sequence, acknowledgment, window: 8192, scale: None, length }),
        group: false,
        hop255: false,
    }
}

fn udp(direction: Direction, remote: Ip, local_port: u16, remote_port: u16) -> Packet {
    let local = if matches!(remote, Ip::V4(_)) { Ip::V4(HERE) } else { Ip::V6(Ipv6::parse("fe80::1").unwrap()) };
    Packet { direction, on: 0, protocol: UDP, local, remote, local_port, remote_port, kind: Kind::Udp, group: false, hop255: true }
}

fn echo(direction: Direction, request: bool, identifier: u16) -> Packet {
    Packet {
        direction,
        on: 0,
        protocol: ICMP,
        local: Ip::V4(HERE),
        remote: Ip::V4(THERE),
        local_port: identifier,
        remote_port: 0,
        kind: if request { Kind::EchoRequest } else { Kind::EchoReply },
        group: false,
        hop255: false,
    }
}

fn state_of(firewall: &Firewall, now: u64) -> Vec<String> {
    firewall.flows(0, FLOWS_MAX, now).0.iter().map(|flow| String::from(flow.state_name())).collect()
}

use Direction::{In, Out};

#[test]
fn a_connection_out_and_its_answers() {
    let (firewall, rules, machine) = (Firewall::new(), no_rules(), Machine::new());
    let judge = |p: Packet| firewall.judge(&rules, &machine, &p, 1000);
    assert_eq!(judge(tcp(Out, THERE, 40000, 80, SYN, 100, 0, 0)), Verdict::Pass);
    assert_eq!(state_of(&firewall, 1000), ["syn-sent"]);
    assert_eq!(judge(tcp(In, THERE, 40000, 80, SYN | ACK, 900, 101, 0)), Verdict::Pass);
    assert_eq!(state_of(&firewall, 1000), ["syn-received"]);
    assert_eq!(judge(tcp(Out, THERE, 40000, 80, ACK, 101, 901, 0)), Verdict::Pass);
    assert_eq!(state_of(&firewall, 1000), ["established"]);
    assert_eq!(judge(tcp(In, THERE, 40000, 80, ACK, 901, 111, 500)), Verdict::Pass);
    // Closing: our FIN, its ACK, its FIN, our ACK.
    assert_eq!(judge(tcp(Out, THERE, 40000, 80, FIN | ACK, 101, 1401, 0)), Verdict::Pass);
    assert_eq!(state_of(&firewall, 1000), ["fin-wait"]);
    assert_eq!(judge(tcp(In, THERE, 40000, 80, ACK, 1401, 102, 0)), Verdict::Pass);
    assert_eq!(state_of(&firewall, 1000), ["close-wait"]);
    assert_eq!(judge(tcp(In, THERE, 40000, 80, FIN | ACK, 1401, 102, 0)), Verdict::Pass);
    assert_eq!(state_of(&firewall, 1000), ["last-ack"]);
    assert_eq!(judge(tcp(Out, THERE, 40000, 80, ACK, 102, 1402, 0)), Verdict::Pass);
    assert_eq!(state_of(&firewall, 1000), ["time-wait"]);
    assert_eq!(firewall.counts().new_out, 1);
}

#[test]
fn nothing_comes_in_uninvited() {
    let (firewall, rules, machine) = (Firewall::new(), no_rules(), Machine::new());
    // A SYN to a port nobody opened: the policy.
    assert_eq!(firewall.judge(&rules, &machine, &tcp(In, THERE, 22, 5555, SYN, 1, 0, 0), 0), Verdict::Drop(Cause::Policy));
    // Not a SYN, no flow: invalid, whatever its flags.
    for flags in [ACK, SYN | ACK, FIN, RST, RST | ACK, 0, FIN | ACK, SYN | FIN] {
        assert_eq!(firewall.judge(&rules, &machine, &tcp(In, THERE, 22, 5555, flags, 1, 0, 0), 0), Verdict::Drop(Cause::Invalid), "flags {flags:#x}");
    }
    // A datagram: the policy; an echo reply nobody asked for: invalid.
    assert_eq!(firewall.judge(&rules, &machine, &udp(In, Ip::V4(THERE), 53, 53), 0), Verdict::Drop(Cause::Policy));
    assert_eq!(firewall.judge(&rules, &machine, &echo(In, false, 7), 0), Verdict::Drop(Cause::Invalid));
    assert_eq!(firewall.counts().flows, 0, "nothing dropped made a flow");
    let log = firewall.take_log();
    assert_eq!(log.len(), 2, "the policy's drops are logged, invalid ones not: {log:?}");
    assert_eq!(log[0], "dropped in tcp 10.0.2.2:5555 > 10.0.2.15:22 on 0 (policy)");
}

#[test]
fn listeners_by_who_made_them() {
    let firewall = Firewall::new();
    let mut machine = Machine::new();
    machine.tcp = vec![(22, Opened::Admin), (2222, Opened::Net)];
    machine.udp = vec![(7, Opened::Admin), (9000, Opened::Net)];
    for (listeners, admin, net) in [(Listeners::Admin, true, false), (Listeners::All, true, true), (Listeners::Closed, false, false)] {
        let rules = RuleSet::new(Config { policy: Policy { listeners, log: false }, rules: Vec::new() });
        let pass = |p: Packet| firewall.judge(&rules, &machine, &p, 0) == Verdict::Pass;
        firewall.forget();
        assert_eq!(pass(tcp(In, THERE, 22, 4000, SYN, 1, 0, 0)), admin, "{listeners:?}");
        assert_eq!(pass(tcp(In, THERE, 2222, 4000, SYN, 1, 0, 0)), net, "{listeners:?}");
        assert_eq!(pass(udp(In, Ip::V4(THERE), 7, 4000)), admin, "{listeners:?}");
        assert_eq!(pass(udp(In, Ip::V4(THERE), 9000, 4000)), net, "{listeners:?}");
        // Nobody on the port: never.
        assert!(!pass(tcp(In, THERE, 23, 4000, SYN, 1, 0, 0)));
    }
    // Never for what came to everyone.
    let rules = RuleSet::new(Config { policy: Policy { listeners: Listeners::All, log: false }, rules: Vec::new() });
    let mut broadcast = udp(In, Ip::V4(THERE), 7, 4000);
    broadcast.group = true;
    assert_eq!(firewall.judge(&rules, &machine, &broadcast, 0), Verdict::Drop(Cause::Policy));
}

#[test]
fn simultaneous_open() {
    let (firewall, rules, machine) = (Firewall::new(), no_rules(), Machine::new());
    let judge = |p: Packet| firewall.judge(&rules, &machine, &p, 0);
    assert_eq!(judge(tcp(Out, THERE, 5000, 6000, SYN, 100, 0, 0)), Verdict::Pass);
    // Its own SYN, crossing ours.
    assert_eq!(judge(tcp(In, THERE, 5000, 6000, SYN, 700, 0, 0)), Verdict::Pass);
    assert_eq!(state_of(&firewall, 0), ["syn-sent2"]);
    assert_eq!(judge(tcp(Out, THERE, 5000, 6000, SYN | ACK, 100, 701, 0)), Verdict::Pass);
    assert_eq!(judge(tcp(In, THERE, 5000, 6000, SYN | ACK, 700, 101, 0)), Verdict::Pass);
    // Each SYN acknowledged by the other's SYN+ACK: over, as RFC 793's
    // SYN-RECEIVED ends on an acceptable ACK (the fourth code review).
    assert_eq!(state_of(&firewall, 0), ["established"]);
    assert_eq!(judge(tcp(In, THERE, 5000, 6000, ACK, 701, 101, 0)), Verdict::Pass);
    assert_eq!(state_of(&firewall, 0), ["established"]);
}

#[test]
fn retransmitted_syns_keep_the_state_and_its_time() {
    let (firewall, rules, mut machine) = (Firewall::new(), no_rules(), Machine::new());
    machine.tcp = vec![(80, Opened::Admin)];
    let judge = |p: Packet, now| firewall.judge(&rules, &machine, &p, now);
    assert_eq!(judge(tcp(In, THERE, 80, 4000, SYN, 1, 0, 0), 0), Verdict::Pass);
    assert_eq!(judge(tcp(Out, THERE, 80, 4000, SYN | ACK, 50, 2, 0), 10), Verdict::Pass);
    // The SYN again (our SYN+ACK lost), and our SYN+ACK again.
    assert_eq!(judge(tcp(In, THERE, 80, 4000, SYN, 1, 0, 0), 20_000), Verdict::Pass);
    assert_eq!(judge(tcp(Out, THERE, 80, 4000, SYN | ACK, 50, 2, 0), 20_010), Verdict::Pass);
    assert_eq!(state_of(&firewall, 20_010), ["syn-received"]);
    // Renewed: alive past the first SYN's 30 s.
    assert_eq!(state_of(&firewall, 45_000), ["syn-received"]);
    assert_eq!(judge(tcp(In, THERE, 80, 4000, ACK, 2, 51, 0), 45_000), Verdict::Pass);
    assert_eq!(state_of(&firewall, 45_000), ["established"]);
    assert_eq!(firewall.counts().new_in, 1, "one flow, not three");
}

/// A connection from here, established, with windows of 8192.
fn established(firewall: &Firewall, rules: &RuleSet, machine: &Machine) {
    for p in [tcp(Out, THERE, 40000, 80, SYN, 100, 0, 0), tcp(In, THERE, 40000, 80, SYN | ACK, 900, 101, 0), tcp(Out, THERE, 40000, 80, ACK, 101, 901, 0)] {
        assert_eq!(firewall.judge(rules, machine, &p, 0), Verdict::Pass);
    }
}

#[test]
fn a_rst_counts_only_in_the_window() {
    let (firewall, rules, machine) = (Firewall::new(), no_rules(), Machine::new());
    established(&firewall, &rules, &machine);
    // The other side is at 901; our window 8192: far outside, dropped,
    // and the flow lives.
    for sequence in [901u32.wrapping_add(100_000), 901u32.wrapping_sub(100_000), 901 ^ 0x8000_0000] {
        assert_eq!(firewall.judge(&rules, &machine, &tcp(In, THERE, 40000, 80, RST, sequence, 0, 0), 0), Verdict::Drop(Cause::Invalid), "{sequence}");
    }
    assert_eq!(state_of(&firewall, 0), ["established"]);
    // Near it: to the stack (a challenge ACK, RFC 5961), the flow as it was.
    assert_eq!(firewall.judge(&rules, &machine, &tcp(In, THERE, 40000, 80, RST, 901 + 4000, 0, 0), 0), Verdict::Pass);
    assert_eq!(state_of(&firewall, 0), ["established"]);
    // The very number: the flow ends.
    assert_eq!(firewall.judge(&rules, &machine, &tcp(In, THERE, 40000, 80, RST, 901, 0, 0), 0), Verdict::Pass);
    assert_eq!(state_of(&firewall, 0), ["closed"]);
    // Closed: 10 s, then gone.
    assert!(state_of(&firewall, 10_001).is_empty());
}

#[test]
fn a_rst_from_here_always_counts() {
    let (firewall, rules, machine) = (Firewall::new(), no_rules(), Machine::new());
    established(&firewall, &rules, &machine);
    assert_eq!(firewall.judge(&rules, &machine, &tcp(Out, THERE, 40000, 80, RST, 0xdead, 0, 0), 0), Verdict::Pass);
    assert_eq!(state_of(&firewall, 0), ["closed"]);
    // A RST from here with no flow: passes, makes none.
    firewall.forget();
    assert_eq!(firewall.judge(&rules, &machine, &tcp(Out, THERE, 1, 2, RST | ACK, 0, 5, 0), 0), Verdict::Pass);
    assert_eq!(firewall.counts().flows, 0);
}

#[test]
fn a_refused_syn_is_believed_only_with_the_right_ack() {
    let (firewall, rules, machine) = (Firewall::new(), no_rules(), Machine::new());
    let judge = |p: Packet| firewall.judge(&rules, &machine, &p, 0);
    assert_eq!(judge(tcp(Out, THERE, 40000, 81, SYN, 100, 0, 0)), Verdict::Pass);
    // A RST without the ACK of our SYN, or the wrong one: forged.
    assert_eq!(judge(tcp(In, THERE, 40000, 81, RST, 0, 0, 0)), Verdict::Drop(Cause::Invalid));
    assert_eq!(judge(tcp(In, THERE, 40000, 81, RST | ACK, 0, 555, 0)), Verdict::Drop(Cause::Invalid));
    assert_eq!(judge(tcp(In, THERE, 40000, 81, RST | ACK, 0, 101, 0)), Verdict::Pass);
    assert_eq!(state_of(&firewall, 0), ["closed"]);
}

#[test]
fn a_new_syn_after_the_end_is_a_new_flow_judged_again() {
    let (firewall, no, mut machine) = (Firewall::new(), no_rules(), Machine::new());
    machine.tcp = vec![(80, Opened::Admin)];
    for p in [tcp(In, THERE, 80, 4000, SYN, 1, 0, 0), tcp(Out, THERE, 80, 4000, SYN | ACK, 50, 2, 0), tcp(In, THERE, 80, 4000, ACK, 2, 51, 0), tcp(In, THERE, 80, 4000, RST, 2, 0, 0)] {
        assert_eq!(firewall.judge(&no, &machine, &p, 0), Verdict::Pass);
    }
    assert_eq!(state_of(&firewall, 0), ["closed"]);
    // Now the port is closed: the same ends' new SYN is not let in.
    let closed = RuleSet::new(Config { policy: Policy { listeners: Listeners::Closed, log: false }, rules: Vec::new() });
    assert_eq!(firewall.judge(&closed, &machine, &tcp(In, THERE, 80, 4000, SYN, 7777, 0, 0), 0), Verdict::Drop(Cause::Policy));
    assert_eq!(state_of(&firewall, 0), ["closed"], "the old flow stays as it was");
    assert_eq!(firewall.judge(&no, &machine, &tcp(In, THERE, 80, 4000, SYN, 7777, 0, 0), 0), Verdict::Pass);
    assert_eq!(state_of(&firewall, 0), ["syn-sent"]);
}

#[test]
fn a_flow_picked_up_from_this_side_only() {
    let (firewall, rules, machine) = (Firewall::new(), no_rules(), Machine::new());
    // Data in on a connection the table does not have: invalid.
    assert_eq!(firewall.judge(&rules, &machine, &tcp(In, THERE, 40000, 80, ACK, 5000, 100, 10), 0), Verdict::Drop(Cause::Invalid));
    // Our stack's ACK: picked up, established; then its data passes.
    assert_eq!(firewall.judge(&rules, &machine, &tcp(Out, THERE, 40000, 80, ACK, 100, 5000, 0), 0), Verdict::Pass);
    assert_eq!(state_of(&firewall, 0), ["established"]);
    assert_eq!(firewall.judge(&rules, &machine, &tcp(In, THERE, 40000, 80, ACK, 5000, 100, 10), 0), Verdict::Pass);
    // And its RST is judged by where our ACK said it is.
    // (No window scale known: the window is taken as up to 2^14 times
    // its field, at most 2^30 - the sixth code review.)
    assert_eq!(firewall.judge(&rules, &machine, &tcp(In, THERE, 40000, 80, RST, 5000 + 0x7000_0000, 0, 0), 0), Verdict::Drop(Cause::Invalid));
    // In the window, not exact: to the stack, the flow as it was.
    assert_eq!(firewall.judge(&rules, &machine, &tcp(In, THERE, 40000, 80, RST, 5010, 0, 0), 0), Verdict::Pass);
    assert_eq!(state_of(&firewall, 0), ["established"]);
}

/// The sixth code review: a flow picked up (no SYN seen, so no window
/// scale known) takes the peer's real RST+ACK, though the window field
/// of this machine's ACK was small (scaled, in truth).
#[test]
fn a_picked_up_flow_takes_the_real_rst_with_windows_scaled() {
    let (firewall, rules, machine) = (Firewall::new(), no_rules(), Machine::new());
    let mut ack = tcp(Out, THERE, 40000, 80, ACK, 100, 5000, 0);
    if let Kind::Tcp(ref mut t) = ack.kind {
        t.window = 502;
    }
    assert_eq!(firewall.judge(&rules, &machine, &ack, 0), Verdict::Pass);
    assert_eq!(firewall.judge(&rules, &machine, &tcp(In, THERE, 40000, 80, ACK, 5000, 100, 1448), 0), Verdict::Pass);
    assert_eq!(firewall.judge(&rules, &machine, &tcp(In, THERE, 40000, 80, RST | ACK, 6448, 100, 0), 0), Verdict::Pass);
    // (Not exact to what this machine acknowledged: the stack judges it,
    // and the flow ends with its connection, `ended`.)
}

#[test]
fn timeouts_on_a_made_up_clock() {
    let (firewall, rules, machine) = (Firewall::new(), no_rules(), Machine::new());
    // An unanswered SYN: 30 s.
    assert_eq!(firewall.judge(&rules, &machine, &tcp(Out, THERE, 1000, 80, SYN, 1, 0, 0), 0), Verdict::Pass);
    assert_eq!(firewall.counts().flows, 1);
    assert_eq!(firewall.flows(0, 10, 29_999).0.len(), 1);
    assert!(firewall.flows(0, 10, 30_000).0.is_empty());
    // A late SYN+ACK finds nothing.
    assert_eq!(firewall.judge(&rules, &machine, &tcp(In, THERE, 1000, 80, SYN | ACK, 5, 2, 0), 30_000), Verdict::Drop(Cause::Invalid));
    // UDP: 30 s unanswered, 2 min once answered, renewed by each.
    assert_eq!(firewall.judge(&rules, &machine, &udp(Out, Ip::V4(THERE), 3000, 53), 100_000), Verdict::Pass);
    assert_eq!(firewall.judge(&rules, &machine, &udp(In, Ip::V4(THERE), 3000, 53), 129_000), Verdict::Pass);
    assert_eq!(firewall.flows(0, 10, 248_999).0.len(), 1);
    assert_eq!(firewall.judge(&rules, &machine, &udp(In, Ip::V4(THERE), 3000, 53), 249_000), Verdict::Drop(Cause::Policy));
    // The sweep lets go of what is over, a stripe a call.
    for _ in 0..STRIPES {
        firewall.sweep(1_000_000);
    }
    assert_eq!(firewall.counts().flows, 0);
    // Established: 5 days.
    established(&firewall, &rules, &machine);
    assert_eq!(firewall.flows(0, 10, 5 * 24 * 3600 * 1000 - 1).0.len(), 1);
}

#[test]
fn udp_answers_and_a_group_s_answers() {
    let (firewall, rules, machine) = (Firewall::new(), no_rules(), Machine::new());
    let judge = |p: Packet| firewall.judge(&rules, &machine, &p, 0);
    assert_eq!(judge(udp(Out, Ip::V4(THERE), 3000, 53)), Verdict::Pass);
    assert_eq!(judge(udp(In, Ip::V4(THERE), 3000, 53)), Verdict::Pass);
    // From another port or address: not the flow's.
    assert_eq!(judge(udp(In, Ip::V4(THERE), 3000, 54)), Verdict::Drop(Cause::Policy));
    assert_eq!(judge(udp(In, Ip::V4(FAR), 3000, 53)), Verdict::Drop(Cause::Policy));
    // DHCP: to everyone from 68 to 67; the server's answer from 67 to
    // 68, from an address not known before - related.
    let mut discover = udp(Out, Ip::V4(Ipv4::BROADCAST), 68, 67);
    discover.local = Ip::V4(Ipv4::NONE);
    discover.group = true;
    assert_eq!(judge(discover), Verdict::Pass);
    assert_eq!(judge(udp(In, Ip::V4(THERE), 68, 67)), Verdict::Pass);
    let mut broadcast_offer = udp(In, Ip::V4(THERE), 68, 67);
    broadcast_offer.group = true;
    broadcast_offer.local = Ip::V4(Ipv4::BROADCAST);
    assert_eq!(judge(broadcast_offer), Verdict::Pass);
    // But not on another interface, not to another port, and not after.
    let mut elsewhere = udp(In, Ip::V4(THERE), 68, 67);
    elsewhere.on = 1;
    assert_eq!(judge(elsewhere), Verdict::Drop(Cause::Policy));
    assert_eq!(judge(udp(In, Ip::V4(THERE), 69, 67)), Verdict::Drop(Cause::Policy));
    assert_eq!(firewall.judge(&rules, &machine, &udp(In, Ip::V4(THERE), 68, 67), 30_001), Verdict::Drop(Cause::Policy));
    // The answers made no flows of their own.
    assert_eq!(firewall.flows(0, 100, 0).0.iter().filter(|flow| flow.group).count(), 1);
}

#[test]
fn mdns_passes_from_the_link_only() {
    let (firewall, rules, machine) = (Firewall::new(), no_rules(), Machine::new());
    let mut question = udp(In, Ip::V4(Ipv4([10, 0, 2, 9])), MDNS_PORT, MDNS_PORT);
    question.local = Ip::V4(Ipv4([224, 0, 0, 251]));
    question.group = true;
    assert_eq!(firewall.judge(&rules, &machine, &question, 0), Verdict::Pass);
    // Unicast to 5353 from the link; from afar, no.
    assert_eq!(firewall.judge(&rules, &machine, &udp(In, Ip::V4(Ipv4([10, 0, 2, 9])), MDNS_PORT, 4444), 0), Verdict::Pass);
    assert_eq!(firewall.judge(&rules, &machine, &udp(In, Ip::V4(FAR), MDNS_PORT, 4444), 0), Verdict::Drop(Cause::Policy));
    let six = udp(In, Ip::V6(Ipv6::parse("fe80::99").unwrap()), MDNS_PORT, MDNS_PORT);
    assert_eq!(firewall.judge(&rules, &machine, &six, 0), Verdict::Pass);
    // A drop rule still wins.
    let mut drop = Rule::new(In, Action::Drop);
    drop.protocol = UDP;
    drop.port = Some((MDNS_PORT, MDNS_PORT));
    assert_eq!(firewall.judge(&config(vec![drop]), &machine, &question, 0), Verdict::Drop(Cause::Rule(0)));
}

#[test]
fn echoes_and_errors() {
    let (firewall, rules, machine) = (Firewall::new(), no_rules(), Machine::new());
    let judge = |p: Packet| firewall.judge(&rules, &machine, &p, 0);
    assert_eq!(judge(echo(Out, true, 9)), Verdict::Pass);
    assert_eq!(judge(echo(In, false, 9)), Verdict::Pass);
    assert_eq!(judge(echo(In, false, 10)), Verdict::Drop(Cause::Invalid));
    // A request in on that flow is not a reply: invalid.
    assert_eq!(judge(echo(In, true, 9)), Verdict::Drop(Cause::Invalid));
    // A ping in, with no rule: the policy; with `in accept icmp`, in,
    // and our reply out is its flow's.
    assert_eq!(judge(echo(In, true, 77)), Verdict::Drop(Cause::Policy));
    let mut ping = Rule::new(In, Action::Accept);
    ping.protocol = ICMP;
    let pings = config(vec![ping]);
    assert_eq!(firewall.judge(&pings, &machine, &echo(In, true, 77), 0), Verdict::Pass);
    assert_eq!(firewall.judge(&pings, &machine, &echo(Out, false, 77), 0), Verdict::Pass);
    // Errors: about a flow, related; about nothing, invalid - even with
    // `in accept icmp` (invalid is dropped before the rules).
    assert_eq!(judge(udp(Out, Ip::V4(THERE), 3000, 53)), Verdict::Pass);
    let error = |source: Ipv4, source_port: u16| Packet {
        direction: In,
        on: 0,
        protocol: ICMP,
        local: Ip::V4(HERE),
        remote: Ip::V4(THERE),
        local_port: 0,
        remote_port: 0,
        kind: Kind::Error(Quoted { protocol: UDP, source: Ip::V4(source), destination: Ip::V4(THERE), source_port, destination_port: 53 }),
        group: false,
        hop255: false,
    };
    assert_eq!(judge(error(HERE, 3000)), Verdict::Pass);
    assert_eq!(judge(error(HERE, 3001)), Verdict::Drop(Cause::Invalid));
    assert_eq!(firewall.judge(&pings, &machine, &error(FAR, 3000), 0), Verdict::Drop(Cause::Invalid));
    // Neighbour Discovery: no flow, passes.
    let mut neighbour = echo(In, true, 0);
    neighbour.protocol = ICMP6;
    neighbour.kind = Kind::Neighbour;
    assert_eq!(judge(neighbour), Verdict::Pass);
}

#[test]
fn rules_decide_before_the_state() {
    let (firewall, machine) = (Firewall::new(), Machine::new());
    let mut drop = Rule::new(In, Action::Drop);
    drop.from = Net::V4(THERE, 32);
    drop.protocol = ICMP;
    let rules = config(vec![drop]);
    // K56's meaning: the answers to our ping are dropped too.
    assert_eq!(firewall.judge(&rules, &machine, &echo(Out, true, 9), 0), Verdict::Pass);
    assert_eq!(firewall.judge(&rules, &machine, &echo(In, false, 9), 0), Verdict::Drop(Cause::Rule(0)));
    assert_eq!(rules.hits(), [1]);
    // Out: blocked, and no flow made.
    let mut block = Rule::new(Out, Action::Drop);
    block.to = Net::V4(Ipv4([192, 0, 2, 0]), 24);
    let rules = config(vec![block]);
    assert_eq!(firewall.judge(&rules, &machine, &tcp(Out, FAR, 40000, 443, SYN, 1, 0, 0), 0), Verdict::Drop(Cause::Rule(0)));
    assert_eq!(firewall.judge(&rules, &machine, &tcp(Out, THERE, 40000, 443, SYN, 1, 0, 0), 0), Verdict::Pass);
    assert_eq!(firewall.counts().flows, 2 - 1 + 1, "the echo's flow and the connection to THERE");
    // Reject: answered, within the machine's limit.
    let mut reject = Rule::new(In, Action::Reject);
    reject.protocol = TCP;
    reject.port = Some((8000, 8000));
    let rules = config(vec![reject]);
    let mut answered = 0;
    for n in 0..100 {
        match firewall.judge(&rules, &machine, &tcp(In, THERE, 8000, 1000 + n, SYN, 1, 0, 0), 5_000_000) {
            Verdict::Reject(Cause::Rule(0)) => answered += 1,
            Verdict::Drop(Cause::Rule(0)) => {}
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(answered, REJECTS_BURST as usize, "at most the burst at once");
    // A reject out is a drop.
    let mut out = Rule::new(Out, Action::Reject);
    out.protocol = UDP;
    assert_eq!(firewall.judge(&config(vec![out]), &machine, &udp(Out, Ip::V4(THERE), 1, 2), 0), Verdict::Drop(Cause::Rule(0)));
}

#[test]
fn a_limit_counts_new_flows_only() {
    let (firewall, machine) = (Firewall::new(), Machine::new());
    let mut ssh = Rule::new(In, Action::Accept);
    ssh.protocol = TCP;
    ssh.port = Some((22, 22));
    ssh.limit = Some(Limit { count: 3, per: Per::Minute });
    let rules = config(vec![ssh]);
    let mut passed = 0;
    for n in 0..10u16 {
        if firewall.judge(&rules, &machine, &tcp(In, THERE, 22, 2000 + n, SYN, 1, 0, 0), 0) == Verdict::Pass {
            passed += 1;
        }
    }
    assert_eq!(passed, 3);
    assert_eq!(firewall.counts().limited, 7);
    // The flows let in go on, whatever the limit.
    assert_eq!(firewall.judge(&rules, &machine, &tcp(Out, THERE, 22, 2000, SYN | ACK, 5, 2, 0), 0), Verdict::Pass);
    for _ in 0..20 {
        assert_eq!(firewall.judge(&rules, &machine, &tcp(In, THERE, 22, 2000, ACK, 2, 6, 0), 0), Verdict::Pass);
    }
    // 20 s later, one more.
    assert_eq!(firewall.judge(&rules, &machine, &tcp(In, THERE, 22, 3000, SYN, 1, 0, 0), 20_000), Verdict::Pass);
    assert_eq!(firewall.judge(&rules, &machine, &tcp(In, THERE, 22, 3001, SYN, 1, 0, 0), 20_000), Verdict::Drop(Cause::Limited(0)));
}

#[test]
fn a_syn_flood_recycles_only_the_opening_half() {
    let (firewall, rules, mut machine) = (Firewall::new(), no_rules(), Machine::new());
    machine.tcp = vec![(80, Opened::Admin)];
    // Some connections in, established; some out.
    let mut kept = Vec::new();
    for n in 0..200u16 {
        let remote = Ipv4([10, 0, 3, (n % 250) as u8]);
        let port = 10_000 + n;
        for p in [tcp(In, remote, 80, port, SYN, 1, 0, 0), tcp(Out, remote, 80, port, SYN | ACK, 9, 2, 0), tcp(In, remote, 80, port, ACK, 2, 10, 0)] {
            assert_eq!(firewall.judge(&rules, &machine, &p, 0), Verdict::Pass);
        }
        kept.push((remote, port));
    }
    // A flood: 100 000 SYNs from made-up addresses.
    let mut seed = 0x1234_5678_9abc_def0u64;
    for n in 0..100_000u32 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let remote = Ipv4((seed as u32).to_be_bytes());
        let _ = firewall.judge(&rules, &machine, &tcp(In, remote, 80, (seed >> 40) as u16 | 1, SYN, n, 0, 0), u64::from(n / 100));
    }
    let counts = firewall.counts();
    assert!(counts.flows as usize <= FLOWS_MAX);
    assert!(counts.opening as usize <= STRIPES * IN_OPENING_MAX, "{counts:?}");
    assert!(counts.evicted > 90_000, "{counts:?}");
    // Every established connection goes on.
    for (remote, port) in kept {
        assert_eq!(firewall.judge(&rules, &machine, &tcp(In, remote, 80, port, ACK, 2, 10, 100), 1000), Verdict::Pass, "{remote} {port}");
    }
    // And a connection out can still be made.
    assert_eq!(firewall.judge(&rules, &machine, &tcp(Out, THERE, 45000, 443, SYN, 1, 0, 0), 1000), Verdict::Pass);
}

#[test]
fn a_full_table_fails_closed() {
    let (firewall, rules, mut machine) = (Firewall::new(), no_rules(), Machine::new());
    machine.tcp = vec![(80, Opened::Admin)];
    machine.udp = vec![(7, Opened::Admin)];
    // Connections in, established (each earned by a whole handshake,
    // so none is evicted), until there is no room.
    let mut refused = 0;
    for n in 0..(FLOWS_MAX as u32 * 2) {
        let remote = Ipv4((0x0a00_0000 + n).to_be_bytes());
        match firewall.judge(&rules, &machine, &tcp(In, remote, 80, 4000, SYN, 1, 0, 0), 0) {
            Verdict::Pass => {
                assert_eq!(firewall.judge(&rules, &machine, &tcp(Out, remote, 80, 4000, SYN | ACK, 9, 2, 0), 0), Verdict::Pass);
                assert_eq!(firewall.judge(&rules, &machine, &tcp(In, remote, 80, 4000, ACK, 2, 10, 0), 0), Verdict::Pass);
            }
            Verdict::Drop(Cause::NoRoom) => refused += 1,
            other => panic!("{other:?}"),
        }
    }
    assert!(refused > 0);
    let counts = firewall.counts();
    assert!(counts.flows as usize <= STRIPES * IN_MAX, "outside holds three quarters at most: {counts:?}");
    // Nothing unknown passes for want of room...
    assert_eq!(firewall.judge(&rules, &machine, &tcp(In, FAR, 80, 4001, SYN, 1, 0, 0), 0), Verdict::Drop(Cause::NoRoom));
    // ...and this machine can still reach out.
    assert_eq!(firewall.judge(&rules, &machine, &udp(Out, Ip::V4(FAR), 5000, 53), 0), Verdict::Pass);
}

#[test]
fn datagrams_from_outside_never_hold_their_place() {
    let (firewall, rules, mut machine) = (Firewall::new(), no_rules(), Machine::new());
    machine.udp = vec![(7, Opened::Admin)];
    // Answered datagrams from forged sources (the echo service answers
    // each): evicted for newer ones, never "no room".
    for n in 0..(FLOWS_MAX as u32 * 2) {
        let remote = Ip::V4(Ipv4((0x0a00_0000 + n).to_be_bytes()));
        assert_eq!(firewall.judge(&rules, &machine, &udp(In, remote, 7, 9), 0), Verdict::Pass);
        assert_eq!(firewall.judge(&rules, &machine, &udp(Out, remote, 7, 9), 0), Verdict::Pass);
    }
    assert_eq!(firewall.counts().no_room, 0);
    // A program here spraying datagrams takes its own share only: new
    // connections in still find room.
    for n in 0..(FLOWS_MAX as u32 * 2) {
        let remote = Ip::V4(Ipv4((0x0b00_0000 + n).to_be_bytes()));
        let _ = firewall.judge(&rules, &machine, &udp(Out, remote, 6000, 9), 0);
    }
    machine.tcp = vec![(22, Opened::Admin)];
    for n in 0..100u32 {
        let remote = Ipv4((0x0c00_0000 + n).to_be_bytes());
        assert_eq!(firewall.judge(&rules, &machine, &tcp(In, remote, 22, 4000, SYN, 1, 0, 0), 0), Verdict::Pass);
    }
}

#[test]
fn ipv6_flows_and_families_apart() {
    let (firewall, rules, machine) = (Firewall::new(), no_rules(), Machine::new());
    let there = Ip::V6(Ipv6::parse("2001:db8::2").unwrap());
    assert_eq!(firewall.judge(&rules, &machine, &udp(Out, there, 3000, 53), 0), Verdict::Pass);
    assert_eq!(firewall.judge(&rules, &machine, &udp(In, there, 3000, 53), 0), Verdict::Pass);
    // An IPv4 rule does not hold an IPv6 address.
    let mut drop = Rule::new(In, Action::Drop);
    drop.from = Net::V4(Ipv4::NONE, 0);
    assert_eq!(firewall.judge(&config(vec![drop]), &machine, &udp(In, there, 3000, 53), 0), Verdict::Pass);
    drop.from = Net::V6(Ipv6::parse("2001:db8::").unwrap(), 32);
    assert_eq!(firewall.judge(&config(vec![drop]), &machine, &udp(In, there, 3000, 53), 0), Verdict::Drop(Cause::Rule(0)));
}

/// A plain reference for `Rule::matches`: each field alone.
fn reference(rule: &Rule, p: &Packet) -> bool {
    let (source, destination, sport, dport) = match p.direction {
        In => (p.remote, p.local, p.remote_port, p.local_port),
        Out => (p.local, p.remote, p.local_port, p.remote_port),
    };
    let net = |net: Net, ip: Ip| match (net, ip) {
        (Net::Any, _) => true,
        (Net::V4(a, n), Ip::V4(b)) => n == 0 || (a.to_u32() >> (32 - n)) == (b.to_u32() >> (32 - n)),
        (Net::V6(a, n), Ip::V6(b)) => (0..usize::from(n)).all(|bit| (a.0[bit / 8] >> (7 - bit % 8)) & 1 == (b.0[bit / 8] >> (7 - bit % 8)) & 1),
        _ => false,
    };
    let ports = rule.sport.is_some() || rule.port.is_some();
    let range = |r: Option<(u16, u16)>, port: u16| r.is_none_or(|(l, h)| l <= port && port <= h);
    rule.direction == p.direction
        && rule.interface.is_none_or(|on| usize::from(on) == p.on)
        && (rule.protocol == 0 || rule.protocol == p.protocol)
        && net(rule.from, source)
        && net(rule.to, destination)
        && (!ports || (matches!(p.protocol, TCP | UDP) && range(rule.sport, sport) && range(rule.port, dport)))
}

struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[(self.next() % of.len() as u64) as usize]
    }
}

fn random_ip(dice: &mut Dice, v6: bool) -> Ip {
    // Few distinct addresses, so networks match often.
    let low = dice.pick(&[0u8, 1, 2, 130, 255]);
    if v6 {
        let mut bytes = [0u8; 16];
        bytes[0] = 0x20;
        bytes[1] = dice.pick(&[0x01, 0x02]);
        bytes[15] = low;
        Ip::V6(Ipv6(bytes))
    } else {
        Ip::V4(Ipv4([10, 0, dice.pick(&[2, 3]), low]))
    }
}

fn random_net(dice: &mut Dice, v6: bool) -> Net {
    match dice.next() % 3 {
        0 => Net::Any,
        _ => match random_ip(dice, v6) {
            Ip::V4(v4) => {
                let prefix = dice.pick(&[0u8, 8, 16, 23, 24, 25, 31, 32]);
                Net::V4(Ipv4::from_u32(v4.to_u32() & Ipv4::mask(prefix)), prefix)
            }
            Ip::V6(v6) => {
                let prefix = dice.pick(&[0u8, 8, 15, 16, 64, 127, 128]);
                let Net::V6(net, _) = text::parse_net(&format!("{v6}/{prefix}")).unwrap() else { unreachable!() };
                Net::V6(net, prefix)
            }
        },
    }
}

fn random_rule(dice: &mut Dice) -> Rule {
    loop {
        let v6 = dice.next().is_multiple_of(2);
        let protocol = dice.pick(&[0u8, TCP, UDP, ICMP, ICMP6]);
        let range = |dice: &mut Dice| -> Option<(u16, u16)> {
            match dice.next() % 3 {
                0 => None,
                _ => {
                    let low = dice.pick(&[1u16, 22, 53, 80, 1024, 65535]);
                    let high = low.saturating_add(dice.pick(&[0u16, 1, 100, 65535]));
                    Some((low, high))
                }
            }
        };
        let action = dice.pick(&[Action::Accept, Action::Drop, Action::Reject]);
        let rule = Rule {
            direction: dice.pick(&[In, Out]),
            interface: dice.pick(&[None, Some(0), Some(1)]),
            protocol,
            from: random_net(dice, v6),
            to: random_net(dice, v6),
            sport: range(dice),
            port: range(dice),
            action,
            limit: if action == Action::Accept && dice.next().is_multiple_of(4) { Some(Limit { count: dice.pick(&[1, 30, 65535]), per: dice.pick(&[Per::Second, Per::Minute, Per::Hour]) }) } else { None },
            log: dice.next().is_multiple_of(2),
        };
        if rule.check().is_ok() {
            return rule;
        }
    }
}

#[test]
fn rules_match_as_the_reference_says() {
    let mut dice = Dice(0x5eed_0001);
    let mut matched = 0;
    for _ in 0..20_000 {
        let rule = random_rule(&mut dice);
        let v6 = dice.next().is_multiple_of(2);
        let protocol = dice.pick(&[TCP, UDP, ICMP, ICMP6]);
        let packet = Packet {
            direction: dice.pick(&[In, Out]),
            on: dice.pick(&[0, 1, 2]),
            protocol,
            local: random_ip(&mut dice, v6),
            remote: random_ip(&mut dice, v6),
            local_port: dice.pick(&[1, 22, 53, 80, 1000, 65535]),
            remote_port: dice.pick(&[1, 22, 53, 80, 1000, 65535]),
            kind: Kind::Udp,
            group: false,
            hop255: false,
        };
        let expected = reference(&rule, &packet);
        assert_eq!(rule.matches(&packet), expected, "{rule:?} {packet:?}");
        matched += usize::from(expected);
    }
    assert!(matched > 100, "the fuzz matched often enough to mean something: {matched}");
}

#[test]
fn words_and_bytes_read_back() {
    let mut dice = Dice(0x5eed_0002);
    for _ in 0..20_000 {
        let rule = random_rule(&mut dice);
        let words = rule_words(&rule);
        let split: Vec<&str> = words.split(' ').collect();
        assert_eq!(parse_rule(&split), Ok(rule), "{words}");
        assert_eq!(Rule::from_bytes(&rule.to_bytes()), Some(rule), "{words}");
    }
    let config = Config { policy: Policy { listeners: Listeners::Closed, log: false }, rules: (0..RULES_MAX).map(|_| random_rule(&mut dice)).collect() };
    assert_eq!(parse_file(&file(&config)), Ok(config));
    assert_eq!(parse_file(&file(&Config::default_config())), Ok(Config::default_config()));
}

#[test]
fn the_default_in_words() {
    assert_eq!(
        file(&Config::default_config()),
        "# The firewall's rules (K305), kept by netfilter; read by the network service at its start.\nlisteners admin\nlog on\nin accept icmp\nin accept icmp6\n"
    );
}

#[test]
fn words_that_are_not_rules() {
    for line in [
        "in",
        "in allow",
        "sideways accept",
        "in accept tcp tcp",
        "in accept udp port 0",
        "in accept udp port 70000",
        "in accept udp port 9-8",
        "in accept udp port -8",
        "in accept udp port 8-",
        "in accept udp port +8",
        "in accept icmp port 8",
        "in drop tcp limit 3/minute",
        "in accept tcp limit 0/minute",
        "in accept tcp limit 3/day",
        "in accept tcp limit 3",
        "in accept from 10.0.0.0/33",
        "in accept from 10.0.0.0/+8",
        "in accept from ::1/129",
        "in accept from ::ffff:1.2.3.4",
        "in accept from 10.0.0.1 to ::1",
        "in accept icmp from ::1",
        "in accept icmp6 to 10.0.0.1",
        "in accept on 255",
        "in accept on x",
        "in accept log log",
        "in accept from",
        "in accept nonsense",
        "listeners some",
        "log maybe",
        "drop from 10.0.0.1",
    ] {
        assert!(parse_line(line).is_err(), "{line}");
    }
    assert_eq!(parse_line("  # a comment"), Ok(None));
    // (The seventh code review: after a rule too.)
    assert!(matches!(parse_line("in accept tcp port 22 # ssh"), Ok(Some(Line::Rule(_)))));
    assert_eq!(parse_line(""), Ok(None));
    assert_eq!(parse_line("listeners all"), Ok(Some(Line::Listeners(Listeners::All))));
    // Bits past the prefix are dropped.
    let Ok(Some(Line::Rule(rule))) = parse_line("in accept from 10.0.2.15/24") else { panic!() };
    assert_eq!(rule_words(&rule), "in accept from 10.0.2.0/24");
    assert_eq!(parse_file("listeners closed\nin drop\nbad line\n"), Err((3, "a line is a rule (in|out ...), listeners, or log")));
    let too_many: String = (0..=RULES_MAX).map(|_| "in drop\n").collect();
    assert!(parse_file(&too_many).is_err());
}

#[test]
fn garbage_never_panics() {
    let mut dice = Dice(0x5eed_0003);
    let pieces = ["in", "out", "accept", "drop", "reject", "tcp", "udp", "icmp", "icmp6", "from", "to", "port", "sport", "on", "limit", "log", "any", "10.0.0.1/8", "::1/64", "5-9", "3/minute", "0", "65536", "/", "-", "x", "listeners", "admin"];
    for _ in 0..50_000 {
        let n = dice.next() % 9;
        let line: Vec<&str> = (0..n).map(|_| dice.pick(&pieces)).collect();
        let _ = parse_line(&line.join(" "));
        let mut bytes = [0u8; RULE_SIZE];
        for byte in bytes.iter_mut().take(52) {
            *byte = if dice.next().is_multiple_of(3) { dice.next() as u8 } else { 0 };
        }
        if let Some(rule) = Rule::from_bytes(&bytes) {
            assert!(rule.check().is_ok());
            assert_eq!(Rule::from_bytes(&rule.to_bytes()), Some(rule));
        }
    }
}

#[test]
fn the_old_rules() {
    let rule = Rule::from_old(Ipv4([10, 0, 2, 2]), 32, ICMP, 0);
    assert!(rule.is_old());
    assert_eq!(text::old_words(&rule), "drop from 10.0.2.2/32 icmp");
    let rule = Rule::from_old(Ipv4([10, 9, 9, 7]), 24, UDP, 53);
    assert_eq!(text::old_words(&rule), "drop from 10.9.9.0/24 udp to port 53");
    assert_eq!(rule.old(), (Ipv4([10, 9, 9, 0]), 24, UDP, 53));
    let any = Rule::from_old(Ipv4::NONE, 0, 0, 7);
    assert_eq!(text::old_words(&any), "drop from anywhere to port 7");
    // A port with no protocol: TCP's and UDP's, never ICMP's (K56).
    let (firewall, machine) = (Firewall::new(), Machine::new());
    let rules = config(vec![any]);
    assert_eq!(firewall.judge(&rules, &machine, &udp(Out, Ip::V4(THERE), 7, 9), 0), Verdict::Pass);
    assert_eq!(firewall.judge(&rules, &machine, &udp(In, Ip::V4(THERE), 7, 9), 0), Verdict::Drop(Cause::Rule(0)));
    let six = Ip::V6(Ipv6::parse("2001:db8::9").unwrap());
    assert_eq!(firewall.judge(&rules, &machine, &udp(Out, six, 7, 9), 0), Verdict::Pass);
    assert_eq!(firewall.judge(&rules, &machine, &udp(In, six, 7, 9), 0), Verdict::Drop(Cause::Rule(0)), "from anywhere holds for IPv6 too");
    // Not old: a limit, an interface, out, accept.
    for words in ["in accept tcp", "in drop on 0", "out drop", "in drop log", "in drop from ::1", "in drop tcp port 5-6"] {
        let split: Vec<&str> = words.split(' ').collect();
        assert!(!parse_rule(&split).unwrap().is_old(), "{words}");
    }
}

/// An IPv4 packet's bytes: header, then `payload`.
fn ipv4(protocol: u8, source: Ipv4, destination: Ipv4, payload: &[u8]) -> Vec<u8> {
    let mut packet = vec![0x45, 0, 0, 0, 0, 0, 0, 0, 64, protocol, 0, 0];
    packet[2..4].copy_from_slice(&((20 + payload.len()) as u16).to_be_bytes());
    packet.extend_from_slice(&source.0);
    packet.extend_from_slice(&destination.0);
    packet.extend_from_slice(payload);
    packet
}

#[test]
fn what_goes_out_read_from_its_bytes() {
    // A SYN with a window scale of 7.
    let mut segment = vec![0x9c, 0x40, 0, 80, 0, 0, 0, 100, 0, 0, 0, 0, 0x80, SYN, 0x20, 0, 0, 0, 0, 0];
    segment.extend_from_slice(&[2, 4, 5, 0xb4, 1, 3, 3, 7, 1, 1, 1, 0]);
    let packet = read_out(&ipv4(TCP, HERE, THERE, &segment), 0).unwrap();
    assert_eq!((packet.local_port, packet.remote_port, packet.direction), (40000, 80, Out));
    assert_eq!(packet.kind, Kind::Tcp(Tcp { flags: SYN, sequence: 100, acknowledgment: 0, window: 0x2000, scale: Some(7), length: 1 }));
    // A piece after the first: not judged alone.
    let mut piece = ipv4(UDP, HERE, THERE, &[0; 16]);
    piece[6..8].copy_from_slice(&[0, 10]);
    assert!(read_out(&piece, 0).is_none());
    // To everyone: a group's.
    assert!(read_out(&ipv4(UDP, Ipv4::NONE, Ipv4::BROADCAST, &[0, 68, 0, 67, 0, 8, 0, 0]), 0).unwrap().group);
    // An echo's identifier; an error's quote.
    let ping = read_out(&ipv4(ICMP, HERE, THERE, &[8, 0, 0, 0, 0x12, 0x34, 0, 1]), 0).unwrap();
    assert_eq!((ping.kind, ping.local_port), (Kind::EchoRequest, 0x1234));
    let quoted = ipv4(UDP, THERE, HERE, &[0, 53, 0x0b, 0xb8, 0, 8, 0, 0]);
    let mut error = vec![3, 3, 0, 0, 0, 0, 0, 0];
    error.extend_from_slice(&quoted);
    let packet = read_transport(In, 0, ICMP, Ip::V4(HERE), Ip::V4(THERE), &error, false, 64).unwrap();
    assert_eq!(packet.kind, Kind::Error(Quoted { protocol: UDP, source: Ip::V4(THERE), destination: Ip::V4(HERE), source_port: 53, destination_port: 3000 }));
    // Neighbour Discovery only with hop limit 255.
    let advert = [136u8, 0, 0, 0, 0, 0, 0, 0];
    let here6 = Ip::V6(Ipv6::parse("fe80::1").unwrap());
    let there6 = Ip::V6(Ipv6::parse("fe80::2").unwrap());
    assert_eq!(read_transport(In, 0, ICMP6, here6, there6, &advert, false, 255).unwrap().kind, Kind::Neighbour);
    assert_eq!(read_transport(In, 0, ICMP6, here6, there6, &advert, false, 254).unwrap().kind, Kind::Other);
    // Short or nonsense: nothing, never a panic.
    for length in 0..40 {
        let bytes: Vec<u8> = (0..length).map(|n| (n * 37) as u8).collect();
        let _ = read_out(&bytes, 0);
        for protocol in [TCP, UDP, ICMP, ICMP6] {
            let _ = read_transport(In, 0, protocol, here6, there6, &bytes, false, 255);
        }
    }
}

#[test]
fn counters_and_the_log_s_limit() {
    let (firewall, rules, machine) = (Firewall::new(), no_rules(), Machine::new());
    for n in 0..1000u16 {
        let _ = firewall.judge(&rules, &machine, &tcp(In, THERE, 8080, n + 1, SYN, 1, 0, 0), 0);
    }
    let log = firewall.take_log();
    assert_eq!(log.len(), LOG_BURST as usize);
    // A second later: one more, saying how many were not.
    let _ = firewall.judge(&rules, &machine, &tcp(In, THERE, 8080, 5000, SYN, 1, 0, 0), 1000);
    let log = firewall.take_log();
    assert_eq!(log, ["dropped in tcp 10.0.2.2:5000 > 10.0.2.15:8080 on 0 (policy) (and 990 more not logged)"]);
    assert_eq!(firewall.counts().policy, 1001);
    // Log off: counted, not said.
    let quiet = RuleSet::new(Config { policy: Policy { listeners: Listeners::Admin, log: false }, rules: Vec::new() });
    let _ = firewall.judge(&quiet, &machine, &tcp(In, THERE, 8080, 7000, SYN, 1, 0, 0), 100_000);
    assert!(firewall.take_log().is_empty());
}

/// The cost of one packet of a flow, judged (K305's measurement; run by
/// hand: `cargo test --release --lib judge_cost -- --ignored
/// --nocapture`): a connection's segments in, in order.
#[test]
#[ignore]
fn judge_cost() {
    let (firewall, rules, machine) = (Firewall::new(), config(Config::default_config().rules), Machine::new());
    firewall.seed([1, 2]);
    established(&firewall, &rules, &machine);
    const SEGMENTS: u32 = 1_000_000;
    let packets: Vec<Packet> = (0..1000).map(|k| tcp(In, THERE, 40000, 80, ACK, 901 + k * 1000, 101, 1000)).collect();
    let started = std::time::Instant::now();
    for k in 0..SEGMENTS {
        // (The same thousand again and again: each in the window.)
        let verdict = firewall.judge(&rules, &machine, &packets[(k % 1000) as usize], 1);
        assert_eq!(verdict, Verdict::Pass);
    }
    std::println!("judge_cost: {:.0} ns a segment", started.elapsed().as_nanos() as f64 / f64::from(SEGMENTS));
}

/// The second code review: the stack's answer to a SYN+ACK of a number
/// it never sent (tcp.rs `Reset::Reply`: RST, no ACK) keeps its
/// connection, and so the flow: the real answer then establishes it,
/// and the server may speak first after a quiet while.
#[test]
fn a_reply_rst_from_here_keeps_the_handshake() {
    let (firewall, rules, machine) = (Firewall::new(), no_rules(), Machine::new());
    let j = |p: Packet, now: u64| firewall.judge(&rules, &machine, &p, now);
    assert_eq!(j(tcp(Out, THERE, 40000, 80, SYN, 100, 0, 0), 0), Verdict::Pass);
    assert_eq!(j(tcp(In, THERE, 40000, 80, SYN | ACK, 5000, 7777, 0), 0), Verdict::Pass);
    assert_eq!(j(tcp(Out, THERE, 40000, 80, RST, 7777, 0, 0), 0), Verdict::Pass);
    assert_eq!(j(tcp(In, THERE, 40000, 80, SYN | ACK, 900, 101, 0), 1), Verdict::Pass);
    assert_eq!(j(tcp(Out, THERE, 40000, 80, ACK, 101, 901, 0), 1), Verdict::Pass);
    assert_eq!(state_of(&firewall, 1), ["established"]);
    assert_eq!(j(tcp(In, THERE, 40000, 80, ACK, 901, 101, 100), 12_000), Verdict::Pass);
    // An abort (RST+ACK) still ends it.
    assert_eq!(j(tcp(Out, THERE, 40000, 80, RST | ACK, 101, 1001, 0), 12_001), Verdict::Pass);
    assert_eq!(state_of(&firewall, 12_001), ["closed"]);
}

/// The second code review: flows that are over are evicted like opening
/// ones - forged SYNs to a port a rule opens but nobody listens on (each
/// answered RST, each flow closed), or real connections made and reset
/// one after another, cannot hold every place from outside.
#[test]
fn closed_flows_never_hold_the_table() {
    let mut r = Rule::new(In, Action::Accept);
    r.protocol = TCP;
    r.port = Some((8000, 8000));
    let rules = config(alloc::vec![r]);
    let mut machine = Machine::new();
    machine.tcp.push((22, Opened::Admin));
    let firewall = Firewall::new();
    for n in 0..4000u32 {
        let from = Ipv4([198, 18, (n >> 8) as u8, n as u8]);
        if firewall.judge(&rules, &machine, &tcp(In, from, 8000, 1024 + n as u16, SYN, n * 7, 0, 0), 0) == Verdict::Pass {
            let _ = firewall.judge(&rules, &machine, &tcp(Out, from, 8000, 1024 + n as u16, RST | ACK, 0, n * 7 + 1, 0), 0);
        }
    }
    assert_eq!(firewall.judge(&rules, &machine, &tcp(In, FAR, 22, 60000, SYN, 1, 0, 0), 5000), Verdict::Pass);
    assert_eq!(firewall.counts().no_room, 0);

    let firewall = Firewall::new();
    for port in 1000..5000u16 {
        if firewall.judge(&rules, &machine, &tcp(In, THERE, 22, port, SYN, 100, 0, 0), 0) == Verdict::Pass {
            let _ = firewall.judge(&rules, &machine, &tcp(Out, THERE, 22, port, SYN | ACK, 900, 101, 0), 0);
            let _ = firewall.judge(&rules, &machine, &tcp(In, THERE, 22, port, ACK, 101, 901, 0), 0);
            let _ = firewall.judge(&rules, &machine, &tcp(In, THERE, 22, port, RST, 101, 0, 0), 0);
        }
    }
    assert_eq!(firewall.judge(&rules, &machine, &tcp(In, FAR, 22, 60000, SYN, 1, 0, 0), 1000), Verdict::Pass);
    assert_eq!(firewall.counts().no_room, 0);
}

/// The second code review: DHCP on two cards at once - each card's
/// answers come in on it (the group flow is the interface's own).
#[test]
fn dhcp_on_two_cards_at_once() {
    let (firewall, rules, machine) = (Firewall::new(), no_rules(), Machine::new());
    let discover = |on: usize| Packet { direction: Out, on, protocol: UDP, local: Ip::V4(Ipv4::NONE), remote: Ip::V4(Ipv4::BROADCAST), local_port: 68, remote_port: 67, kind: Kind::Udp, group: true, hop255: true };
    let offer = |on: usize| Packet { direction: In, on, protocol: UDP, local: Ip::V4(Ipv4::BROADCAST), remote: Ip::V4(Ipv4([10, 0, 2, 2])), local_port: 68, remote_port: 67, kind: Kind::Udp, group: true, hop255: false };
    assert_eq!(firewall.judge(&rules, &machine, &discover(0), 0), Verdict::Pass);
    assert_eq!(firewall.judge(&rules, &machine, &discover(1), 0), Verdict::Pass);
    assert_eq!(firewall.judge(&rules, &machine, &offer(0), 10), Verdict::Pass);
    assert_eq!(firewall.judge(&rules, &machine, &offer(1), 10), Verdict::Pass);
    // A card that asked nothing gets nothing.
    assert_ne!(firewall.judge(&rules, &machine, &offer(2), 10), Verdict::Pass);
}

/// The third code review: an ACK in of a number never sent, during the
/// handshake in, does not establish the flow - the stack answers it RST
/// (no ACK) and keeps its connection, and so the flow: the real ACK
/// then establishes it, and it lives through a quiet while.
#[test]
fn a_wrong_ack_in_keeps_the_handshake() {
    let (firewall, rules) = (Firewall::new(), no_rules());
    let mut machine = Machine::new();
    machine.tcp.push((22, Opened::Admin));
    let j = |p: Packet, now: u64| firewall.judge(&rules, &machine, &p, now);
    assert_eq!(j(tcp(In, THERE, 22, 50000, SYN, 100, 0, 0), 0), Verdict::Pass);
    assert_eq!(j(tcp(Out, THERE, 22, 50000, SYN | ACK, 900, 101, 0), 0), Verdict::Pass);
    assert_eq!(j(tcp(In, THERE, 22, 50000, ACK, 101, 5555, 0), 0), Verdict::Pass);
    assert_eq!(state_of(&firewall, 0), ["syn-received"]);
    assert_eq!(j(tcp(Out, THERE, 22, 50000, RST, 5555, 0, 0), 0), Verdict::Pass);
    assert_eq!(j(tcp(In, THERE, 22, 50000, ACK, 101, 901, 0), 1), Verdict::Pass);
    assert_eq!(state_of(&firewall, 1), ["established"]);
    assert_eq!(j(tcp(In, THERE, 22, 50000, ACK, 101, 901, 100), 12_000), Verdict::Pass);
}

/// The fourth code review: the handshake ends only when both SYNs are
/// acknowledged - the stack's challenge ACK to a blind forger's ACK
/// acknowledges the forger's SYN only, and leaves the flow opening
/// (evictable, not established for days).
#[test]
fn a_challenge_ack_does_not_end_the_handshake() {
    let (firewall, rules) = (Firewall::new(), no_rules());
    let mut machine = Machine::new();
    machine.tcp.push((22, Opened::Admin));
    let j = |p: Packet, now: u64| firewall.judge(&rules, &machine, &p, now);
    assert_eq!(j(tcp(In, FAR, 22, 50000, SYN, 100, 0, 0), 0), Verdict::Pass);
    assert_eq!(j(tcp(Out, FAR, 22, 50000, SYN | ACK, 900, 101, 0), 0), Verdict::Pass);
    assert_eq!(j(tcp(In, FAR, 22, 50000, ACK, 50, 12345, 0), 0), Verdict::Pass);
    assert_eq!(j(tcp(Out, FAR, 22, 50000, ACK, 901, 101, 0), 0), Verdict::Pass);
    assert_eq!(state_of(&firewall, 0), ["syn-received"]);
}

/// The fourth code review: a forged SYN+ACK after the real one moves
/// nothing - the ACK of the real one ends the handshake, and the
/// connection lives through a quiet while.
#[test]
fn a_forged_synack_after_the_real_one_moves_nothing() {
    let (firewall, rules, machine) = (Firewall::new(), no_rules(), Machine::new());
    let j = |p: Packet, now: u64| firewall.judge(&rules, &machine, &p, now);
    assert_eq!(j(tcp(Out, THERE, 40000, 80, SYN, 100, 0, 0), 0), Verdict::Pass);
    assert_eq!(j(tcp(In, THERE, 40000, 80, SYN | ACK, 900, 101, 0), 0), Verdict::Pass);
    let _ = j(tcp(In, THERE, 40000, 80, SYN | ACK, 2_000_000, 5, 0), 0);
    let _ = j(tcp(In, THERE, 40000, 80, SYN, 3_000_000, 0, 0), 0);
    assert_eq!(j(tcp(Out, THERE, 40000, 80, ACK, 101, 901, 0), 0), Verdict::Pass);
    assert_eq!(state_of(&firewall, 0), ["established"]);
    assert_eq!(j(tcp(In, THERE, 40000, 80, ACK, 901, 101, 10), 31_000), Verdict::Pass);
}

/// The fourth code review: after a forged SYN+ACK (answered by the
/// stack's RST, the connection kept), the server's real refusal - a
/// RST+ACK of this machine's SYN - still comes in.
#[test]
fn the_real_refusal_after_a_forged_synack_comes_in() {
    let (firewall, rules, machine) = (Firewall::new(), no_rules(), Machine::new());
    let j = |p: Packet, now: u64| firewall.judge(&rules, &machine, &p, now);
    assert_eq!(j(tcp(Out, THERE, 40000, 80, SYN, 100, 0, 0), 0), Verdict::Pass);
    assert_eq!(j(tcp(In, THERE, 40000, 80, SYN | ACK, 2_000_000, 7777, 0), 0), Verdict::Pass);
    assert_eq!(j(tcp(Out, THERE, 40000, 80, RST, 7777, 0, 0), 0), Verdict::Pass);
    assert_eq!(j(tcp(In, THERE, 40000, 80, RST | ACK, 0, 101, 0), 1), Verdict::Pass);
    assert_eq!(state_of(&firewall, 1), ["closed"]);
}

// The fifth code review's cases (blind forgers in the handshake and after it;
// data on SYN and SYN+ACK), as the reviewer wrote them.
#[test]
fn fifth_review_stale_syn_acked_from_ack_before_synack() {
    let (firewall, rules) = (Firewall::new(), no_rules());
    let mut machine = Machine::new();
    machine.tcp.push((22, Opened::Admin));
    let j = |p: Packet, now: u64| firewall.judge(&rules, &machine, &p, now);
    // Blind forger: SYN (the stack, backlog full, says nothing), then an ACK of anything.
    assert_eq!(j(tcp(In, FAR, 22, 50000, SYN, 100, 0, 0), 0), Verdict::Pass);
    let _ = j(tcp(In, FAR, 22, 50000, ACK, 101, 7777, 0), 0);
    // the stack's "no connection" RST (no ACK)
    let _ = j(tcp(Out, FAR, 22, 50000, RST, 7777, 0, 0), 0);
    // later the SYN again, the stack answers
    assert_eq!(j(tcp(In, FAR, 22, 50000, SYN, 100, 0, 0), 1), Verdict::Pass);
    assert_eq!(j(tcp(Out, FAR, 22, 50000, SYN | ACK, 900, 101, 0), 1), Verdict::Pass);
    assert_eq!(state_of(&firewall, 1), ["syn-received"], "no ACK of 901 ever came");
}

#[test]
fn fifth_review_stale_syn_acked_from_synack_before_synack() {
    let (firewall, rules) = (Firewall::new(), no_rules());
    let mut machine = Machine::new();
    machine.tcp.push((22, Opened::Admin));
    let j = |p: Packet, now: u64| firewall.judge(&rules, &machine, &p, now);
    assert_eq!(j(tcp(In, FAR, 22, 50000, SYN, 100, 0, 0), 0), Verdict::Pass);
    let _ = j(tcp(In, FAR, 22, 50000, SYN | ACK, 100, 7777, 0), 0);
    assert_eq!(j(tcp(Out, FAR, 22, 50000, SYN | ACK, 900, 101, 0), 1), Verdict::Pass);
    assert_eq!(state_of(&firewall, 1), ["syn-received"], "no ACK of 901 ever came");
}

#[test]
fn fifth_review_forged_synack_then_rst_breaks_connection_out() {
    let (firewall, rules, machine) = (Firewall::new(), no_rules(), Machine::new());
    let j = |p: Packet, now: u64| firewall.judge(&rules, &machine, &p, now);
    assert_eq!(j(tcp(Out, THERE, 40000, 80, SYN, 100, 0, 0), 0), Verdict::Pass);
    // blind: SYN+ACK seq 5000, ack anything
    let _ = j(tcp(In, THERE, 40000, 80, SYN | ACK, 5000, 12345, 0), 0);
    let _ = j(tcp(Out, THERE, 40000, 80, RST, 12345, 0, 0), 0);
    let _ = j(tcp(In, THERE, 40000, 80, RST, 5001, 0, 0), 0);
    // the real handshake
    let _ = j(tcp(In, THERE, 40000, 80, SYN | ACK, 900, 101, 0), 0);
    let _ = j(tcp(Out, THERE, 40000, 80, ACK, 101, 901, 0), 0);
    assert_eq!(j(tcp(In, THERE, 40000, 80, ACK, 901, 101, 10), 31_000), Verdict::Pass, "idle connection's data after 31 s");
}

#[test]
fn fifth_review_forged_syn_then_rst_breaks_connection_in() {
    let (firewall, rules) = (Firewall::new(), no_rules());
    let mut machine = Machine::new();
    machine.tcp.push((22, Opened::Admin));
    let j = |p: Packet, now: u64| firewall.judge(&rules, &machine, &p, now);
    assert_eq!(j(tcp(In, FAR, 22, 50000, SYN, 100, 0, 0), 0), Verdict::Pass);
    assert_eq!(j(tcp(Out, FAR, 22, 50000, SYN | ACK, 900, 101, 0), 0), Verdict::Pass);
    let _ = j(tcp(In, FAR, 22, 50000, SYN, 5000, 0, 0), 0);
    let _ = j(tcp(Out, FAR, 22, 50000, ACK, 901, 101, 0), 0); // stack's answer: where it is
    let _ = j(tcp(In, FAR, 22, 50000, RST, 5001, 0, 0), 0);
    let _ = j(tcp(In, FAR, 22, 50000, ACK, 101, 901, 0), 0);
    assert_eq!(j(tcp(In, FAR, 22, 50000, ACK, 101, 901, 10), 31_000), Verdict::Pass, "idle connection's data after 31 s");
}

#[test]
fn fifth_review_forged_data_then_rst_breaks_established() {
    let (firewall, rules, machine) = (Firewall::new(), no_rules(), Machine::new());
    let j = |p: Packet, now: u64| firewall.judge(&rules, &machine, &p, now);
    assert_eq!(j(tcp(Out, THERE, 40000, 80, SYN, 100, 0, 0), 0), Verdict::Pass);
    assert_eq!(j(tcp(In, THERE, 40000, 80, SYN | ACK, 900, 101, 0), 0), Verdict::Pass);
    assert_eq!(j(tcp(Out, THERE, 40000, 80, ACK, 101, 901, 0), 0), Verdict::Pass);
    // blind: four forged segments a quarter of the space apart, then four RSTs
    let mut closed = false;
    for k in 0..4u32 {
        let s = k.wrapping_mul(1 << 30);
        let _ = j(tcp(In, THERE, 40000, 80, ACK, s, 0, 0), 0);
        let _ = j(tcp(In, THERE, 40000, 80, ACK, s, 0, 1), 0);
    }
    for k in 0..4u32 {
        let s = k.wrapping_mul(1 << 30).wrapping_add(1);
        let _ = j(tcp(In, THERE, 40000, 80, RST, s, 0, 0), 0);
        if state_of(&firewall, 0) == ["closed"] { closed = true; }
    }
    assert!(!closed);
}

#[test]
fn fifth_review_tfo_out() {
    let (firewall, rules, machine) = (Firewall::new(), no_rules(), Machine::new());
    let j = |p: Packet, now: u64| firewall.judge(&rules, &machine, &p, now);
    assert_eq!(j(tcp(Out, THERE, 40000, 80, SYN, 100, 0, 10), 0), Verdict::Pass);
    assert_eq!(j(tcp(In, THERE, 40000, 80, SYN | ACK, 900, 101, 0), 0), Verdict::Pass);
    assert_eq!(j(tcp(Out, THERE, 40000, 80, ACK, 101, 901, 10), 0), Verdict::Pass);
    assert_eq!(j(tcp(In, THERE, 40000, 80, ACK, 901, 111, 0), 0), Verdict::Pass);
    assert_eq!(state_of(&firewall, 0), ["established"]);
}

#[test]
fn fifth_review_synack_with_data_acked_partly() {
    let (firewall, rules, machine) = (Firewall::new(), no_rules(), Machine::new());
    let j = |p: Packet, now: u64| firewall.judge(&rules, &machine, &p, now);
    assert_eq!(j(tcp(Out, THERE, 40000, 80, SYN, 100, 0, 0), 0), Verdict::Pass);
    assert_eq!(j(tcp(In, THERE, 40000, 80, SYN | ACK, 900, 101, 20), 0), Verdict::Pass);
    // the stack takes the SYN, not the data (acks 901)
    assert_eq!(j(tcp(Out, THERE, 40000, 80, ACK, 101, 901, 0), 0), Verdict::Pass);
    assert_eq!(j(tcp(In, THERE, 40000, 80, ACK, 901, 101, 20), 0), Verdict::Pass);
    assert_eq!(j(tcp(Out, THERE, 40000, 80, ACK, 101, 921, 0), 0), Verdict::Pass);
    assert_eq!(state_of(&firewall, 0), ["established"]);
}

/// The seventh code review: a closed flow that saw a FIN stays closed
/// for a late segment - not close-wait again, days long.
#[test]
fn a_closed_flow_stays_closed() {
    let (firewall, rules, machine) = (Firewall::new(), no_rules(), Machine::new());
    established(&firewall, &rules, &machine);
    assert_eq!(firewall.judge(&rules, &machine, &tcp(Out, THERE, 40000, 80, FIN | ACK, 101, 901, 0), 1), Verdict::Pass);
    assert_eq!(firewall.judge(&rules, &machine, &tcp(In, THERE, 40000, 80, ACK, 901, 102, 0), 1), Verdict::Pass);
    firewall.ended(Ip::V4(HERE), 40000, Ip::V4(THERE), 80, 2);
    assert_eq!(state_of(&firewall, 2), ["closed"]);
    let _ = firewall.judge(&rules, &machine, &tcp(In, THERE, 40000, 80, ACK, 901, 102, 0), 3);
    assert_eq!(state_of(&firewall, 3), ["closed"]);
}
