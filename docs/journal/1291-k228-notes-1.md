# k228-notes-1 (K228): a joined segment acknowledged at once; no message-sized buffers on the NIC paths' stacks

*Journal entry · TheJat-WSL, 2026-12-24 (M6). On k228-rx-1 (dffb3f385), TheKernel unchanged at k228-rx-1's 31e45fc. TheTaaJ: `net/src/stack.rs` (`ACK_EVERY`'s byte rule, `deferred`), `net/src/tcp.rs` (`Connection::mss_ours`), `user/src/nic.rs` (`Nic::push`, `Way::Messages`, `Frames::next_checked_until`), `user/src/nic_service.rs` (`Service::pass_on`, `serve_lines`). k228-rx-1's "Not done" note on acknowledgments, and the open note on 16 KiB stack arrays in `Nic::push`, `Frames::next_checked_until` and `serve_lines`.*

## Why

- **Acknowledgments.** In a batch, the stack acknowledges in-order data at least every second segment (k228-1, RFC 9293 3.8.6.3 / RFC 1122 4.2.3.2: "at least every second full-sized segment"). Since k228-rx-1, a segment may be one the card joined: up to 64 KiB, about 45 full-sized segments. Counted as one, it was held for a second one, so the sender got one acknowledgment per 128 KiB within a batch. The RFC counts full-sized segments, not packets, and Linux acknowledges a joined segment of more than one full-sized segment at once. k228-rx-1 left this "if the A/B shows the sender held back". It is the RFC's rule rather than a tuning, so it is made here; the A/B still decides whether it shows in the numbers.
- **Stacks.** MaK-WSL's bug 13 showed that small thread stacks matter. Three NIC paths had a MESSAGE_MAX (16 KiB) array on the stack:
  - `Nic::push`: every frame net sends. The array was in the function's frame even on the ring path, which never uses it.
  - `Frames::next_checked_until`: every frame read. Same.
  - `Service::pass_on`: every frame passed to a listener on messages, inside the card's receive callback.
  - `serve_lines` held two more, 32 KiB, for the service's life.

## Design

- **`ACK_EVERY` counts bytes too.**
  - A connection in `deferred` now carries the segments it holds and their bytes.
  - A segment of data in order is held only while both counts stay under the rule: fewer than ACK_EVERY segments, and fewer than ACK_EVERY times the MSS this side said (`Connection::mss_ours`, the most the peer may put in one ordinary segment).
  - So a joined segment of 2 x 1460 bytes or more is answered at once. One a byte shorter is held to the batch's end, as before. Small segments keep the old rule: every second one, or the batch's end.
  - Gaps, FINs, keepalives and data outside a batch are unchanged: answered at once.
- **Each buffer the size of what goes through it:**
  - `Nic::push` sends a frame of up to FRAME_MAX in PIECE_MAX pieces (`nic::split_by`), so it uses a buffer of 1 + PIECE_MAX (1 KiB) on the stack. Only a segment the card cuts up (over FRAME_MAX, sent in message-sized pieces through messages) takes a MESSAGE_MAX buffer, on the heap and for that send only. Ring sends use neither.
  - `pass_on` sends at most FRAME_MAX through messages (a longer, joined frame is dropped before this point), in PIECE_MAX pieces, so it uses 1 + PIECE_MAX on the stack.
  - `next_checked_until` receives each piece into a MESSAGE_MAX buffer that `Way::Messages` now owns on the heap, made once when a listener is set up on messages. A smaller buffer could turn a driver's longer message into a BufferTooSmall error, which is a change of behaviour; the size stays and only its place changes.
  - `serve_lines`' request and reply buffers moved to the heap, made once.

## What changed

- `net/src/tcp.rs`: `Connection::mss_ours`.
- `net/src/stack.rs`: ACK_EVERY's comment, `deferred`'s triple, the byte rule in `receive_tcp`, and a test.
- `user/src/nic.rs`: `Nic::push`'s buffers; `Way::Messages(Assembler, Vec<u8>)`; `next_checked_until` receives into it.
- `user/src/nic_service.rs`: `pass_on`'s piece buffer; `serve_lines`' buffers on the heap.

## Bugs

1. **A joined segment was held for a second one** (k228-rx-1's note).
   - Evidence: by reading `receive_tcp`. Held counted segments only, so a 64 KiB joined segment waited for another segment or the batch's end.
   - Cause: the rule was written when every segment was at most one MSS (k228-1).
   - Fix: the byte rule above.
   - Proof: the new test `a_joined_segment_in_a_batch_is_acknowledged_at_once`. It checks a joined segment answered at once and nothing more at the batch's end; one a byte short held to the end; and a small one held, then a joined one, both answered at once. The existing every-second-segment test passes unchanged. Mutants: 3 of 4 caught (below).
2. **16 KiB arrays on the stack on every frame's path.**
   - Evidence: by reading. `Nic::push`, `next_checked_until` and `pass_on` each had `[0u8; MESSAGE_MAX]`, and Rust reserves it in the frame even on the branch that does not use it.
   - Cause: written before small thread stacks were in use (MaK-WSL's bug 13).
   - Fix: as in the Design.
   - Proof: by reading, plus `cargo check` on both machines. Every piece written into a 1 + PIECE_MAX buffer comes from `nic::split`/`split_by` with PIECE_MAX for frames of at most FRAME_MAX, and both callers check that limit before splitting. The boot runs these paths: frames through messages are QEMU's default network.

## Tests

- `cd net && cargo test --release`: 159 + 13 passed, including the new test.
- **Mutations of the byte rule: 3 of 4 caught.**
  - Caught: the first segment's byte test removed; `<` made `<=`; the threshold cut to one MSS.
  - Not caught: the byte test on the *second* held segment removed. This mutant is equivalent while ACK_EVERY is 2, because the second segment is always answered by the count rule; it matters only if ACK_EVERY is raised.
- `user/`: `cargo check --release` for the lib and for net, nic, e1000, i219, rtl8168 and usbnet, on x86-64 and `aarch64-unknown-none`: no warnings. Clippy: nothing new in these files (the `large_enum_variant` on `Way` was there before, 2 before and after).
- Fuzzing: no parser changed. The TCP segment parser and `virtio::merge` keep their fuzz targets.
- Not run under memory caps beyond 3-4 GB; no test needed more.
- **Not booted.**

## Not done

- **The A/B over the tap** (k228-1's `make netbench-tap64`), with and without this branch: whether TCP in grows with the joined segments now acknowledged at once. No speed is claimed before it.
- The checksum of a joined segment is still summed in software (k228-rx-1's note), and still waits for a profile.

## The goals

| Goal | Kept? How |
|---|---|
| Correct | RFC 1122/9293's rule read as written: every second full-sized segment's worth, a joined segment counted by its bytes |
| Reliable | Smaller stacks are safe on every frame's path; no receive buffer was made smaller (no new refusals) |
| Fast | Not claimed: the tap A/B decides |
| Old tools | Small segments acknowledged as before; message and ring protocols unchanged |

## Testing note

**Not booted.** For MaK-WSL, on top of k228-rx-1 (this branch has nothing else under it):

1. `make net64-test` and `make test64`: pass as before. Frames go through messages on QEMU's default network, which exercises `Nic::push`'s small buffer, `next_checked_until`'s heap buffer and `pass_on`.
2. `make netbench-tap64`, on k228-rx-1 and then on this branch: TCP in and out MB/s. This is the A/B for the acknowledgments.
3. `cd net && cargo test --release`.

Start: `make run64`.

| Type | You should see |
|---|---|
| `fetch http://...` (or any TCP use) | as before |
