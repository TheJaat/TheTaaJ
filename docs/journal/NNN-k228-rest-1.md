# K228's rest, k228-rest-1: a shard thread per queue pair, RSS, steps 2 and 6, and K203's four shards made to pass tcp64

*Journal entry · TheJat-WSL/network, 2026-12-27. Branch `k228-rest-1` in TheTaaJ, from origin/big-net-pool-1 (61b1d0e08: K203's network service on several threads, built on stack-night-2). TheKernel: branch `k228-rest-1` from the commit big-net-pool-1 points to (08de3a2d).*

## Step 0: what was really left

- **K228's row** (docs/items/era-13.md), read in full. Done: steps 0 and 5 (`k228-1`), step 1 (K210, entry 697), step 3 (`k228-2`, `k228-tso64-1`, `k228-rx-1`, `k228-notes-1`), the A/B over the tap (`m6-sched-1`), and step 4's driver half (`k228-mq-1`: nic drives up to 4 queue pairs, opt-in with `nic.queues=N`). The row's own "Left": "K203's threads, one per pair (net's shard = `pair_for_flow`), then several pairs by default; the CPU count, the DMA budget on restarts, RSS (the host's tap picks the receive queue), steps 2 and 6".
- **Journals read**: 691 k228-step0-note, 1126 k228-1, 1216 k228-2, 1252 k228-tso64-1, 1253 k228-rx-1, 1291 k228-notes-1, NNN-k228-mq-1, and K203's: NNN-k203-split-1, NNN-k203-threads-1, NNN-k203-threads-2, NNN-big-net-pool-1, and the design note `docs/design/net-per-connection.md`.
- **Branches**: `git branch -r | grep -i 'k228\|net-pool'` lists k228-1, k228-2, k228-mq-1, k228-notes-1, k228-rx-1, k228-step0-note, k228-tso64-1 and big-net-pool-1. All the k228 ones are in big-net-pool-1 (through stack-night-2); big-net-pool-1 is not on origin/main. Nothing else has multi-queue, RSS or per-pair work.
- **What the code says, against the rows**:
  - K203 step 5 (k203-threads-2) is half built: each shard thread **sends** through a ring of its own to the driver (`abi::nic` RING_SENDS, its frames on pair k), but **every frame received** still comes through the one ring to net's control thread, which parses it, copies each TCP segment into its shard's queue and rings that shard's doorbell. The design's "receive thread goes away" (its step 5) is not built.
  - The driver serves all pairs from one thread (`nic_service::serve_lines`), and hands every pair's frames to the one ring.
  - Nothing steers a flow's frames to a pair: no RSS (`VIRTIO_NET_F_RSS`), and the driver accepts only the low 32 feature bits' worth of net features.
  - `shard_of` is SipHash-2-4 of the remote end and the two ports in order: it cannot be what a card computes.
- **The agreed list**: "threads per queue pair, RSS, steps 2 and 6". So this branch builds those, and the tcp64 SHARDS=4 failures, which belong to K203's sharding.

### The tcp64 failures with four shards, found

`TAAJ_NET_SHARDS=4 make tcp64-test` on big-net-pool-1 (this tree, before any change): "cnet self: 1 of 71 checks failed": "non-blocking connects: EINPROGRESS, writable and SO_ERROR 0 once made - until nobody takes more (errno 115)". The first free port check passed this time (49152), and failed in big-net-pool-1's run.

- **The backlog is per shard.** A SYN to a listened port makes a connection while fewer than TCP_BACKLOG (16) connections to that port are waiting **on its shard** (`Shard::receive`: `self.slots...filter(waiting && local_port == port).count()`). cnet's test listens with a backlog it never accepts from, and connects until one is not answered, at most PENDING_MOST (64) times. With one shard the 17th waits; with four, each shard takes 16, so all 64 are made and none is left pending. The check is right and the stack is wrong: a listener's backlog is the listener's, not a shard's. The cause is in the sharded path, so it is fixed here (below).
- **"tcpsend did not connect from the first free port"**: with shards, `port_for` takes the first of the next PORT_TRIES (8) free ports whose connection lands on the least-loaded shard (the design's step 2). So the port is 49152 only when that one hashes there. The check's own words ("from the first free port") are what sharding changes on purpose; tcp-test.sh now accepts the first PORT_TRIES ports (4915[2-9]) when net said it spreads connections over several shards (and only 49152 otherwise), and cnet's connection, the second, up to 49167 then (it failed once at 49160 with four shards).

## The design (written before the code)

### A shard thread per queue pair, frames received straight to it

- **Further receive rings** in `abi::nic`'s LISTEN_RING, as k203-threads-2 added further send rings:
  - The client brings one more handle per receive ring: a channel for that ring's doorbells (RING_READY), so that the driver wakes **that ring's thread** and nobody else. `[LISTEN_RING, types]` with handles (channel, memory, bell 0, ..., bell r-1), r at most RING_RECEIVES_MAX (4). An older driver refuses a LISTEN_RING with more than two handles (it closes them), and the client then listens as before.
  - The memory is RING_MEMORY, the further send rings (as before), then r receive rings, each RING_SEND_SIZE (`ring_receive_at(sends, k)`). The driver says how many it took at RING_RECEIVES_AT, before RING_TAKEN, as it does for sends.
  - **Which frames go there**: a TCP segment (`abi::nic::is_tcp_segment`: IPv4 with protocol 6 and not a fragment, or IPv6 whose next header is TCP), received on the card's queue pair p, goes to receive ring p mod r. Everything else - ARP, ICMP, UDP (DHCP, DNS, NTP), fragments, IPv6's Neighbour Discovery - goes to the first ring as before, to the control thread. So the control path, and DHCP before the shard threads exist, are unchanged, and a shard thread only ever gets what a shard's stack takes.
- **net**: shard thread s listens on receive ring s of every card (`Shared::receives[s][card]`, set again at every listen, as `set_sends`), its doorbell bound on its own port. Each turn it takes up to FRAMES_AT_ONCE frames from its rings, in one batch (K228's deferred acknowledgments), into **its own stack** (`receive_on`). A segment whose connection is on another shard is handed on by the stack as now (`away` -> `Passed` -> that shard's queue): the shard thread always computes where a segment belongs, so steering by the card is only ever an optimisation, never a correctness matter.
- **Order within a flow**: a connection is served by one thread, and its segments reach that thread through FIFOs. With RSS (below) a flow's frames always arrive on one pair, so one ring, so one order. Without RSS the host picks the receive queue (Linux's tap: the queue the flow last went out on - which is the flow's shard's pair, since each shard sends on its own pair); if the host moves a flow from one queue to another, the segments before and after the move reach the owning shard by two ways (handed on, and its own ring), and may be reordered once at the move. TCP reassembles them (nothing is lost); with RSS it cannot happen.
- **The driver keeps one thread** in this branch (see Not done if measured as the limit).
- With one shard and one pair - the default - the shard thread gets the TCP segments without the control thread's parse, copy and doorbell. That changes the default build's path, so every net boot runs on it.

### RSS

- **The card's**: VIRTIO_NET_F_RSS (feature bit 60, virtio 1.2's 5.1.6.5.7) on the modern interface (the legacy interface has 32 feature bits; QEMU's `virtio-net-pci,rss=on` is offered only there, and with vhost-net only when QEMU can load its eBPF program - not in a user's namespace). The driver accepts it with several pairs. When a listener asks for steering (RING_STEER_AT: over how many rings; RING_KEY_AT: a 40-byte key), the driver sends VIRTIO_NET_CTRL_MQ_RSS_CONFIG: hash types IPv4, TCPv4, IPv6, TCPv6 (those the card says it supports), an indirection table of RSS_TABLE (128) entries `net::toeplitz::entry(i, r)` (a fixed shuffle, then mod r: see Bugs - `i mod r` sent runs of ports to few queues), the listener's key, and `max_tx_vq` = the pairs in use. It writes 1 at RING_STEERED_AT if the card answered OK. The table length must be within the card's `rss_max_indirection_table_length`, the key within `rss_max_key_size`, else no RSS.
- **The same function in net**: a connection to a remote machine is on shard `(toeplitz(key, remote, local, remote port, local port) mod RSS_TABLE) mod shards` - exactly the queue the card puts its incoming frames on (the hash's input is the received frame's source then destination, Microsoft's RSS order, which QEMU follows). The key is made from the service's secret (BLAKE2s of "rss" under it, once, as the SipHash key), and handed to the driver in the ring memory. A connection between two ends of this machine (remote == local address) keeps SipHash with the ports in order (both ends on one shard, big-net-pool-1's shortcut): no card sees it.
- **Without RSS in the card** (vhost-net, e1000, the legacy interface, one pair): the same Toeplitz value in net chooses the shard; frames arrive on whatever ring the host picked, and the shard thread hands on what is not its own. **The same hash for TX**: a shard sends on its own ring, so its own pair, which is the pair RSS steers that flow's incoming frames to. (The driver's own `pair_for_frame` stays for the first ring: the control path's frames.)
- **Toeplitz, and the key's secrecy.** Toeplitz is linear in its input, so it is a weaker keyed hash than SipHash: someone who learns which shard many of their connections land on can work out more. It is what every card computes (and what Linux's software RPS falls back on), and a flow can only stay on one shard if net's choice is the card's. The key is random per boot and never leaves the machine (only the driver sees it). For loopback, the stronger SipHash stays.
- The hash in software: a table per nibble of the input built once from the key (the input is at most 36 bytes: 72 nibbles x 16 x u32 = 4.6 KiB), so a segment's hash is 24 (IPv4) or 72 (IPv6) lookups. Checked against Microsoft's RSS verification vectors.

### Steps 2 and 6, as K228's row defines them

- **Step 2, fewer copies** ("one, or none with the card reading shared pages - DMA through the IOMMU, K80, K221"). None needs K221's DMA into shared pages, which is not this branch's. One fewer on each way, without it:
  - **receive**: the control thread's copy of every TCP segment into its shard's queue is gone (the shard reads its own ring);
  - **send**: the driver copies a frame from the ring into its own scratch buffer (`from_ring`), then into the DMA buffers. It is copied once, from the ring record straight into the DMA buffers; the hint is then checked against the DMA copy - memory the client cannot change and the card does not read until it is given the descriptors - so the rule that the driver checks what it acts on holds.
- **Step 6, cheaper wake-ups and IPC across CPUs** (MaK-WSL/sched's, shared with K212): the control thread's doorbell to a shard for each batch of a card's frames is gone; the driver rings the shard's own doorbell only when that ring's reader said it sleeps (the ring's flag), so a busy shard takes frames with no system call at all. Measured: doorbells counted before and after (below).

### What is not changed

- `abi::net`, programs, libc: nothing.
- One shard and one pair stay the default unless the numbers say otherwise (the gate is K203's: below).

### The tests planned

- Host: Toeplitz against the verification vectors; `shard_of` equal to the card's queue for random tuples and keys; the backlog across shards; `is_tcp_segment`; the RSS command's bytes; the driver's ring-taking with receive rings (nic_service has no host tests: through niccheck's boot).
- Boots: tcp64, net64, http64, ssh, https, dhcp (net64's), netstress64 with SHARDS 1 and 4, and over a tap with 1 and 4 queues; quickboot64 at the end.
- Measured: A/B with big-net-pool-1, tap in a user namespace, KVM, `TAAJ_CPU=host`, second runs, at least 3 pairs, single flow and 4 flows, 1 and 4 queues, vhost off (RSS) and on (software steering).

## What was built

- **abi::nic** (TheKernel): further receive rings in LISTEN_RING - RING_RECEIVES_AT (how many the driver took), RING_RECEIVES_MAX (4), `ring_receive_at(sends, j)` after the further send rings; steering words RING_STEER_AT (over how many), RING_KEY_AT (the 40-byte key, RSS_KEY), RING_STEERED_AT (1: the card steers), RSS_TABLE (128); `is_tcp_segment` (IPv4 protocol 6 with a header of 20 bytes or more and not a fragment, or IPv6 with next header 6). `idl/nic.idl`'s ListenRing says the same (the C header and docs/protocols regenerated; `make idl-check`).
- **virtio::multiqueue**: VIRTIO_NET_F_RSS (bit 60), the RSS configuration's offsets (max key 17, max table 18, hash types 20), `Rss::types_for` (the hash types to ask for, or None if the key or table do not fit the card), `rss_config_command` (CTRL_MQ / RSS_CONFIG, the layout of virtio 1.2's `virtio_net_rss_config`).
- **ring**: `Consumer::next_in_place` - a record looked at where it lies (its place and length checked first, as `next`), the room given back after; `next` is built on it.
- **net::toeplitz** (new): the Toeplitz hash (a table per nibble from the key, 4.6 KiB; the bit-by-bit reference kept for the tests), `entry(i, queues)` - the steering table's entry i, a fixed bijection of 0..127 then mod the queues - `queue(hash, queues)`, `input(...)` in Microsoft's order.
- **net::stack**: `ShardKeys` (the SipHash key, the RSS key, the Toeplitz tables; all from the secret, `rss_key`); `shard_of` by Toeplitz for a connection with another machine (the queue the card puts its frames on), SipHash for one between two ends of this machine; `Stack::shard_of_ends` (by the frame's own local address) used by the receive paths (`away`, `receive_tcp`, ICMP errors); a listener's backlog counted once across shards (`Common::backlog`, `take_backlog`/`give_backlog`).
- **nic_service** (the drivers' shared loop): `Card::receive_pairs` (frames with the pair they came on) and `Card::steer`; `Rings::take` takes up to RING_RECEIVES_MAX receive rings with their bells and asks the card to steer when the client asked; a TCP segment from pair p goes to receive ring p mod r with that ring's doorbell, everything else to RING_IN. Send: each frame straight from the client's ring into the card (`drain` with `next_in_place`; the buffer `from_ring` is gone).
- **nic** (virtio): RSS accepted with several pairs on the modern interface when the configuration is long enough, its configuration read (16- and 32-bit fields read whole), the control queue kept; `steer` sends RSS_CONFIG with the table from `toeplitz::entry` and `max_tx_vq` = the pairs in use; `send` copies the frame once into the DMA buffers and reads the TCP header's length for the segmentation note from that copy, not from the ring.
- **e1000**: a segment whose TCP header says it is longer than the frame is refused (`checked_sub`; it used to underflow, now that the frame may be the client's ring).
- **taaj::nic** (client): `listen_rings(types, sends, receives, steer)` -> `Listened { frames, sends, receives, steered }`, with a bell channel per receive ring, the key written before the driver has the memory, and a fallback to no receive rings (an older driver) and then to messages.
- **net (the service)**: the secret made before the cards are listened to; every listen (first card, second card, a driver replaced, hot plug, gone) hands each shard thread its ring (`Order::Receives`); a shard thread binds its rings' bells, takes up to FRAMES_AT_ONCE frames from each in the same batch as its queue (`take_from_cards` -> `receive_on`), checks a ring's doorbell channel only after it rang (so a busy ring is read with no system call), and does not sleep while a ring has frames; INFO's frames in count both ways.
- **tcp-test.sh** (TheKernel): the first-port checks as above.

## Bugs

1. **A listener's backlog was per shard** (found by tcp64 with TAAJ_NET_SHARDS=4 on big-net-pool-1: "non-blocking connects ... until nobody takes more (errno 115)", 1 of 71 cnet checks). Cause: `Shard::receive` counted waiting connections on its own shard only, so four shards took 4 x 16 = 64 and cnet's 64 connects never found one pending. Fix: `Common::backlog`, a count per port taken under one lock when a SYN makes a waiting connection and given back exactly once (accepted, or emptied while waiting). Proof: `a_listeners_backlog_counts_every_shard` (fails without the fix: 40 SYNs over four shards made 40); tcp64 with four shards passes; `threads_check`'s test, which relied on 40 waiting on one port, listens on three.
2. **tcp-test.sh's port checks assumed one shard**: "tcpsend did not connect from the first free port", and in this branch's first four-shard run "cnet send did not connect" (port 49160). Cause: with shards, `port_for` takes the first of the next eight free ports that lands on the least-loaded shard - on purpose (K203's design). Fix: the checks accept those ports only when net said it spreads connections over shards. Proof: tcp64 with one and four shards passes.
3. **A steering table of `i mod r` sent runs of ports to few queues** (found by the host test `a_batch_ends_on_every_shard`: four connections from consecutive ports landed on shards [4, 8, 0, 0] of 12). Cause: Toeplitz is linear (XOR) in its input, so ports differing in low bits give hashes differing by fixed XOR masks, and `hash mod 128 mod 4` keeps only 2 bits of that. Fix: the table's entry i is a fixed nonlinear bijection of i, then mod the queues (`toeplitz::entry`), the same in the driver's table and net's choice. Proof: `runs_of_ports_reach_every_queue_for_nearly_any_key` - over 2000 random keys a run of 16 ports reaches all 4 queues for 1974 with the table, 1883 with `i mod 4`; the batch test passes.
4. **ICMP errors about a TCP connection could go to the wrong shard** (found by the independent review): `transport_error` looked the connection up by `Stack::shard_of`, whose local address is the routes' source; with Toeplitz the local address is in the hash, and a connection to another of this machine's addresses (a second IPv6 address, the second card's) is on the shard of its real address. Fix: the quoted packet's own source address (`shard_of_ends`, `tcp_find` by both ends). Proof: the receive paths and the lookup now use one function of the same four values; net's 207 tests and ipv6-64/ip64 pass.
5. **A shard thread polled its rings' channels every turn** (review): `Frames::ready` is a system call; the ring's `pending` is not. Fix: `pending` first, the channel only after its doorbell woke the thread (`rung`). Proof: the boots after it (below) and the A/B numbers.
6. **e1000's segmentation could underflow** on a TCP header longer than the frame (review; there before this branch, reachable through the copy as well): refused now (`checked_sub`).
7. **The driver read the RSS configuration a byte at a time** (review): virtio 1.2 4.1.3.1 says 16- and 32-bit fields are read whole; QEMU took bytes. Now read whole.

### A second review's findings (fixed in a second commit)

8. **e1000 could still panic on a hint that does not fit its frame**: a segment hinted with `checksum_offset` 6 on a frame ending 8 bytes after `checksum_start` read `frame[start + 12]` past the end; and the context's byte fields (TUCSS, TUCSO, HDRLEN) were cut at 255 rather than refused. Fix: a segment must be TCP's (sum at 16), the header byte read with `get`, offsets and headers past 255 refused. Proof: `a_hint_that_does_not_fit_its_frame_is_refused_not_a_panic` (panicked before the fix on its first case), e1000's 51 tests.
9. **Single-queue cards sent every TCP segment to shard 0's ring**: with several shards, the first shard thread did the control thread's old handing-on for all of them. Fix: `nic_service::receivable` - one ring asked (one shard) is taken; several, no more than the card has queue pairs (`Card::queue_pairs`, virtio's active pairs; 1 for every other driver), and with one pair none, so net's control thread hands segments on as before. Proof: e1000-64-tcp and tcp64 with four shards (below).
10. **`next_in_place` made a `&[u8]` over memory the client writes** (a soundness hole in Rust's terms, whatever the hardware does). Fix: `ring::Record`, a pointer and a length that can only be copied out (`copy_to`, `copy_to_raw`); the drivers' send paths take frames still in a ring only through `Card::send_record` - virtio's copies the record straight into DMA (its flow's pair hashed from a copy of the headers), every other driver gets the old copy into the driver's own buffer first.
11. **A failed doorbell on one further receive ring dropped net's whole listener**: now only that ring is let go (its frames to the first ring, which net's control thread hands on) and said in the log. Net's shard thread, seeing that ring's channel closed with nothing in the ring, lets go of its end too (a closed channel would otherwise wake it for ever).
12. **The four-shard loopback gap** (above): not rerun - the base build is gone and building it again is not cheap. Loopback touches none of the receive rings; the only change on its path is the shard thread's look at its rings each turn (atomic loads, and the sleep flag's store and fence before a wait), and in the vhost=on block the same comparison was 2124 against 2008 with overlapping spreads, the 4-flow loopback equal (2219/2194). Likely noise on a busy host; recorded as unconfirmed.

## Tests

- Host (`cargo test --release`): net 207 + 13 (new: Microsoft's IPv4 and IPv6 RSS verification vectors; the nibble tables against the bit-by-bit hash for random keys and inputs; the steering table a fair share whose every queue depends on every bit; runs of ports reaching every queue for at least 97% of keys and more often than `i mod 4`; every input bit and the key matter; a connection with another machine on the shard of the card's queue; a listener's backlog counted over every shard); abi 146 (`a_tcp_segment_whole_and_nothing_else`); virtio (`the_rss_command_as_the_specification_lays_it_out`); ring 12 (`a_record_looked_at_in_place_is_the_one_written`). nic_service, nic and net's service have no host tests: through the boots.
- Hand mutants, each alone and restored, 12 of 12 caught: the table's bijection broken (x*108); Toeplitz input destination first; net's hash input with the ports swapped; the backlog's `>=` as `>`; the backlog not given back on `empty`; `is_tcp_segment` without the fragment check; IPv6 without the next-header check; `ring_receive_at` one ring further; the RSS command's mask as the table length; its key length fixed at 40; `next_in_place` taking a record 8 bytes over the limit; `shard_of` choosing SipHash for remote ends and Toeplitz for loopback.
- Boots, one shard (the default), after the review's fixes unless said: quickboot64 (first and last), net64, tcp64, http64, netstress64, e1000-64-tcp, ipv6-64; before the fixes also ssh64, sshd64, tls64, netbench-parallel64, route64, ip64, netinfo64, netdebug-cards64, udpdrain64, netescape64, aarch64-tcp - all passed.
- Boots with TAAJ_NET_SHARDS=4: tcp64 (failed once on the cnet port check - Bugs 2 - then passed), net64, http64, netstress64, ssh64, tls64, netbench-parallel64, e1000-64-tcp, ipv6-64, route64 - all passed.
- After the second review's fixes: e1000 51 host tests (one new), net 207 + 13, virtio 130, ring 12; boots quickboot64, net64, tcp64, e1000-64-tcp with one shard, and tcp64, e1000-64-tcp, net64 with TAAJ_NET_SHARDS=4 - all passed. Then, with net's shard thread letting go of a ring whose channel closed (the last change), again: net64, tcp64, e1000-64-tcp with one shard and with four - all passed.
- Over a tap with 1 and 4 queues, 1 and 4 shards, vhost off and on: every netbench run below completed (TCP both ways, 200 connections, pings, loopback, 4 flows); with 4 shards and 4 queues the driver said "the card steers each connection to one of 4 queue pairs (RSS ...)" and net "the card steers each connection to its shard's queue pair (RSS)" in every boot.

## Measured

KVM, `TAAJ_CPU=host`, 4 CPUs, a tap in a user namespace (no root), the peer on the host; `virtio-net-pci,disable-legacy=on` (plus `mq=on,vectors=10,rss=on` and `queues=4` for 4 queues). Base: big-net-pool-1 (this branch's start), built the same way. Each boot runs netbench twice and `netbench -p 4` twice; the **second** of each is counted. Base and branch alternated, A B A B, 4-5 pairs per configuration (each under the shared perf lock; the host was busy with other boots and builds throughout, so the spreads are wide). MB/s unless said; median (min-max).

| Configuration | What | Base | Branch |
|---|---|---|---|
| 1 shard, 1 queue (default) | TCP out, 1 flow | 1377 (817-1634) | 1389 (1004-1637) |
| | TCP in, 1 flow | 689 (564-799) | 738 (629-821) |
| | connections/s | 2691 (1649-2818) | 2671 (1896-3023) |
| | ping median, us | 93 (74-102) | 90 (65-102) |
| | TCP out, 4 flows | 1642 (1572-2133) | 2100 (613-2204) |
| | TCP in, 4 flows | 771 (582-1013) | 937 (522-1040) |
| | loopback, 1 / 4 flows | 2027 / 2190 | 2227 / 2200 |
| 1 shard, 4 queues | TCP out, 1 flow | 1436 (380-1652) | 1696 (1566-1734) |
| | TCP in, 1 flow | 769 (721-791) | 795 (746-837) |
| | connections/s | 2335 (2207-2535) | 2707 (2380-3123) |
| | ping median, us | 107 (69-139) | 92 (63-116) |
| | TCP out, 4 flows | 1854 (952-1984) | 2188 (1974-2387) |
| | TCP in, 4 flows | 878 (836-918) | 977 (924-1003) |
| | loopback, 1 / 4 flows | 2335 / 2208 | 2371 / 2161 |
| 4 shards, 4 queues, RSS (branch steers) | TCP out, 1 flow | 1160 (447-1635) | 1535 (987-1756) |
| | TCP in, 1 flow | 602 (470-862) | 722 (483-865) |
| | connections/s | 2408 (1536-3055) | 2394 (1957-3441) |
| | ping median, us | 82 (57-105) | 87 (59-122) |
| | TCP out, 4 flows | 1692 (1509-2398) | 2102 (1887-2547) |
| | TCP in, 4 flows | 745 (669-1019) | 823 (745-1074) |
| | loopback, 1 / 4 flows | 2390 (1948-2655) / 2219 | 1974 (1741-2250) / 2194 |
| 4 shards, 4 queues, vhost=on asked | TCP out, 1 flow | 1088 (775-1347) | 1463 (1160-1751) |
| | TCP in, 1 flow | 525 (194-652) | 689 (560-911) |
| | TCP out, 4 flows | 1684 (1319-2009) | 1448 (1312-1708) |
| | TCP in, 4 flows | 907 (595-974) | 714 (593-804) |

- **The shard cost** (big-net-pool-1's ~15%: one connection with four shard threads at 0.83-0.87 of one): over the card with 4 queues, one flow with 4 shards against 1 shard was 0.81 out and 0.78 in on the base, **0.91 and 0.91 on the branch**. Through loopback it went the other way: 1.02 on the base, 0.83 on the branch (the medians 2390 against 1974, spreads overlapping only at their ends) - the one number this branch made worse, with four shards only; one shard's loopback is not slower (2027 -> 2227, 2335 -> 2371). Not explained yet (see Not done).
- **vhost=on with rss=on**: QEMU still offered RSS and the card steered (every branch boot said so), so QEMU used its own RSS in software, which it can only do without vhost-net: the last block is not a vhost-net measurement. In it 4 flows were slower on the branch (out 1684 -> 1448, in 907 -> 714), while in the same configuration with vhost=off they were faster; with spreads this wide over 4 pairs, I report it and do not explain it.
- **The default (1 shard, 1 queue)** is not slower anywhere beyond the noise, and 4 flows are faster (out 1642 -> 2100, in 771 -> 937): the shard thread takes its segments straight from the driver.
- **K203's gate** (four shards worth being the default): still not met. With 4 queues, 4 flows on the branch: 4 shards 2102 out / 823 in against 1 shard 2188 / 977. One shard stays the default, and `nic.queues` stays opt-in.

## Not done

- **The driver is still one thread** for every pair (the design said so). On TCP in the driver was the fuller of the two before this branch (nic 98% with 4 flows); a thread per pair in nic, each with its own DMA and MSI-X entries, is the next step.
- **Loopback with four shards** measured slower on the branch (above), likely noise (Bugs 12); a rerun with pinned shard threads against a fresh base build would settle it.
- The A/B numbers were measured before the second review's fixes: with one shard and one queue the path is the same (one ring asked, taken), with 4 shards on a 1-queue card segments now go through the control thread as on the base, and the send path copies as before for every driver but virtio.
- **Fewer copies on receive into the shard** beyond the control thread's: the driver still copies each frame from its DMA buffer into the ring, and the shard from the ring into its stack (K221's shared-page DMA is not this branch's).
- **The CPU count and the DMA budget on restarts** (the row's other leftovers): not touched.
- vhost-net with steering: QEMU cannot load its RSS eBPF program in a user's namespace, so a real vhost-net + RSS measurement needs the user's root (once) or a host that allows it.

## Testing note

- What to test by hand: `TAAJ_NET_SHARDS=4 make tcp64-test` (was failing); `make tcp64-test net64-test netstress64-test`; over a tap with 4 queues, `QUEUES=4 TAAJ_NET_SHARDS=4 make netbench-tap64` and look for "[nic] the card steers each connection to one of 4 queue pairs (RSS" and "[net] the card steers each connection to its shard's queue pair (RSS)".
- With one shard and one pair - the default - TCP segments now reach the shard thread straight from the driver: every net boot covers that path.
- An older driver that takes no receive rings: the client asks again without them (`listen_rings`); not booted against an old driver.
- Reviewed: an independent review of the whole diff (memory safety of the ring offsets and the key's copy, handle closing on every error path, the fallback for an older driver, the wake-up protocol, the RSS command against virtio 1.2, the Toeplitz order and the table matching between driver and net, the backlog's accounting, values read twice from shared memory) found nothing serious and five smaller things, all fixed (Bugs 4-7, and the protocol description: idl/nic.idl's ListenRing now describes the bells and the steering words). Then `git diff --cached` re-read by me: no host paths, no stray debug lines; the mutant runner left no change behind (checked with `git diff`, after one run interrupted mid-mutant was restored by hand and rerun).
