# The network service on two threads: a control thread and a shard thread (K203 step 3, k203-threads-1)

*Journal entry · TheJat-WSL/network, 2026-12-25. On `k203-split-1` (48eda4668, TheKernel e5ffca9). TheTaaJ: the `net` crate (stack.rs, stack6.rs, lib.rs; new sync.rs; split_check.rs becomes threads_check.rs; stack_before.rs and stack_before6.rs removed), `user/src/bin/net.rs`, `user/src/net.rs` (INFO's shards), `user/src/bin/netinfo.rs`, the new `netstress` program, its manifest and `tools/netstress-test.sh` / `tools/netstress-host.py`, the Makefile (`netstress64-test`, in TEST64_PARTS), documentation/14-networking.md, K203's row. No kernel change, no change to the driver's interface (abi::nic).*

## Before starting

- **K203's row** (docs/items/era-13.md): steps 1-2 built in `k203-split-1` (one thread); "Steps 3-5 (threads, behind step 4's measured gate) still to do".
- **The design**: `docs/design/net-per-connection.md` on `design-j78-k203-1` (7be2afd1a), not merged. Step 3 is a control thread and one shard thread, the receive path through the shard's queue with a doorbell, `Neighbours` behind a reader lock, and a wait list per address. Step 4 is N shard threads behind the gate.
- **k203-split-1's "Not done"**: step 3, with `netstress64-test`; INFO's tail for `netinfo`; the identification counter made atomic; `split_check` and `stack_before` to go with step 3.
- **Branches**: `k203-split-1` is this branch's base, pushed and not merged. Nothing of step 3 is on any branch (`git branch -r | grep -i 'k203\|shard\|thread'`: k203-1 is merged as entry 1125, and k203-split-1 is the base). Two other lanes run at the same time. `k228-mq-1` (MaK-WSL's card side) is changing virtio-net to several queue pairs. `k264-6` runs CPython on k203-split-1 and changes no net code. Neither changes what this entry changes.

## What changed

### In the crate: a stack per thread, one `Common` between them

- **`Common`** (an `Arc`) holds everything the threads share. Each item has its own lock:
  - `neighbours`: `RwLock<Neighbours>`, the ARP/NDP table and the wait lists.
  - `looped`: `Mutex<Loopback>`, the queues.
  - `identification`: an `AtomicU32`, of which the low 16 bits are used. `AtomicU16` is not on every target TheTaaJ builds for.
  - `listening`: `RwLock<[u16; TCP_LISTENERS]>`.
  - `ports`: the ports in use, and the ones set aside.
  - `loads`: each shard's connection count.
  - `tables`, `generation`: the published tables.
  - `counted`: each shard's published counters.
- **`Stack::split(s)`** hands shard `s` to a new `Stack` for another thread: the same `Common`, the same tables, `control = false`. The control path's stack keeps everything that is not a connection.
- **A TCP segment from a card for a shard served elsewhere** is not checked or parsed by the control path. `away` hashes its ends before the TCP parse, in `receive_ip` and `receive_ip6`. The frame goes onto that shard's queue whole (`Item::Frame`, card frames bounded by `PASSED_MAX` = 1024 a queue), and `Wire::wake(queue)` rings that thread's doorbell. The shard's thread takes its queue (`serve`) and counts nothing twice: the control path counted the frame in.
  - An ICMP error about a TCP segment goes the same way.
  - So do two things only the control path learns: `GaveUp(address)`, when nobody answered ARP or NDP (the shard fails the connections that wait on it), and `Unlisten(port)` (it cuts off the connections waiting there).
- **Frames to this machine itself** go onto the queue of the shard they are for, as in step 2, and that shard's doorbell is rung.
- **The wait list per address**: `Neighbours::hold` puts a frame onto its address's list (`Wait`), whichever thread sent it, and says whether to ask (`Holding::Held { ask }`). It also says if another thread has learned the address meanwhile (`Known`), and then the frame goes at once. `learn` takes the whole list under the writer's lock and sends it after letting go, in the order held. `HELD` (16) bounds all lists together.
- **The tables** change only on the control path. `tables_mut` now returns a guard (`TablesMut`), whose drop publishes the new `Arc` and moves the generation on. A shard's stack takes it at the start of a turn (`refresh`).
- **Counters**: a shard's stack publishes its own (`publish`), and the control path's `counters()` adds them up.
- **Ports**: a port is in use from `fill` to `empty` of its connection, wherever it is, and `tcp_port_free` reads `Common.ports`. `reserve_port` / `unreserve_port` hold one for a connection another thread is about to make. A connection to itself checks the other end's shard's load through `loads`.
- **`net::sync`**: spin `Mutex` and `RwLock` of the crate's own, because the crate is `no_std` and runs on the host and on TheTaaJ.
  - A writer sets `WANTED` and new readers wait, so readers cannot starve a writer.
  - While waiting, a thread calls `set_relax`'s function: `taaj::yield_now` in the service, the standard library's yield in tests.
- **Lock order** (in sync.rs and stack.rs): listening, then neighbours, then looped, then ports, then tables. No lock is held across a `Wire` send, and no lock is taken while another is held.

### In the service: two threads (`user/src/bin/net.rs`)

- **The control thread** (`Service`) keeps the cards (receiving, the links, hotplug, DHCP, IPv6's groups), the requests on net, net.admin and net.ssh, the UDP sockets, pings, time, the filter and the routes. It takes the listeners' messages too: `LISTENER_ACCEPT` rings every shard's doorbell, and a listener that has gone is unlistened.
- **The shard thread** (`ShardThread`) keeps the connections: their streams, K210's rings and records, the retry of a full channel, accepting new connections and handing them to the listeners, its clock and its queue. It waits on a port of its own, with its streams and its doorbell (`KEY_BELL`).
  - Each turn it refreshes the tables, takes its orders, serves its queue in batches of up to `QUEUE_AT_ONCE` (256), up to 8 rounds with its programs given what came, ticks, publishes its counters, and waits until its next timer, retry or doorbell.
- **What the threads share** (`Shared`):
  - `Cards`: the `Nic`s behind a futex mutex. A shard sends under it one frame at a time. Every `Rc` count of a ring is changed on the control thread alone, which the `unsafe impl` states.
  - The listeners, behind a mutex, with the hold for keeping them.
  - Each shard's `Bell`: a channel, and an atomic `rung` so it is sent once until heard.
  - Each shard's orders.
  - The frames the driver had no room for, and the loss setting (K35's test).
- **A connection from a program**: the control thread picks the port (`port_for`), sets it aside, and puts `Order::Connect` on that shard's orders. The shard's thread makes the connection, lets the port go, and answers the program as before.
- The split happens just before the main loop, after the secret, the hold's taking back, DHCP and IPv6 have started: everything before it runs as in step 2.
- **INFO** gives, after its `Info`, the number of shards and each one's connections (two bytes each, up to 16). `taaj::net::Net::info` reads the `Info` alone, so old readers are unaffected. `Net::shards` reads the rest, and `netinfo` prints `shards   1, a thread each; connections 0`. abi::net is unchanged (it is in TheKernel).
- **`TAAJ_NET_SHARDS`** (2 to 4, at build time) gives one thread per shard; the default is 1. Step 4's gate is below.

### For k228-mq-1 (several virtio queue pairs)

- The interface to the driver is unchanged: the control thread receives every card's frames and sends through the same `Nic`.
- A connection's frames may come on any queue pair, as k228-mq-1 says: the host chooses the receive steering. This stack never assumes pair = shard on receive. Every frame goes to its shard by the keyed hash of its four numbers (`shard_of`), whatever queue it came on.
- What k228-mq-1 proposes (INFO's pair count, `pair_for_flow` to place connections) is additive. A shard thread sending on a pair of its own would replace `Cards`' one lock per card with one per pair. That is step 5, not built here.

### Removed

`split_check` compared the split stack with `stack_before`, the stack as it was before step 1. `threads_check` now compares a control stack with a shard served apart against the whole stack, frame for frame, over the same 24 random scenarios. That covers step 1's equivalence, and both old files are gone, as split-1 planned. The benchmark against `stack_before` went with them.

## Tests

**Host** (`cd net && cargo test --release`): 185 tests (plus http_client's 13), all pass. threads_check's 11 tests were run 8 more times in a row, all passing (9-12 s each).
- **`a_shard_served_apart_sends_what_the_whole_stack_sent`**: 24 seeds of 1,500 steps. Machine A is a control stack plus its shard's stack, the shard served only after each control call and only for what that call queued. It is compared after every step with A as one whole stack: frames, hints, receive results, states, counters, timers. All equal.
- **Threads, with every byte checked**:
  - `one_shard_thread_carries_every_byte_and_leaves_nothing`: seeds 1-3. A control thread and shard threads with real locks and wake-ups. Machine B echoes, and A listens too. 10 clients, each 4 rounds of up to 300 KB, one in ten aborted. Every byte is checked. Afterwards there are no connections, ports, queued frames or held frames left. The IPv4 ids are all distinct. Each run must end within 120 s, or a thread is stuck.
  - `shard_threads_with_a_lossy_wire_carry_every_byte`: one in 40 frames lost, with 1 and 2 shard threads.
  - `four_shard_threads_carry_every_byte_across_each_other`: seeds 21-23.
- **One by one**:
  - `a_segment_goes_to_the_queue_of_its_shard`: 4 shards; only the right thread is woken and serves the segment. Each card frame is counted once.
  - `one_answer_sends_what_every_shard_held_for_the_address`: 12 connections from 4 shard stacks to a peer nobody knows yet. One question; one answer sends all 12 SYNs, in the order held, to the right card.
  - `a_shard_hears_that_its_connections_neighbour_never_answered`: `GaveUp` reaches the shard, and its connection fails as Unreachable.
  - `a_port_set_aside_for_another_thread_is_not_free`.
  - `every_thread_numbers_its_packets_apart`: 4 threads, 48,000 datagrams, all ids distinct.
  - `the_scenarios_do_something`.
  - sync.rs's four: a mutex across 8 threads; readers never see a change half made, and writers get in; many readers at once; a doorbell rung while it is heard is not lost.
- **Mutants, by hand** (`lanef-mutants.py`): each applied alone, the crate's tests run (a hang caught by a 420 s timeout), then restored. All 21 caught:
  1. a non-atomic id counter (`every_thread_numbers_its_packets_apart`);
  2. a segment passed to the next shard (`a_segment_goes...`);
  3. a later waiter not added to its wait list;
  4. the last waiter lost on release;
  5. every held frame asking again;
  6. refresh ignoring the generation;
  7. a shard never publishing its counters;
  8. reserve_port setting nothing aside;
  9. pass waking nobody;
  10. Unlisten not passed;
  11. GaveUp not passed (survived the first round: `a_shard_hears...` written for it);
  12. the reader's lock held into the writer's in `dispatch_written`, a lock-order deadlock (caught by the hang);
  13. tables changed but not published;
  14. passed card frames counted twice (survived: `a_segment_goes...` now counts frames);
  15. a reader let in under a writer (hang);
  16. a mutex that never waits;
  17. a writer that does not wait for readers (survived: the readers' test now waits between its two words);
  18. the doorbell's flag cleared before its channel is emptied: bug 4, caught 5 times in 5 by `a_doorbell_rung_while_it_is_heard_is_not_lost`;
  19. a connect to itself that promises nothing;
  20. a SYN from itself that never takes its promise (caught by `a_syn_from_itself_that_finds_no_place_is_refused`);
  21. new connections that take promised places (19 and 21: bug 5's test).

**Boots** (KVM, this host loaded by other lanes). The first build: `netstress64-test`, `tcp64-test` (its netsurvive step restarts net with listeners in the hold, taken back into `Shared`), `net64-test`, `ip64-test`, `ipv6-64-test`, `http64-test`, `lossy64-test`, `e1000-64-tcp-test` and `netinfo64-test` passed. With bug 4 fixed, all of these again, and `quickboot64-test`, `aarch64-net-test` and `aarch64-tcp-test`, passed. netstress64-test failed there, which was bug 5. The gate's six `netbench-parallel64-test` boots finished. The final build, with bug 5 fixed: `netstress64-test` three runs of three, then `tcp64-test`, `net64-test`, `ip64-test`, `ipv6-64-test`, `http64-test`, `lossy64-test`, `e1000-64-tcp-test`, `netinfo64-test`, `quickboot64-test`, `aarch64-net-test` and `aarch64-tcp-test`, all passed.

- **`netstress64-test`**: netstress's 8 threads, each with a loopback echo server of its own (and the host's `netstress-host.py` through the card). 100 connections a thread, half through loopback and half through the card, every byte checked, one in eight dropped half sent. It runs in the background while `route` adds a route, sets the router and takes the route away: each is a table the shard thread takes at its next turn. Then nothing may be left over once TIME-WAIT has passed, `netinfo` must show the shards, and the service must not have ended. A 40-round run with the first script: 281 connections whole, 64,891,586 bytes checked, 39 dropped, 0 failed, connections left `[0]`.

## Step 4's gate

The design's gate: keep N > 1 only if loopback with 4 connections is over 1.3 GB/s in total, and one connection is not slower by more than 5%.

How it was measured: `TAAJ_CPU=host make netbench-parallel64-test NETBENCH_COUNTS="1 4" NETBENCH_MIB=32`, under KVM with 4 CPUs and virtio-net on QEMU's user network. Builds with `TAAJ_NET_SHARDS=1` and `=4` were booted in turns, 1, 4, 1, 4, 1, 4, each from a build of its own. Each run is its build's first boot. **The host was loaded**: other lanes were building and booting all along, and the same build's runs differ by up to 1.8 times. MB/s, and net's CPU in percent of one CPU:

| | 1 shard thread (3 runs) | 4 shard threads (3 runs) |
|---|---|---|
| loopback, 1 connection | 2135, 1283, 1175 (net 100%) | 993, 802, 148 (net 81-100%) |
| loopback, 4 connections, total | 1897, 1941, 1319 (net 99-100%) | 1122, 1104, 471 (net 166-202%) |
| out through the card, 1 / 4 | 139, 94, 102 / 172, 152, 105 | 95, 96, 21 / 147, 105, 99 |
| in through the card, 1 / 4 | 222, 137, 168 / 87, 84, 75 | 173, 171, 14 / 43, 63, 78 |

- **The gate fails, so N stays 1.** With four shard threads net uses two CPUs, yet loopback with 4 connections carries less: medians 1104 against 1897 MB/s. One connection is about 1.6 times slower, not within 5%: medians 802 against 1283.
- **Why it is slower.** A loopback connection's two ends hash to different shards three times in four. So every segment goes to another thread's queue, which costs a copy, the queue's lock and a doorbell (a channel message and a wake-up), where one thread did all of it in a call.
- **The third run with 4 threads** (148 MB/s loopback, 14 MB/s in) is far below its other two. The host was busiest then, and a waiting spin lock gives its CPU away (`yield_now`) behind threads of other processes. It was not looked into further: N = 4 is off by default, and the first two runs already fail the gate.
- **One shard thread already passes the gate's total** in two runs of three (1897 and 1941 MB/s for 4 connections; 1.3 GB/s was the gate). Through a card the drivers (`nic` 77-90%) are what limit, as k203-1 measured.
- So `TAAJ_NET_SHARDS` stays an option for step 5, where a queue pair per shard (k228-mq-1) gives each thread its own card frames, and a connection's loopback ends might be put on one shard.

## Bugs

1. **An assertion locked the same spin lock twice in one expression, and the test hung** (while writing the tests, before any commit). `(stack.common.looped.lock().x, stack.common.looped.lock().y)` takes the second lock while the first guard lives. With a spin lock that waits for ever, unlike `RefCell`'s panic.
   - Fix: one guard.
   - Lesson, kept in the lock order's comment: nothing takes a lock while holding another, and mutant 12 checks that such a deadlock is caught.
2. **A shard serving looped frames early made the side-by-side test diverge** (threads_check, before any commit). In the whole stack a looped frame is taken at the next turn, but the shard's stack took it at once.
   - Fix: the test's shard serves only what the control call queued (`queued_next`, `serve_range`), which is when the whole stack would have.
3. **A client that sent nothing ended its connection while the SYN was still out**, and the threaded test reported a byte count it had not got.
   - Fix: the client waits for the connection to be made before its end, and "closed before the end" is an error the test reports.

4. **A doorbell rung while it was being heard was lost for good, and the shard thread then ran only on its own timers.** Found by the gate's first boot (`netbench-parallel64-test`, `TAAJ_NET_SHARDS=1`): `netbench -p 1` never finished its first 32 MiB.
   - Evidence: a boot that typed `netinfo` and `top` during it. Net used 0.0% of a CPU. The connection was there, and in 90 s only 94 more segments came in and 65 went out: about one round a second, the pace of a timer.
   - Cause: `Bell::heard` cleared `rung` and then emptied the channel. A ring between the two set `rung`, sent its message, and the message was emptied with the old ones. `rung` stayed set, so no later ring sent anything. netstress did not see it: its clients poll (`try_write`, reads of one tick), so their own doorbells kept the shard thread turning.
   - Fix: `net::sync::Doorbell`. The channel is emptied first and the flag cleared after. A ring in between sends nothing, and the thread looks at its queue after `heard`, so it still sees what that ring was for.
   - Proof: `a_doorbell_rung_while_it_is_heard_is_not_lost` (four threads ring 200,000 times each; the taker waits on a channel). The old order fails it 5 times in 5 (mutant 18), and the new order passes. The gate's boots then finished (below).

5. **A connection to a port of its own that is listened on could be refused when the table was nearly full.** Found by netstress64-test once it ran 100 rounds a thread. That is enough to fill the 256 places with connections in TIME-WAIT. It failed in 4 runs of 5 with one or two loopback connections refused ("nothing is listening on that port there").
   - Cause: k203-split-1 made a connect to itself check that the other end had a place. It did not keep that place, though, and the SYN takes it only when the queue is served. The shard's thread takes all its orders before it serves its queue, so several connects in a row each counted the same free place, and so could a connection to the card. The last SYN found none, and was answered with the RST meant for "listened on only after the connect".
   - Fix: `Common::promised`. A connect to itself counts the place it is owed on the other end's shard until its SYN comes. No new connection takes an owed place (`free_place_leaving`), and the connect is refused (NoRoom, so ENOBUFS; netstress asks again) when nothing is left that is not owed.
   - Proof: `two_connections_to_itself_do_not_count_one_free_place_twice` (with 3 places the second connect to itself is refused at once; with 2 so is one to the card; afterwards nothing is owed), and mutants 19-21. Then netstress64-test passed three runs of three on the final build.

## Not done

- **Step 4 above `TAAJ_NET_SHARDS=1`**: built and measured. It failed its gate (above), so the default is one shard thread. Two things could make it pay, and neither is built: a loopback connection's two ends on one shard (`port_for` already chooses ports), and a card queue pair per shard thread (step 5).
- **Step 5**: a queue pair per shard thread on multi-queue virtio, with k228-mq-1. See the section above: receive keeps dispatching by the hash, whatever pair a frame came on.
- The design's netstress restarted net once. Here the restart is tcp64-test's netsurvive step, which keeps listeners in the hold across it. DHCP renewal in the middle was not driven: QEMU's leases last a day.

## The goals

- Nothing changed for programs: abi::net, libc's sockets and K210's rings are as they were. INFO's answer is longer, and the old reader reads its first part.
- The service is one restartable process, now with two threads. The shard thread ends with it (an exit ends every thread), and init starts it again as before.
- No lock is taken per segment on the shard's own work. The locks are taken for a passed frame (the queue's), a send (the neighbours' reader lock, then the card's mutex), and a turn (the listeners).

## Testing note

Automated: `cd net && cargo test --release` (threads_check: the split stack against the whole one frame for frame, and real threads carrying every byte; sync.rs's lock tests). Boots: `make netstress64-test tcp64-test net64-test ip64-test ipv6-64-test http64-test lossy64-test e1000-64-tcp-test netinfo64-test quickboot64-test`. Measured, not judged: `TAAJ_CPU=host make netbench-parallel64-test NETBENCH_COUNTS="1 4"`, with builds of `TAAJ_NET_SHARDS=1` and `=4` booted in turns. By hand: `netinfo` shows `shards   1, a thread each; connections N` while programs hold connections; `top` shows the net process using more than 100% of a CPU when connections run through loopback and the card at once.
