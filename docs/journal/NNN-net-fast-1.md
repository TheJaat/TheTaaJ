# net-fast-1: TCP over virtio-net - batched doorbells, the event index, a faster checksum, joined segments

*Journal entry · TheJat-WSL, 2026-12-28 (M6, speed). On stack-night-4 (fc4307bb2), TheKernel unchanged at 6ac05e4d. TheTaaJ: `net/src/checksum.rs` (`add`, `sum_even`), `net/src/gro.rs` (new: `Joiner`; `pub mod gro` in `net/src/lib.rs`), `net/src/stack.rs` (a test), `virtio/src/lib.rs` (`net::accepted`), `user/src/bin/nic.rs` (`Pair::send`, `Pair::kick`, `Card::finish`, `Card::kick`), `user/src/nic_service.rs` (`Card::kick`, `serve_lines`, `Service::join_or_pass`), `documentation/14-networking.md`. bench-1 measured TCP at 1.84 times slower than Linux sending and 3.18 times slower receiving, on the same machine.*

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

## Boots

On the final build, one at a time (two in parallel in one tree had raced each other rebuilding the image, so those were run again alone): net64-test, tcp64-test, kill64-test (the driver dies in the middle of sending), netbench64-test (virtio and e1000e), virtio-modern64-test, prt64-test (a modern virtio card on wired interrupts, no MSI-X), e1000-64-tcp-test, netstress64-test, sshd64-test, quickboot64-test, boot64-test, netdebug64-test, aarch64-net-test, riscv64-net-test: **all 14 passed.** Before the review's fixes, on the build before them, http64-test, ssh64-test, wifi64-test, route64-test, ip64-test and iommu64-test passed too. The logs show `[nic] event index: ...` on every virtio boot, and `joining TCP segments ...` in tcp64, netbench64 (virtio and e1000e) and netstress64.

## Not done

- Cutting segments in software in the driver, and fewer copies on receive (above, "Considered and not done").
- On a tap with offloads (K228's `make netbench-tap64`), steps 1-4 should help too, and step 5 does nothing (the card already joins). Not measured here.
- The e1000 driver (`e1000/src/lib.rs`, `send` and `send_offloaded`) still writes its tail register (TDT) for every frame, also an exit to the hypervisor under QEMU. The same batching fits it: write TDT in `Card::kick`. Its transmit ring is also only 16 descriptors (`TX_DESCRIPTORS`), and the card is asked for an interrupt for every frame it sends (RS on each descriptor; ITR moderation, K246, caps how often they come). A larger ring and TDT once a batch belong together. Not done here: bench-1 uses virtio, and the e1000 crate's tests check TDT after every send, so it is its own change with its own measurement (`make e1000-64-tcp-test`'s card).

## The goals

| Goal | Kept? How |
|---|---|
| Correct | The checksum equal to the old one modulo 0xFFFF and zero only for zeroes (tests against the old sum); joined segments carry the same bytes in order (stack test, 20000 hostile frames) |
| Secure | Every joined frame's lengths are checked against the frame and both sums checked before anything is joined; nothing new is shared between processes; the driver still writes only into its own and the card's memory |
| Reliable | All network boots pass, including the driver killed in the middle of sending |
| Fast | Measured: sending 270 to 388 MB/s, receiving 343 to 841, on bench-1's machine; Linux is still 1.13 and 1.26 times faster there (was 1.63 and 3.09) |
| Old tools | No protocol, ring or message changed. Other card types (e1000, i219, rtl8168, usbnet, wlan) send as before; a virtio card without EVENT_IDX still gets one doorbell a batch. The joiner applies to all of them, and passes on unchanged everything it may not join |

## Testing note

For MaK-WSL, on stack-night-4 with this branch:

1. `cd net && cargo test --release`; `cd virtio && cargo test --release`.
2. `make net64-test tcp64-test e1000-64-tcp-test kill64-test`: pass as before.
3. bench-1's TCP rows (`bench/run.py taaj` and `linux`, see bench-1): tcp_out and tcp_in about as in the table above.

Start: `make run64`.

| Type | You should see |
|---|---|
| (at boot) | `[nic] event index: a doorbell only when the card asks for one, an interrupt only when the driver does (EVENT_IDX)` |
| `fetch http://10.0.2.2:PORT/` against a host server | as before |
