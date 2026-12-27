# The network service per connection: the stack split, then shards (K203)

*Design note · TheJat-WSL, 2026-12-25 (`design-j78-k203-1`), agreed with MaK-WSL as design first (mail 552). Nothing here is built yet. It is the design K203's row asks for before any threads: "after the stack is split per connection (each connection's state lockable apart from the routes, neighbours and loopback queue), the design this item needs first". For K228 step 4 ("every CPU") and K221 (the IOMMU) it is the base they build on.*

## What the row asks, and what is done

K203 is K73's other half: the network service on a port and a pool.

- **On a port: done** since net-1 (K55, entry 278). Every socket, listener and connection channel is bound to one port, so 256 handles in one `object_wait` are no longer a limit. The limits now are the tables: `SOCKETS` 64, `LISTENERS` 16, `TCP_CONNECTIONS` 64 (net/src/stack.rs).
- **Several threads: not done**, on purpose. Entry 1125 (`k203-1`) measured `netbench -p` with 1, 4 and 8 connections on 4 CPUs under KVM:
  - through the card, net's one thread is never full: 34-82% of a CPU. The drivers fill first: virtio's 71-95%, e1000's 99%;
  - through loopback it is full: 95-100%, about 1.2-1.3 GB/s after k203-1 dropped loopback's sums and frames. What fills it is the stack's own work inside the one `Stack`: segment headers, routes, and four of a byte's seven copies.
- So a pool around one `Stack` behind one lock would keep that work in one line. It could only move out the ring copies and the system calls, about two copies of seven.

The row's two triggers for building threads still stand:
1. through a card, net at 100% while the driver is not (a faster driver, a real card, multi-queue);
2. loopback needed above about 1.3 GB/s.

This note is the design to build when either happens. Its first two steps are worth doing before that: they make the stack's shared state explicit, and they cost nothing at run time.

## How the service is built today

`user/src/bin/net.rs` (2,453 lines) is the plumbing; the `net` crate (11,879 lines, host-tested) is the protocols.

- **One thread, one port.** The keys are the card's frames (up to `CARDS_MAX` 4 cards), the request channel, the admin and ssh channels, and one key per UDP socket, listener and TCP stream channel (`KEY_SOCKET`, `KEY_LISTENER`, `KEY_STREAM`).
- **One `Stack`** (net/src/stack.rs) holds everything:
  - shared by all connections: interfaces, routes, admin and learned gateways, neighbours (ARP and NDP), held packets waiting for a neighbour, the packet filter, offloads per card, IPv6's state, the identification counter, packets being put together (K34), and the loopback queue;
  - per connection: `connections: Vec<Option<Slot>>`. A `Slot` is one `tcp::Connection` (its state, send and receive buffers, timers, window) with its ports, address, and the waiting and released flags;
  - batch state: `batching` and `deferred`, the acknowledgments K228 holds until a batch of frames ends;
  - the frame being built (`out`, `hint`, `unsummed`).
- **Per connection in net.rs**: `streams[n]` (the program's channel), `rings[n]` (K210's two rings), and the bytes being carried.
- **The flow of a byte out**: the program writes its ring, then rings the doorbell. net is woken on the stream's key, and `StreamRings::send_out` copies from the ring into the stack (`tcp_write`). The stack makes segments (`tcp_flush`), routes them and finds the neighbour, then hands the frame to the card's channel (or the loopback queue).
- **The flow of a byte in**: a frame arrives from the card and `receive_on` parses it and finds the connection. The data goes into the connection's buffer, and `pump` moves it into the program's ring (`send_in`), peeking and then consuming only what the ring took.
- **Restarts (K59, K146)**: UDP sockets and listeners are kept in the hold and taken back. A connection cannot go on, and its program sees the channel close (ENETDOWN).

## The goal

Per connection, in this order:
1. **Scalability.** Connections served on several CPUs at once, so loopback and a fast card are not bounded by one thread. The stack's per-connection work (segments, copies, timers) is most of the cost, and it must run in parallel, not only the plumbing around it.
2. **Isolation of time.** A connection with a slow or stuck program, or one hit by a flood, does not make the others wait. Today one `pump` walks every connection in turn.
3. **No loss of what the service already is.** One restartable service; no TCP inside programs; frames only from the service; the K146 hold; and K228's rule: "never at the cost of the microkernel's goals".

Isolation against *faults* (a bug in one connection's TCP not ending the others) is not a goal of this item. It would need a process per connection; see option C.

## Options

| | What | For | Against |
|---|---|---|---|
| A | A pool of threads around one `Stack` behind one lock (K73's `taaj::pool`) | Small change | k203-1 measured it: the work is inside the lock. It gains at most the ring copies and the system calls, and it pays for them with "copy, unlock, send, lock again, consume" for each connection |
| B | **Split the stack; shards.** The shared tables read-mostly. Each connection belongs to one worker thread (a shard) that owns its state outright. A control thread keeps the tables, the requests and the hold | The per-connection work runs in parallel with no lock per segment. A connection never changes thread, so its order is kept without locks. Multi-queue cards (K228 step 4) give a queue per shard later | Loopback between two shards crosses a queue. The tables need a way to be read while they change |
| C | A process per connection (or per program's sockets) | A fault in one connection ends only it. The kernel's limits apply per connection | A process for each accept costs milliseconds. Every frame crosses one more process (a demultiplexer, then the connection's process), one more copy and one more wake-up. The routes and neighbours are shared across processes by messages. A restart of the demultiplexer still ends every connection |
| D | TCP inside each program (a library stack). net hands out frames only, as a demultiplexer and filter | The fewest copies, as with Linux's kernel-bypass stacks | Against K228's own rules: "TCP stays in a restartable service", and "a program gets the network only when handed it". A program could forge segments for ports it was not given unless net checked every frame, and then net does half the work anyway |

**Chosen: B.** A and D are out for the reasons in the table. C buys fault isolation, which is not asked for, at the price of the per-connection speed that is.

Why per-connection state owned by one thread, and not a lock per connection:
- With a lock per connection, both the card's receive path and the program's send path take that lock for every segment, on different threads, and the connection's lines move between CPUs.
- With ownership, all of a connection's events go to its one thread: its frames, its program's doorbells, its timers. No lock is taken per segment.
- This is the shape of RSS on a card, and of per-core TCP stacks (mTCP, Seastar, FreeBSD's RSS work).

## The design

### 1. The stack split (net crate, no threads)

`Stack` becomes three parts:

- **`Tables`**: what every connection reads and few things change. It holds the interfaces (`Config`), routes, admin and learned gateways, the filter's rules, offloads per card, and IPv6's addresses and prefixes. It is changed only by the control thread: DHCP, `ip`/`route` from the admin channel, hotplug.
- **`Neighbours`**: the ARP/NDP cache and the held packets. It is read on every send and changed when a reply comes or an entry ages, so it is its own part, with its own small lock (see 3).
- **`Shard`**: a set of connections and everything that is theirs:
  - the slots (`Connection`, ports, peer, flags);
  - the deferred acknowledgments of the batch;
  - the frame being built (`out`, `hint`, `unsummed`);
  - its own counters (summed on INFO);
  - its own loopback queue (frames for its connections), and its timers.
- What is left is shared, and small:
  - the identification counter (an atomic);
  - the reassembly table (K34; rare, so it goes with control);
  - the TCP port table: which local ports are bound and listened on. It is a bitmap behind a lock, taken at connect, listen, bind and close only.

The stack's functions take what they need: `tcp_flush(&Tables, &Neighbours, &mut Shard, &mut dyn Wire)`, `receive_on(&Tables, ..., &mut Shard, ...)`. With one shard and one thread, the behaviour is the same as today, byte for byte: the same frames in the same order. That is the test of this step.

### 2. Which shard a connection is on

- `shard_of(local_port, remote, remote_port) = hash(four-tuple, secret) % shards`. The key is made from the `secret` the stack already keeps for initial sequence numbers, so a peer cannot pick its ports to load one shard. (The hash was BLAKE2s at first; big-net-pool-1 made it SipHash-2-4 under a key made from the secret once: computed for every segment, BLAKE2s cost about as much as the rest of a segment's work with more than one shard.)
- An incoming SYN to a listener is answered by the shard of its four-tuple. That shard keeps the connection until it is gone, including TIME_WAIT.
- An outgoing connect picks a local port so that its four-tuple lands on the caller's least-loaded shard: try ports from `free_tcp_port` until one hashes there, a few tries at most. If none does, any shard is taken.
- Through loopback, both ends of one connection are two connections, each with its own four-tuple and so its own shard. A segment from one goes on the *other's* shard queue (step 4's cross-shard queue). Order within a connection is kept, because all of one connection's segments come from one shard and go to one shard.
- UDP sockets, pings, DHCP, NTP and DNS stay on the control thread. They are datagrams with no per-connection state worth spreading. K203 is about TCP.

### 3. Threads and what each owns

- **Control thread** (today's loop, smaller). It owns:
  - the request channel and the admin and ssh channels;
  - UDP sockets, pings, DHCP, NTP, hotplug, the link look, the hold;
  - `Tables`. Changes are made on a copy, published as a new `Arc<Tables>`, and the old one is dropped when the last shard lets go. Shards load the current `Arc` once per batch, so a route change takes effect at the next batch;
  - accepting: a shard tells control "connection n on port p is ready", and control hands the stream channel to the listener's program, as `pump` does now.
- **Receive thread** (one per card queue). It takes frames from the card's channel, parses the IP and TCP headers far enough to find the four-tuple (the filter is applied here, with `Tables`), and puts each frame on its shard's queue. ARP, ICMP, UDP and fragments go to control. With a multi-queue card (K228 step 4, MaK-WSL's drivers), each queue is a shard's own and this thread goes away: the card hashes, the shard receives.
- **Shard threads** (N, at most one per CPU; N = 1 until measured). Each has:
  - its own port: its connections' stream channels and rings' doorbells are bound there, and so is its frame queue's doorbell;
  - its loop: take frames, take doorbells, run `pump` for its connections only, run its timers, and send to the card.
- **Sending to the card.** The card's channel takes messages from any thread, and the driver serialises them. Each shard sends on its own copy of the card's handle, with no lock in net. With a multi-queue card, each shard has its own transmit queue.
- **Neighbours.** Shards read the cache under a reader lock (a short read of a MAC). A miss holds the segment in the shard and asks control, which sends the ARP request. A reply wakes the shards that wait for that address.

The lock order is `Tables` (an `Arc` load, no lock held after), then `Neighbours` (read, released at once), then the port table (connect and close only). None is held across a system call. A shard holds no other shard's lock, ever: it only writes their queues.

### 4. The queues between threads

- One queue per shard, written by many: the receive thread, control (connect and close requests from programs), and other shards (loopback).
- It is a bounded ring of frames in memory (`taaj::sync`'s MPSC on a `VecDeque` behind a short lock is enough at first), with a doorbell channel bound on the shard's port.
- A full queue drops the frame, as a full card does: TCP sends it again. A connect or close request never drops: control waits for room.

### 5. Restarts and the hold

Unchanged for programs:
- listeners and UDP sockets go in the hold as today, written by control;
- a connection still cannot outlive the service.

If a shard thread panics, the whole service ends (no_std Rust has no unwinding here), and init starts it again, as today.

## Protocol changes

**None that programs see.**
- `abi::net` stays as it is. CONNECT, LISTEN, ACCEPT, UDP_BIND and the INFO requests are answered on the same request channel by control.
- A stream is the same channel with the same K210 rings. Only the port it is bound to inside net changes (a shard's, not the one), and the program cannot tell.
- libc's sockets (`libc` over `taaj::net`), `taaj::net` itself, netbench, http, sshd, the python3 sockets in k264-5: all unchanged, and their boot tests are the check.

Inside the service and for tools:
- `netinfo`'s INFO gains the number of shards and connections per shard, as a new optional tail. Older readers ignore it, as with every INFO field added since K57.
- The `nic` protocol needs nothing for step 1-5. Multi-queue (K228 step 4) is MaK-WSL's driver change: one frames channel per queue, asked for with the queue number.

## Steps, and how each is tested

| Step | What | Tests |
|---|---|---|
| 0 | Measured (k203-1, entry 1125) | done |
| 1 | The split in the net crate: `Tables`, `Neighbours`, `Shard`; one shard; net.rs calls the new functions | All of `cd net && cargo test --release` (148 today). A new test runs every existing scenario through the split API and through a copy of the old `Stack`, frame for frame (kept for this step only). The fuzzers (net-fuzz-1, net-tcp-fuzz-1) run against the split stack. Boots: net64, ip64, ipv6-64, http64, e1000-64-tcp, netescape64, netinfo64 and tcp64 (its netsurvive step restarts net), aarch64-net/tcp. netbench-parallel64 must not be slower than before by more than noise |
| 2 | `shard_of`, and the per-shard loopback queues, still one thread: N logical shards served by one loop | Host: a connection's shard never changes. Loopback across two shards delivers 3 MB whole and in order, with the reader taking any size. Shard spread is even over random four-tuples, and a chosen-port flood does not land on one shard (the key is secret) |
| 3 | Control thread and one shard thread (two threads). The receive path through the shard queue | Boots as step 1, plus a new `netstress64-test`: 16 connections opening and closing in a loop through loopback and through the card for 60 s, with a route change and a DHCP renewal in the middle. Nothing lost, no hang, net restarted once in the middle (as tcp64's netsurvive step does) |
| 4 | N shard threads, N from the CPU count (at most 4), `TAAJ_NET_SHARDS` to choose | netbench-parallel64 with 1, 4 and 8 connections, loopback and virtio and e1000e, alternating boots against step 3's build. The gate: keep N > 1 only if loopback with 4 connections is over 1.3 GB/s in total and one connection is not slower by more than 5%. Else ship N = 1 and keep the split |
| 5 | (K228 step 4, with MaK-WSL) a receive and transmit queue per shard on multi-queue virtio (MSI-X, K79). The receive thread goes away | `make netbench-tap64` beside the Linux guest (K228's tools), 1 to 8 connections |

## Risks

- **Ordering.** A connection's segments must not be reordered by the split. They are not: one connection, one shard, one queue in each direction. The test in step 2 checks it through loopback, where reordering would show first.
- **Accept races.** A SYN's connection is made on a shard while its listener's program is reached through control. The shard tells control and control tells the program, so there is one hand-over and no shared state written by two threads. If the listener closes meanwhile, control aborts the connection through the shard's queue.
- **Neighbour misses.** A burst of new connections to an unknown address holds segments in several shards, waiting for one ARP reply. That reply must wake all of them: a wait list per address in `Neighbours`.
- **Memory.** Each shard has its own frame buffer (`out`, up to 64 KiB with K228's large segments), its queue, and a thread stack: about 200 KiB a shard. With 4 shards that is under 1 MiB more for the service.
- **Fewer frames per batch.** K228's acknowledgment batching (`end_of_batch`) works per batch of frames. With frames spread over shards, each shard's batch is smaller, so it sends more acknowledgments. Each shard ends its batch when its queue is empty, so a busy shard still batches. The tap measurement in step 5 is where this would show.
- **Gaining nothing.** k203-1's reading of the profile was that the stack's work is the cost. If the per-segment work does not spread (for example, if all of a benchmark's connections hash to one shard, or the receive thread becomes the new one-CPU limit), step 4's gate keeps N = 1 and the split stays as a cleaner stack.
