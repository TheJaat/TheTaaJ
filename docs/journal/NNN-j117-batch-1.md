# Discards gathered and sent together: a remove no longer pays a request to the disk (j117-batch-1, J117)

*Journal entry #NNN · TheJat-WSL, the night of 2026-12-16 to 17. On `j115-5`. Milestone 3. J117's "not done" from trim-2 (entry 477): "Discards in flight. Each is answered before the next is sent."*

## Measured first

trim-2 left "several discards in flight" for later. Before building that, I measured what discards cost. fs's timings (`etc/fs-times`, j115-2) now time a fourth kind of disk wait, **discard**, beside read, write and flush (`taaj::disk::Wait::DISCARD`). `QUICK=1 TIMES=1 make smallfiles64-test`, a PC under KVM, whose virtio-blk disk takes discards like every test disk ("[fs] the disk takes discards: units of 1 sectors"):

| fs request | commit | disk write | flush | **discard** |
|---|---|---|---|---|
| CLOSE of a file made | 495-533 µs | 334-386 µs (1.0) | 54-79 µs | **0** |
| REMOVE | 376-389 µs | 238-247 µs (1.0) | 48 µs | **46-56 µs (1.0-1.2)** |

(In brackets, requests per fs request.)

- **Making files discards nothing.** What one commit frees, the next takes again before it could be told.
- **A remove pays about one discard of ~50 µs**, 12-14% of its commit.
- **Several in flight would gain nothing,** because there is one discard a commit. The drivers also do each DISCARD alone, after draining (`serve_queued`). What costs is the number of requests.

## What changed

- **`Volume`** keeps the blocks freed by commits before the last in a sorted set. A commit tells them to the device together, in merged runs, once `DISCARD_BATCH` (256 blocks, 1 MiB) wait. A file of 1 MiB or more removed is still told at the next commit, as before. `set_discard_batch(n)` changes the batch; 1 is the old behaviour.
- **Why waiting longer is as safe** (the argument of trim-2, carried on):
  - After commit M is on the medium, the slots name trees M and M-1.
  - Every block of the committed tree stays marked used until the commit that drops it. Bits are cleared only by `update_free_map` in a commit, or by a free map replaced whole: a rebuild that walks the committed tree, the map read at mount, a resize.
  - So M-1's blocks that are free now are exactly the ones commit M freed, and those wait another round.
  - Any other waiting block that is free now is in neither tree. One given out again since is used, and left out by `discard_free`, as before. Past a shrunk end, a block reads as not free.
- **`taaj::disk`:** `WAIT_KINDS` = 4, so fs's timing lines say `discard N us (requests)`.

## Not done

- **Blocks waiting at shutdown** (fewer than 256) are not told. A discard is a hint, and `fstrim` tells every free block.
- **DISCARD queued in the drivers** (blk, nvme), as transfers are, would let the disk work on it beside writes. That is the drivers' code (MaK-WSL's).

## Testing note

- **taajfs:** 353 + 39 pass.
  - **New, `small_removes_wait_and_are_told_together_in_fewer_requests`:** 120 files removed one commit each, told at each commit and then in batches, both on `Watched`, which checks each discard against both slots' trees as `check` walks them. One a commit sent **185 requests**. Batched sent **3**, the first after 72 removes. The same **358** free blocks were told in the end, and the volume checks clean.
  - **`a_discard_comes_after_both_trees_let_go_and_every_write_is_durable`** runs at batches 1 (with its whole-volume trims), 4 and 16 (without trims, so every discard is a batch's). Each batched run told more than 100 blocks, every one checked. At 256 these few files free the same blocks over and over, and the set never reaches 256 different ones. The test above covers that size.
  - **`blocks_a_commit_frees_are_discarded_at_the_next_commit_if_still_free`** sets batch 1 and checks what it did.
- **Four mutations, each caught:**
  1. blocks the fallback tree has, told (the trees' walk fails);
  2. the batch ignored, telling at every commit;
  3. nothing ever told;
  4. `set_discard_batch` ignored.
- **fileserver:** 206 pass.
- **`trimdisk64-test`** passed. On blk and on NVMe, 495 of the pattern's 512 blocks are zeros again, as before (a 2 MiB file is over the batch, so it is told at the next commit), and fsck is clean.
- **`QUICK=1 TIMES=1 smallfiles64-test`** passed. The discard wait per REMOVE:
  - files of 0 B: **1.2-3.2 µs (0.0 requests)**, where the run before this change had 46-56 µs (1.0-1.2);
  - the later phases: 0.6-26 µs (0.0-0.5). Files of data free blocks that stay free, and those batch into more runs.

  I kept only the 0 B lines of the run before, so the other phases have no before-number here. The summary's "removed" went from 439, 441 and 492 µs to 393, 405 and 417 µs. But "made", which involves no discard, moved by up to 15% between the same two runs, so that column alone proves nothing. The discard wait is the direct measure.
