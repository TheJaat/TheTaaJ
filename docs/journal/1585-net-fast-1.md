# net-fast-1: TCP over virtio-net and the e1000 - batched doorbells and tails, the event index, a faster checksum, joined segments, one copy fewer each way

*Journal entry · TheJat-WSL, 2026-12-28 (M6, speed). On stack-night-4 (fc4307bb2), TheKernel unchanged at 6ac05e4d. TheTaaJ: `net/src/checksum.rs` (`add`, `sum_even`), `net/src/gro.rs` (new: `Joiner`; `pub mod gro` in `net/src/lib.rs`), `net/src/stack.rs` (a test), `virtio/src/lib.rs` (`net::accepted`), `user/src/bin/nic.rs` (`Pair::send`, `Pair::kick`, `Card::finish`, `Card::kick`), `user/src/nic_service.rs` (`Card::kick`, `serve_lines`, `Service::join_or_pass`), `documentation/14-networking.md`. Round two: `e1000/src/lib.rs` (`batch_sends`, `kick`, `give_back_in_batches`, `queue_interrupt_seen`; 256-descriptor rings), `e1000/src/pch.rs` (the ring flush), `e1000/src/tests.rs`, `user/src/bin/e1000.rs`, `devices/drivers.table`, `devices/src/lib.rs` and `devices/src/table.rs` (the e1000's DMA, 258 pages), `net/src/tcp.rs` (`push_with`, `parts`, `peek_parts`, `write_with`), `net/src/stack.rs` (`tcp_peek_parts`, `tcp_write_with`, `tcp_writable`), `user/src/bin/net.rs` (`send_in`, `send_out`), `user/src/nic_service.rs` (`Card::interrupt_seen_on`), and stale quotes in `documentation/09-drivers-and-devices.md`, `14-networking.md` and `17-aarch64-and-portability.md`. bench-1 measured TCP at 1.84 times slower than Linux sending and 3.18 times slower receiving, on the same machine.*

## Why

bench-1 (`bench/`) runs TheTaaJ and Linux on one QEMU/KVM machine: 2 CPUs, 2 GiB, a virtio network card on QEMU's own user-mode network (slirp), and a host server at 10.0.2.2. `taajbench net` sends 64 MiB to the host (tcp_out) and receives 64 MiB from it (tcp_in). It measured TheTaaJ at 244 MB/s out and 341 in, against Linux's 447 and 1087. The user's order is that TheTaaJ be faster than the others, taking the best of what they do. This entry profiles the path first and then changes only what the profile and the packets point at.

## The path, measured

### Sending (app to wire)

1. The program writes into its connection's **stream ring**: shared memory with the network service, 128 KiB each way in records of up to 32 KiB (net-rings-1). This is copy 1. There is no IPC per write; the only message is a doorbell when the service is asleep.
2. The service's shard thread moves the record into the connection's send buffer (256 KiB, `TCP_BUFFERS`). Copy 2.
3. TCP cuts segments of the MSS (1460 bytes, or 1448 with timestamps) into frames. Copy 3, then the checksum as a second pass over the same bytes (`checksum::add`), two bytes at a time.
4. The frames go into the **frame ring** to the driver (K54), FRAMES_AT_ONCE = 64 per batch. Copy 4.
5. The driver (`user/src/bin/nic.rs`) copies each frame into a DMA buffer behind a 10-byte virtio header. Copy 5. Before this entry it first zeroed the whole buffer (a sixth pass), and then rang the card's doorbell, an `outw` to its I/O port, **for every frame**.

### Receiving (wire to app)

DMA buffer, then the driver's frame ring to the service (copy 1), the connection's receive buffer (copy 2, plus the checksum pass), the stream ring (copy 3), and the program's buffer (copy 4). One MSI-X interrupt (entry 0 receives, entry 1 sends) wakes the driver for a batch of frames, and the stack acknowledges at least every second full-sized segment (k228-1, k228-notes-1).

### What QEMU's network offers

- **Offloads.** None. On slirp QEMU gives the card no vnet header, so there is no CSUM, GUEST_CSUM, HOST_TSO4 or GUEST_TSO4. K228's 64 KiB TSO and joined receive (k228-tso64-1, k228-rx-1) only work on a tap device; bench-1 does not use one. The card is legacy virtio (I/O ports) with MSI-X. It does offer `VIRTIO_F_EVENT_IDX`, which the driver did not take.
- **Windows.** A capture (`filter-dump` on the card, 96 bytes a frame) shows that slirp answers the SYN with `mss=1460` and nothing else: no window scale, no timestamps, no SACK. So both TheTaaJ and Linux are limited to a 64 KiB window, both ways. The speed is set by how fast a window is turned around: how soon the receiver acknowledges, and how soon the sender's next window is on the wire.
- **Acknowledgments.** In the capture of tcp_in, TheTaaJ sent 26768 pure acknowledgments for about 46600 segments, one every 1.7 segments. Linux sent 4510, one every 10 or 11. Linux joins what arrives together (GRO) and acknowledges the joined segment once.

### The profile (`profile -s 2 -n 60` during tcp_out, the baseline)

122 samples over 2 s on 2 CPUs (the profiler drops many under load, so these are rough):

| Where | Share |
|---|---|
| nic, at the `outw` of `Registers::notify` (the doorbell; an exit to QEMU each time) | 44.6% |
| kernel: waiting, idle, system call entry | about 30% |
| nic: copying, `Slots::give`, `take_used`, zeroing | about 9% |
| net: building frames, the checksum, copying, `push_ring` | 8.5% |

Almost half of both CPUs' time went on one I/O-port write per frame. The checksum and the copies came next, far behind.

## What changed, and what each was worth

Measured with bench-1's machine and host server (`bench/run.py`'s `Machine` and `hostserver.py`), the TCP rows only. Each comparison alternated the two builds' images, one boot each, two rounds, 3 timed runs after a first warm-up run, under one lock so no other measurement ran at the same time. MB/s, median of the timed runs.

1. **One doorbell per batch, not per frame** (Linux's `xmit_more`, and virtio-net's `virtqueue_kick_prepare` after a batch). `Pair::send` counts the frames it has queued and rings at most once every KICK_AFTER = 32. The service calls the new `Card::kick` after each batch from the rings, so nothing waits for the 32nd. (A frame sent on its own still goes at once: the batch ends after it.) KICK_AFTER = 8 measured the same as 32.
2. **The event index** (`VIRTIO_F_EVENT_IDX`, virtio 1.x 2.7.10). The card writes in `avail_event` the point after which it wants a doorbell, and the driver writes in `used_event` the point after which it wants an interrupt. A card that is still busy with a queue is not rung, and a driver that is still taking frames is not interrupted: the NAPI idea, with no new code in the kernel. It uses the `Queue::should_notify`/`use_event_idx` that doorbell-1 (K281) added for the disk. The driver now logs `[nic] event index: ...` when it is agreed.
3. **Only the padding is zeroed.** The DMA buffer was zeroed whole before the frame was copied in. Now only the header, and the bytes between the frame's end and the 60-byte minimum, are written with zeros.

   Steps 1-3 together (build B) against the baseline (build P), same session:

   | | tcp_out | tcp_in |
   |---|---|---|
   | baseline (stack-night-4) | 259 | 350 |
   | 1-3 | 430 | 835 |

4. **The checksum, four bytes at a time** (RFC 1071, sections 2(B) and 2(C); Linux's `csum_partial` does the same with 64-bit words). The sum is the same whichever order each 16-bit word's two bytes are read in, if the result's two bytes are swapped at the end. And since 2^16 is 1 modulo 0xFFFF, a 32-bit word counts the same as its two halves. So `sum_even` reads 32-byte blocks as little-endian u32 words into two u64 sums, folds the carries, and swaps the result. The result is equal to the old one modulo 0xFFFF, and zero only for all-zero data, which is all `finish` and its callers use. Measured alone (the final build with and without it): tcp_out about 275 without, 318 with, in a noisy session (host load 6). tcp_in did not change (on receive the checksum is a smaller share).
5. **Joined segments, at most 16 KiB** (Linux's GRO, `net/ipv4/tcp_offload.c`; `net/src/gro.rs`). The network card service (`nic_service.rs`) joins, within one batch from the card, the TCP segments that follow one another on one connection, before they go into the listener's ring. The rules, strict because every byte comes from the wire:
   - IPv4 with a 20-byte header, not a fragment (neither "more fragments" nor an offset), TCP, at least one byte of data;
   - no SYN, FIN, RST, URG, CWR or ECE;
   - both sums checked first: the IPv4 header's always (a card's "checked" may cover only TCP's, as virtio's DATA_VALID does), TCP's unless the card checked it;
   - every header byte the same as the first segment's, except the IPv4 length, number and sum, the TCP sequence number and sum, and PSH;
   - the next sequence number exactly, no longer than the first segment, the whole no longer than 65535 bytes of IPv4 and the limit;
   - a shorter segment, or one with PSH, ends the join; the join is let go at the end of each batch from the card, when another frame arrives that does not join, and as soon as no other full segment would fit;
   - a segment with PSH, or one too long for another to join it (one a card on a tap joined already, K228), goes straight on without being copied;
   - the joined frame gets a new IPv4 length and header sum, and goes on marked "checked". Its TCP sum is not made again: the stack does not add up a checked frame, and every part was checked.

   The stack sees one segment of several MSS and acknowledges it at once (k228-notes-1's byte rule). The joiner is in the network card service, so it runs for every card type (virtio, e1000, i219, rtl8168, usbnet, wlan). The driver logs `[<driver>] joining TCP segments that arrive together, up to 16384 bytes of data (GRO)` at its first joined frame (`[nic]` for virtio).

   **Its size was chosen by measurement.** Joins up to the full 64 KiB (build D) made tcp_in worse: about 570 against 715 for B in the same session. With a 64 KiB window, a join of a whole window holds back its acknowledgment until it is let go, and the sender stops and waits. Linux's acknowledgments come every 10 or 11 segments, about 16 KiB. With the limit at 16 KiB (build E), tcp_in was about 840 against B's 795 (two rounds, both in E's favour), and tcp_out the same.

### Considered and not done

- **TSO and checksum offload.** The card on slirp offers neither. K228 already uses them on a tap (64 KiB TSO, joined receive).
- **Cutting segments in software in the driver** (GSO). TCP already hands the driver whole frames in batches of 64, through shared memory, and the per-frame cost on the way out was the doorbell, now gone. GSO would save the frame ring's copy but needs a second segmenter, with its own checks, in the driver. It is left until a profile shows the copies first.
- **Window scaling, timestamps, buffers.** TheTaaJ already asks for window scale 7, timestamps and SACK, with 256 KiB buffers. slirp refuses all three, so nothing on this side changes the 64 KiB limit.
- **Fewer copies on receive** (DMA straight into the listener's ring). The ring is shared with the network service, which is another process. The driver may write only into its own memory and the card's, so this would mean the service mapping the driver's DMA buffers. Not done: it gives up the rule that a process's memory is not shared with another's unless a ring is made for that purpose.

## Before and after, against Linux

The final numbers are below (*The goals* and *Testing note*). Factors are Linux's speed divided by TheTaaJ's; under 1 means TheTaaJ is faster.

The final comparison: the final build (F) and stack-night-4 built the same way (A), both as bench-1 builds them (stripped, address randomisation on), alternated over three rounds of one boot each, 3 timed runs per boot after a warm-up run; Linux (bench-1's Alpine image) booted before and after them. Everything under one lock, nothing else measured meanwhile. Medians in MB/s (tcp_rtt in µs, lower is better); in brackets, F without the two runs during which another program pushed the host's load to 5.2 (its tcp_rtt doubled in them).

| | stack-night-4 | net-fast-1 | Linux | Linux / stack-night-4 | Linux / net-fast-1 |
|---|---|---|---|---|---|
| tcp_out | 270 | 388 (414) | 440 | 1.63 | 1.13 (1.06) |
| tcp_in | 343 | 841 (844) | 1059 | 3.09 | 1.26 (1.25) |
| tcp_rtt (TheTaaJ / Linux: time) | 107 | 101 (98) | 84 | 1.27 | 1.20 (1.17) |

TheTaaJ against itself: 1.44 times faster sending (1.53 without the loaded runs), 2.45 times faster receiving. Linux is still ahead on this machine, by 6-13% sending and about 25% receiving. bench-1 had measured 1.84 and 3.18.

The raw runs (second runs only, 9 per build, 6 for Linux):

- stack-night-4: tcp_in 363 347 350 330 336 326 343 354 336; tcp_out 247 228 234 267 277 270 274 274 281.
- net-fast-1: tcp_in 936 420 611 962 841 869 844 793 671; tcp_out 414 186 340 459 414 444 388 361 298 (the second and third of each list are the loaded runs).
- Linux: tcp_in 1096 1022 1134 1108 963 1004; tcp_out 416 479 510 434 429 446.

## Round two: the e1000, copies, acknowledgments, latency, a tap

A review of round one asked for six things: acknowledgments as Linux sends them, fewer copies on receive, the round trip (1.20 times Linux's), the e1000 batched like virtio, the tap benchmark with offloads, and the documentation's stale quotes. Each was measured on bench-1's machine as before (alternating images, one boot each, 3 timed runs after a warm-up, under one lock), against Linux on the same machine.

### Acknowledgments: already one per joined segment

The figure in the review (26768 pure acknowledgments against Linux's 4510) came from build B, before the joiner. A packet capture of the committed build (F) during tcp_in counted 9628 acknowledgments for 93204 data segments over two runs: 9.7 segments per acknowledgment, about 4800 a run, Linux's rate. The most common acknowledgment covers 11 segments; 1240 cover one (the ends of batches). The stack already acknowledges a joined segment of two MSS or more at once, holds in-order data back to the batch's end, and acknowledges every second segment otherwise; out-of-order data and FIN are acknowledged at once (K228). Nothing was changed. Larger joins were measured in round one (bug 4): with slirp's 64 KiB window, a join holds its acknowledgment, and 16 KiB stays the best.

### Receive copies: one fewer each way

On receive a byte was copied five times inside TheTaaJ: the card's DMA buffer into the listener ring (nic), the ring into the service's own frame (net: checked there, never read twice from shared memory), the frame into the connection's buffer, the buffer into a record buffer, and the record into the program's ring. The fourth is gone: `send_in` pushes straight from the connection's buffer into the program's ring, in two pieces when the buffer wraps (`Stack::tcp_peek_parts`). On sending, a record the connection has room for whole is copied from the program's ring straight into the connection's send buffer (`Stack::tcp_write_with`, `Consumer::next_in_place`); only a record it takes in part waits in `carry`. Each byte is still read from shared memory once. The others stay: the first and second are the two processes' own copies (a ring is the only memory they share), and the third is the connection's buffer, which outlives the frame.

Measured (F against the final build, virtio, 8 runs each, alternated): tcp_out 406 to 435 MB/s; tcp_in 901 to 877, inside the noise (two identical builds differed by 7% in one session).

### The e1000 and e1000e

The e1000 driver wrote TDT for every frame and RDT for every buffer, had rings of 16 and 32 descriptors, and read ICR on every interrupt: every register access is an exit to the hypervisor. Now, as Linux's e1000e:

1. **TDT once a batch** (`batch_sends`, `kick`, at least every TELL_AFTER = 32 frames; `transmit_full` kicks before it says "full"). The service calls `Card::kick` as for virtio.
2. **RDT once a look, and once 16 buffers are given back** (`give_back_in_batches`, Linux's E1000_RX_BUFFER_WRITE).
3. **256 descriptors each way** (DMA 26 to 258 pages: `drivers.table`, `E1000_DMA_PAGES` now worked out from the crate's layout). A 64 KiB window fits the receive ring, and the transmit ring holds 25 longest segments to cut up, not one.
4. **ICR not read on a queue's own MSI-X vector** (`queue_interrupt_seen`, through the new `Card::interrupt_seen_on`): EIAC cleared those causes as the message went.

Step by step, QEMU's 82574L (`NIC=e1000e`), medians in MB/s and µs:

| | tcp_in | tcp_out | tcp_rtt |
|---|---|---|---|
| F (round one) | ~65 | ~30 | ~165 |
| 1 and 3, one RDT write a look | ~340 | ~200 | ~170 |
| and a send interrupt only while full (later removed) | ~450 | ~260 | ~167 |
| and no ICR read on queue vectors | 478 | 301 | 158 |
| and RDT every 16 | 492 | 286 | 161 |
| the same, send interrupts on again (final) | 470 | 261 | 127 |

(The first three rows were taken with the host at load 6-7, the rest at 2-4; F at load 2-3 gave about 75, 40 and 110-130.) The send interrupt asked for only while the ring is full, as virtio's queue is quiet, was a win before step 4 but not after it, and cost a quarter of the round trip; the final build leaves send interrupts on, as Linux does. Interrupt moderation (ITR, K246) stays at Linux's starting 20000 a second: Linux's default dynamic mode (3) also stays at 20000 for small packets, and QEMU's ITR does not delay an interrupt after a quiet spell.

### The round trip

Two things were tried and measured, neither kept:

- **A short busy poll** (NAPI's polling while busy): after frames moved, the card service and the network service's shard thread looked again for 50 µs without waiting, giving up the CPU each round. On virtio it was much worse (tcp_rtt 108 to 155 µs, tcp_in 870 to 680): on two CPUs, two threads polling took the CPU from the program the reply was for. On the e1000e it helped (157 to 137), but the send interrupt above did more, for nothing. Removed. The virtio queues already poll as NAPI does through the event index (round one): the driver asks for an interrupt only when it has stopped looking.
- **The kernel's halt polling** (K252, `idlepoll=on`): tcp_rtt 92 to 83 µs, tcp_in 940 to 950-1000. Not changed: it is off by default on KVM with shared CPUs, the rule Linux's cpuidle-haltpoll follows, and it burns host CPU; a kernel change belongs to its own entry.

The rest of the gap is the hops: a reply wakes the card's service, then the network service, then the program (three wakes where Linux has one, its stack running in the interrupt's softirq). That is the microkernel's price; the services stay restartable processes.

### Before and after, against Linux (round two)

Virtio (bench-1's card): round one's build (F) and the final build alternated over two rounds, 4 runs each per round, Linux after each round. The e1000e: the final build (N), F and Linux alternated the same way, two rounds of 4 runs (10 timed runs each), with the host loaded by other work (load about 7); in brackets, the quieter session (load 2-3) that compared the same behaviour (M: N's code with the switch it was measured by) against F, with Linux from the session before it. Medians, MB/s (tcp_rtt in µs). Factors: Linux / TheTaaJ (time for tcp_rtt); under 1, TheTaaJ is faster.

| | net-fast-1 round one | final | Linux | Linux / final |
|---|---|---|---|---|
| virtio tcp_out | 406 | 435 | 489 | 1.12 |
| virtio tcp_in | 901 | 877 | 1078 | 1.23 |
| virtio tcp_rtt | 94 | 98 | 79 | 1.24 |
| e1000e tcp_out | 29 (38) | 166 (261) | 150 (233) | 0.90 (0.89) |
| e1000e tcp_in | 62 (72) | 322 (470) | 210 (260) | 0.65 (0.55) |
| e1000e tcp_rtt | 171 (132) | 190 (127) | 135 (125) | 1.41 (1.02) |

On the e1000e, the card VMware gives, TheTaaJ now moves bytes faster than Linux both ways, 1.1 to 1.8 times, where it was 3 to 7 times slower. Its round trip matched Linux's on the quiet host and was 1.4 times Linux's on the loaded one, worse than round one's there (a reply needs three processes woken; under load each waits longer for a CPU). On virtio over slirp TheTaaJ is not yet ahead: 12% behind sending, 23% receiving, 24% in the round trip.

### The tap, with offloads (`make netbench-tap64`)

TCP checksums and TSO on, the card joining segments it receives, 256 MiB each way, KVM. One CPU (the target's default):

| | TheTaaJ, vhost off | Linux, vhost off | TheTaaJ, vhost on | Linux, vhost on |
|---|---|---|---|---|
| TCP out (MB/s) | 854 | 2622 | 798 | 2169 |
| TCP in (MB/s) | 599 | 3188 | 533 | 3046 |
| connections a second | 3649 | 5749 | 3530 | 7872 |
| loopback (MB/s) | 1284 | 3749 | 1222 | 3821 |

Two CPUs, vhost on (`SMP=2 tools/nettap/tap-bench.sh`): TheTaaJ out 1890, in 948, 4573 connections a second, loopback 2797; Linux 2438, 3081, 8104, 2466. **TheTaaJ does not beat Linux on a tap.** It is ahead only through loopback on two CPUs. On one CPU every frame costs three processes' switches (card service, network service, program) where Linux's stack runs inside the interrupt. On two, sending is at 78% of Linux and receiving at 31%. Receiving is the gap to close next (below, "Not done").

### Stale documentation

Every quote in the three chapters from a file this entry changed now matches its source (`~/src/doc-check.py`): the e1000 receive loop, the devices table section (rewritten to quote `devices/drivers.table`), virtio's `take_used`, the stack's ARP, ICMP, loopback, source address, first number and interface quotes, TCP's congestion window, and the network service's watch list, DHCP, ring listen, hold and stream quotes. Where the code had moved, the prose moved with it (the port rule now in `net/src/ports.rs`, with `net.ssh`; streams watched by the shard's thread; byte counting in congestion growth).

## Bugs

1. **A doorbell for every frame sent** (the profile).
   - Evidence: 44.6% of the samples during tcp_out were at the `outw` in `Registers::notify`.
   - Cause: `Pair::send` notified after each frame. Every I/O-port write is an exit to the hypervisor.
   - Fix: steps 1 and 2.
   - Proof: tcp_out from 259 to 430 MB/s with steps 1-3, the same session. All network boots pass (below), including kill64-test, which kills the driver in the middle of sending.
2. **The DMA buffer zeroed whole for every frame.**
   - Evidence: `memset` in the driver's profile; by reading, `write_bytes(0, size)` over the whole run before the copy.
   - Fix: only the header and the padding.
   - Proof: by reading (the card reads the header, the frame, and for a short frame the padding to 60 bytes; all three are written). The boots' short frames (ARP, SYN, pure acknowledgments) are answered.
3. **The checksum two bytes at a time.**
   - Evidence: `write_with` (the frame's checksum) in the network service's profile.
   - Fix: step 4.
   - Proof: the new test compares it with the old two-bytes-at-a-time sum for every start 0..33 and length 0..100, long lengths up to 69000, a carried-in sum and all-0xFF data; and that only zeroes sum to zero. Six hand mutants, all caught (below).
4. **A join of a whole window slowed receiving** (found while building step 5, not shipped).
   - Evidence: build D, joins up to 64 KiB: tcp_in about 570 against 715.
   - Cause: slirp's 64 KiB window, and an acknowledgment held until the join is let go.
   - Fix: the 16 KiB limit, and letting go as soon as no other full segment fits.
   - Proof: build E against B (above); `a_limit_lets_go_as_soon_as_it_is_reached`.
5. **Found by the review (round 1), fixed before anything was committed:**
   - *An underflow in the joiner.* `fits` was worked out before checking that a frame was held, as `length + size - data`. After a flush `length` is 0 and `data` is not, so a segment shorter than the old headers (a keystroke) wrapped. The release build wraps quietly and the value was not used, but a build with overflow checks would panic on a peer's small segment. Fixed: worked out only while a frame is held, as `length - data + size`. Test: `a_short_segment_after_a_join_is_taken_alone`. It catches the old code only with overflow checks on, so the joiner's tests were also run as a debug build (`cargo test gro`: 17 passed), and the old expression put back fails it there.
   - *The IPv4 sum not checked when the card said "checked".* virtio's DATA_VALID covers TCP's sum only, and a joined frame gets a new IPv4 sum, which would have hidden a wrong one. Fixed: always checked (20 bytes). Test: `a_wrong_ipv4_sum_is_never_joined_even_if_the_card_checked`.
   - *A copy for nothing on a tap.* A 64 KiB segment the card had joined was copied into the joiner and let go at once. Fixed: passed straight on. Test: `a_segment_no_other_could_join_goes_straight_on`.
   - *With TSO the card could sit idle.* A few long frames fill the transmit queue before KICK_AFTER is reached. Fixed: `transmit_full` tells the card before it says "full".
   - *Frames lost before a deliberate crash.* In kill64-test's "die in the middle of sending", up to 31 frames before the fatal one had not been told to the card. Fixed: told first, as each was before.
   - The trait comment on `kick`, a wrong word in `checksum::add`'s comment, and a test comment that said the sums were made again when they were not: corrected. That test now does make both sums again (new helper `reseal`) and feeds the frames unchecked, so each header change is refused for itself and not for a wrong sum; three more changes are tried in it (ACK cleared, a reserved bit, the urgent pointer).
   - Not changed: the reviewer noted that the sums are checked on the card's buffer and then copied, so a card could change the bytes in between. A card can just as well write wrong data with right sums, so this protects nothing the stack had.
6. **The test harness ran a stale build** (in this entry's own testing).
   - Evidence: after the hand mutants, a test failed with a mutant's behaviour.
   - Cause: the script put the original file back with its old modification time, so cargo did not rebuild.
   - Fix: the script now touches each file it restores. Every result below was taken after that fix, or with a build that the next mutant forced.

7. **Round two: the e1000 told the card of every frame and every buffer.**
   - Evidence: by reading (`send`, `send_offloaded` and `receive` each wrote a tail register); bench-1 with `NIC=e1000e`: tcp_in about 65 MB/s, tcp_out 30, Linux 250 and 200 on the same card.
   - Fix: steps 1-4 of round two's e1000 section.
   - Proof: the final table above. Tests `batched_sends_tell_the_card_once_a_batch`, `the_receive_tail_is_written_once_a_look`, `receive_buffers_are_given_back_in_batches_when_asked`, `a_queue_vector_is_answered_without_reading_its_cause`. The e1000 boots pass (below).
8. **Round two: the transmit ring held one longest segment.** With 16 descriptors and up to 10 for a segment to cut up (MOST_PER_FRAME), a second could not be queued while the first went. Fix: 256 descriptors. Proof: the segment test now expects 25.
9. **Round two, found by the review:**
   - *The ring flush could write past a smaller owner's ring* (`pch.rs`, `flush_desc_rings`). The flush descriptor's place, TDT, was taken modulo this driver's ring, not the hung ring's (TDLEN), so with 256 descriptors a previous owner's 16-descriptor ring could get TDT = 16. Fixed: modulo TDLEN / 16, at most this driver's ring. (By reading; no test drives a hung ring.)
   - *A send interrupt left unmasked in MSI-X mode* after a receive vector's message. Fixed, then removed with the feature (bug 10).
   - The interrupt_when_full comment, and a sentence in chapter 09 that said a batch never waits for room: corrected, then removed with the feature.
   - Noted, not changed: the kernel's netcons now asks for 258 contiguous pages (about 1 MiB) for the e1000 and i219, from 26. netdebug64-test and netdebug-cards64-test pass; at early boot the memory is there.
10. **Round two: a send interrupt only while full slowed the round trip** (found by measuring, not shipped). Before the ICR change it took tcp_in from about 340 to 450 MB/s; after it, the comparison (8 runs each) gave 452 and 470 MB/s with and without it, and a round trip of 162 against 127 µs. Removed.
11. **Round two: a busy poll slowed virtio** (found by measuring, not shipped): above, "The round trip". Removed.

## Tests

- `cd net && cargo test --release`: 223 + 13 passed. New:
  - `checksum`: `the_same_sum_as_two_bytes_at_a_time`, `zero_only_from_zeroes`.
  - `gro` (13 tests): joining in order, with padding after the packet, PSH and short segments ending a join, the limit, nothing across a gap or a reordering, wrong sums going on alone (unchecked when the card did not check; a wrong IPv4 sum on a frame the card checked goes on with the card's flag, and the stack sums the IPv4 header of every frame), everything that may not be joined going on as it came (options, fragments including the last fragment, UDP, ARP, short, lying lengths, TCP header past the packet or too short, SYN/FIN/RST/URG/ECE/CWR, no data), a changed header byte (each one tried), and 20000 random and mutated frames that must never panic, never be joined wrongly, and come out with every byte in order.
  - `stack`: `segments_joined_by_the_driver_carry_the_same_bytes_with_fewer_acknowledgments`: 600000 bytes from one stack to another, with and without the joiner, and with a reordering in each batch. The same bytes in order, nothing sent again, and fewer than a third of the acknowledgments.
- `cd virtio && cargo test --release`: 131 passed. `net::accepted` now takes EVENT_IDX when offered, and only then (its test changed).
- **Hand mutants: 24 of 25 caught, the one left equivalent.**
  - Checksum (6): a word dropped from a block; one fold instead of all; no byte swap; the last pair read big-endian; the second sum's carry lost; the tail's words dropped.
  - Joiner (19): no sequence check; a longer segment joined; no header check; the IPv4 sum not made again; sums not checked; FIN joined; the acknowledgment number not compared; PSH lost; the limit ignored while holding; only "more fragments" checked, not the offset (missed at first: the test's "last fragment" had a wrong IPv4 sum, so it was refused for that; fixed, then caught); the IPv4 length not checked against the frame; a segment with no data joined; the window not compared; the options not compared; the IPv4 sum not checked; a frame with a wrong sum passed on as checked; a long segment held. Missed, and equivalent: the limit check on joining removed. A frame is held only if another as long would fit under the limit (`feed` passes a segment straight on when `size + size > limit`, and `room_for_another` lets go after a join), and a segment joins only if it is no longer than the first, so the check can never be false when reached. It stays as a second guard.
- `cargo check --release --target aarch64-unknown-none --bin nic --bin net --bin e1000`: clean. Clippy with tools/unsafe-check.sh's lints, on user's nic and net and on the net and virtio crates: clean.
- Fuzzing: the joiner's hostile-input test above (20000 frames, random and mutated from real ones). The TCP and IPv4 parsers did not change.
- Coverage (`python3 tools/coverage.py net virtio`): net 97.5% of lines (floor 97), virtio 95.7% (floor 92); both at or above their floors.

- Round two:
  - `cd e1000 && cargo test --release`: 58 passed. New or changed: `batched_sends_tell_the_card_once_a_batch`, `the_receive_tail_is_written_once_a_look`, `receive_buffers_are_given_back_in_batches_when_asked` (a ring's worth three times round, never short), `a_queue_vector_is_answered_without_reading_its_cause`; the full-ring and segment tests follow the new ring sizes. The simulator counts RDT writes.
  - `cd net && cargo test --release`: 225 + 13 passed. New: `a_ring_shows_and_takes_its_bytes_in_two_pieces_round_its_end`, `written_in_place_is_sent_as_written`.
  - `cd devices && cargo test --release`: 355 passed (the table's DMA rows and their mutations at 258). `cd servicefile && cargo test --release`: 73 + 9 passed.
  - **Hand mutants: 15 of 15 caught.** e1000 (10): batch never told; unbatched sends held; full ring not told; RDT never written; RDT to the wrong place; ICR not read without MSI-X; one untold frame kept; the receive batch never told; the queue vector's mask not given again. net (5): an empty push filled; the second piece lost; a wrapped peek cut short; `most` ignored; written before the connection is made.
  - `cargo check --release` of user's e1000, i219, nic and net: clean.
  - Coverage (`python3 tools/coverage.py net e1000 devices`): net 97.3% (floor 97), e1000 99.4% (99), devices 100% (100).
  - An independent review, twice: the first found the three points under bug 9; the second, after the fixes and the removal, found nothing.

## Boots

On the final build, one at a time (two in parallel in one tree had raced each other rebuilding the image, so those were run again alone): net64-test, tcp64-test, kill64-test (the driver dies in the middle of sending), netbench64-test (virtio and e1000e), virtio-modern64-test, prt64-test (a modern virtio card on wired interrupts, no MSI-X), e1000-64-tcp-test, netstress64-test, sshd64-test, quickboot64-test, boot64-test, netdebug64-test, aarch64-net-test, riscv64-net-test: **all 14 passed.** Before the review's fixes, on the build before them, http64-test, ssh64-test, wifi64-test, route64-test, ip64-test and iommu64-test passed too. The logs show `[nic] event index: ...` on every virtio boot, and `joining TCP segments ...` in tcp64, netbench64 (virtio and e1000e) and netstress64.

## Boots (round two)

On the final build, one at a time: e1000-64-test, e1000-64-tcp-test, e1000-64-82540em-test, e1000-64-82574l-test, e1000-64-ip-test, e1000-64-ipv6-test, netdebug64-test and netdebug-cards64-test (the kernel's netcons on the e1000 and i219, with the larger DMA), net64-test, tcp64-test, kill64-test, netbench64-test (virtio and e1000e), virtio-modern64-test, prt64-test, netstress64-test, sshd64-test, http64-test, iommu64-test (the e1000's DMA through the IOMMU), aarch64-e1000-test, aarch64-net-test, aarch64-netdebug-test, riscv64-net-test, quickboot64-test: **all 23 passed.**

## Not done

- Cutting segments in software in the driver, and fewer copies on receive (above, "Considered and not done").
- (Round one's note that the tap was not measured: measured in round two, above.)
- (Round one's note that the e1000 wrote TDT for every frame, with a 16-descriptor ring: done in round two, above.)

- Round two left: receiving on a tap (31% of Linux on two CPUs). The card joins segments of up to 64 KiB there, so the cost is per byte and per hop: the copies above, two of them across processes. Next: the joined frame's payload put into the connection's buffer without the service's private copy where the ring's record can be checked in place, and the card service's copy into the listener ring done straight from the DMA buffer in larger pieces.
- Round two left: the round trip, 1.24 times Linux's on virtio. Halt polling helps (above) and is a kernel policy decision. Fewer hops (the card's service and the network service in one process) would give up a restartable driver.

## The goals

| Goal | Kept? How |
|---|---|
| Correct | The checksum equal to the old one modulo 0xFFFF and zero only for zeroes (tests against the old sum); joined segments carry the same bytes in order (stack test, 20000 hostile frames) |
| Secure | Every joined frame's lengths are checked against the frame and both sums checked before anything is joined; nothing new is shared between processes; the driver still writes only into its own and the card's memory |
| Reliable | All network boots pass, including the driver killed in the middle of sending |
| Fast | Measured: sending 270 to 388 MB/s, receiving 343 to 841, on bench-1's machine; Linux is still 1.13 and 1.26 times faster there (was 1.63 and 3.09). Round two: on the e1000e, ahead of Linux both ways; on a tap, still well behind (measured and said) |
| Old tools | No protocol, ring or message changed. Other card types (e1000, i219, rtl8168, usbnet, wlan) send as before; a virtio card without EVENT_IDX still gets one doorbell a batch. The joiner applies to all of them, and passes on unchanged everything it may not join |

## Testing note

For MaK-WSL, on stack-night-4 with this branch:

1. `cd net && cargo test --release`; `cd virtio && cargo test --release`; `cd e1000 && cargo test --release`; `cd devices && cargo test --release`.
2. `make net64-test tcp64-test e1000-64-tcp-test e1000-64-82574l-test netdebug64-test kill64-test`: pass as before.
3. bench-1's TCP rows (`bench/run.py taaj` and `linux`, see bench-1): tcp_out and tcp_in about as in the tables above; with an e1000e card (`-device e1000e` on bench-1's machine), TheTaaJ ahead of Linux both ways.
4. `make netbench-tap64`: the tap numbers above (Linux well ahead there).

Start: `make run64`.

| Type | You should see |
|---|---|
| (at boot) | `[nic] event index: a doorbell only when the card asks for one, an interrupt only when the driver does (EVENT_IDX)` |
| `fetch http://10.0.2.2:PORT/` against a host server | as before |
