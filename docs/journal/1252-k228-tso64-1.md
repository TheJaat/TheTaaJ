# k228-tso64-1 (K228 step 2): 64 KiB segments to the virtio card, as one descriptor each

*Journal entry · TheJat-WSL, 2026-12-23 (M6, the user's order for the night: all of M6 built, at full quality). On m5-all-1 (28dbc1869, which holds k228-2), TheKernel k228-tso64-1 on m5-all-1's 1779f71. TheTaaJ: `virtio` (new `slots.rs`), `user/src/bin/nic.rs`, `devices`, `net/src/stack.rs`, `user/src/bin/net.rs`, `user/src/nic.rs`, `user/src/nic_service.rs`. TheKernel: `abi` (`nic::OFFLOAD_SEGMENT_LARGE`, `nic::SEGMENTED_LARGE`). k228-1's proposal (entry 1126, "Step 3's card side", item 2), after k228-2's item 1.*

## Why

k228-1 (entry 1126) counted where Linux's lead over a tap comes from: for the same 256 MiB, Linux sends 64 KiB segments to its card and TheTaaJ 16 KiB, so TheTaaJ's stack, rings, driver and card do four passes where Linux does one. k228-2 (MaK-WSL, in m5-all-1) gave the card seven 16 KiB segments at once. This branch is the next item of the proposal: segments of 64 KiB.

## Design

- **The card says it takes them: `OFFLOAD_SEGMENT_LARGE` (8)**, a new bit of INFO's offloads, only beside OFFLOAD_SEGMENT. A segment may then be `SEGMENTED_LARGE` bytes, headers and all: **65535**, 64 KiB less one. That is under Linux's GSO limit (65536 bytes), and inside IPv4's 65535-byte packet, so the IP header's 16-bit length is never cut short.
- **Only through the rings (K54).** Through messages a segment stays SEGMENTED_MAX (16 KiB): the driver's `Assembler` for messages keeps its 16 KiB array, and `Nic::push` refuses a longer frame on the message path before any piece goes (`InvalidArgument`, no torn frame). So the stack is told `large` only when the card says so **and** its frames go through the rings (`Nic::takes_large`). A driver started again that did not take the rings gets 16 KiB segments again: net tells the stack the card's offloads again after every new listen (`offloads_of`, with each card's INFO bits kept in `Service::offered`).
- **The stack (`net`):** `Offloads::large`. `tcp_flush` gives a connection whose card cuts segments and takes large ones `SEGMENT_LARGE - OPTIONS_MAX` bytes of room (65441 bytes of data), else 16 KiB as before. Loopback is unchanged (its segments are SEGMENTED_MAX, k203-1's); IPv6 has no offloads, as before. The frame being built (`out`) is 64 KiB. The TCP sender needed nothing: a segment is already bounded by the window, the congestion window in whole segments, and the room it is given.
- **The driver (`nic`): 256 transmit buffers of 2 KiB, taken in runs** (`virtio::slots`). The buffers are side by side in the DMA memory, so a run of them is one piece of physical memory and goes to the card as **one descriptor**: a 64 KiB segment is 33 buffers and one descriptor, where k228-2's chain would have been 33. `Slots::take` looks for one free run long enough, first from where the last frame ended (the card gives buffers back in about the order it took them), then before; only if there is none does it chain the free runs it finds, in order. It never fails for want of a run, only for want of buffers (or of room for the chain's pieces, which cannot happen here: a chain has at most as many runs as buffers). Seven 64 KiB segments fit in the card at once, as seven 16 KiB ones did in k228-2.
- **A descriptor refused gives its buffers back.** If the queue has no descriptors left for the chain, `send` gives the buffers back before it says "no room" (k228-2's copy of the bitmap did that by not storing it).
- **DMA memory: 64 -> 160 pages** (`devices::NIC_DMA_PAGES`: the queues' 64 KiB, 32 receive and 256 transmit buffers of 2 KiB). The driver still refuses to start with less (`DMA_NEEDED`).
- **The driver's ring buffer** (`nic_service`'s `from_ring`) is SEGMENTED_LARGE long for a card that says it takes large segments, SEGMENTED_MAX for the others (e1000 and the USB adapters keep their 16 KiB: a longer record is refused as before).
- **The log** says it: `[net] the card finishes checksums, checks them, cuts segments of up to 64 KiB`.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How the stack learns the limit | A new offload bit, per card | Raising SEGMENTED_MAX for all: e1000's TSO path, the messages' `Assembler` (an array on the driver's stack) and every client would change at once |
| Large segments through messages | Never: refused before the first piece | Five 16 KiB messages per segment, and a 64 KiB `Assembler` in every driver |
| The driver's buffers | 2 KiB slots taken in runs, one descriptor per run | A few fixed 64 KiB areas: a small frame (an acknowledgment) would take a whole area, or two allocators would be needed; chains of 2 KiB descriptors (k228-2's): 33 descriptors and 33 reads by the card per segment |
| The limit | 65535 bytes, headers and all | 14 + 65535 (IPv4's packet limit): past 65536, Linux's GSO limit, which the host's side of a tap may hold to |

## What changed

- `kernel/abi`: `nic::OFFLOAD_SEGMENT_LARGE`, `nic::SEGMENTED_LARGE`.
- `virtio/src/slots.rs` (new): `Slots`, `Run`, `Mask`, and their tests.
- `user/src/bin/nic.rs`: `TRANSMIT_BUFFERS` 64 -> 256 as `Slots`; `BUFFERS_PER_FRAME` from SEGMENTED_LARGE; `send` writes each run and submits one descriptor per run, giving the buffers back if the queue refuses; `offloads` says OFFLOAD_SEGMENT_LARGE with TSO.
- `devices/src/lib.rs`: `NIC_DMA_PAGES` (160), its test.
- `net/src/stack.rs`: `SEGMENTED_LARGE`, `SEGMENT_LARGE`, `Offloads::large`, `Stack::offloads_on`; `tcp_flush`'s room; `out` 64 KiB; tests.
- `user/src/bin/net.rs`: `offloads_of`, `Service::offered`, the offloads told again after a driver is replaced, the log line; an assertion that net's and abi's limits agree.
- `user/src/nic.rs`: `Nic::takes_large`; the message path's refusal; the ring's record limit asserted against SEGMENTED_LARGE.
- `user/src/nic_service.rs`: `from_ring`'s length.

## Bugs

1. **My first test of large segments proved nothing.**
   - **Evidence:** `large_segments_for_a_card_that_takes_them_carry_the_same_bytes` failed with its longest segment 14,546 bytes - shorter than the 16 KiB ones.
   - **Cause:** the test, not the stack: its reader took 4 KiB every 10 ms, and 200,000 bytes were sent, so the windows never opened past a few segments. The segments were as long as the windows allowed.
   - **Fix:** with `large` the helper sends 2,000,000 bytes and reads up to 256 KiB a tick, as a program would; the 16 KiB test keeps its own numbers.
   - **Proof:** the test passes with its longest segment over SEGMENTED_MAX and at most SEGMENTED_LARGE, every byte through, nothing sent twice, and each long frame's IPv4 length equal to the frame's.
2. **Noticed, not changed (not this branch's):** `Nic::push`'s message path keeps a MESSAGE_MAX (16 KiB) array on the stack for each frame sent by messages. It runs on net's main thread, whose stack is large; MaK's rule (mail 521, bug 13) is about new such buffers. The ring path, the common one, has none.

## Tests

- `cd virtio && cargo test --release`: 64 passed, 7 of them new for `Slots`: one run, the next after it; given back and taken again; a run after the cursor before one before it, and one before it when none after is long enough; a chain of runs in order when no run is long enough, refused (nothing taken) when the chain's room is short; nothing for 0 or more than is free; no bit past the count, even when given back; and 4,000 random takes and gives for each of 1, 7, 64, 65, 200 and 256 slots against a plain model (free slots only, side by side in each run, exactly what was asked, one run whenever one was free, refused only for want of slots or room).
- **Mutations of `slots.rs`** (each made in the file, the tests run, the file put back; compared byte for byte after): 7 of 7 caught - the one-run path skipped, the cursor never moved, `give` past the count, a chain never extending a run, the second pass (before the cursor) skipped, `run_at` one short, `mark` leaving a bit free.
- `cd net && cargo test --release`: 157 passed. New: `large_segments_for_a_card_that_takes_them_carry_the_same_bytes`, `large_alone_cuts_nothing` (`large` without `segment` makes frames no longer than a frame; `offloads_on`), `a_card_that_takes_large_segments_leaves_loopback_as_it_was`. `segments_the_card_cuts_up_carry_the_same_bytes` is the same test through a helper. (One `let mut` that needed no `mut`, in an older test, fixed: the crate's tests have no warnings.)
- `cd devices && cargo test --release`: 157 passed (nic's 160 pages).
- `user/`: `cargo check --release` of nic, net and e1000 for x86-64 and `--target aarch64-unknown-none`: no warnings; `cargo clippy --release`: none in the lines changed (the files' older ones are as they were). The kernel's library (`kernel64`, `--lib`, both targets): no warnings.
- No fuzzing: no parser of outside input changed. The card's answers (descriptor numbers and lengths) are read as before.
- **Not booted.**

## Not done

- **The measurement.** The gain is k228-1's estimate (a quarter of the passes per byte out), not a number: the boot steps below.
- **K228 step 3**: incoming segments joined (GUEST_TSO4 with MRG_RXBUF) and more receive buffers - the next branch.
- **e1000's TSO** stays at 16 KiB (its buffers are 2 KiB chained, as nic's were). After step 3, if the Intel cards matter for speed.
- **Loopback at 64 KiB** (k203-1's segments to itself): not changed here; a loopback measurement first.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | A quarter of the stack's, the rings' and the driver's passes per byte out, and one descriptor per segment (measured: not yet) |
| The card reads only what it was given | Every run is inside the transmit area (`Slots` keeps no slot past its count; tested); the DMA memory grew, the rule did not |
| Every length checked | The driver still refuses a frame longer than its buffers hold; the stack's segments are asserted against SEGMENTED_LARGE in the tests |
| Restartable services | A driver started again is asked again; large segments only after it took the rings |
| Old clients | A client that does not know the bit sends 16 KiB as before; e1000 and USB adapters unchanged |
| Portable | Shared code; AArch64's virtio-mmio card gets the same 160 pages and the same driver |

## Testing note

**Not booted.** The steps for MaK-WSL, in order:

1. **The measurement** (under the boots' lock, KVM, one CPU, tap with vhost-net, 256 MiB each way, as k228-1): build `iso64 cprogs64 tfstool-rs` in a tree at m5-all-1 (A, 28dbc1869) and in one at this branch (B); copy each ISO and a test disk aside; then A, B, A, B: `VHOST=on tools/nettap/tap-bench.sh taaj build/ab/k228-tso64-A1 ISO_A DISK_A 256` and so on (the logs under `build/ab/`: QEMU's socket path must stay under 108 bytes, k228-1's bug 3). Compare TCP out, TCP in, connections and loopback. B's log has `[net] the card finishes checksums, checks them, cuts segments of up to 64 KiB`; A's says `cuts segments` with nothing after.
2. **No regression:** `make net64-test`, `make aarch64-net-test`, `make netbench64-test`, and the full `make test64` with the night's stack. On the default boots (QEMU's user network) the card offers no TSO, so the new path does not run there - only the tap measurement exercises it.

Start: `make run64`.

| Type | You should see |
|---|---|
| `netinfo` | the card up, with its address, as before |
| `fetch http://10.0.2.2/` (any page the host serves) | the page, as before |

Automated: `cd virtio && cargo test --release`, `cd net && cargo test --release`, `cd devices && cargo test --release`; the speed: `tools/nettap/tap-bench.sh taaj LOG ISO DISK 256` A/B as above.
