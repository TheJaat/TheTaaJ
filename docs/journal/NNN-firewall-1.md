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
- `net/src/stack_wall.rs` (new) and `net/src/stack.rs`, `stack6.rs` - the firewall inside the stack (Not done item 1):
  - `Tables::firewall` (`Option<Arc<RuleSet>>`, off until `set_firewall`: a test's stack judges nothing, as before) replaces K56's rule list; `Common` holds the `Firewall` (its key two SipHash-2-4 hashes of the stack's secret, at `seed`; swept a stripe a tick on the control path) and `opened`, each TCP port listened on and UDP port bound with how many through "net.admin"/"net.ssh" and through "net" (the listener policy's `Host::opened`; filled by the service, item 2).
  - Packets in are judged where their sum has been checked: ICMP and ICMPv6 (before echo, errors and Neighbour Discovery are looked at), UDP (a reject answered "port unreachable"), TCP just before its connection sees it - on the thread that serves it, after `away`, so once (S7); a reject answered with the RST the stack sends for no such connection (`Shard::refuse`, split from `Shard::receive` for it).
  - Each frame's origin is carried (B1): `Item::Frame` has `own`, true only for what `Way::dispatch_written` loops back (`Route::Local`); a packet put together from a card's pieces (K34, `piece`) goes on the queue as `push_whole`, with the card's interface, not own, and is judged as the card's. The service takes looped frames by `take_looped_from` and gives them back by `receive_as` with their origin (`net.rs`'s `frame_as`). With the firewall on, a frame from a card whose source is this machine's address, or whose source or destination is 127/8 or ::1, is dropped before anything else (`spoofed`).
  - Packets out are judged in `Way::dispatch_written`, once routed and before the neighbour lookup, for unicast, broadcast and group alike; loopback never. A datagram in pieces is judged by its first (it has the ports); refused, no more are sent. `tcp_connect` asks first (`may_connect`, S6): a connection the rules would not let out fails at once with `NoRoute`.
  - A TCP flow is closed (10 s) when the stack frees its connection (`Firewall::ended`, S2); so FIN-WAIT and CLOSE-WAIT keep the established timeout (5 days) rather than 2 min and 1 min - a half-closed connection may send for hours, and the stack, not a timer, says when it is over.
  - Locks (S5): the firewall's are taken after the stack's and never while sending; `Common::opened`, taken under a stripe's lock by `Host::opened`, is a leaf.
  - FilterSet/FilterGet (K56) keep working: `set_filter` replaces the firewall's leading run of K56-shaped rules and keeps the rest (S11); `filter` reads them back. On a test's stack with the firewall off, K56 rules turn it on with everything else let in, and no rules turn it off again.
- `user/src/bin/net.rs` - the service's part (Not done item 2):
  - Who opened each port (B3): a listener remembers whether it was made through "net.admin", or through "net.ssh" on port 22 (S12: "net.ssh" may listen on any port of 1024 or more, as "net" may); a UDP socket whether it was bound through "net.admin" and whether by number (S12: a port bound as "any free one" is a client's, and is never opened). Each is told to the stack (`set_opened`) when made, taken back (K59) or let go. K59's records carry it: `udp.PORT` has a second byte (bit 0 admin, bit 1 by number), `listen.PORT` a sixth (admin); a record from a service before K305 is taken back as "net", by number.
  - A port opened by a plain "net" program that the rules and policy keep closed from outside is said once on the console, with the words that open it (`netfilter in accept tcp port N`).
  - `/etc/firewall` (section 9): the firewall is on from before the first frame, with the built-in rules and `listeners closed` (S9); the file is read at once, waiting up to 3 s for the file service; not there, it is looked for again every 10 s (waiting 100 ms each time, the loop waiting on it) until it answers, once. A file not there: the built-in rules. A damaged one: said, with its line, and `/etc/firewall.good` (the last good one, netfilter's, S8) taken instead; if that does not read either, fail closed. Rules set by an administrator (FilterSet, now; FirewallSet, item 3) before the file could be read settle it: the file is not read over them, and the listener policy is the built-in one.
  - The firewall's log printed, as `[net] firewall: ...`, at each of the service's ticks.
  - The stack's `on_link`: an interface with no address yet has no network to be outside of, so DHCP's first answer - from the server, to everyone - is let in by the DISCOVER's group flow (found by the new host test; without it every boot's DHCP would have failed).

## Not done

The firewall is **not yet in force**: nothing calls `net::firewall` yet. What remains, in order (the design's section 15 says which review finding each answers):

1. ~~The stack's part~~: done, above.
2. ~~The service's part~~: done, above; the four requests (40-43) are served with item 3.
3. **ABI and protocol**: `kernel/abi` constants, `idl/net.idl`, `protocols/` regenerated, `taaj::net` client calls.
4. **`netfilter`**: the new words, `status`, `flows`, `listeners`, `log`, `insert`, `delete`, `default`; writing `/etc/firewall`; its manifest gets "files".
5. **The tests that listen through plain "net"** type `netfilter in accept tcp port N` first (B4): tcp64 (`cnet serve 8000`), sshd64, git-ssh, tls, debugserver, lldb.
6. **`firewall64-test`** (the design's section 14) and the existing net boots; the per-packet cost on netstress64 and netbench, before and after.
7. settings-net-1's page reads FilterGet and keeps showing the drop rules; showing every rule (FirewallGet) is its follow-up.
8. A FIN moves the state only in order (S13); a per-source rate limit; a generation number for FirewallSet (two administrators at once).

## Bugs

- **DHCP's first answer would have been dropped** (found by the host test `the_firewall_lets_dhcp_answer_before_there_is_an_address`, before any boot). *Evidence:* the server's OFFER, to everyone, judged `Drop(Policy)`. *Cause:* the group answer is let in only from the interface's own network (review S3), and `StackHost::on_link` said "no" for an interface with no address yet - which is every interface when DHCP first asks. *Fix:* an interface with no address has no outside: anything answering on it is on its link. *Proof:* the test passes; a datagram to port 68 from another network, once the address is set, is still dropped.

None found in running code: nothing here runs on TheTaaJ yet. The review's findings against the design (section 15) are design corrections, not bugs: B2 (a RST in the window closed a flow the stack kept), B5 (flows nobody earned filled the table), S1 (the default SSH limit a denial-of-service lever), S3 (group answers opening any port), S4 (mDNS by a forgeable source) are fixed in `firewall.rs` and host-tested; the rest are open, above.

## Tests

- Host: `cargo test --lib firewall` in `net/`, 28 tests: a connection out and its answers through FIN; nothing uninvited in (every flag combination without a flow is invalid); listeners by who made them, in each listener mode; simultaneous open; retransmitted SYN and SYN+ACK keeping state and renewing the timeout; RST outside the window (dropped), near it (to the stack, flow unchanged), exact (closes); RST from here; a refused SYN believed only with the right ACK; a new SYN after the end judged again; picking up from this side only; timeouts on a made-up clock and the sweep; UDP answers, DHCP's group answers (interface, port, time); mDNS; echoes and ICMP errors related or not; rules before state (K56's ping case), out rules, rejects within the machine's limit; a limit counting new flows only; a 100 000-SYN flood from made-up sources leaving 200 established connections working and the table within its limits; a full table failing closed; datagrams from outside never holding their place, and a local sprayer leaving room for connections in; IPv6 and the families apart; rule matching against a plain reference (20 000 fuzzed rules and packets); words and bytes read back (20 000 fuzzed rules, a file of 64); words that are not rules; 50 000 garbage lines and byte strings never panicking; K56's rules; packets out read from their bytes; the log's limit. `cargo clippy --all-targets` clean for the module.
- Host, the stack (`cargo test` in `net/`, 257 tests, all passing; four new): `the_firewall_keeps_out_what_nobody_asked_for` (a SYN to a port listened on through "net" dropped with no RST; a datagram nobody asked for and a segment of no connection dropped silently; through "net.admin" the connection is made; a rule opens a port for "net"; reject answers RST+ACK and "port unreachable"; spoofed own-address and 127/8 frames dropped), `the_firewall_lets_answers_in_and_blocks_out` (a connection out and its SYN+ACK; `out drop` failing `tcp_connect` at once and `out reject` a datagram, nothing on the wire; rule counters), `the_firewall_lets_dhcp_answer_before_there_is_an_address` (the DISCOVER from 0.0.0.0, the server's answer to everyone let in; a datagram to port 68 from another network later dropped), `this_machine_to_itself_is_never_judged_but_its_pieces_from_a_card_are` (a connection to itself under `Config::closed`; a datagram in two pieces from the peer put together, not own, and dropped).
- The service (`user/`, `cargo check --release --bin net`) builds with the origin carried. No boot yet.

## Testing note

On MaK-WSL, 2027-01-01: `net` host tests of the module (28 passed) and clippy; no boot test (nothing on TheTaaJ changed in behaviour).
