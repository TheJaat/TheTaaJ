# The network service's shard threads made to pay, and K264's two network items (K203 steps 4-5, k203-threads-2)

*Journal entry · TheJat-WSL/network, 2026-12-25. On `k203-threads-1` (2b8c477b6), with `k228-mq-1` (30d27b654) and `k264-6` (43003de46) merged in; TheKernel at the merge of 7b637b8a (abi::nic's further send rings) and k264-6's 5cc7205b. TheTaaJ: the `net` crate (stack.rs), `user/src/bin/net.rs`, `user/src/bin/nic.rs`, `user/src/nic.rs`, `user/src/nic_service.rs`, `user/src/bin/niccheck.rs`, `user/src/net.rs` (`Connecting`), `libc/src/sockets.rs`, `libc/programs/cnet.c`, `idl/nic.idl` with what `make idl` makes of it, K203's row. TheKernel: `abi` (mod nic), `kernel64/scripts/tcp-test.sh`.*

## Before starting

- **K203's row** (docs/items/era-13.md): step 4 (`TAAJ_NET_SHARDS`, up to 4 shard threads) built and measured in `k203-threads-1`. It failed its gate: 4 loopback connections carried 1104 MB/s against one thread's 1897, and one connection was 1.6 times slower. So one shard thread stayed the default. "Step 5 (a card queue pair per shard thread, with k228-mq-1) still to do."
- **k203-threads-1's journal** gave the reason: a loopback connection's two ends hash to different shards three times in four, so every segment crosses threads (a copy, the queue's lock, a doorbell). It named the two things that could make N > 1 pay: both ends on one shard, and a card queue pair per shard thread. Neither was built.
- **k203-split-1's journal and the design** (`docs/design/net-per-connection.md` on `design-j78-k203-1`): step 5 sends on the shard's pair and keeps receive dispatched by the four-tuple, whatever pair a frame came in on. RSS steering is a later step.
- **k228-mq-1's journal**: the virtio driver takes up to 4 queue pairs when asked (`nic.queues=N`). It picks a pair for each frame it sends by hashing the frame (`pair_for_frame`), and the host picks the receive queue. `abi::nic` was unchanged: one LISTEN_RING, so one ring from net to the driver. That one ring is what step 5 needs to multiply.
- **k264-6's journal**, "What is left": "test_manager: ENOBUFS from the network service at 256 connections - Manager proxies' connections are not given back fast enough. K203's lane." libc's `connect` waits in `Net::tcp_connect`, with no EINPROGRESS and no EINTR; `sockets.rs`'s module comment says "connect still waits: EINPROGRESS is not here".
- **Branches**: nothing of steps 4-5 or of these two K264 items is on any other branch. `git branch -r | grep -i 'k203\|k264\|connect'` lists k203-split-1, k203-threads-1, k264-1 to k264-6. k264-6 changes libc's sockets.rs (accept and send end on a signal), so it was merged first, as asked.

## What changed

### Both ends of a loopback connection on one shard

- **`shard_of` hashes the two ports in order**, the lower first, where it hashed local then remote. A connection to this machine has two ends, (A, a, B, b) and (B, b, A, a). Each sees the other address as the remote, and both are this machine's. With the ports in order, both ends give the same key, so both are on one shard. A segment between them then goes on its own shard's queue and is served by the thread that sent it: no copy, doorbell or lock is shared with another thread.
- **Why this way, and not another.**
  - It is deterministic, and it costs nothing at connect time. It also holds for a port the program chose with bind, where steering the port (`port_for`) could not help.
  - The hash is still keyed (BLAKE2s with the service's secret), so nobody outside can aim connections at one shard. Ordering the ports makes (a, b) and (b, a) one key, and a remote host could only use that by opening the same connection from both ends at once. That is a connection it already has.
  - The other way, a per-port choice made at connect, needs both ends' shards known before the SYN, and it does not hold for bound ports.
- **The remote address is still hashed as the remote.** For a loopback connection, both ends have the same remote (127.0.0.1, the machine's address, or ::1).
  - A connection to 127.0.0.2 is answered from 127.0.0.1. So its two ends do not have the same address pair, and the connection never completes. That was already so (see "Not done"), and `threads_check`'s cross-shard tests stay with their two-machine wires.

### A ring to the card for each shard thread

- **abi::nic** (TheKernel 7b637b8a):
  - A LISTEN_RING memory longer by k rings asks the driver for k more rings to send through (`RING_SENDS_MAX` 4). The k-th is at `ring_send_at(k)`, and its frames go on the card's queue pair k mod pairs.
  - The driver writes how many it took at `RING_SENDS_AT` before it sets `RING_TAKEN`. A driver older than this takes none and writes 0, and net then sends through the first ring, as before.
  - No message's fields changed, so `idl/abi.lock` is unchanged. Only nic.idl's ListenRing comment says more, and `make idl` remade docs/protocols/nic.md, protocols/include/taaj/nic.h and protocols/src/nic.rs from it. `make idl-check` passes.
- **nic_service.rs** (the virtio driver's and e1000's shared loop):
  - It takes the further rings from the memory's size (`Rings.sends`).
  - Each ring is emptied with the first one (`drain`, `send_frame_on`) onto `Card::send_on_pair(k, ...)`. virtio's nic sends on pair k mod its pairs (`Card::send(Some(k), ...)`). e1000 has one queue and keeps the default, its one send.
  - `rings_sleep` and `rings_awake` include them.
- **taaj::nic**:
  - `listen_ring_with(types, more)` returns the frames and `more` `SendRing`s. Each is a producer with its own count and `send_hinted`, Send and Sync, with the mapping shared through an `Arc` (it was an `Rc`).
- **net.rs**:
  - `listen` asks for one further ring for each shard thread.
  - A shard thread sends through its own ring first (`Card::send_with`: `Cards.sends[card][shard]`, each behind its own lock that only that thread takes). The first ring, behind the card's mutex, is for the control path, and for a card that gave no further rings.
  - The rings are set again at each listen: the first card, a second card, a driver replaced, a card hot-plugged, a card gone.
  - The old `unsafe impl Send/Sync for Cards` is gone, because every part is Send and Sync now.
- **Receive is unchanged**: each frame is dispatched by its four-tuple's shard, whatever pair it came in on. That is the design's step 5. Steering the card's receive queues (RSS) is not built.
- **niccheck** checks two further rings: an echo through each, beside the first ring.

### Loopback: a lock for each queue, and frame buffers used again

The gate's first runs (below) showed four shard threads using 1.7-1.9 CPUs and carrying no more than one thread. So I looked for what each frame costs every thread at once.
- **The loopback queues each have their own lock** (`Loopback { queues: Vec<Mutex<Queue>>, next: AtomicU64, count: AtomicUsize }`). One lock over all the queues was taken by every thread for every segment.
  - The item number that keeps one thread's order across queues is now an atomic, taken under the queue's lock, so a queue's items stay in order.
  - The machine's LOOPED_MAX bound is an atomic that is counted up first and taken back if over, so two threads cannot both take the last place.
  - A thread takes only from its own queues, so the front it finds is still there when it takes it.
- **A frame's buffer goes back to its queue once received** (`Loopback::buffer`, `give_back`, at most `SPARE_MAX` 8 a queue), for the next frame put there. Before this, one heap block was taken and freed per segment: the user heap's lock, shared by every thread.
- Neither change made four threads pass the gate. One shard thread got faster with the buffers: medians 1781 against 1449 MB/s for one loopback connection.

### TIME-WAIT between two ends of this machine (K264's test_manager, ENOBUFS)

- **Why test_manager ran out.** CPython's multiprocessing Manager opens a connection for each proxy in each thread and process, and closes it soon after. The end that closes first stays in TIME-WAIT for 10 s (`TIME_WAIT_MS`), in one of the 256 places (`TCP_CONNECTIONS`). So 256 connections closed within 10 s fill the table, and the next connect is refused at once (ENOBUFS, k203-split-1). The places are not leaked, only held too long, and a test that churns connections in bursts holds them all.
- **The fix.** A TIME-WAIT between two ends of this machine gives its place back as soon as its program has let go (`Shard::time_wait_apart`, called from `flush`). Its port stays held until the TIME-WAIT would have ended (`held_ports`, counted in `Common.ports`, let go in `tick`, and in `next_timer`).
- **Why that is sound.**
  - TIME-WAIT exists for two reasons: so that a late segment of the old connection is not taken by a new one with the same four numbers, and so that the last ACK can be sent again if it was lost.
  - Through loopback nothing is late or doubled. Both ends are on one shard now, and its queue is in order.
  - A new connection with the same four numbers cannot be made meanwhile, because a connection is made only from a free port and the connecting end's port is held.
  - The last ACK is not lost on the way: a frame is either queued or refused at send.
- **Only the connecting end's port is held.** Holding the listener's port would make a program that listens again on it at once get IN_USE. netbench's pairs do exactly that: bug 1.
- **Bounded**: a shard holds at most `HELD_PORTS_MAX` (4096) ports. Past that, a TIME-WAIT keeps its place as before. A TIME-WAIT with another machine always keeps its place.

### A connect that a signal can end, and one that does not wait (K264)

- **No protocol change.** The service already answers TCP_CONNECT when the connection is made or has failed, on the answer channel sent with the request. If the connection's channel is gone by then, it closes the connection.
- **`taaj::net::Net::tcp_connect_start`** sends the request and returns a `Connecting`, without waiting.
  - `answer_channel()` is what to wait on (READY). `answered()` says whether the service has answered.
  - `finish()` gives the stream, or why there is none, without waiting.
  - Dropping a `Connecting` closes both channels.
  - `tcp_connect` is unchanged.
- **libc** (sockets.rs; `Is::Connecting`, `Socket.error`, `settle`, `unmade`):
  - A non-blocking `connect` says EINPROGRESS. `connect` again says EALREADY while the connection is being made, then 0 (or EISCONN), or why it failed, once.
  - `poll` says a socket whose connection is being made is writable once the connection is made. A failed one is writable and hung up.
  - `getsockopt(SO_ERROR)` gives why it failed, once, and 0 otherwise.
  - A blocking connect waits with the socket's lock let go (`connect_wait`, `Unless::restartable().wait_ready`). A handler without SA_RESTART ends the wait with EINTR. The connection goes on being made, as POSIX has it.
  - `send` on a socket still connecting: EAGAIN without waiting, else it waits until the connection is made (EINTR on a signal). `recv` waits through `ready`. A failed connection's read or write says why, once.
  - `listen` on such a socket says EINVAL. getsockname gives port 0 until the connection is made, and getpeername says ENOTCONN.
- **cnet self** checks it all (`unfinished_connects`). A refused non-blocking connect: EINPROGRESS, then poll says writable, SO_ERROR says ECONNREFUSED and then 0. Non-blocking connects to a listener nobody accepts from (backlog 1) say EINPROGRESS and are made until its queue is full. The next one stays being made: connect says EALREADY, and SO_ERROR says 0. A blocking connect then ends with EINTR on a SIGALRM without SA_RESTART. Once one connection is accepted, the pending one is made (writable, SO_ERROR 0, connect again says so, it takes bytes), and the interrupted one goes on to be made too.
  - The refusal comes from tcp-test.sh's host, from its closed port (`cnet self 10.0.2.2 PORT`). A refusal from this machine itself is a segment answered "no such connection", and tcp64-test requires that count to be 0 (bug 3).
  - The same checks pass on Linux (`cc cnet.c && ./a.out self`: 80 checks, all passed).

## Step 4's gate, again

The gate, as in k203-threads-1: keep N > 1 only if 4 loopback connections carry over 1.3 GB/s in all **and** more than one thread does, and one connection is no more than 5% slower. `TAAJ_CPU=host make netbench-parallel64-test NETBENCH_COUNTS="1 4" NETBENCH_MIB=32` (KVM, 4 CPUs), and the tap with `QUEUES=4 SMP=4 make netbench-tap64` (4 queue pairs: "frames in/out on every queue pair (4)"). Builds of `TAAJ_NET_SHARDS=1` and `=4` were booted in turns, 1, 4, 1, 4, 1, 4. **The host was loaded** by four other lanes' builds and boots (load 6-30), and the same build's runs differ by up to 1.9 times. MB/s.

**Run 1** was not valid: 3 of 4 loopback pairs failed at N=1 and N=4 alike (bug 1).

**Run 2**: a loopback connection's two ends on one shard, the send rings, the TIME-WAIT change:

| | 1 shard thread | 4 shard threads |
|---|---|---|
| loopback, 1 connection | 1067, 1194, 1822 | 307, 1339, 380 |
| loopback, 4 connections | 1782, 2032, 1957 (net 100%) | 747, 1765, 925 (net 132-190%) |
| tap, vhost off, out / in | 478 / 444, 645 / 363, 1082 / 600 | 1303 / 754, 1362 / 742, 546 / 215 |
| tap, vhost on, out / in | 398 / 292, 920 / 685, 821 / 720 | 936 / 671, 1405 / 833, 1215 / 653 |

**Run 3**: with a lock for each loopback queue (loopback only):

| | 1 shard thread | 4 shard threads |
|---|---|---|
| loopback, 1 connection | 1310, 1631, 1449 | 1064, 1338, 1559 |
| loopback, 4 connections | 1907, 1485, 1664 (net 90-100%) | 1821, 1975, 1448 (net 189-234%) |

**Run 4**: with the frame buffers used again (loopback only; the branch as it is):

| | 1 shard thread | 4 shard threads |
|---|---|---|
| loopback, 1 connection | 2047, 1781, 1681 | 1041, 1177, 1292 |
| loopback, 4 connections | 1644, 2049, 1825 (net 99-101%) | 1694, 1729, 1888 (net 190-212%) |

- **The gate fails, so N stays 1** (`SHARDS` default 1, unchanged).
  - Four shard threads now carry about as much as one through 4 loopback connections: run 4's medians are 1729 against 1825, and run 3's 1821 against 1664. In k203-threads-1 it was 1104 against 1897.
  - One connection is 1.4 to 1.7 times slower with four threads: 1177 against 1781. That is far outside 5%.
  - Through the tap, four threads sent more in 2 runs of 3: medians 1303 against 645 with vhost off, and 1215 against 821 with vhost on. Receive was mixed, and run 2's third N=4 boot was slow throughout. One connection is one shard, so this is not more threads at work but each sending into its own ring; it is not clear enough to count.
- **Where it goes now.** With four threads net uses 2 CPUs, yet 4 connections carry what 1 CPU carries with one thread. The loopback queue locks and the heap blocks per frame are gone (runs 3 and 4), so what is left is shared per frame elsewhere: the IPv4 identification atomic, the neighbours' reader lock taken for each send, the yield of a spin lock that is waited on, and netbench itself (57-72%). One connection being slower with four threads, when it is on one shard either way, points at a per-frame cost that four threads pay and one does not. Finding it needs a profile of net under load, which this lane did not have. See "Not done".

## Bugs

1. **The listener's port held in TIME-WAIT made a listen again on it fail** (found by the gate's first run: "TCP through loopback, 4 at once: FAILED - 3 of 4 connections finished", at N=1 and N=4 alike).
   - Cause: the first version of `time_wait_apart` held both ports, the listener's too. netbench's pairs listen again on the same port at once, and got IN_USE.
   - Fix: hold only the port of the end that made the connection (`Slot.from_here`). That is the end whose port could be chosen again for the same four numbers.
   - Proof: `loopback_connections_closed_in_bursts_give_their_places_back` now listens again on the port after unlisten. Mutants 7 and 8 (the listener's port held, always this end's port held) are caught.
2. **A test that made a loopback connection to 127.0.0.2 carried 0 bytes** (while writing threads_check's tests, before any commit). 127.0.0.2 is answered from 127.0.0.1, so the SYN-ACK does not match the connect. That was already so; it is noted in "Not done", and the tests went back to two-machine wires.
3. **tcp64-test failed: `1 answered "no such connection"`** (the first boot of the connect checks). cnet self's refused connect went to 127.0.0.1:9007, and this machine's RST to its own SYN counts as a segment answered "no such connection". The test requires that count to be 0, for the wire.
   - Fix: `cnet self ADDRESS PORT` takes the port to be refused by. tcp-test.sh gives it its host's closed port (TheKernel), so the RST comes from the host. Run alone on Linux, `cnet self` still uses 127.0.0.1:9007.

## Tests

**Host** (`cd net && cargo test --release`): 191 tests (plus http_client's 13), all pass. New and changed:
- `a_loopback_connection_carries_much_whole_and_in_order_beside_others` (was the test of a connection across two shards).
- `a_loopback_connections_two_ends_are_on_one_shard`: 127.0.0.1, this machine's address and ::1, 4 shards. Both ends are on one shard, and the hash is the same with the ports in either order.
- `loopback_connections_closed_in_bursts_give_their_places_back`: 1 and 4 shards. 768 loopback connections made, used and closed within one second, three times the table. The listener's port is free again after unlisten, the held ports are let go after TIME_WAIT_MS, and nothing is left over.
- `past_the_ports_a_shard_holds_a_time_wait_keeps_its_place`, and `a_time_wait_with_another_machine_keeps_its_place`.
- `a_frames_buffer_given_back_is_used_again_empty_and_few_are_kept`, `a_queue_takes_passed_max_card_frames_and_its_own_count`, and `no_more_than_looped_max_wait_on_all_the_queues` now also checks that the refused frames took no place.

**Mutants, by hand** (each applied alone in a copy of net/, the crate's tests run under a timeout, then restored). 25 in all, 24 caught:
1. the shard hash with the ports not in order;
2. only the lower port hashed;
3. TIME-WAIT given back for any remote;
4. given back before the program let go;
5. given back in any closing state;
6. the port not held;
7. the listener's port held, not the connecting end's;
8. always this end's port held;
9. held ports never let go;
10. let go at once;
11. held ports not in `next_timer`;
12. `HELD_PORTS_MAX` not checked;
13. the place not given back;
14. `time_wait_apart` never called;
15. held until 0, not the TIME-WAIT's end;
16. LOOPED_MAX never bounded;
17. LOOPED_MAX not taken back when full (survived the first round: the test above was extended for it);
18. the count not taken down at pop;
19. pop taking the latest front, not the first (`frames_to_itself_are_taken_in_the_order_sent_whichever_queue`);
20. PASSED_MAX not bounded (survived the first round: `a_queue_takes_passed_max_card_frames_and_its_own_count` written for it);
21. a buffer given back not emptied (caught by threads_check's byte checks too);
22. spare buffers unbounded;
23. a buffer given back to the wrong queue. **Survived, and it is equivalent**: it only puts the buffer on another queue, which changes no frame.

Mutants 1-15 were run on the TIME-WAIT code after bug 1's fix, 16-23 on the queue code.

**C**: cnet self's connect checks pass on Linux (80 checks). `make libc-test` passes. Two libc mutants, each booted with tcp64-test, both caught: SO_ERROR always 0 ("SO_ERROR: ECONNREFUSED" failed), and a connection being made said writable at once (3 checks failed).

**Boots** (KVM, the host loaded by other lanes):
- With part 1 (send rings): `net64-test` (niccheck: 1183 checks, all passed) and `netstress64-test` passed.
- The gate's 24 boots finished (runs 2-4; run 1's failures were bug 1).
- tcp64-test with the connect checks: "cnet: self: 80 checks, all passed" (67 before, and 13 new). Its first run failed on bug 3, and it passed after the fix, with `0 answered "no such connection"`.
- On the final build, one at a time: `netstress64-test` (connections left 0), `net64-test`, `ip64-test`, `ipv6-64-test`, `http64-test`, `lossy64-test`, `netinfo64-test`, `eintr64-test` ("EINTR (x86_64): 23 checks passed"), `python64-test`, `quickboot64-test` (1.970 s) and `aarch64-net-test`, all passed.
- **test_manager** (`make python64-suite PYTHON_SUITE=test_multiprocessing_spawn.test_manager PYTHON_SUITE_LIMIT=1200`). There is no ENOBUFS any more. 47 tests pass and 11 are skipped (7 "not appropriate for manager", 4 "needs sharedctypes"). The run goes through the Barrier, Condition, Containers, Event, Lock, ManagerRestart, MyManager and most of the Pool classes. In k264-6, 9 passed before a proxy's connect met ENOBUFS.
  - It then stops at `WithManagerTestPool.test_map_no_failfast`. The Manager's Pool's result thread read a corrupt pickle from its pipe: `UnicodeDecodeError: 'utf-8' codec can't decode byte 0x95 in position 1032626`, a message of about 1 MB. The thread died, the test's `map` waited for ever, and the module hit its time limit (no counts).
  - That is a pipe (`os.pipe`, libc's pipes.rs, eintr-1 and k264-6's lane), not the network: see "Not done".

## Not done

- **N > 1 by default**: the gate fails (above). `TAAJ_NET_SHARDS=4` stays a build option. What should come next is a profile of net with four shard threads under loopback load, to find the per-frame cost that four threads pay and one does not.
- **A connection to 127.0.0.2 or another address of 127/8 other than 127.0.0.1** never completes: the answer comes from 127.0.0.1. This was already so.
- **RSS**: the card's receive queues are not steered to the shard. Receive dispatches by the four-tuple's hash, as the design's step 5 says.
- **A connect given up before it is answered** (a `Connecting` dropped, or a socket closed while connecting) leaves the service to finish or give up the connection, as when a program dies during `tcp_connect`. Its place is held until then (up to the SYN's 31 s of tries).
- **test_manager's next stop**: a message of about 1 MB through a pipe came out corrupt in `WithManagerTestPool.test_map_no_failfast` (above). It is for the K264 lane, in libc's pipes (eintr-1's and k264-6's read and write). This lane did not touch them.
- **e1000 has one queue**, so its further rings all go to it. That is correct, but it gains nothing.

## The goals

- Nothing changed for programs that do not ask: `tcp_connect` waits as before, and a blocking connect without a signal behaves as before. abi::net and `idl/abi.lock` are unchanged. abi::nic is longer by rings that an older driver or client does not ask for.
- No lock is shared between shard threads on their own sends to a card: each has its own ring.
- The service is still one restartable process. A driver restart gives new rings, and net takes them at the next listen.

## Testing note

Automated: `cd net && cargo test --release` (191 tests: one shard for a loopback connection's two ends, TIME-WAIT places given back, the loopback queues). Boots: `make net64-test` (niccheck's two further rings), `make tcp64-test` (cnet self: non-blocking connect, EINPROGRESS, poll, SO_ERROR, EALREADY, a connect a signal ends), `make netstress64-test tcp64-test net64-test ip64-test ipv6-64-test http64-test lossy64-test netinfo64-test eintr64-test python64-test quickboot64-test aarch64-net-test`. Measured, not judged: `TAAJ_CPU=host make netbench-parallel64-test NETBENCH_COUNTS="1 4"` and `QUEUES=4 SMP=4 make netbench-tap64`, with builds of `TAAJ_NET_SHARDS=1` and `=4` in turns. By hand: in Python, `socket.create_connection` with a timeout to a host that does not answer ends with `TimeoutError` after the timeout, not 31 s later. Ctrl-C during a blocking `connect` in a C program with a SIGINT handler without SA_RESTART returns EINTR. Opening and closing a few hundred loopback connections a second (a Manager in multiprocessing) no longer runs into ENOBUFS.
