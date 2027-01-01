# firewall-1: a stateful firewall (K305) - the design, reviewed, and its core, host-tested

## Why

The full OS audit (`os-audit-1`, `docs/audit/full-os-audit.md`, networking) found the firewall partial: K56's `netfilter` (entry 280) drops incoming packets by source network, protocol and port, judging each packet alone; nothing is tracked, nothing goes out filtered, nothing is kept across a restart. The user approved a stateful firewall. This branch is its first two steps: the design, reviewed with an adversarial round, and the core as a pure module that the stack will call.

## The design

`docs/design/firewall.md`. In short:

- A host firewall inside the network service's stack (it forwards nothing). Per packet: classified against the tracked flows (new, established, related, invalid - invalid dropped); then the rules for its direction, first match decides (accept, drop, reject; judged on every packet, as K56's were); then, with no rule, established and related pass, new flows out pass, new flows in only by an implicit allow or the listener policy; a new flow with no room is dropped (fail closed).
- **Default policy:** in dropped unless established, related or allowed; out allowed; loopback never filtered. Default rules: `in accept icmp`, `in accept icmp6`. **Listener policy `listeners admin`:** a listener or socket made through "net.admin" or "net.ssh" is reachable (an administrator started it: the machine's sshd is off until `service enable sshd`); one made through plain "net" needs a rule (`netfilter in accept tcp port N`), and the service says so once per port.
- **Implicit allows (all of them):** loopback; DHCP's answers (related to the DISCOVER/REQUEST sent to everyone, from the interface's network only); Neighbour Discovery (ICMPv6 133-137, hop limit 255); mDNS (UDP 5353 to its group or from the interface's network, TTL/hop limit 255); ICMP errors quoting a tracked flow; ARP (below IP).
- **Tracking:** TCP's states from SYN to TIME-WAIT with windows (a RST from outside closes a flow only at the exact next number, as the stack believes it), UDP (30 s unanswered, 2 min answered), echo, answers to DHCP and mDNS groups, ICMP errors. 4096 flows in 16 stripes of 256, each its own lock, keyed SipHash-2-4 with the stack's secret. Flows from outside hold at most half a stripe opening and three quarters in all; every flow from outside but an established TCP connection is evictable, oldest first; flows from here at most three quarters. Established connections are never evicted; a SYN flood recycles only the evictable part.
- **Persistence:** `/etc/firewall`, in `netfilter`'s words, written by `netfilter` (write then rename), read by the service before it listens to any card.
- **Protocol:** FirewallSet 40, FirewallGet 41, FirewallStatus 42, FirewallFlows 43 (35-39 left for branches in flight; 29-34 are taken on origin's branches - net-fast-5, mdns-1, settings-net-1, app-template-1). FilterSet 6 and FilterGet 7 keep K56's meaning.

## What changed

- `docs/design/firewall.md` (new): the design, and section 15, the review's findings and what became of each.
- `net/src/firewall.rs` (new): `Firewall` (the flow table, its counters, the log queue with its limit, the rejects' limit), `RuleSet` (the rules, each with its counter and limit), `Rule` (matching, checking, K56's shape, 56-byte form), `Policy`, `Config` (the default, and `closed` for a damaged file), `Packet` and `read_out`/`read_transport` (the firewall's view of a packet), `FlowView` (56-byte form, for `netfilter flows`).
- `net/src/firewall/text.rs` (new): one parser and printer for `netfilter`'s words and `/etc/firewall`.
- `net/src/firewall/tests.rs` (new): 28 host tests.
- `net/src/lib.rs`: the module.

## Not done

The firewall is **not yet in force**: nothing calls `net::firewall` yet. What remains, in order (the design's section 15 says which review finding each answers):

1. **The stack's part** (`net/src/stack.rs`, `stack6.rs`): the judge in the checksum branches (TCP on its shard, after `away`: judged once, S7), in `Way::dispatch_written` for packets out (UDP pieces judged once as the whole datagram), in `tcp_connect` (S6); each frame's origin carried through `Item::Frame` and `Passed`, only this machine's own exempt, spoofed loopback and own-source packets from a card dropped (B1); a TCP flow closed when the stack frees its connection (S2); rejects answered after the stripe is let go (S5); `Tables` holding an `Arc<RuleSet>`; K56's `Rule` replaced.
2. **The service's part** (`user/src/bin/net.rs`): who opened each listener and UDP socket, kept in K59's records too (B3, S12); `/etc/firewall` read before any card is listened to, `listeners closed` until it is read or known absent (S9), `/etc/firewall.good` as the fallback (S8); the log queue printed; the four requests, FirewallFlows on net.admin only (S10); FilterSet's rules kept as one block first (S11).
3. **ABI and protocol**: `kernel/abi` constants, `idl/net.idl`, `protocols/` regenerated, `taaj::net` client calls.
4. **`netfilter`**: the new words, `status`, `flows`, `listeners`, `log`, `insert`, `delete`, `default`; writing `/etc/firewall`; its manifest gets "files".
5. **The tests that listen through plain "net"** type `netfilter in accept tcp port N` first (B4): tcp64 (`cnet serve 8000`), sshd64, git-ssh, tls, debugserver, lldb.
6. **`firewall64-test`** (the design's section 14) and the existing net boots; the per-packet cost on netstress64 and netbench, before and after.
7. settings-net-1's page reads FilterGet and keeps showing the drop rules; showing every rule (FirewallGet) is its follow-up.
8. A FIN moves the state only in order (S13); a per-source rate limit; a generation number for FirewallSet (two administrators at once).

## Bugs

None found in running code: nothing here runs on TheTaaJ yet. The review's findings against the design (section 15) are design corrections, not bugs: B2 (a RST in the window closed a flow the stack kept), B5 (flows nobody earned filled the table), S1 (the default SSH limit a denial-of-service lever), S3 (group answers opening any port), S4 (mDNS by a forgeable source) are fixed in `firewall.rs` and host-tested; the rest are open, above.

## Tests

- Host: `cargo test --lib firewall` in `net/`, 28 tests: a connection out and its answers through FIN; nothing uninvited in (every flag combination without a flow is invalid); listeners by who made them, in each listener mode; simultaneous open; retransmitted SYN and SYN+ACK keeping state and renewing the timeout; RST outside the window (dropped), near it (to the stack, flow unchanged), exact (closes); RST from here; a refused SYN believed only with the right ACK; a new SYN after the end judged again; picking up from this side only; timeouts on a made-up clock and the sweep; UDP answers, DHCP's group answers (interface, port, time); mDNS; echoes and ICMP errors related or not; rules before state (K56's ping case), out rules, rejects within the machine's limit; a limit counting new flows only; a 100 000-SYN flood from made-up sources leaving 200 established connections working and the table within its limits; a full table failing closed; datagrams from outside never holding their place, and a local sprayer leaving room for connections in; IPv6 and the families apart; rule matching against a plain reference (20 000 fuzzed rules and packets); words and bytes read back (20 000 fuzzed rules, a file of 64); words that are not rules; 50 000 garbage lines and byte strings never panicking; K56's rules; packets out read from their bytes; the log's limit. `cargo clippy --all-targets` clean for the module.
- No boot: the firewall is not called yet.

## Testing note

On MaK-WSL, 2027-01-01: `net` host tests of the module (28 passed) and clippy; no boot test (nothing on TheTaaJ changed in behaviour).
