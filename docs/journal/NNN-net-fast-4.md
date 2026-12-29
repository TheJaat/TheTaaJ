# net-fast-4: connections with fewer hops - straight to a shard's thread, the rings in the answer, an accept queue

*Journal entry · TheJat-WSL, 2026-12-29 (M6, speed). On net-fast-3 (05ccfb28e). TheKernel: `abi/src/lib.rs` (abi::net's TCP_CONNECT_RINGED, TCP_CONNECT6_RINGED, TCP_LISTEN_RINGED, TCP_LISTEN6_RINGED, TCP_CONNECTOR, ACCEPT_AHEAD_MAX, `connect_ringed_encode`/`decode`), `kernel64/scripts/tcp-test.sh`. TheTaaJ: `idl/net.idl`, `idl/abi.lock` and what `make idl` writes from them (`protocols/`, `docs/protocols/net.md`); `net/src/stack.rs` (`Stack::claim_tcp_port`, `tcp_listen`'s locks); `user/src/bin/net.rs` (a connector for each shard's thread, `ShardThread::connects` and `make`, `StreamRings::make`, ringed answers and ringed listeners); `user/src/net.rs` (`Net`'s connector, `tcp_connect` by way of `tcp_connect_start`, `TcpListener::ask`, `TcpStream::with_rings`), which libc's sockets use; `documentation/14-networking.md`.*

## Why

net-fast-3 found that a connection costs about 99 system calls and 6 switches across netbench, net and nic, at 5-20 us a hop, with no one step large. The order:
- send CONNECT straight to the shard that owns the connection;
- return the stream rings in the connect and accept answers;
- borrow Linux's accept queue and SO_REUSEPORT sharding where they fit;
- poll the card NAPI-style on one CPU;
- measure against Linux.

The driver stays its own process and IBPB stays on (the user's decisions).

## What changed

- **Straight to a shard's thread.** A program asks once for `TCP_CONNECTOR`. The answer is a copy (SEND and TRANSFER only) of a channel whose other end a shard's thread watches. `taaj::net::Net` keeps it, and every `TCP_CONNECT_RINGED` goes there. The control thread's receive, and its order and doorbell to the shard, are gone. With several shards, each program is given the next shard's connector, as SO_REUSEPORT spreads connections over threads.
  - The shard's thread picks a port whose connection lands on itself, with the new `Stack::claim_tcp_port`. It finds the port and sets it aside under one lock, so two threads never pick the same port. The control thread uses it too, in place of `port_for` then `reserve_port`.
  - With several shards it tries 32 free ports (CLAIM_TRIES) where `port_for` tried 8. With four shards it misses one time in 10,000. A port that lands on another shard is ordered of that shard's thread, as the control thread orders it.
  - `tcp_listen` now looks and takes under the listening lock, then the ports lock: the same order as `claim_tcp_port`.
- **The rings in the answer.** `TCP_CONNECT_RINGED` is answered `[OK, port]` with the rings' memory as its handle. The program takes them as given, as one that answered `[STREAM_RINGS, 2]`. No message for them goes on the channel, and no answer is waited for. That saves a send and a receive on each side, and a wake of the shard's thread. Without memory for rings, the answer comes without a handle, and the stream is in messages.
- **Accepted with their rings.** A listener asked for with `TCP_LISTEN_RINGED` gets each connection with its rings as a second handle, taken as given, so the STREAM_RINGS message and its answer are gone on that side too. The listener may say `[LISTENER_ACCEPT, count]` for up to ACCEPT_AHEAD_MAX (16) at once, as Linux's accept queue holds connections made before the program takes them. But `taaj::net` asks for one at a time (bug 4): a connection handed over early is one the stack took off its queue of those waiting, so more would be made than the listener's backlog lets wait.
- **Old and new.** A service from before these answers `BAD_REQUEST` to `TCP_CONNECTOR` and to `TCP_LISTEN_RINGED`, and `taaj::net` then asks as before (for the connector, it remembers the refusal). A program from before them is served as it was. A ringed listener is kept over a restart (K59); its hold entry is a byte longer, six bytes.
- **K148's crash guard on the connector too.** The record of the request in hand (`servicefile::crashes`) has one slot, and the shards' threads now serve requests beside the control thread. The record moved into what the threads share, behind one lock. Each request on a request channel and each request on a connector is served through `servicefile::crashes::guarded` with that lock held. A request the service died serving twice is refused (`BAD_REQUEST`, its other handles closed) on either way.
  - After a restart, a program's connector is closed with the old process. Its next connect finds it gone (PeerClosed), asks the old way, and asks for a new connector the time after. A connect in flight when it died has its answer channel closed with the old process, so `finish_by`'s receive ends with an error, not a wait (by the code; not tested).
  - `netsurvive` (tcp64-test) checks this: two connections after the service died twice, one after the other, neither waiting, the first finding the kept connector gone.
- **One way to connect.** `tcp_connect` is now `tcp_connect_start` and a wait for its answer, so the blocking connect and the non-blocking one (libc's) take one way.

## Polling the card (NAPI): measured, and not kept

Two forms were built and measured against the build without them, alternated under the perf lock, 256 MiB, two or three rounds:
1. **Quiet and yield.** After a look that found frames, the card was asked not to interrupt for frames received (`Queue::quiet` on every receive queue). The driver gave the CPU away and looked again. It turned interrupts back on after two looks that found nothing.
   - One CPU: TCP out 1319-1402 MB/s against 1505-1552; connections 3695-3785 a second against 3840-4268.
   - Two CPUs: no difference beyond the noise.
2. **Quiet and a timer.** As above, but between looks the driver waited 50 us for its clients (a one-shot timer, `object_wait_for_or_signal_ns`).
   - One CPU: TCP out 1222-1291 against 1470-1517 MB/s; TCP in 1942-2069 against 2362-2547; connections 3042-3141 against 4028-4309.
   - Two CPUs: connections 3640-3972 against 4188-4645.

Both lost. The card already interrupts only once until its driver re-arms (EVENT_IDX, `take_used`), and the driver takes every frame that comes while it works in the same look. Holding interrupts back only made acknowledgements late, so the sender's window waited. Neither form is in the branch.

## Before and after, against Linux

On the tap (`netbench-tap64`'s setup), 256 MiB per run. net-fast-3, this branch and Linux were alternated in one series of two rounds. Host load was 1.5-3, lower than net-fast-3's 17-19, so every row is higher than in that entry. For connections, three more rounds of this branch follow the semicolon.

| | net-fast-3 | net-fast-4 | Linux |
|---|---|---|---|
| 1 CPU connections a second | 3075 / 3799 | 3840 / 4268; 4028 / 4309 / 4198 | 6965 / 6453 |
| 2 CPUs connections a second | 4544 / 4531 | 5221 / 4517; 4336 / 4188 / 4645 | 6364 / 8235 |
| 1 CPU TCP out MB/s | 1489 / 1459 | 1552 / 1505 | 2518 / 2453 |
| 1 CPU TCP in | 2311 / 2293 | 2353 / 2361 | 2730 / 3166 |
| 1 CPU loopback | 2033 / 2221 | 1989 / 1991 | 3756 / 3767 |
| 2 CPUs TCP out | 4008 / 4134 | 4115 / 4163 | 2499 / 2476 |
| 2 CPUs TCP in | 3241 / 3237 | 3170 / 3135 | 3191 / 3143 |
| 2 CPUs loopback | 3674 / 3591 | 3715 / 3785 | 1792 / 2597 |

- **Connections:** 10-25% more on one CPU. On two CPUs the gain is within the noise. Linux still makes 1.5-1.8 times as many.
- **The byte rows:** unchanged within the noise. Nothing on their path changed.
- **Against Linux:**
  - On two CPUs, TheTaaJ is ahead on TCP out (4.1 against 2.5 GB/s) and on loopback, and level on TCP in.
  - On one CPU it is behind on every row.

## Not done

- **Connections are still well behind Linux.** What is left per connection is the wakes across three processes: the card's interrupt to nic, nic to net, net to the program. On top of that come the end-of-stream records and the unmapping at close. Cutting those needs the driver in net's process, which the user has ruled out, or fewer messages at close.
- **NAPI polling:** measured and dropped (above). Adaptive interrupt coalescing was not tried: an index set a few frames ahead of the driver (`used_event`), with a timer, would hold the same acknowledgements back.
- **One shard per program:** all of a program's connections are on the shard whose connector it was given, as with SO_REUSEPORT. Before, each connection went to the least-loaded shard. This matters only with several shards (TAAJ_NET_SHARDS; one by default).
- **K148, what the guard covers:**
  - A connect ordered of a shard's thread (from the control thread, or a connector's port that landed on another shard) is made there outside the guard, as before this branch: the guard covered the order, not the making.
  - A death in unguarded code (a frame, a stream) is blamed on whatever request is in hand, which can now be a connector's as well as the control thread's. Likewise, a watchdog stop while its INFO ping waits for the lock behind a slow connector connect blames the connect, which is then not forgiven.
  - TCP_CONNECT_RINGED and its fallback TCP_CONNECT are different bytes, so a destination that kills the service is refused after three deaths, not two (within init's restarts).
  - A slow control request (HOSTS reading `/etc/hosts` through the files service, up to its 1 s patience) holds the record's lock, so a shard's thread with a connect to serve waits for it, with that shard's connections.
- **Accept queue:** asking for several connections at once is in the protocol but unused (bug 4). Doing it right needs libc's `listen` backlog passed on, so that the connections handed over and those waiting count together. Connections handed over but never accepted would end with a FIN when the listener goes, where Linux sends a RST.
- **An older service** does not take back a ringed listener's six-byte hold entry. That matters only when a newer service is replaced by an older one.

## Bugs

1. **The shard's thread blocked on its connector.** `taaj::receive` waits. The first build took up to 16 requests in a row, so its second receive waited for ever, and every connection after the first timed out ("the network service is not answering"). It now polls before each receive.
2. **tcp64-test's first port.** The shard's thread started its port search away from the control thread's. The test wants the first connection to come from the first free port (49152), so the search now starts there. Picking under one lock keeps the threads apart. The test's range for several shards is widened to CLAIM_TRIES (49152-49183).
3. **Review, round 1:**
   - A request longer than the connector's 32-byte buffer stayed first on the channel, refused each time. The thread spun and served no more connects. It now receives into a MESSAGE_MAX buffer.
   - Any failed send dropped the shared connector, even a full queue during a burst. Now it is dropped only when the service has gone (PeerClosed).
   - A connection whose rings could not be mapped could have taken grown rings for first ones.
   - The shard's port search could start from stale tables.
   - The port-start arithmetic wrapped (moot after bug 2).
4. **Asking for 8 connections at once broke the listen backlog.** cnet's `self` test (in tcp64-test) fills a listener's queue and expects the next connection to stay unmade. With 8 asked for ahead, the stack handed connections over and made the next one. `taaj::net` now asks for one at a time.
5. **Review of the K148 change:** `netsurvive`'s new step never met a dead connector: step 4 had already dropped it, and nothing asked for a new one before the deaths. Step 4 now makes a second connection, which keeps a new connector.

## Tests

- `net` host tests: 227 and 13 pass, among them the new `a_claimed_port_is_set_aside_at_once_and_lands_on_the_shard_asked`.
- abi's encoding test covers the ringed connect: both kinds of address, port 0 and wrong lengths.
- `make idl-check` passes.
- servicefile host tests: 74 and 9 pass, among them the new `a_request_that_kills_the_service_on_another_way_in_is_guarded_the_same` (a request that dies on the second way is counted, then refused unserved; the others still served).
- The 20 network boots all pass on the final code: net64, tcp64, kill64, netescape64, netstress64, virtio-modern64, prt64, sshd64, http64, iommu64, e1000-64-tcp, netdebug64, netdebug-cards64, netbench-parallel64, quickboot64, boot64, netbench64, aarch64-net, riscv64-net and netbench-tap64. `niccheck`: 1192 checks and 9 restart checks, all passed.
- An independent review: round 1's findings are in Bugs 3 and Not done; round 2 was clean. The K148 change had a review of its own: round 1's test finding is Bug 5, its risks are under Not done; round 2 found only wording, fixed.

## Testing note

On TheTaaJ, connections are made the new way with nothing to set. `netbench HOST PORT ... -c` measures connections alone, and `netinfo` shows the shard count. A program built before this branch still connects and listens as before. On the tap, compare `netbench`'s "connections" line with Linux's, on one CPU and on two.
