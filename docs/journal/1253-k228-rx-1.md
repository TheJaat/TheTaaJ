# k228-rx-1 (K228 steps 3 and 4): segments the host joined, taken whole - GUEST_TSO4 with merged receive buffers

*Journal entry · TheJat-WSL, 2026-12-23 (M6). On k228-tso64-1 (151aae68f), TheKernel k228-rx-1 on k228-tso64-1's 5ef69f5. TheTaaJ: `virtio` (new `merge.rs`; `net::accepted`), `user/src/bin/nic.rs`, `devices`, `user/src/nic_service.rs`, `user/src/nic.rs`, `user/src/bin/net.rs`, `net/src/stack.rs` (tests), `fuzz` (new target `virtio_rx`). TheKernel: `abi` (`nic::OFFLOAD_JOINED`, `nic::JOINED_MAX`). k228-1's proposal (entry 1126, "Step 3's card side", items 3 and 4).*

## Why

k228-1 counted it: for the same 256 MiB in, the Linux guest received about 22,000 segments and TheTaaJ about 410,000. Linux's card hands it segments of tens of KiB, joined by the host (virtio-net's GUEST_TSO4; the host's GRO). TheTaaJ took 1460 bytes a frame: a pass of the driver, the ring, the stack and an acknowledgment decision for each. This branch takes what the host joined.

## Design

- **Features: GUEST_TSO4 with MRG_RXBUF, both or neither** (`virtio::net::accepted`), and only with GUEST_CSUM, which GUEST_TSO4 needs. With GUEST_TSO4 the host may hand over a TCP segment of up to 64 KiB; without merged buffers each receive buffer would have to hold 64 KiB. QEMU offers MRG_RXBUF on its user network too, where there is no GUEST_TSO4: there it is **not** taken, so the default boots' receive path (one buffer, one frame, a ten-byte header on the legacy card) is exactly as before. Only a tap with a vnet header (the measurement's) gets the new path.
- **Merged buffers (`virtio::merge::Joiner`).** The first buffer of a frame starts with the header, whose `num_buffers` says how many buffers the frame takes; the rest follow in the used ring, in order. `Joiner` takes one used buffer at a time:
  - one buffer (`num_buffers` 1, or 0, which the spec does not allow): the frame as it is, no copy, as before;
  - several: copied, in order, into a room of `JOINED_MAX` bytes on the driver's heap (not on a stack, nor moved with the card), and passed on once its last buffer came;
  - a count of more buffers than the driver offered: no frame - that buffer is dropped and the next taken as a first one;
  - a frame longer than the room: all its buffers taken and given back, the frame dropped;
  - every length is bounded by the buffer it came in (as before) and by the room.
  - `num_buffers` is read **only** when MRG_RXBUF was agreed: a modern card's header always has the field, but without MRG_RXBUF the card need not write it (QEMU does not), so it holds whatever an earlier frame left there.
- **The header on the legacy card is twelve bytes with merged buffers** (`Card::finish`), going out too (`num_buffers` 0 there, as the spec asks of a driver).
- **256 receive buffers** (step 4; 32 before). A joined 64 KiB segment takes 33 buffers of 2 KiB, and the card hands nothing over until it has buffers enough for the whole frame: with 32 it could never have handed one over. 256 hold seven such and the small frames between them; QEMU's receive queue has 256 entries at least. A smaller queue is offered what it holds, as before. `Carried` keeps a buffer's number in a u16 (a u8 held 255 at most). DMA memory: 160 -> 272 pages (`devices::NIC_DMA_PAGES`: the queues, 256 receive and 256 transmit buffers).
- **The checksum**, per frame as before, from the frame's first buffer's note (`checked`, now a function of its own): checked by the card (DATA_VALID), or still to be finished here (NEEDS_CSUM, as the host's joined segments come), which makes it checked.
- **The card says it (`OFFLOAD_JOINED`, 16), and a frame may then be `JOINED_MAX` bytes**: an IPv4 packet's most and the Ethernet header (65549). `nic_service` takes frames that long from such a card (`Service::longest`), passes a joined one **only to a listener on the rings** (one record holds it: asserted), and drops it for a listener on messages (counted as dropped), where a frame stays FRAME_MAX.
- **net reads into JOINED_MAX bytes** (`Frames::next_checked_until` takes a slice; net's two buffers are on the heap). A listener with a frame's room (niccheck's) skips what is longer, as the ring path did before.
- **The stack needed nothing**: it already took a segment longer than a frame (k203-1's loopback). A test now proves it from a card: `segments_joined_by_the_card_are_taken_whole`.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Receive buffers for 64 KiB | Merged 2 KiB buffers, joined by a copy | 64 KiB buffers without MRG_RXBUF ("big packets"): 64 KiB for every acknowledgment, and few buffers; 4 KiB buffers: half the copies' pieces, half the small frames' buffers |
| MRG_RXBUF on QEMU's own network | Not taken (only with GUEST_TSO4) | Taken whenever offered: every default boot's header changes, for nothing |
| A joined frame for a message listener | Dropped, counted | Cut again into frames in the driver: a second TCP segmenter, in a driver |
| A count past what was offered | That buffer dropped, the next a first one | Following the count: the same garbage either way, and longer |

## What changed

- `kernel/abi`: `nic::OFFLOAD_JOINED`, `nic::JOINED_MAX`.
- `virtio/src/merge.rs` (new): `Joiner`, `Step`; tests. `virtio/src/lib.rs`: `FEATURE_GUEST_TSO4`, `FEATURE_MRG_RXBUF`, `accepted`, its test. (`slots.rs`' random test: a loop clippy's `needless_range_loop` named, rewritten; no change to what it checks.)
- `user/src/bin/nic.rs`: `RECEIVE_BUFFERS` 256; `Carried` u16; the header with merged buffers; `joiner` and `joined` in `Card`; `take_received` through `Joiner`; `checked`; `offloads` says OFFLOAD_JOINED.
- `devices/src/lib.rs`: `NIC_DMA_PAGES` 272.
- `user/src/nic_service.rs`: `Service::longest`; a joined frame only to a ring listener; the ring's record asserted to hold JOINED_MAX.
- `user/src/nic.rs`: `next_checked_until` and the ring's reader into a slice.
- `user/src/bin/net.rs`: JOINED_MAX on the heap for the main loop and DHCP's; the log line (`... cuts segments of up to 64 KiB, joins segments coming in`).
- `net/src/stack.rs`: `segments_joined_by_the_card_are_taken_whole`.
- `fuzz`: target `virtio_rx`; `virtio` a dependency.

## Bugs

1. **A modern card's `num_buffers` would have been believed without MRG_RXBUF** (found in my review, before anything ran). My first `Joiner` read the count whenever the header was twelve bytes - always, on a modern card. Without MRG_RXBUF agreed the spec does not ask the card to fill it, and QEMU leaves it as it was: the count of an earlier frame in the same buffer. Every boot on a modern card would then have joined unrelated frames. Fix: `Joiner::new` takes `merged`, and the count is read only with it. Proof: `a_short_header_has_no_count`'s modern case (a stale count of 3 makes one frame); the mutation "count read without merged" is caught; the fuzz target's model reads the count only when merged.
2. **With 32 receive buffers a joined segment could never have arrived.** Not a bug in code that ran - found by reading the spec for this branch: a card with MRG_RXBUF waits for buffers enough for the whole frame before it hands it over, and 64 KiB takes 33 of 2 KiB. Taking GUEST_TSO4 with 32 buffers would have stalled every connection's data in at its first long segment. Fix: 256 buffers (step 4, which k228-1 had put after this step). Proof: by count (`RECEIVE_BUFFERS` 256 >= 33, `JOINED_MAX` takes 33); the boot below.

## Tests

- `cd virtio && cargo test --release`: 71 passed; 7 new for `Joiner` (one buffer as it is, 0 read as 1; several joined in order and the next a frame of its own; longer than the room dropped whole and the next kept, the room exactly kept; a count past what was offered; a buffer shorter than its header, a header alone, an empty continuation; a short header and a modern one without merged buffers have no count; a reset), and `accepted`'s joined cases.
- **Mutations of `merge.rs`**: 8 of 8 caught - the count read without `merged`, a count past the buffers offered allowed, `<= 1` as `== 1`, a frame too long joined anyway, the length or the too-long mark not reset for the next frame, `reset` keeping what is to come, the first buffer's bytes not kept.
- **Fuzz:** `FUZZ_JOBS=1 nice tools/fuzz.sh run 300 virtio_rx` (new target): the steps against a plain model of the rule, every joined frame's bytes compared, the note checked for each first buffer. 300 s: coverage 77, 113 inputs kept, no crash.
- `cd net && cargo test --release`: 158 passed (`segments_joined_by_the_card_are_taken_whole`: the 16 KiB and the 64 KiB segments handed to the receiver whole, checked, every byte through, nothing sent twice).
- `cd devices && cargo test --release`: 157 passed (nic's 272 pages).
- `user/`: `cargo check --release` of nic, net, e1000 and niccheck for x86-64, and nic, net, niccheck for `--target aarch64-unknown-none`: no warnings; clippy: none in the lines changed. The kernel library (`--lib`, both targets): none.
- **Not booted.**

## Not done

- **The measurement**: the boot steps below; TCP in is where this should show (k228-1: about 45 frames a 64 KiB in TheTaaJ's stack today).
- **Acknowledgments of joined segments**: the stack answers in-order data at least every second segment (k228-1, RFC 9293) - with 64 KiB segments, an acknowledgment per 128 KiB within a batch. Linux acknowledges a joined segment of more than one full-sized segment at once. If the A/B shows the sender held back, count bytes, not segments, for `ACK_EVERY`.
- **GUEST_TSO6, GUEST_ECN, GUEST_UFO**: not asked for (IPv6 has no offloads here at all, K58).
- **The checksum of a joined segment is summed here** (NEEDS_CSUM finished in software, 64 KiB at a time), as each frame's was before. Linux trusts NEEDS_CSUM (CHECKSUM_PARTIAL: the bytes came from the host's own stack). A measured step of its own, if the profile shows the sum.
- **e1000 and the USB adapters** join nothing (their cards have no such feature here).

## The goals

| Goal | Kept? How |
|---|---|
| Fast | One stack pass, one ring record and one acknowledgment decision per joined segment, not per 1460 bytes (measured: not yet) |
| The driver checks every length the card says | `num_buffers` bounded by the buffers offered, and read only when agreed; each buffer's length by its buffer; the frame by its room; fuzzed against a model |
| The card writes only into what it was given | The receive buffers grew inside the DMA memory, which grew with them; the rule is unchanged |
| Restartable services | A driver started again starts its `Joiner` empty; net's buffers are its own |
| Old clients | A message listener gets frames of FRAME_MAX as before; a joined one is dropped there, counted |
| The default boots unchanged | Without GUEST_TSO4 (QEMU's user network) neither feature is taken: one buffer, one frame, the same header |
| Portable | Shared code; the AArch64 card (virtio-mmio) is the same driver |

## Testing note

**Not booted.** The steps for MaK-WSL, after k228-tso64-1's:

1. **The measurement** (under the boots' lock, as k228-tso64-1's step 1, the same commands): A = k228-tso64-1 (151aae68f), B = this branch; A, B, A, B with `VHOST=on tools/nettap/tap-bench.sh taaj build/ab/k228-rx-B1 ISO_B DISK_B 256`. TCP in is the number to watch; out, connections and loopback should not fall. B's log has `[net] the card finishes checksums, checks them, cuts segments of up to 64 KiB, joins segments coming in`.
2. **No regression on the default network** (no GUEST_TSO4 there: the old path): `make net64-test`, `make aarch64-net-test`, `make netbench64-test`, `make netinfo64-test`, the full `make test64`.
3. **A modern card** (the case of bug 1): `make ip64-test` (ip-test.sh boots `virtio-net-pci,disable-legacy=on`) and `make prt64-test` (a modern card behind a bridge); and a tap measurement with `NIC=virtio-net-pci,disable-legacy=on` in step 1's command, once.

Start: `make run64`.

| Type | You should see |
|---|---|
| `netinfo` | the card up, with its address, as before |
| `fetch http://10.0.2.2/` (any page the host serves) | the page, as before |

Automated: `cd virtio && cargo test --release`, `cd net && cargo test --release`, `tools/fuzz.sh run 300 virtio_rx`; the speed: `tools/nettap/tap-bench.sh taaj LOG ISO DISK 256` A/B as above.
