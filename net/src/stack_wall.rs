//! The firewall inside the stack (K305, firewall-1; docs/design/firewall.md):
//! where `net::firewall` is asked, what it is told, and the stack's
//! requests for it - the rules in force, the ports opened and by whom,
//! the counts, the flows, the log.
//!
//! Off until `set_firewall` (a `Stack` made for a test judges nothing,
//! as before K305); the network service sets it before it listens to any
//! card. Once on:
//!   - a packet in is judged where the stack has checked its sum - TCP
//!     on the thread that serves its connection, after `away` (judged
//!     once, review S7), UDP and ICMP on the control path (an ICMP error
//!     about a connection another thread serves is judged there, not
//!     again when handed over) - and only if
//!     it came from a card or was put together from a card's pieces;
//!     what this machine sent itself (`Route::Local`) never is;
//!   - a packet out is judged in `Way::dispatch_written`, its flow made
//!     before the frame goes (review S6), and a connection out in
//!     `tcp_connect` first, so that its program hears "unreachable" now;
//!   - frames from a card claiming to be from this machine (its own
//!     addresses, 127/8, ::1) or to 127/8 or ::1 are dropped (review B1).
//!
//! Locks (review S5): the firewall's (a stripe, a rule's bucket, the
//! rejects', the log) are taken after any of the stack's and let go
//! before anything is sent; with a stripe held, `Host::opened` takes
//! `Common::opened`, which is never held while a stripe is taken.

use super::{Common, Received, Stack, Tables, Why};
use crate::firewall::{self, Config, Counts, Direction, FlowView, Host, Kind, Opened, Packet, RuleSet, Verdict, TCP, UDP};
use crate::wire::tcp;
use crate::{Ip, Ipv4};
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

/// What the firewall asks of the stack, from its tables and `Common`.
pub(super) struct StackHost<'a> {
    pub tables: &'a Tables,
    pub common: &'a Common,
}

impl Host for StackHost<'_> {
    fn opened(&self, protocol: u8, port: u16) -> Opened {
        match self.common.opened.lock().get(&(protocol, port)) {
            Some([admin, _]) if *admin > 0 => Opened::Admin,
            Some([_, net]) if *net > 0 => Opened::Net,
            _ => Opened::No,
        }
    }

    fn on_link(&self, on: usize, remote: Ip) -> bool {
        match remote {
            // An interface with no address yet (DHCP's first answer, K30)
            // has no network to be outside of: whatever answers on it is
            // on its link.
            Ip::V4(remote) => self.tables.interfaces.get(on).is_some_and(|config| config.address == Ipv4::NONE || config.prefix == 0 || config.address.same_network(remote, config.prefix)),
            Ip::V6(remote) => remote.is_link_local() || self.tables.six.get(on).is_some_and(|six| six.addresses.iter().any(|a| a.address.same_network(remote, a.prefix))),
        }
    }
}

impl Stack {
    /// The firewall on, with `config` (checked: Err says why not).
    pub fn set_firewall(&mut self, config: Config) -> Result<(), &'static str> {
        config.check()?;
        self.tables_mut().firewall = Some(Arc::new(RuleSet::new(config)));
        self.walled = true;
        Ok(())
    }

    /// The rules and policy in force, with each rule's count; None while
    /// the firewall is off.
    pub fn firewall(&self) -> Option<(Config, Vec<u64>)> {
        self.tables.firewall.as_ref().map(|set| (set.config.clone(), set.hits()))
    }

    pub fn firewall_counts(&self) -> Counts {
        self.common.firewall.counts()
    }

    /// The flows from place `from`, at most `most` (`Firewall::flows`).
    pub fn firewall_flows(&self, from: usize, most: usize, now: u64) -> (Vec<FlowView>, Option<usize>) {
        self.common.firewall.flows(from, most, now)
    }

    /// The firewall's log lines waiting, for the service to print.
    pub fn take_firewall_log(&self) -> Vec<String> {
        self.common.firewall.take_log()
    }

    /// `port` of `protocol` (TCP: listened on; UDP: a socket bound to it)
    /// opened (`open`) or let go, through "net.admin" or "net.ssh"
    /// (`admin`) or "net" - what the listener policy asks (review B3).
    pub fn set_opened(&self, protocol: u8, port: u16, admin: bool, open: bool) {
        let mut opened = self.common.opened.lock();
        let counts = opened.entry((protocol, port)).or_insert([0, 0]);
        let count = &mut counts[usize::from(!admin)];
        *count = if open { count.saturating_add(1) } else { count.saturating_sub(1) };
        if *counts == [0, 0] {
            opened.remove(&(protocol, port));
        }
    }

    /// Who holds `port` of `protocol` open.
    pub fn opened(&self, protocol: u8, port: u16) -> Opened {
        StackHost { tables: &self.tables, common: &self.common }.opened(protocol, port)
    }

    /// Whether the packet being received is to be judged: the firewall
    /// is on, and it came from a card (or from a card's pieces).
    fn judging(&self) -> Option<&Arc<RuleSet>> {
        self.tables.firewall.as_ref().filter(|_| !self.receiving_own)
    }

    /// A packet in, from a card, claiming this machine as its source, or
    /// 127/8 or ::1 at either end (review B1): never from a wire.
    /// (`error_from_loopback`: an ICMPv4 error, which may come from 127/8
    /// - QEMU's user network sends them so.)
    pub(super) fn spoofed(&self, source: Ip, destination: Ip, error_from_loopback: bool) -> bool {
        if self.judging().is_none() {
            return false;
        }
        let loopback = |ip: Ip| match ip {
            Ip::V4(v4) => v4.0[0] == 127,
            Ip::V6(v6) => v6.is_loopback(),
        };
        let own = match source {
            Ip::V4(v4) => v4 != Ipv4::NONE && self.tables.interfaces.iter().any(|config| config.address == v4),
            Ip::V6(v6) => !v6.is_unspecified() && self.tables.is_mine6(v6),
        };
        (loopback(source) && !error_from_loopback) || loopback(destination) || own
    }

    /// Judges a packet in; Pass if the firewall is off or it is this
    /// machine's own.
    pub(super) fn judge_in(&self, packet: &Packet, now: u64) -> Verdict {
        let Some(set) = self.judging() else { return Verdict::Pass };
        let host = StackHost { tables: &self.tables, common: &self.common };
        self.common.firewall.judge(set, &host, packet, now)
    }

    /// An ICMP or ICMPv6 message in (`payload` its bytes, checked), from
    /// `from` to `to`: None to go on, or what to return.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn judge_icmp<'a>(&mut self, protocol: u8, from: Ip, to: Ip, payload: &[u8], group: bool, hop_limit: u8, now: u64) -> Option<Received<'a>> {
        self.judging()?;
        // Judged on the control path before it was handed over.
        if self.receiving_passed {
            return None;
        }
        let packet = firewall::read_transport(Direction::In, self.receiving_on, protocol, to, from, payload, group, hop_limit);
        // From 127/8 off a card, only an error that quotes one of this
        // machine's flows (`spoofed` let it this far): one whose quote
        // cannot be read would be "other ICMP", which `in accept icmp`
        // lets in (the second code review).
        let from_loopback = matches!(from, Ip::V4(v4) if v4.0[0] == 127) && !self.receiving_own;
        if from_loopback && !packet.as_ref().is_some_and(|packet| matches!(packet.kind, firewall::Kind::Error(_))) {
            return Some(Received::Dropped(Why::Filtered));
        }
        let packet = packet?;
        match self.judge_in(&packet, now) {
            Verdict::Pass => None,
            Verdict::Drop(_) | Verdict::Reject(_) => Some(Received::Dropped(Why::Filtered)),
        }
    }

    /// A UDP datagram in, its sum checked: None to go on, or what to
    /// return - a reject answered "port unreachable" (`packet` is the IP
    /// packet, as `refuse_udp` takes it).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn judge_udp<'a>(&mut self, from: Ip, to: Ip, from_port: u16, to_port: u16, group: bool, hop_limit: u8, packet: &[u8], now: u64, wire: &mut dyn super::Wire) -> Option<Received<'a>> {
        self.judging()?;
        let seen = Packet { direction: Direction::In, on: self.receiving_on, protocol: UDP, local: to, remote: from, local_port: to_port, remote_port: from_port, kind: Kind::Udp, group, hop255: hop_limit == 255 };
        match self.judge_in(&seen, now) {
            Verdict::Pass => None,
            Verdict::Drop(_) => Some(Received::Dropped(Why::Filtered)),
            Verdict::Reject(_) => {
                self.refuse_udp(packet, now, wire);
                Some(Received::Dropped(Why::Filtered))
            }
        }
    }

    /// A TCP segment in, its sum checked, on the thread that serves it:
    /// whether it goes on to its connection. A reject answered with a
    /// RST, as the stack refuses a segment for no connection.
    pub(super) fn judge_tcp(&mut self, from: Ip, to: Ip, segment: &tcp::Segment<'_>, now: u64, wire: &mut dyn super::Wire) -> bool {
        if self.judging().is_none() {
            return true;
        }
        let packet = Packet {
            direction: Direction::In,
            on: self.receiving_on,
            protocol: TCP,
            local: to,
            remote: from,
            local_port: segment.destination_port,
            remote_port: segment.source_port,
            kind: Kind::Tcp(tcp_of(segment)),
            group: false,
            hop255: false,
        };
        match self.judge_in(&packet, now) {
            Verdict::Pass => true,
            // (Counted as filtered where the drop is returned.)
            Verdict::Drop(_) => false,
            Verdict::Reject(_) => {
                let s = self.shard_of_ends(to, segment.destination_port, from, segment.source_port);
                if let Some((shard, mut way)) = self.shard(s) {
                    shard.refuse(&mut way, from, segment, now, wire);
                }
                false
            }
        }
    }

    /// A connection out from `local_port` to `remote`:`remote_port`,
    /// starting at `first`, asked of the firewall before it is made
    /// (review S6): false if its SYN would not be let out. The SYN's
    /// flow is made now; the SYN itself then fits it.
    pub(super) fn may_connect(&self, local_port: u16, remote: Ip, remote_port: u16, first: u32, now: u64) -> bool {
        let Some(set) = self.tables.firewall.as_ref() else { return true };
        if self.is_mine_ip(remote) {
            return true;
        }
        // (As the SYN will go: from the address its shard sends from, out
        // of the interface the routes say - the same flow.)
        let on = self.interface_for(remote).unwrap_or(0);
        let syn = firewall::Tcp { flags: firewall::SYN, sequence: first, acknowledgment: 0, window: 0, scale: None, length: 1 };
        let packet = Packet { direction: Direction::Out, on, protocol: TCP, local: self.tables.source_for(remote, None), remote, local_port, remote_port, kind: Kind::Tcp(syn), group: false, hop255: true };
        let host = StackHost { tables: &self.tables, common: &self.common };
        self.common.firewall.judge(set, &host, &packet, now) == Verdict::Pass
    }
}

/// TCP's part of a segment, as the firewall reads it.
pub(super) fn tcp_of(segment: &tcp::Segment<'_>) -> firewall::Tcp {
    let flags = segment.flags;
    let length = segment.payload.len() as u32 + u32::from(flags & firewall::SYN != 0) + u32::from(flags & firewall::FIN != 0);
    firewall::Tcp { flags, sequence: segment.sequence, acknowledgment: segment.acknowledgment, window: segment.window, scale: segment.options.window_scale, length }
}

/// A packet out, in `Way::dispatch_written` (`ip`: from its IP header
/// on, out of interface `on`): whether it may go. Its flow is made or
/// moved on here, before the frame goes.
pub(super) fn judge_out(tables: &Tables, common: &Common, ip: &[u8], on: usize, now: u64) -> bool {
    let Some(set) = tables.firewall.as_ref() else { return true };
    let Some(packet) = firewall::read_out(ip, on) else { return true };
    let host = StackHost { tables, common };
    common.firewall.judge(set, &host, &packet, now) == Verdict::Pass
}

/// The firewall's hash key from the stack's secret: two different
/// hashes of it, so that the flow table's buckets cannot be chosen from
/// outside (a flood aimed at one chain), and its key is not the one the
/// stack's own tables use.
pub(super) fn key_of(secret: &[u8; super::SECRET]) -> [u64; 2] {
    use crate::siphash::siphash24;
    [siphash24(&[0x6669_7265, 0x7761_6c6c], secret), siphash24(&[0x7761_6c6c, 0x6669_7265], secret)]
}
