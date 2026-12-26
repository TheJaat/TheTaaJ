# The network stack split into tables, neighbours and shards, one thread still; the machine's TCP limits raised (K203 steps 1-2, k203-split-1)

*Journal entry · TheJat-WSL/network, 2026-12-25. On main 831046758 (TheKernel e5ffca9). TheTaaJ: the `net` crate (stack.rs, stack6.rs, lib.rs; new test-only split_check.rs, stack_before.rs, stack_before6.rs), `user/src/bin/net.rs`, documentation/14-networking.md, K203's row. No kernel change, no protocol change.*

## Before starting

- **K203's row** (docs/items/era-13.md): on a port since net-1; threads still to do; measured in k203-1 (entry 1125): through a card net's one thread is never full, through loopback it is, filled by the stack's own work inside the one `Stack`. "Worth its locks ... and then after the stack is split per connection ... the design this item needs first."
- **The design** is TheJat-WSL's `docs/design/net-per-connection.md` on `design-j78-k203-1` (7be2afd1a), not merged yet. Option B: split the stack, connections owned by shards. Its steps 1-2 are what this entry builds: the split, then `shard_of` and per-shard loopback queues, still one thread.
- **Branches:** `k203-1` is merged (entry 1125). `design-j78-k203-1` is one commit, documents and `fsconc`; nothing of the split is built on any branch (`git branch -r | grep -i 'k203\|split\|shard'`).
- **The limits:** k264-5's journal (bugs 3 and 7) met them. test_ftplib held all 16 listeners with servers its failed set-ups left running. test_multiprocessing_spawn.test_manager met ENOBUFS at connect after 20 tests (a connection per Manager proxy), and the threads that had theirs then waited for ever.

## What changed

### The split (design step 1)

`Stack` keeps its whole public interface, and is now made of parts that a later step can give to different threads:

- **`Tables`**: the interfaces, routes, admin and learned routers, filter rules, offloads per card, and each interface's IPv6 (`Six`).
  - Every function that only reads them (`route`, `route4`, `route6`, `source_for`, `is_mine`, `card_sums`, `offloads_to`, `hop_limit6`, ...) is now `impl Tables`. The interface a datagram is pinned to (`send_udp_on`) is a parameter, not a field.
  - Held as `Arc<Tables>`, changed only through `tables_mut` (`Arc::make_mut`): DHCP, the admin's routes and routers, hotplug, the filter, IPv6's own clock. `Stack::tables()` hands the current one out. While nobody else holds it, a change is made in place; when a shard does (step 3), a change makes a copy and the shard keeps the old one until its next batch.
- **`Neighbours`**: the ARP/NDP table and the held frames, with `known` to look one up.
- **`Shard`**: its connection slots, their ends (a small index `find` scans, see below), the acknowledgments its batch holds back (K228's `deferred`), its own `Frame` (`out`, `hint`, `unsummed`) and its own `Counters`.
  - `Shard::flush`, `receive`, `connect`, `tick` and `end_of_batch` are the old `tcp_flush`, `receive_tcp`'s body, and so on, with only what they need: `&mut self` and a `Way`.
- **`Way`**: what a frame needs on its way out besides itself: `&Tables`, the pinned interface, `&mut Neighbours`, the loopback queues, the shared IPv4 identification, the key and the number of shards. `dispatch` and `dispatch_written` are now `Way`'s, taking the sender's `Frame` and `Counters`. The control path (ARP, ICMP, UDP, NDP) sends through a `Way` with its own frame and counters; each shard through one with its own.
- **ARP's and NDP's questions** (`ask`, `six::solicit`) build their frame on the stack now, not in the control path's buffer, since a shard's send can ask.
- **What is left shared** is small: the identification counter, the listened ports (changed at listen and unlisten only), the key, the packets being put together (K34, the control path's) and the batching flag.
- **`counters()`** returns a `Counters` by value: the control path's and every shard's added up. net.rs's INFO reads it as before.

### Shards and the loopback queues (design step 2, still one thread)

- **`Stack::with_shards(config, n)`**: 1 to `SHARDS_MAX` (4) shards, sharing `TCP_CONNECTIONS` out (256 / n places each). `Stack::new` is one shard, and the service uses one.
  - A connection's number is `shard * places + place`, so net.rs's arrays (`streams`, `rings`) need no change.
- **`shard_of(local_port, remote, remote_port)`**: BLAKE2s keyed with the stack's secret (the one K29's first numbers use), over a "shard" tag, the remote address and both ports, mod the number of shards.
  - This machine's own address is left out: it follows from `remote` by the routes, and the hash must not change while a connection lasts.
  - With one shard it is 0 with no hash, so today's service pays nothing for it.
  - A segment goes to the shard its ends hash to, and is looked for there alone (`tcp_find`, `Shard::receive`). An incoming SYN makes its connection on that shard. A connection made from here is on the shard of its ends.
- **`Stack::port_for(remote, remote_port, next_free)`**: of the next `PORT_TRIES` (8) free ports, the first whose connection lands on the least-loaded shard, else the first. net.rs's `connect` uses it; with one shard it takes the first port, as before.
- **Loopback**: one queue per shard, plus the control path's. A TCP segment to this machine goes on the queue of the shard of the connection *at the other end* (the reversed ends); everything else, and packets put together from pieces, go on the control path's.
  - Each frame is numbered as it is queued. `take_looped` takes the oldest head of all the queues, so one thread taking them all takes them in the order sent, as when there was one queue. A shard's thread will take its own (step 3).
  - LOOPED_MAX (256) still bounds all of them together.

### The limits, and the hang at them

- **`TCP_CONNECTIONS` 64 → 256** for the machine, shared out among the shards.
  - What bounds it is net's handles (abi::HANDLES_MAX, 1024): a stream channel per connection, besides each listener's and socket's channel. net.rs's compile-time check of the sum is now 2 + 64 + 64 + 256 + 64 = 450 of 1024.
  - Memory: each connection's K210 rings are 260 KiB of the service's, charged when the stream is made; its TCP buffers grow as it is used (`RING_FIRST`). So the ceiling costs nothing until used.
- **`TCP_LISTENERS` 16 → 64**, and net.rs's `LISTENERS` is the stack's constant (they were two numbers before, both 16).
- UDP sockets stay at 64: nothing met that limit, and each one is kept in init's hold too.
- **Why test_manager's connections hung.** At the limit, a connection to this machine itself took the last place for its own end. Its SYN, through loopback, found no place for the other end, and a SYN with no place is dropped without a word (right for a peer on a wire, which asks again). So the program waited out the SYN's four tries, 1 + 2 + 4 + 8 + 16 = 31 s, for each connect, then got ETIMEDOUT. No reply was missing; the wait was the stack's.
  - Now `tcp_connect` to a port of this machine that is listened on also needs a place for the other end, on that end's shard (two places if it is the same shard). Without one it is refused at once: `Sent::NoRoom`, NO_ROOM to the program, ENOBUFS in libc.
  - A SYN from this machine itself that still finds no place (the port listened on only after the connect began) is answered with a RST, so the program hears ECONNREFUSED at once. A SYN from another machine is dropped as before.

## Tests

**Host** (`cd net && cargo test --release`): 172 tests, from 159, plus one ignored benchmark; all pass.
- **`split_check`**: the design's test for step 1. The stack as it was, kept verbatim as `stack_before` (test-only, with its limits set to the new ones so the two are compared on what they do), runs beside the split stack.
  - 24 random scenarios of 1,500 steps each: machine A (old or split) with machine B (the split stack in both worlds) on one wire, a sixteenth of frames lost both ways.
  - The steps: listens, connects to B and to itself (127.0.0.1, its address, ::1), B's connects to A, writes up to 70 KB, reads, shutdowns, closes, aborts, unlistens, accepts, B's reads and writes, the clock (up to 20 s at once), datagrams and pings to B and to itself, and K228's batches.
  - Card offloads differ per seed (none, sums, TSO, large TSO), and a third of the seeds run over IPv6 link-local addresses.
  - After every step, everything A sent (bytes and hints), what it made of every frame it got and looped, connection numbers, states, failures, readable and writable counts, peeked bytes, counters and next timer are compared line for line. All equal.
  - `the_scenarios_do_something` checks that the scenarios really make connections, loop frames and carry bytes.
- **Step 2's tests**:
  - `a_connection_across_two_shards_carries_much_whole_and_in_order`: 4 shards, a connection whose two ends hash to two different shards carries 3 MB through loopback whole and in order, with the reader taking 1 to 70,000 bytes at a time. Eight more connections beside it, from `port_for`'s ports, carry 100 KB each. Its SYN waits on the other end's shard's queue, and every connection is on the shard its ends hash to.
  - `connections_to_a_card_on_shards_are_found_again`: 12 connections from a peer on 4 shards, each gets its own bytes, and a stray segment's RST is counted from its shard.
  - `the_shards_share_out_connections_evenly_and_by_a_secret`: 20,000 random ends are within a tenth of even. One machine choosing 4,000 ports to one port here is within 15% of even. Another key moves about three in four. One shard is always 0.
  - `a_port_is_chosen_for_the_shard_with_the_fewest`: 40 connections from `port_for` are spread 8-12 per shard. With one shard, exactly one port is asked for.
  - `frames_to_itself_are_taken_in_the_order_sent_whichever_queue` (1 and 4 shards); `no_more_than_looped_max_wait_on_all_the_queues`; `an_icmp_error_reaches_a_connection_on_any_shard`; `a_batch_ends_on_every_shard`; `every_shard_keeps_its_own_time`.
  - `a_connection_to_itself_with_no_place_for_the_other_end_is_refused_at_once` (with one place: NoRoom; with two: made); `a_syn_from_itself_that_finds_no_place_is_refused` (RST and Refused; from a peer, still silence).
- **Mutants, by hand**, each applied alone in a copy of the crate and then restored: 14 caught, and a 15th that was equivalent.
  1. `pop` takes the newest head;
  2. the loopback never full;
  3. `shard_of` always 0;
  4. `shard_of` with a zero key;
  5. a looped segment onto the sender's queue;
  6. `tcp_find` on shard 0 only;
  7. the place kept for the other end not counted when it is the same shard;
  8. no RST to a SYN from itself with no place;
  9. `counters()` without the shards';
  10. `port_for` always the first port;
  11. `end_of_batch` on shard 0 only;
  12. `tick` on shard 0 only;
  13. `tcp_accept` looking at shard 0 only;
  14. the IPv4 identification moving by two (caught by `split_check`);
  15. (equivalent) the first round's `push` no longer refusing past LOOPED_MAX.

  Mutants 1, 6, 11 and 12 survived the first round and got the four tests named for them. Mutant 15 was equivalent: `push`'s own check repeated `full()`, which every caller looks at first, so the check was taken out and mutant 2 put in its place.
- **Fuzzers:** none of fuzz/src/bin drives a `Stack`. `net_wire` is the parsers' and `net_tcp` is one `Connection`'s, and neither changed. So `split_check`'s random scenarios are the stack's randomized test here.

**Boots** (KVM; each passed):
- the first build (without `Shard::ends`): `net64-test`, `ip64-test`, `ipv6-64-test`, `tcp64-test` (its netsurvive step restarts net with listeners in the hold), `route64-test`, `lossy64-test`, `netinfo64-test`, `http64-test`, `e1000-64-tcp-test`, `netescape64-test`, `quickboot64-test`;
- the final build: `tcp64-test`, `net64-test`, `http64-test`, `ip64-test`, `ipv6-64-test`, `e1000-64-tcp-test`, `aarch64-net-test`, `aarch64-tcp-test`, `quickboot64-test`.

**netbench** (`netbench-parallel64-test`: 4 CPUs, KVM, `TAAJ_CPU=host`, virtio-net on QEMU's user network, 16 MiB a connection). Builds from before (main 831046758) and after were booted in turns: before, after, before, after... MB/s:

| | before (3 runs) | after (4 runs) | median before / after |
|---|---|---|---|
| loopback, 1 at once | 1494, 1027, 932 | 1306, 1253, 1801, 1258 | 1027 / 1282 |
| loopback, 4 at once | 1429, 1482, 1312 | 1257, 1987, 1307, 1344 | 1429 / 1326 |
| loopback, 8 at once | 2159, 1488, 1325 | 1468, 1202, 1619, 1276 | 1488 / 1372 |
| out, 1 / 4 / 8 at once | 124, 111, 34 / 155, 146, 107 / 141, 133, 128 | 102, 139, 137, 113 / 90, 132, 102, 77 / 142, 47, 131, 100 | 111 / 146 / 133 and 125 / 96 / 116 |
| in, 1 / 4 / 8 at once | 217, 158, 219 / 43, 34, 33 / 27, 28, 26 | 220, 215, 228, 153 / 48, 33, 44, 34 / 41, 26, 25, 21 | 217 / 34 / 27 and 218 / 39 / 26 |

- **Read with care.** This host had a dozen other lanes building and booting, and the same build's runs differ by 1.5 to 4 times (loopback with one connection: 932 to 1494 before, 1253 to 1801 after; an earlier round, before the `ends` fix, had 640 to 1442 before). The medians move both ways, by less than the spread within either side.
- So the stack's own cost was measured where nothing else runs, on the host: `loopback_as_fast_as_before` moves 512 MiB through loopback on one connection with the old stack and the split one in turn, 5 rounds.
  - Before the `ends` fix: median 11.4 GB/s before, 9.3 GB/s split (bug 2).
  - After it: 11,336 / 11,957, 11,722 / 9,779, 10,942 / 11,754, 11,601 / 10,188, 11,362 / 12,300 MB/s; medians 11.4 and 11.8 GB/s. No regression beyond noise.
- With one shard, nothing per segment was added but the work of finding a `Way`: no hash, no lock, no copy.

## Bugs

1. **Connections to this machine at the table's limit waited 31 s, then failed** (k264-5's test_manager hang).
   - Evidence: k264-5's journal, bug 7. Reproduced on the host by `a_connection_to_itself_with_no_place_for_the_other_end_is_refused_at_once`, written first: `tcp_connect` returned `Ok` with one place left, and the connection stayed in SynSent.
   - Cause: the connect took the last place; its SYN, looped, found none for the accepting end and was dropped silently, by the rule meant for peers on a wire.
   - Fix: a connect to a listened port of its own keeps a place for the other end, or is refused (ENOBUFS) at once; a looped SYN with no place gets a RST.
   - Proof: the two tests, and mutants 7 and 8.
2. **The split made every segment's lookup four times longer** (found while measuring, before any commit). The limit went from 64 to 256 places, and `find` scanned whole slots (a `Connection` each) for every segment received.
   - Evidence: `loopback_as_fast_as_before` (host, 512 MiB through loopback a round, old and split stacks in turn), median of 5 rounds: before 11.4 GB/s, split 9.3 GB/s.
   - Fix: `Shard::ends`, each place's three numbers in a small array that `find` scans, filled and emptied with the slot (`fill`, `empty`).
   - Proof: the same benchmark, median of 5: before 11.4 GB/s, split 11.8 GB/s; `split_check` unchanged.

## Not done (steps 3 and later)

- **Step 3:** a control thread and one shard thread, the receive path through the shard's queue (an MPSC with a doorbell), `Neighbours` behind a reader lock, and a wait list per address for neighbour misses. The new `netstress64-test` (16 connections opening and closing for 60 s, a route change and a DHCP renewal in the middle, net restarted once).
- **Step 4:** N shard threads (`TAAJ_NET_SHARDS`), behind the gate: keep N > 1 only if loopback with 4 connections is over 1.3 GB/s in total and one connection is not slower by more than 5%.
- **Step 5:** with MaK-WSL, a receive and transmit queue per shard on multi-queue virtio (K228 step 4).
- **INFO's tail**: the number of shards and connections per shard, for `netinfo`. Nothing to show with one shard.
- **The identification counter** is a plain `u16` behind `&mut`. It becomes an atomic when shards are threads; an `AtomicU16` is not on every target TheTaaJ builds for.
- `split_check` and `stack_before` are for this step only, and go with step 3.

## The goals

No change for programs: `abi::net`, libc's sockets, `taaj::net` and K210's rings are as they were, and the boots above use them all. The service is still one restartable process with one thread. The split adds no lock and no copy, and with one shard no hash. What it adds is the shape that lets a connection's work move to its own thread later without a lock per segment.

## Testing note

Automated: `cd net && cargo test --release` (`split_check` compares the split stack with the one before it, frame for frame; the step 2 tests use four shards on one thread). Boots: `make net64-test ip64-test ipv6-64-test tcp64-test route64-test lossy64-test netinfo64-test http64-test e1000-64-tcp-test netescape64-test aarch64-net-test aarch64-tcp-test quickboot64-test`. Measured, not judged: `TAAJ_CPU=host make netbench-parallel64-test`, best in turns with a build from before; on the host, `cargo test --release -- --ignored --nocapture loopback_as_fast` in net/. By hand: a program that opens more than 256 TCP connections gets ENOBUFS at once, and so does one that opens more than 64 listeners; neither hangs. CPython's test_manager (k264-5's python3) is the real check; it was not run here.
