# net-fast-2: TCP on a tap - the card's checksum trusted, rings that grow for a busy connection, larger frame rings for the network service

*Journal entry · TheJat-WSL, 2026-12-29 (M6, speed). On net-fast-1 (a2650bc44), TheKernel 6ac05e4d with its branch net-fast-2. TheKernel: `abi/src/lib.rs` (`abi::nic`: RING_CAPACITY_LARGE, RING_CAPACITY_AT, RING_TAKEN_LARGE, RING_MEMORY_LARGE, `ring_out`, `ring_memory`, `ring_size`, `ring_send_at_of`, `ring_receive_at_of`; `abi::net`: STREAM_GROW_AFTER, STREAM_GROWN_*, STREAM_RECORD_MOVED). TheTaaJ: `user/src/bin/nic.rs` (`checked`), `ring/src/lib.rs` (`Consumer::room_needed_half`), `user/src/bin/net.rs` (`StreamRings::grow`, `send_in`, `send_out`, the large frame rings), `user/src/net.rs` (`TcpStream::leave`, `move_rings`, `moved_both`), `user/src/nic.rs` (`listen_rings`' `large`, `Listened::capacity`), `user/src/nic_service.rs` (`Rings::take`), `net/src/stack.rs` (TCP_BUFFERS), `user/src/bin/netescape.rs`, `user/src/bin/netbench.rs` (`-i`), `user/src/bin/niccheck.rs`, `idl/net.idl`, `idl/nic.idl` and what `make idl` makes of them, `documentation/14-networking.md`, and stale quotes repointed in `documentation/01`, `05`-`08`, `10`, `11`, `15`, `16`, `18`.*

## Why

net-fast-1 left TCP on a tap (QEMU's tap device with vhost-net and the card's offloads, `make netbench-tap64`) far behind Linux: receiving 948 against 3081 MB/s on two CPUs, 599 against 3188 on one; sending 1890 against 2438. The order was to be faster than Linux on every row: receive offloads, bigger rings, window scaling, the round trip and its three wakes, and the e1000e and slirp kept where they were.

## What was already there

- **The card's receive offloads.** The virtio driver already takes GUEST_CSUM, GUEST_TSO4/6 and mergeable receive buffers (K228, k228-rx-1): a segment of up to 64 KiB arrives whole. Nothing to add.
- **Window scaling, timestamps, SACK.** The stack asks for window scale 7, timestamps and SACK on every connection (net-fast-1); only slirp refused them, and the host's own stack on a tap takes them. The receive buffer (TCP_BUFFERS) was 256 KiB: now 1 MiB, so the window offered can cover a tap's bandwidth-delay product (Linux auto-tunes up to 6 MiB; here one size, as below).

## The profile at 1 GB/s

`netbench -i` (new: TCP in only, so a profile sees nothing else) against the host, `profile` on the guest. The card service (`nic`) was the busiest process, and about 30% of its samples were in `nic::Hint::finish`: the TCP checksum of every 64 KiB segment, computed in software. The card had marked those frames NEEDS_CSUM (Linux's CHECKSUM_PARTIAL): they come from the host's own stack over vhost, never from a wire, and the checksum field holds only the pseudo-header's sum. Linux trusts such a frame and does not sum it (`skb->ip_summed = CHECKSUM_PARTIAL` counts as verified).

## What changed, and what each was worth

The tap (`netbench-tap64` as net-fast-1 made it, under `unshare -rn`, offloads on, vhost on, 2 CPUs unless said, 256 MiB each way), alternating builds and Linux under one lock.

1. **NEEDS_CSUM trusted** (`nic.rs`, `checked`): such a frame is taken as checked after a bounds check that its checksum's place is inside the frame, as Linux's virtio_net does. TCP in 935 to 1652 MB/s.
2. **Stream rings that grow** (as Linux grows a busy connection's buffers). The program's stream ring was what limited receiving next: a sweep of its size gave 1.9 GB/s at 128 KiB, 2.45 at 256 KiB and 3.3-3.4 at 512 KiB. Memory is made whole and zeroed (`MemoryObject::new`), so 512 KiB for every connection would cost the service 256 MiB at 256 connections. So a connection starts at 128 KiB each way; after 1 MiB has gone through (STREAM_GROW_AFTER) the service makes 512 KiB rings each way (STREAM_GROWN_MEMORY), sends `[STREAM_RINGS]` again with them, and writes STREAM_RECORD_MOVED as the last record of the old ring. A program opts in by answering the first rings with `2` (one built before answers `1` and keeps its rings). Each way moves on its own: the program's ring to send moves as soon as the grown memory is there (`leave`), the ring of what arrived at the service's MOVED (`move_rings`); the first memory goes when both have (`moved_both`).
3. **Frame rings of 1 MiB for the network service.** With grown stream rings, the card's ring of frames (256 KiB, about 170 frames or 3 joined segments) became the limit: TCP in about 2.0 against 2.7 GB/s with 1 MiB. The client now asks the ring size (`RING_CAPACITY_AT`; RING_CAPACITY_LARGE, 1 MiB) and the driver says it laid them out so (`RING_TAKEN_LARGE`); the network service asks for it, other listeners keep 256 KiB.
4. **A writer told when half the ring is free** (`Consumer::room_needed_half`, Linux's `sock_writeable`: a writer is woken when half the buffer is free, not at each byte taken). No gain measured alone; kept, as it halves the doorbells of a full ring.
5. **TCP receive buffer 1 MiB** (above).

## Before and after, against Linux

**The tap, 2 CPUs, vhost on** (host loaded, load 4-7; two runs each, MB/s, connections a second, ping in µs):

| | before (net-fast-1) | after | Linux | Linux / after |
|---|---|---|---|---|
| TCP out | 1324 / 1477 | 1920 / 1939 | 2082 / 2112 | 1.09 |
| TCP in | 836 / 894 | 2496 / 2767 | 2555 / 2555 | 0.97 |
| connections | 3902 / 3778 | 4090 / 4105 | 7107 / 6258 | 1.63 |
| loopback | 2506 / 2558 | 3360 / 3334 | 2324 / 2487 | 0.72 |
| ping | 59 / 53 | 52 / 55 | | |

On a quieter host earlier in the session the after builds gave TCP in about 2950-3080 against Linux's 2980-3004, and TCP out 2536-2558 against 2462-2598.

**The tap, 1 CPU, vhost off:**

| | before | after | Linux | Linux / after |
|---|---|---|---|---|
| TCP out | 752 | 1026 | 2050 | 2.00 |
| TCP in | 513 | 1603 | 2566 | 1.60 |
| connections | 2988 | 2979 | 6124 | 2.06 |
| loopback | 1127 | 1270 | 3327 | 2.62 |

**bench-1 (slirp)**, medians of the timed runs, two rounds of 3 (MB/s, tcp_rtt µs):

| | before | after | Linux |
|---|---|---|---|
| virtio tcp_in | 596 | 749 | 824 |
| virtio tcp_out | 293 | 362 | 355 |
| virtio tcp_rtt | 128 | 121 | 117 |
| e1000e tcp_in | 480 | 489 | 249 |
| e1000e tcp_out | 240 | 258 | 179 |
| e1000e tcp_rtt | 124 | 125 | 124 |

(The before builds' virtio runs fell in the loaded part of the session: load 7.)

## The round trip and the wakes: in-process driver, single wake, halt polling, busy poll

A reply costs three wakes: the card's interrupt wakes the card service (`nic`), its doorbell wakes the network service, and that service's doorbell wakes the program. Linux handles the interrupt and the TCP work in one context and wakes only the program.

**Fuchsia's way is already this one.** Fuchsia's netstack does not drive the card in its own process. Its network device drivers stay in their driver host, and the netstack talks to them over a *session*: shared memory for the frames and FIFOs of descriptors, one signal per batch. TheTaaJ's frame rings (K54) are that design: the driver writes frames into shared memory and rings once per batch, and only when the other side said it sleeps. So "hand frames over shared rings with a single wake" describes what is there, not something new.

**Running the driver's queues inside the network service** (one card, the common case) would remove the first wake and one copy each way. A design that keeps the capability boundaries clear:

- The card code moves from `user/src/bin/nic.rs` into a library module (`Card` is already a trait, `nic_service::Card`) that both `nic` and `net` link.
- init's driver table gets a mode for the card: hand the device handle (registers, interrupt, DMA) to `net` instead of starting `nic`. Only `net`'s manifest may ask for it. The IOMMU still limits the card's DMA to the memory made for it.
- `net`'s shard waits on the card's interrupt lines together with its channels. A batch goes from the DMA buffers straight into the stack: no frame ring and no copy into it. Sends go from TCP's buffer straight into the DMA buffers.
- Separate driver processes stay the default for every other card, and for this one when the table says so.

What it costs: the card's code runs in the network service's address space. A driver bug (a virtio queue index a hostile or buggy device reports, for one) then takes down TCP and every connection, where today init restarts `nic` alone and the connections live on (kill64-test kills it in the middle of sending). It also changes init, the driver table, `net`'s manifest and its rights. **Not done in this entry.** It is a change to the system's isolation that the user should decide. On one CPU, where every wake is a switch on the same CPU, it would matter most (the table below).

**Halt polling** (K252, `idlepoll=on`): measured in round one (bench-1 tcp_rtt 92 to 83 µs) and in k252-wake-1 (no gain beyond the noise on this host, slower idle wakes). The kernel polls only when KVM says each vCPU has a host CPU of its own, the rule Linux's cpuidle-haltpoll follows. The Linux guest measured here runs under the same rule, so the comparison is fair as it stands. Not changed.

**A busy-poll socket option** (Linux's `SO_BUSY_POLL`, per socket, off by default). Linux's busy poll lets the reading thread poll the card's queue itself (NAPI), so it saves the interrupt and the softirq. Here a program can only spin on its own stream ring. The card service and the network service still wake as before, so at most the last wake (the program's) is saved, and only while the spinning thread does not take the CPU that `net` or `nic` needs. Round one measured spinning in the services themselves (50 µs in `nic` and in the net shard): virtio tcp_rtt 108 to 155 µs, tcp_in 870 to 680, because on two vCPUs three processes fight for two CPUs. **Not offered.** It would also need `setsockopt` in libc, another lane's code. Worth measuring again after the in-process driver, which frees a CPU.

## Memory

- A connection: 256 KiB of stream rings, and 1 MiB more once grown (both memories held until both ways have moved, at most about 1.3 MiB, then 1 MiB). TCP's own buffers: 256 KiB to send, 1 MiB to receive.
- The network service's frame rings: about 4 MiB a card with one shard (RING_MEMORY_LARGE and a further ring each way), about 10 MiB with four shards; zeroed when made, again at every listen after a driver restart. Other listeners (niccheck) keep 256 KiB rings.

## Compatibility

- A program built before: answers `1`, keeps 128 KiB rings, works as before. A program built now with a service built before: never sees grown rings.
- A card client built now asking for large rings of a driver built before: that driver sets RING_TAKEN on a layout of its own; the client closes that listen and listens again at 256 KiB. A client built before writes nothing in RING_CAPACITY_AT and gets 256 KiB rings.

## Bugs

1. **Programs built before would hang after growth** (review, round 1). The first design grew every connection's rings; a program that did not know STREAM_RECORD_MOVED would read it as data or stop. Growth is now opt-in: only a program that answered the first rings with `2` gets grown rings.
2. **A hostile program could make the service create and zero 1 MiB on every pass** (review, round 1): `grow` was tried again whenever the channel was full. Now the channel is checked writable first, and growth is tried once per connection (`grown` set before anything is made).
3. **Growth after END or a shutdown** (review, round 1): rings were grown for a connection that would never carry data again. Skipped now (`!stream.end_told && !stream.shut`).
4. **netbench `-i` with `-p`** gave nonsense (review, round 1): now a usage error.
5. **Grown rings measured slower than fixed 512 KiB rings** (build J against E). Two causes, found with a debug build that showed growth happening: (a) the frame ring of 256 KiB then held receiving back (build L, with 1 MiB frame rings, measured as E); (b) a program that only sends never read its ring of what arrived, so never saw the service's MOVED, so its ring to send never grew. The two ways now move on their own (build M).
6. **niccheck broken by 1 MiB frame rings** (review, round 3): its ring tests overfill the ring with 200 long frames (now about 686 fit), number frames in a byte, and the host's end of the wire (`wire.py`, a UDP socket of at most some 185 long frames) would have to hold a whole ring at once. Rather than a test that needs more than the host holds, the ring size is now the client's choice (`RING_CAPACITY_AT`): the network service asks for 1 MiB, niccheck keeps 256 KiB and its numbers, and a new niccheck block tests the larger rings.
7. **A failed large listen never fell back** (review, round 4): `listen_rings` returned the large attempt's error with `?`, so a card whose 4 MiB could not be made would never be listened to. An error now goes on to the default rings.
8. **`grown` kept after a reset** (review nit): the program library now drops the grown memory at once in both error arms, not at the stream's drop.
9. **Editing while a build ran** broke one build (a function missing half-way). Rebuilt; nothing is edited during a build now.

## Tests

- Host, release: `ring` 14 (new: `room_is_told_once_half_the_ring_is_free`), `net` 225 + 13, `protocols` 54, TheKernel's `abi` 153 (the nic layout test extended: the capacity word's place, both layouts, the old functions equal to the new at RING_CAPACITY). `make idl-check` passes.
- Mutants, each alone and restored: the half rule R1-R5 (told while full, half not told, the sleeper's flag ignored, the tail ignored, a quarter): 5 of 5 caught. abi: further rings sized by RING_SEND_SIZE instead of the capacity's (twice), the capacity word on the steering word: 3 of 3 caught.
- Coverage (`tools/coverage.py net virtio`): net 97.3% (floor 97), virtio 95.7% (floor 92). One run under host load 10 lost `threads_check::shard_threads_with_a_lossy_wire_carry_every_byte` to a reset: that test's clock moves a millisecond each turn of its control thread whatever the shard threads manage, so a starved, instrumented shard thread can run out of retries. It passed in the next coverage run and in three plain runs.
- Hostile input: `netescape` answers `2`, takes one grown offer (checking its size and scanning it for the marker), and fuzzes the MOVED tag among its records; the card side's ring size word is refused for any value but 0 and RING_CAPACITY_LARGE, and the layout read from one copy of it (review).
- An independent review after each round: rounds 1, 3 and 4 found the bugs above; round 5 clean.

## Boots

On the final code but for bug 7's one line (the build before it), one at a time: net64-test (niccheck: 1192 checks, the larger rings among them), tcp64-test, kill64-test (the driver killed in the middle of sending), netescape64-test, netstress64-test, virtio-modern64-test, prt64-test, sshd64-test, http64-test, iommu64-test, e1000-64-tcp-test, netdebug64-test, netdebug-cards64-test, netbench-parallel64-test, quickboot64-test, boot64-test, netbench64-test (virtio and e1000e), aarch64-net-test, riscv64-net-test, netbench-tap64: **all 20 passed.** After bug 7's fix: net64-test, tcp64-test and kill64-test again, and the tap comparison below.

`make netbench-tap64` itself ran while the host was at load 8-10 from other work (TheTaaJ 207-382 MB/s out, 608 in, loopback 344, against Linux 1971-2024 and 1920-2226): it boots each system once, unlocked, with one CPU. The tables above come from the locked, alternated runs. A locked run of the final build (O) beside M and Linux at load 10, 2 CPUs, vhost on: O 1557 out, 2321 in, 2916 connections, 2850 loopback; M 1076, 2122, 2016, 1413; Linux 1886, 2077, 4631, 2022.

## Not done

- **One CPU, and connections a second, are still behind Linux** (1.6-2.6 times on one CPU, 1.6 on two). Both are the wakes and switches across three processes; the in-process driver above would remove one hop, and is the user's decision.
- **TCP out on two CPUs** is 1.09 times Linux under load; on the quieter host it was even (2536-2558 against 2462-2598). TSO already sends 64 KiB segments (K228); the copies left are the two processes' own (net-fast-1).
- **Receive buffers auto-tuned** as Linux does (growing per connection with its rate): the stream rings grow once, to one size; TCP's buffer is fixed at 1 MiB.
- The in-process driver and the busy-poll option (above).

## The goals

| Goal | Kept? How |
|---|---|
| Correct | Grown rings: each way's records in order, none lost or doubled across the move (host tests); the card's checksum trusted only where Linux trusts it (NEEDS_CSUM from the host's own stack), its place bounds-checked |
| Secure | A hostile program: answers `2` and never moves, moves twice, moves before the memory, sends rings too small - each a reset (netescape fuzzes MOVED; review rounds); a hostile client of the card: any other ring size word refused, the layout read from one copy of it |
| Reliable | All network boots pass, the driver killed in the middle of sending included |
| Fast | Tap, 2 CPUs: TCP in 836-894 to 2496-2767 MB/s (Linux 2555), out 1324-1477 to 1920-1939 (Linux 2082-2112), loopback ahead of Linux; one CPU and connections still behind (said) |
| Old tools | Programs and drivers built before work as before (Compatibility, above) |

## Testing note

For MaK-WSL, on this branch (TheKernel net-fast-2):

1. `cd ring && cargo test --release`; `cd net && cargo test --release`; `cd protocols && cargo test --release`; `cd kernel/abi && cargo test --release`; `make idl-check`.
2. `make net64-test tcp64-test kill64-test netescape64-test netbench64-test`: pass. net64-test's niccheck says `1192 checks, all passed`.
3. `make netbench-tap64` (needs the tap tools of net-fast-1), with the host quiet: TheTaaJ about as in the tables above on 2 CPUs (`SMP=2`), Linux ahead on one CPU and in connections a second.

Start: `make run64`.

| Type | You should see |
|---|---|
| (at boot) | `[nic] event index: ...` and `[net] the card finishes checksums ...` as before |
| `netbench -i HOST SINK SOURCE CLOSE` against a host server | TCP in only: `netbench: TCP in, 16 MiB: ... MB/s` |
| `netbench -i -p 2 ...` | `netbench: -i measures one connection: not with -p` |
| `fetch http://10.0.2.2:PORT/` of a file over 1 MiB | arrives whole (the connection's rings grow on the way) |
