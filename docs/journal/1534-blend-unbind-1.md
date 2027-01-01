# blend-unbind-1: the display's Unbind done once the batch it came in is shown, so a window's last frame is not drawn with its piece missing

*Journal entry · TheJat-WSL, 2026-12-26. On `k229-blend-2` (ee388eb93, TheKernel a67ced6f). TheTaaJ: `virtio/src/compose.rs` (`Unbinds`), `user/src/bin/gpu/three.rs`, `user/src/bin/gpu.rs`.*

## Why

The review of k229-blend-2 found an ordering fault in the gpu driver. It handled a display's Unbind as soon as it read the record: the window's share was taken out of the compositor's context and its texture let go. But the driver gathers several of the display's messages into one batch before drawing. Blits from an earlier message of the same batch could still refer to that window. When the batch was drawn, `Three::compose` found no source for them (`source` is None), skipped them, and the frame showed the window's place without its piece: the desktop's pixels, or the CPU's holes. One frame only, but visible when a window closes.

Before starting: no branch carries this. `git branch -r` shows no blend-unbind branch. k229-blend-2 is not merged, so this branch is built on it. Its journal (1531-k229-blend-2.md) and its reviews' fixes cover a lost Unbind kept by the display for its next flush (479ba9537) and the Adopt status 5 vs 6 (ee388eb93), but not this order. The K229 row (docs/items/era-19.md) lists no step for it. The lane rules list K229's virgl path as MaK's claim; the coordinator gave the display and GPU to this lane for this item.

## Bugs

### 1. An Unbind in a batch dropped a window's share or texture under the batch's earlier blits

- **Evidence**: in `flushes_loop`, the `MARK_UNBIND` record called `three.unbind` at once. Blit records only go into `extra`, and are drawn by `flush_composed` → `three.compose` after the inner loop ends. A drain holding [a flush message with blits of window w] and then [the display's Unbind of w] (the display sends an Unbind the moment a window closes, `Screen::unbind`) unbound w before its blits were drawn. `compose`'s `let Some(source) = self.source(place.window) else { continue }` then skipped them.
- **Fix**: the Unbind is kept until the batch is shown.
  - `virtio::compose::Unbinds` is a list of up to 64 windows, host-tested. `defer` adds a window once, however often it comes. `take` removes a window's entry if it is there. `next` hands them out in order.
  - `Three::unbind_later` adds to it. If the list is full, the Unbind is done at once, as before.
  - After every batch's flush, whether or not anything was drawn, `flushes_loop` calls `Three::unbinds_due`, which does them in order.
  - Four places keep the display's order:
    - A **Bind** first does a waiting Unbind of its window, and of the window its share is bound to now. Otherwise the share would still be bound to the closed window and the Bind refused `Taken`.
    - An **Adopt** first does its window's waiting Unbind. Left waiting, it would let go the texture the Adopt just made.
    - An Adopt at the most textures (`TEXTURES_MAX`) does every waiting Unbind first rather than refuse. Their textures were about to go anyway; only at that limit may a closing window's last frame miss a piece.
    - A Hello (`unbind_all`) forgets the list, since every window is let go then anyway.
  - The inner loop counts a waiting Unbind as something gathered. An Unbind alone is then done as soon as no more messages are waiting, not left until some later flush.
- **Proof**:
  - `compose::tests::unbinds_wait_for_the_batch_in_their_order_and_a_bind_takes_its_own` checks:
    - order;
    - a window kept once;
    - `take` of one in the middle keeping the others' order;
    - `take` of one never there or already taken;
    - the full list refusing a new window but not one already there;
    - the last slot taken out and filled again.
  - virgl64-test passes with Mesa built for this branch. Its texture runs let go windows' textures through Unbind and Adopt 14 times ("window N's texture let go" in build/virgl64.log). The screen compares still hold: the GPU-composed window against softpipe's, 269 of 307200 pixels differ, by at most 150, 8 on an edge, 0 magenta.
  - The one-frame hole itself is not caught by a boot. virgl64-test takes its screens while windows stay open, and the driver loop is not host-tested.

## Tests

On TheJat-WSL, 2026-12-26, cargo under `systemd-run --user --scope -p MemoryMax=3G`:

- **`cd virtio && cargo test`: 129 passed** (128 before, and the new test).
- **Hand mutations of `Unbinds`**, each alone, then restored. All 8 were caught by the new test:
  - `defer` without its already-there check;
  - `defer` full one early;
  - `defer` saying "kept" when full;
  - `defer` not storing the window;
  - `take` shifting from the wrong slot;
  - `take` not counting down;
  - `next` handing out the last instead of the first;
  - `is_empty` wrong.
- **Mesa** was built for this branch (`make mesa64`: 25.0.7, softpipe and OSMesa; glspin with `--mark-memory`). No other worktree had a glspin with the k229-blend-2 patches. The render node (/dev/dri/renderD128) was open to all, so no help from the user was needed.
- **`make virgl64-test`**: passed. The three "Submit refused: Size" lines are virglcheck's own checks (k229-virgl-1's journal lists 3).
- **`make gui64-test`**: passed.
- **`make quickboot64-test`**: passed (the shell in 1.544 s).

Reviewed: the whole diff read as a reviewer would. Checked:
- every way out of a batch reaches `unbinds_due`: the flush, an empty batch after an Unbind alone, a layout change that drops the batch, and a carried message, whose own Unbinds come before its blits in the display's message and so are done before its blits are drawn in the next batch.
- the 3D serve path, which runs only when nothing is gathered, never runs with an Unbind waiting.
- the loop after the flush only runs `unbind` for each window, as the record did before.
- a refused Adopt (no 3D, does not fit, not plain) still lets go the window's old texture first, as before.
- no debug output was left.

Found nothing to fix.

## The goals

- Reliable: a closing window's last frame on the GPU is drawn whole. The display's order of Unbind, Bind and Adopt is kept as it sent them.

## Testing note

```
cd virtio && cargo test
make mesa64
make virgl64-test
make gui64-test
make quickboot64-test
```

`cargo test` ends with 129 passed. virgl64-test (with Mesa built) ends with "virgl64-test passed" and prints "window N's texture let go" lines from its texture runs. gui64-test and quickboot64-test pass.
