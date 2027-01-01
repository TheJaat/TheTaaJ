# A stateful firewall for the network service (firewall-1, K305)

*Design note · MaK-WSL, 2027-01-01 (`firewall-1`). The full OS audit (`os-audit-1`, `docs/audit/full-os-audit.md`, networking) found: "Firewall: partial. `netfilter.rs` (entry 280): incoming by network, protocol, port. Not stateful; no outgoing rules." The user approved building it. This note comes first, and is reviewed (including an adversarial round) before the code.*

## 1. What there is today (K56, entry 280)

- `net/src/stack.rs`: `Rule { from, prefix, protocol, port }`, at most 16, kept in `Tables` (the read-mostly tables every shard thread has a copy of, K203). `receive_ip` drops any whole IPv4 packet a rule matches (`Why::Filtered`), before it is handed to a shard; `receive_ip6` applies the rules "from anywhere" to IPv6 too (never to ICMPv6).
- The requests FilterSet 6 and FilterGet 7 (`idl/net.idl`), FilterSet only on "net.admin" (the network service serves it, init hands it out; `netfilter`, `route`, `httpd`, `tcpecho`, `udpecho`, `timesync`, `netsurvive` are given it as their "net" by their manifests).
- `netfilter` lists, adds (`drop FROM [tcp|udp|icmp] [PORT]`) and clears rules; `netfilter loss` is K35's lossy wire. Nothing is kept across a restart.
- `netinfo` counts what was filtered.

So: incoming only, every packet judged alone, no outgoing rules, no state, nothing kept.

## 2. What this is, and what it is not

**A host firewall.** The network service is the only stack on the machine and it does not forward between interfaces (a packet not for this machine is `NotForUs`). So there is no FORWARD chain: every packet is either *in* (to this machine) or *out* (from it). Loopback (this machine to itself, `Route::Local`) is never filtered.

**Where it runs.** Inside the stack (`net::firewall`, a pure, host-tested module; `stack.rs` calls it), on whichever thread handles the packet. No new process, no new copy.

## 3. The model

Every packet not on loopback, in order:

1. **Parsed as the stack parses it.** The firewall sees the transport the stack will act on, not the raw bytes:
   - IPv4 pieces are put together first (K34, overlapping pieces drop the packet) and the whole packet is judged; a piece alone is never judged or delivered.
   - IPv6: hop-by-hop, destination options and a routing header with no segments left are skipped by `ipv6::parse` exactly as the stack skips them; a fragment header drops the packet (the stack takes no IPv6 fragments); anything else unknown is dropped by the stack.
   - TCP and UDP are judged **after their checksum is checked** (in the same branch that hands them to TCP or to a socket). A segment with a wrong sum never changes a flow's state: otherwise a forged RST with a bad sum would close the firewall's flow while the stack ignored it (Linux has `nf_conntrack_checksum` for the same reason).
2. **Classified** against the flow table (section 4): *new*, *established* (a flow exists and this packet fits it), *related* (an ICMP error quoting a packet of a flow; DHCP's and other answers to a datagram sent to a group, section 6) or *invalid* (a TCP segment that is not a SYN and has no flow, a RST outside the window, an ICMP error quoting nothing tracked). **Invalid is dropped**, before the rules.
3. **The rules**, in order, for the packet's direction: the first that matches decides - accept, drop or reject. Rules are judged on every packet, not only on a flow's first: a drop rule added for a network cuts its established flows as well (K56's rules did that, and `tcp64-test` relies on it: `netfilter drop 10.0.2.2 icmp` stops the answers to a ping).
   - An accept rule with a limit counts only new flows; past the limit the packet is dropped (counted "limited").
4. **No rule matched:** established and related pass; a new flow meets the policy:
   - **out: accepted**;
   - **in: dropped**, except the implicit allows (section 6) and the listeners allowed by the listener policy (section 5).
5. **Accepted** packets create or update their flow. A new flow that finds no room is **dropped** (fail closed, section 4.4).

Every drop and reject is counted (per rule, and by cause), and logged at a limited rate (section 8).

### 3.1 Rules

```
Rule {
  direction: In | Out,
  interface: any | N            (the stack's interface numbers; a WireGuard tunnel is one more),
  protocol:  any | tcp | udp | icmp (IPv4's) | icmp6,
  from, to:  any | IPv4/prefix | IPv6/prefix   (a rule with an IPv4 network never matches IPv6, and the other way),
  sport, port: a range of ports (TCP and UDP only: a rule with a port never matches anything else),
  action:    accept | drop | reject,
  limit:     none | N per second|minute|hour   (accept only: new flows),
  log:       whether a match is logged,
}
```

For `in`, `from` is the other machine and `to` this one; for `out` the other way round. `port` is the packet's destination port. At most `RULES_MAX` = 64; each has a counter of the packets it decided.

**Reject** answers, at most 20 a second for the machine (a token bucket, then plain drops): a TCP segment with a RST (as the stack refuses a segment for no connection); anything else with ICMP "port unreachable" (ICMPv6 code 4). Over `out`, drop and reject both mean the packet is not sent and the sender hears "unreachable" at once (`Sent::NoRoute`): there is nobody to send a RST to.

### 3.2 The old rules (K56)

`netfilter drop FROM [tcp|udp|icmp] [PORT]` makes the rule `in drop from FROM [protocol] [port PORT]` - K56's meaning exactly, since rules are judged on every packet. FilterSet (6) and FilterGet (7) keep working: FilterGet answers the rules that have K56's shape (in, drop, any interface, an IPv4 source or any, one destination port or none, no limit, no log); FilterSet replaces those and keeps the others after them. K56's IPv6 rule ("a rule from anywhere holds for IPv6 too, never ICMPv6") is kept: `from any` matches both families, and K56's `icmp` is IPv4's. settings-net-1's read-only page reads FilterGet and so still shows the drop rules; showing the rest is its follow-up (Not done).

## 4. Connection tracking

### 4.1 The flow

A flow is keyed from this machine's side: `(protocol, local address, local port or ICMP identifier, remote address, remote port)`, both addresses as IPv6 (IPv4 as `::ffff:a.b.c.d`). The packet's direction decides which end is local. A flow keeps: who opened it (in or out), its interface, its state, when it expires, the rules' generation (unused: rules are judged per packet), and for TCP each side's window tracking (4.2). Lookups are O(1): a hash table keyed by SipHash-2-4 (`net::siphash`) with a key from the kernel's random numbers (the stack's `secret`), so nobody on the wire can aim many flows at one chain.

### 4.2 TCP

The states (as Linux's conntrack names them, from the opener's view):

| state | entered when | timeout |
|---|---|---|
| SynSent | the opener's SYN | 30 s |
| SynSent2 | simultaneous open: the other side's own SYN (no ACK) while SynSent | 30 s |
| SynRecv | the answer's SYN+ACK | 30 s |
| Established | the opener's ACK of the SYN+ACK (or any ACK in SynRecv from the side that sent the first SYN) | 5 days |
| FinWait | the first FIN (either side) | 5 days, as Established: a half-closed connection may go on sending for hours; the flow ends with the stack's connection (S2) |
| CloseWait | the other side's ACK of it, no FIN yet | 5 days, as FinWait |
| LastAck | the second FIN | 30 s |
| TimeWait | the last FIN acknowledged | 2 min |
| Close | a RST in the window | 10 s |

- A retransmitted SYN (or SYN+ACK) keeps the state and renews the timeout.
- A SYN for a flow in TimeWait or Close starts a new flow (the rules and the policy judge it again, as any new flow).
- A SYN from the remote end while Established, or anything in the window the stack would answer with an ACK, passes to the stack, which is the authority on its own connection (RFC 5961's challenge ACK is the stack's).
- **Windows**, per side: `end` (the highest sequence number + length that side sent), `maxwin` (its largest window advertised, scaled by the scale it gave in its SYN), `scale`. A RST from the remote end is judged by `heard`, the number this machine last acknowledged (the stack's own `receive_next`; nothing from outside moves it - the code's fifth review): in the window if within `[heard - local.maxwin, heard + local.maxwin]`, and it closes the flow only at exactly `heard` (B2); outside the window it is invalid and dropped - it never reaches the stack either. Before anything is acknowledged from here, only a RST+ACK of this machine's SYN is taken. A RST from this machine closes its flow, but for the stack's RST without ACK in the handshake (tcp.rs `Reset::Reply`, the connection kept). The handshake is over when each side's SYN is acknowledged: the other side's by any ACK from here, this machine's by an ACK of exactly its number (the code's third to fifth reviews).
- Data outside the window is **not** dropped by the firewall (counted only): the stack decides what to do with it (usually an ACK). Enforcing the window on data is the stack's job; doubling it here would only break connections the stack accepts (retransmits after a lost ACK, zero-window probes).
- **Picking up (from this side only).** An outgoing segment that is not a SYN or RST and has no flow (after net restarted, or the flow expired while the stack's connection stayed) makes an Established flow: only this machine's own stack can make one, and it sends such a segment only for a connection it has. An incoming segment with no flow is never picked up.

### 4.3 UDP and ICMP

- **UDP**: a datagram makes a flow. Unanswered: 30 s. Once the other side has answered, *assured*: 2 min, renewed by each datagram.
- **A datagram to a group or to everyone** (a broadcast, 224.0.0.0/4, ff00::/8) makes a flow whose remote address is *any*, on its interface: an answer from any address on that interface, from the port it went to and to the port it came from, is *related* for 30 s. This is how DHCP's answers (from the server to port 68, the server not known before), and unicast answers to mDNS questions, pass.
- **ICMP and ICMPv6 echo**: the request makes a flow keyed by its identifier; the reply is established; 30 s.
- **ICMP errors** (IPv4 unreachable, time exceeded, parameter problem; ICMPv6 unreachable, packet too big, time exceeded, parameter problem) are *related* if the packet they quote is a flow's (the quoted packet went out from this machine: its source is local), else invalid. They never make a flow.

### 4.4 The table, its limit, and floods

- `FLOWS_MAX` = 4096 flows (about 400 KiB), in 16 stripes of 256, each behind its own lock (`net::sync::Mutex`), the stripe chosen by the same keyed hash. A stripe is full at 256.
- **Opening flows** (TCP not yet Established, UDP and echo not yet answered) are on a per-stripe list, oldest first. **Flows opened from outside may hold at most half of a stripe while opening**, and at most three quarters of it in all; past that, a new one from outside first takes the place of the oldest opening flow opened from outside; if there is none, it is dropped (counted "table full").
- A new flow from this machine takes a free place, else the oldest opening flow (from anywhere), else it is dropped, and the program sees "unreachable".
- **Established flows are never evicted**, only expired; flows that are over (LAST-ACK, TIME-WAIT, closed) are evicted like opening ones (the code's second review: forged SYNs to a port a rule opens, each answered RST, left closed flows that held every place). So a SYN flood, at any rate, from any addresses, can only recycle the opening half of the table: established flows and this machine's own new connections go on.
- **Fail closed:** no room means the packet is dropped, never passed untracked. A table that cannot be used is never "allow everything".
- Expiry: each stripe is swept on the stack's clock (`tick`, about every 100 ms, a stripe at a time, so each stripe every 1.6 s); a flow found expired on lookup is treated as absent.
- The stack's own limits are below the table's: 256 TCP connections, a backlog of 16 per port (`stack.rs`); so the table is never the first thing to fill in ordinary use.

## 5. Listeners: how sshd and servers are reached

A stateful default-deny would, taken alone, cut every server on the machine off from the network - the machine's `sshd` (K185), `httpd`, `tcpecho`, `udpecho` - and break remote access that works today. The decision:

**`listeners admin` (the default):** a new incoming TCP connection to a port that is listened on, or a new UDP datagram to a port bound by a socket, is allowed **when that listener or socket was made through "net.admin" or "net.ssh"**. Those names are given only by an administrator:
- "net.ssh" only to the machine's `sshd` service (`user/services/sshd.service`), which is off until an administrator runs `service enable sshd` (K185, the user's decision of 2026-12-22);
- "net.admin" only to the programs whose manifests say so (`httpd`, `tcpecho`, `udpecho`, ...), which only an administrator's shell grants (K108).

So starting such a server *is* the administrator's explicit allow. A listener made through plain "net" (a user's program, the personal `sshd -p 2222`, `debugserver`, `tlsserve`) is **not** reachable from the network until a rule opens its port; the service says so in the log, once per port: `[net] firewall: port 2222 is listened on through "net": closed to the network until an administrator allows it (netfilter in accept tcp port 2222)`. Remote access through the machine's sshd keeps working; a personal sshd needs one rule, and the log says which.

`netfilter listeners closed` turns this off (only rules open ports); `netfilter listeners all` opens every listener (the stack as it was before, for a machine behind another firewall).

The **default rules** (what a machine has with no `/etc/firewall`):

```
in accept icmp                            # IPv4 pings answered
in accept icmp6                           # IPv6 pings answered (Neighbour Discovery is implicit anyway, section 6)
```

No SSH rule: the machine's sshd listens through "net.ssh" and is let in by the listener policy. (The first draft had `in accept tcp port 22 limit 30/minute`; the review's S1: a limit for all sources together, counting forged SYNs, lets anyone shut every administrator out at half a packet a second. A per-source limit is Not done, section 12.) This guards against a port left open by mistake, not against a local user: any program with "net" can connect out to a relay.

## 6. The implicit allows (every one)

Judged after the rules (an administrator's rule can still drop them), before the policy:

1. **Loopback**: this machine to itself, never filtered.
2. **DHCP's answers** (UDP from port 67 to port 68): related to the DISCOVER/REQUEST this machine sent to everyone (section 4.3); a renewal sent to the server itself (dhcp-renew-1) is an ordinary UDP flow. No rule for port 68 is needed, and none is open to anyone who did not get a question.
3. **Neighbour Discovery**: ICMPv6 router advertisement, neighbour solicitation and advertisement (133-137) with hop limit 255 - the stack accepts them only so (RFC 4861: they cannot have crossed a router). Without them IPv6 does not work at all. Router solicitations and redirects are not taken by the stack, so they are dropped.
4. **mDNS** (mdns-1): UDP to port 5353 sent to the mDNS group (224.0.0.251, ff02::fb), or from an address on the network of the interface it came on. Unicast answers to this machine's own questions are related flows (4.3).
5. **ICMP errors** quoting a tracked flow (related, 4.3): so a connection hears "unreachable", and IPv6's "packet too big".
6. **ARP** is below IP and never filtered.

Nothing else comes in uninvited.

## 7. Outgoing

Accepted, unless an `out` rule says otherwise - per destination network, protocol, port range and interface. A blocked new flow is not sent; the program hears "unreachable" (`Sent::NoRoute`). IPv4 UDP datagrams in pieces are judged once, as the whole datagram, before they are cut up (a later piece has no ports).

## 8. Counters and the log

- Each rule: the packets it decided.
- The firewall: new flows accepted in and out; dropped by the policy, by rules, as invalid, over a limit, for no room; rejected; evicted opening flows; flows now, and of them opening.
- `netinfo`'s `filtered` stays: every drop by the firewall.
- **The log**: a drop or reject by the policy, or by a rule with `log`, is logged (`[net] firewall: dropped in tcp 10.0.2.2:40000 > 10.0.2.15:8080 on 0 (policy)`), at most 10 lines at once and one a second after that; the rest are counted and said once logging resumes (`... and 5321 more not logged`). The stack puts the lines on a bounded queue (32) in `Common`; the service prints them (to the log service, as all of `[net]`'s lines). `netfilter log off` stops the policy's lines (a rule's `log` still logs).

## 9. Persistence and the boot

- **Kept in `/etc/firewall`**, text, in `netfilter`'s own words, one rule or setting a line:
  ```
  # The firewall's rules, kept by netfilter (K305). Read by the network service at start.
  listeners admin
  log on
  in accept tcp port 22 limit 30/minute
  in accept icmp
  in accept icmp6
  ```
- **Written by `netfilter`**, after every change it makes, from what the service then says its rules are (so the file is what is in force): written to `/etc/firewall.new` and renamed over (as settingsd writes `/etc/settings`, term-13). `netfilter`'s manifest gets "files" for it; in a session whose files cannot write `/etc` (not an administrator's), it cannot change the rules either (no net.admin). If the write fails, the change is in force and `netfilter` says it is not kept. The network service itself keeps only "files.look" (read-only): a broken service cannot write its own rules file.
- **Why a file and not settingsd:** a setting is 256 bytes at most (`abi::settings::VALUE_MAX`); 64 rules are up to ~4 KiB. `/etc` is read-only to users (K108), written only in an administrator's session.
- **Read by the network service at start, before it listens to any card or asks DHCP.** From the moment the `Stack` exists, the built-in default (above) is in force; the file, if there is one, replaces it before the first frame is taken. If "files.look" is not there within 3 s (no disk, the file service slow), the built-in default stays, the service says so, and it reads the file again every 10 s until it can, once - unless an administrator set rules meanwhile.
- **A damaged file** (a line `netfilter` would not take, or more than 64 rules) is **fail closed**: no rules, `listeners closed` - only established, related and the implicit allows pass - and the log says which line. (Not the built-in default: that opens SSH, and the administrator's file may have meant to close it.) A file that is not there is not damaged: the built-in default.
- **A restart of the service** (K59, crash or `Restart`) reads the file again before it takes its sockets and listeners back.
- **The boot window**: the firewall is in the `Stack` from its first line, and the stack takes no frame before the file is read; nothing passes that the built-in default would not pass. Between the card driver starting and net listening to it, frames wait in the driver's ring or are dropped - nothing answers them.

## 10. The protocol (net.admin for every change)

New requests, numbered from 40 (35-39 left for the branches in flight: settings-net-1 has 32-34, mdns-1 30, net-fast-5 29, app-template-1 24-28; wireguard-1 not pushed):

- **FirewallSet 40** (net.admin): `policy` (u8: listeners 0 closed, 1 admin, 2 all; bit 7: log the policy's drops) and `rules` (FirewallRule::SIZE, 56 bytes each, RULES_MAX at most). Answered Status: OK, NOT_ALLOWED, NO_ROOM, BAD_REQUEST (a rule that does not check: a limit on a drop, a port without TCP/UDP, a prefix too long, a port range backwards).
- **FirewallGet 41**: answered FirewallRules: the policy, the rules, and each rule's counter (u64).
- **FirewallStatus 42**: answered FirewallCounts: the counters of section 8, flows now and opening, FLOWS_MAX.
- **FirewallFlows 43** `from: u32`: answered FirewallFlowList: the flows from that place in the table, as many as fit (FirewallFlow::SIZE each), and where to go on from (0: no more).

Reading (41-43) is allowed on "net": as `netinfo` shows the filter today, and as settings-net-1's page reads it. Only changing needs net.admin.

## 11. `netfilter`

Everything it did keeps working, with the same words and lines: `netfilter` (the rules; K56-shaped ones still as `netfilter: drop from 10.0.2.2/32 icmp`), `drop FROM [tcp|udp|icmp] [PORT]`, `clear` (no rules at all; the policy stays), `loss PERCENT`, and `netfilter: N rules` after a change. New:

```
netfilter in|out accept|drop|reject [on N] [tcp|udp|icmp|icmp6] [from NET] [to NET] [sport P[-Q]] [port P[-Q]] [limit N/second|minute|hour] [log]
netfilter insert K in|out ...    the same, as rule K (1 is first)
netfilter delete K
netfilter listeners admin|all|closed
netfilter log on|off
netfilter default                the built-in rules and policy again
netfilter status                 the policy, the counters, the flows
netfilter flows                  each flow tracked: protocol, state, ends, interface, time left
```

NET is `any`, an address, or address/prefix, IPv4 or IPv6. One parser (`net::firewall::text`) reads `netfilter`'s words, the file and tests' words alike; it is fuzzed on the host.

## 12. Not done here (and why)

- **Per-source rate limits** (SSH from one address): a limit is per rule, all sources together. A per-source table is itself something to flood (a SYN's source is free to forge), so it needs its own design.
- **Forwarding/NAT**: the stack does not forward.
- **Editing in Settings**: settings-net-1's page stays read-only and shows the drop rules (FilterGet); showing all rules (FirewallGet) is its follow-up.
- **Rules by program** (which program may connect out): the firewall sees ports, not programs. The capability ("net" or not) is that.
- **Per-interface policies** (a zone per interface): rules can name an interface; the policy is one for all.

## 13. What it costs

Measured before and after on `netstress64-test` and `netbench` (the journal says the numbers). Expected: per packet, one SipHash of 37 bytes, one uncontended stripe lock, the TCP window arithmetic, and the rules (none match-tested when a direction has no rules). No copy.

## 14. Tests

- **Host** (`net/src/firewall/tests.rs`): TCP's transitions (open, simultaneous open, retransmitted SYN and SYN+ACK, FIN both ways, RST in and out of the window, RST from here, TIME-WAIT reopened), timeouts with a fake clock, the table's limit and which flow is evicted, a SYN flood leaving established flows, UDP's and echo's flows, broadcast answers, ICMP errors related and not, the rules' matching (fuzzed rules and packets against a plain reference), the text (fuzzed: what is printed is read back the same; nothing panics), the old rules' mapping; in `stack.rs`, the firewall inside the stack (both directions, both families, fragments, loopback).
- **Boot, `firewall64-test`** (new): the machine on a wire to a Python program (QEMU's socket netdev, as `ip64-test`'s `wire.py`) that answers ARP and acts as the other machine: an unsolicited TCP SYN and UDP datagram get nothing; the machine's connection out works and its answers come in; `netfilter in accept tcp port 7` opens tcpecho... (a plain "net" listener) port; `in reject` answers a RST; `out drop to` stops a connection out; the rules are there after a reboot; a SYN flood (a few thousand SYNs from made-up sources) leaves the table under its limit and an established connection working; the counters and the log's drop lines.
- The existing boots: tcp64, netescape64, netstress64, netinfo64, lossy64, ip64, sshd64, aarch64-net, boot64.

## 15. Review (independent, with an adversarial round), 2027-01-01

An independent reviewer read this note against the code (read-only). Its findings, and what became of each. **B** = blocker, **S** = should fix.

- **B1, loopback can be faked.** Reassembled IPv4 packets come back on the loopback queue (`piece` pushes them as `looped`, on interface 0); and by address, a card may bring a source of this machine's own or 127/8, and `::1` is checked only by the card address. *Decision:* every frame carries its origin (card, reassembled from card N, this machine) through `Item::Frame` and `Passed`; only "this machine" is exempt; frames from a card with a source or destination in 127/8 or `::1`, or a source of this machine's own, are dropped. **Open: in the stack's part (not built yet).**
- **B2, RST closed a flow anywhere in the window**, where the stack believes only the exact number and answers the rest with a challenge ACK (RFC 5961). *Fixed in `firewall.rs`:* a RST from outside closes the flow only at the exact next number (or, while this machine's SYN waits, with the ACK of that SYN); one in the window but not exact passes to the stack with the flow unchanged; one outside is invalid. Host-tested.
- **B3, the listener policy needs who listened**, which neither the stack's `listening` nor K59's kept records (`listen.PORT`, `udp.PORT`) hold. *Decision:* the asker is kept with each listener and UDP socket and in the kept records (a new version of them); the stack gets a table of opened ports with who opened them. **Open (service part, not built).**
- **B4, existing tests break under `listeners admin`**: tcp64 (`cnet serve 8000`), sshd64 and git-ssh (personal sshd 2222), tls (`tlsserve 8443`), debugserver and lldb (1234) listen through plain "net"; and `netfilter drop` must go before `in accept icmp` for tcp64's ping check. *Decision:* each of those tests types `netfilter in accept tcp port N` first (an administrator's shell); K56's rules go first, as one block. **Open (with the boot tests).**
- **B5, flows nobody earned filled the table**: forged pings (under `in accept icmp`) and forged datagrams to an answering port made answered flows that could not be evicted; local flows had no cap. *Fixed in `firewall.rs`:* a ping in makes no flow; every flow opened from outside except an established TCP connection stays evictable, oldest first; flows opened from here hold at most three quarters of a stripe, so a quarter is always left for new flows from outside. Host-tested (`datagrams_from_outside_never_hold_their_place`, `a_full_table_fails_closed`).
- **S1, the default SSH limit was a denial-of-service lever** (30 a minute for all sources, forged SYNs count). *Fixed:* the default has no SSH rule; the machine's sshd is let in by the listener policy (net.ssh). A limit stays for administrators, with this caveat in `netfilter`'s words.
- **S2, timeouts against the stack's connections** (half-closed connections going quiet; established flows outliving the stack's keepalive). *Decision:* a TCP flow follows the stack's connection - when the stack frees it, the flow closes. **Open (stack part).**
- **S2b, picking up**: its stated reason (net restarts) was wrong - connections do not survive a restart. Kept only for a flow expired under a live connection; a SYN+ACK out with no flow rebuilds the inbound opening flow (counted from outside). Done so in `firewall.rs`.
- **S3, group flows opened any port to the link.** *Fixed:* answers to a datagram sent to a group or to everyone are related only for DHCP (68 to 67) and mDNS (5353), only from the interface's own network, and match any local address (DHCP's DISCOVER leaves from 0.0.0.0).
- **S4, mDNS's source address can be forged.** *Fixed:* the implicit allow also needs a TTL or hop limit of 255 (RFC 6762 11).
- **S5, lock order.** *Decision:* stripes, rule buckets, the rejects' bucket and the log are leaves after the stack's locks; the listener answer is read before a stripe is taken where it can be; a reject's answer is sent after the stripe is let go (the judge returns, the stack sends). Never two stripes at once.
- **S6, "the program hears unreachable at once" is false for TCP** (`tcp_connect` checks only the route). *Decision:* `tcp_connect` asks the firewall before it makes the connection; and a flow is written before its frame goes out. **Open (stack part).**
- **S7, judged once**: only in the checksum branch, on the thread that serves the packet (TCP after `away`, on the shard). **Decision, open (stack part).**
- **S8, a damaged file locks administrators out.** *Decision:* a version line; `netfilter` keeps `/etc/firewall.good`, the last the service accepted, and the service falls back to it; fail closed only if neither reads, said on the console. **Open.**
- **S9, the boot window opened SSH while the file could not be read.** Moot after S1 (no SSH rule in the default); and until the file is read or known absent, `listeners closed`. **Open (service part).**
- **S10, FirewallFlows on plain "net" shows everyone's connections.** *Decision:* net.admin only. **Open (protocol).**
- **S11, FilterSet reordered rules of K56's shape.** *Decision:* rules made through FilterSet are tagged and kept as one block, first; FilterGet answers at most 16. **Open (protocol).**
- **S12, every UDP port a net.admin program binds** (timesync's client ports too) would be opened; and net.ssh may listen on any port of 1024 or more. *Decision:* only a bind to a port asked by number opens; net.ssh listeners opened on 22 only. The listener policy guards against a port left open by mistake, not against a local user (any "net" program can connect out to a relay): said in section 5. **Open.**
- **S13, a FIN moves the state only in order.** **Open** (`firewall.rs` takes any FIN; the stack is the authority and an early FIN only shortens the flow's timeout).
- Minor: scale windows only when both SYNs had the option (done); IPv4 "too big" and parameter problem are not taken by the stack (section 6's words corrected here: ICMP errors never change a flow); never reject packets to a group (done: packets to a group are never answered by the stack) or from non-unicast sources; a fallback hash key when the kernel has no random numbers makes stripes guessable (to be said in the log); two administrators changing rules at once (a generation number, compare-and-set) - open.

Clean by the review: IPv4 fragments (put together first, overlaps drop the packet), IPv6 extension and fragment headers, the log's limits, hash flooding with the kernel's key, TSO/GRO joined segments (data only; SYN, FIN and RST always alone), reject's amplification (1:1, limited).
