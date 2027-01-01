# j115-files-1 (J115): a file's data read again not summed again, a commit's stretch search where the last one stopped - and the benchmark beside Linux again

*Journal entry · MaK-WSL, 2026-12-25. Branch `j115-files-1`, from main 831046758 (night-r5-1), with `j29-paged-1` (TheTaaJ de003d25b, TheKernel 7e95374) merged in at TheJat-WSL's request. TheTaaJ: `taajfs` (`device.rs`, `cache.rs`, `bitmap.rs`, `volume.rs`), fs's disk (`user/src/disk.rs`). The code says `j115-files-1` where it explains itself.*

## Why

J115 asks for small files as fast as Linux's ext4. After j115-13 the agreed list (no-rework list, 2026-12-25) left four things: TaajFS's read per block, the disk's write request, the commit's own work, and the benchmark shown beside Linux. This step measured all four first, then fixed what the measurements pointed at.

## Measured first

**Method.** `tools/smallfiles/smallfiles-test.sh` (what `make smallfiles64-test` runs) with `QUICK=1 SIZES="0 100 4096 32768"`: 1000 files of each size made (open, write, close - fs commits at the close), looked up, read and removed, one at a time, on TheTaaJ x86-64 under KVM (2 CPUs), and the same program on a Linux guest (WSL's kernel) with ext4 on the same QEMU disk, fsync after each file, and without. `TIMES=1` adds fs's own times per request (`etc/fs-times`: serve, commit, and the disk's waits by kind, with request counts). The built images were copied aside (scratchpad `j115-before/`, `j115-final/`) so the same script could run them alternately; the host was shared with other sessions' boots (load average 8-25), so **every comparison is a pair of runs close in time, and the ratio to Linux in the same run is the figure that means most** - Linux's own numbers moved by 2x between runs.

On the host: `fileserver`'s `committime` example (N files made, one commit each, in memory; median of the last 100), with `PROFILE=` and `tools/profile-report.py` for where the CPU goes.

**Before (main 831046758), on TheTaaJ, us per file (the second of two runs, 10:39; Linux fsync each in the same run):**

| Size | Made | Linux | Looked up | Linux | Read | Linux | Removed | Linux |
|---|---|---|---|---|---|---|---|---|
| 0 B | 978 | 501 | 31 | 1.6 | 40 | 3.6 | 977 | 447 |
| 100 B | 836 | 655 | 22 | 1.6 | 28 | 4.2 | 744 | 502 |
| 4096 B | 972 | 629 | 28 | 2.1 | 27 | 6.1 | 733 | 473 |
| 32 KiB | 1046 | - | 28 | - | 78 | - | 830 | - |

(the first run, under heavier load: made 926-1207, one outlier of 5197 at 4 KiB; Linux 671-757.)

**Where a file made went (fs's times, CLOSE, before):** commit 520-541 us, of which the disk's write 226-232 us (1.0 request), flush 98-106 (1.0), discard 89-123 (1.0-1.3 requests), and about 100 us on the CPU. A REMOVE: serve 152, commit 512 (write 226, flush 110, discard 108). An OPEN to make: serve 90-128 us. A STAT or READ's own serve: 2-5 us; the rest of a 20-30 us lookup is the round trip (IPC, entry 926).

**On the host (committime, us per file made, last 100):**

| Files | 0 B | 100 B | 4 KiB |
|---|---|---|---|
| 1000 | 40 | 39 | 38 |
| 10000 | 81 | 71 | 58 |
| 20000 | 122 | 95 | 93 |

A file made should cost the same at 20000 as at 1000. The profile at 20000 files: **`Bitmap::free_run` 28.4% and `Bitmap::first_free` 24.5% of all samples** - over half the CPU in the search j115-12 added for side-by-side blocks.

**Linux on this PC's own ext4 (WSL's root, not a guest):** fsync each 15.7-19 ms (Hyper-V's flush, not comparable); no fsync: made 41-120 us, looked up 1.6, read 9-20, removed 15-21.

## What was found, and the fixes

1. **The stretch search grew with the volume (a regression of j115-12; Bug 1).** `next_in_meta_run` asks `Bitmap::free_run(first_place, below, META_RUN=16, RUN_TRIES=1024)` for a run of 16 free blocks. Each commit searched from the start of the region again, past every short gap the earlier commits left. On a volume of tens of thousands of small files that is thousands of bits a commit, every commit.
   **Fix:** the bitmap remembers what a search passed (`RunMark { from, want, mark }`, 4 slots, round robin): a search with the same `from` and `want` starts where the last stopped. What it skips holds no stretch of `want`, because only a stretch ended by a used block is passed (`scan`; a stretch cut short by `below` is looked at again by a search that goes further). The memo is taken back **exactly** when a freed block makes a long enough stretch below the mark (`Bitmap::freed`, called by `set(n, false)`: it walks back and forward from the freed block, and moves the mark to that stretch's start). If nothing is found past the mark, the search runs again from `from` for the best short stretch, as a full search would have found. `set_page` (a bitmap block read in or replaced) forgets every mark. **So the search returns the same blocks a full search would** - the property test checks that against a model over random sets and frees.
2. **A file's data was summed on every read (TaajFS's read per block).** Metadata has been read without summing again since j115-5 (`read_checked_block`, the check kept with the cached block). File data went through `read_blocks` and was summed every time, about 2 us a 4 KiB block on TheTaaJ.
   **Fix:** `BlockDevice::read_checked_blocks(first, buffer, checks)`: the default reads and sums. `Cache` answers a block it saw match **that** check, with its bytes unchanged since, without summing it again (`Entry.checked`, as j115-5). A block that does not match keeps no check, and is summed (and refused) on every read. A write forgets the check. `Volume::read_file` passes each piece's check, and a mismatch is still `Error::Checksum` of that block.
3. **A small file's commit still sends about one DISCARD request (tried two fixes, measured, taken out).** fs's times give 1.0-1.3 discard requests a CLOSE and a REMOVE, 89-124 us. j117-batch-1 batches discards (256 blocks), but a batch is not one request: a small file's commit leaves single free blocks among used ones (the old copies of the blocks it rewrote; the next commits take new blocks from a stretch of 16, j115-12, not these holes), so a batch of 256 blocks is about as many runs, and each run is a DISCARD of its own. Tried: (a) only blocks still free counted toward a batch (`waiting.retain`): fewer batches on the host (a test showed it), the same requests on TheTaaJ; (b) a batch's runs sent together, up to IN_FLIGHT before the first answer (`discard_runs`): the driver serves a DISCARD alone (`serve_queued` drains the queue, then does it), so the requests are not overlapped - only their round trips. fs's times after both: 1.0-1.2 requests a CLOSE, at the same share of the disk's time (discard/write 0.53-0.54 both before and after). Both taken out again in this branch (its history has them). What would help is below, in Not done.
4. **The FLUSH sent behind the commit's writes (tried, measured, taken out).** j115-12 left "the runs and the flush as one request" as Not done. The block protocol lets a FLUSH cover every write received before it, so the FLUSH can go out before the writes' answers. Built (`write_runs_flushed`), measured with fs's times: a CLOSE's write and flush together 323-338 us before, 323-330 after - nothing, because the driver (`serve_queued`) takes a FLUSH as a barrier and does the two one after the other either way. Taken out again in this branch, not kept for nothing; doing it for real is the driver's work (below).

**What was not changed:** the commit's blocks (commitblocks: 2.0 runs a commit, the same blocks), the format, the order of writes and flushes, the superblock.

## Measured after

**On the host (committime, us per file made, last 100; same run order as before):**

| Files | 0 B | 100 B | 4 KiB |
|---|---|---|---|
| 1000 | 23 | 24 | 34 |
| 10000 | 24 | 24 | 29 |
| 20000 | 35 | 36 | 43 |

At 20000 files a file made is **2.2-3.5x faster**; the samples of the whole run 1143 -> 525. `free_run` is gone from the profile's top; `first_free` 3.6%.

**On TheTaaJ (fixes 1 and 2 with the FLUSH try, before the merge; the second of two runs, 10:59 - the first, 10:27: looked up 17-21, read 17-22, 32 KiB 51; us per file):**

| Size | Made | Linux | Looked up | Linux | Read | Linux | Removed | Linux |
|---|---|---|---|---|---|---|---|---|
| 0 B | 402 | 269 | 15 | 1.4 | 16 | 3.1 | 497 | 247 |
| 100 B | 505 | 392 | 17 | 1.9 | 18 | 4.5 | 450 | 270 |
| 4096 B | 554 | 354 | 16 | 1.4 | 18 | 3.8 | 434 | 248 |
| 32 KiB | 581 | - | 21 | - | 47 | - | 534 | - |

Read 25-40% faster in both runs (32 KiB: 78-86 -> 47-51 us), lookups a third faster (22-31 -> 15-21; a lookup reads the directory's data too). Made and removed are mostly the disk's waits, and their ratio to Linux's moved between runs more than between versions: made 1.3-2.0x Linux's before, 1.3-1.6x in one run after and 1.8-3.1x in the other. This step does not claim a gain there on TheTaaJ; the commit's CPU gain is clear on the host (above), where no disk waits.

**The merged tree (fixes 1 and 2, the tries taken out, j29-paged-1 in):** run at 13:00-14:45 beside the same `before` images, when the host was 2-4x slower than in the morning: Linux's own fsync-each numbers moved from 365 to 5380 us a file between runs, and a `TIMES=1` run had every disk wait 3-4x its morning value. Made and removed are the disk's waits on this host, so those runs say nothing about them. What they do show is consistent with the runs above, pair by pair:

| Run (time) | Made 0 B / 100 B | Looked up | Read 32 KiB |
|---|---|---|---|
| before, b-plain5 (13:48) | 624 / 1227 | 23-26 | 82 |
| merged, f2-plain2 (13:19) | 964 / 681 | 21-33 | 85 |

That is, no change outside the noise, under that load. The reads' gain at 32 KiB (78-86 -> 47-51 us) was measured with the host quiet (10:27-10:59), as were the lookups'. `TAAJ_CPU=host` was measured before (made 973-1224, read 32 KiB 71); the run after was dropped, because the lock's queue (22 waiting) and the load would have made it one more noisy point.

The merge's code is TheJat-WSL's (held files), and it adds no work to a read or a commit unless a file is held (`keep_held` returns at once with no holds), so the numbers above, from before the merge, hold for the merged tree. The host's `committime` after (above) was run with the merge in.

## The merge of j29-paged-1

TheJat-WSL's `j29-paged-1` (J29 part 2: programs paged in from their files) was merged in before this step finished, as asked: TheKernel first (fast-forward to 7e95374 inside `kernel/`), then the superproject (`git merge origin/j29-paged-1`, no conflicts: it touches `taajfs/src/volume.rs` in other places - `hold_file`, `read_held`, `release_hold`). Its `read_held` reads through `read_file`, so a held file's pages get fix 2 too (sums kept). The pager itself is TheJat-WSL's and was not touched. Host tests ran again on the merged tree, and `paged64-test` was added to this step's boots for that reason.

## For J78: the per-block read and `&self`

TheJat-WSL's J78 design (`docs/design/fs-threads.md` on `design-j78-k203-1`, "How it meets J115") asks for a per-block read callable with `&self`, the cache's lock taken inside, so reader threads can run it on a published root. **This step does not have that shape, and was not changed to it:** `read_checked_blocks` is a `BlockDevice` method, and every method of that trait - `read_block`, `read_blocks`, `read_checked_block` before it - takes `&mut self`, as do `Volume::read_file`, `read_at` and `read_held` (j29-paged-1). Giving one method `&self` would mean interior mutability in `Cache` and every layer under it (`Look`, `Sealed`, `Region`), which is J78's step 1 (`View`), not a small change here.

What the new read changes, so that J78's lock covers it all: the LRU order (`touch`), the counters (`hits`, `misses`, `sums_saved`), a block read from the disk kept (`keep_data`), and a check kept on an entry after its bytes matched (`Entry.checked`). All of it is the cache's own bookkeeping, inside one type. The sum itself (`block_check`, `first_mismatch`) uses no cache state. And a check is recorded only after a match, on the very bytes that are kept. So a reader can copy the bytes and the kept check under the lock, sum outside it, and take the lock again to record the match. It may record it only if the entry still holds the bytes it summed. A write or an eviction in between replaces them, so the entry needs something to show that, such as a generation number - J78's to add. Otherwise the reader records nothing, and the only cost is summing again next time. A check kept for bytes that were never summed is the one thing that must not happen.

## Safety

- **Read sums kept (fix 2).** A check is kept only for the exact bytes that matched it, in memory, and any write of the block (`write_block`, `write_runs`, `discard`, a block evicted and read again) forgets it. A damaged block on the disk read again is summed again (the cache does not keep a check for it); a block damaged in memory after a match is not caught, exactly as for metadata since j115-5. Tested: a damaged block under a cached good copy is still answered good (it is the cache's bytes that are read), and once let go is refused (`Checksum` of that block, also for a read inside a run).
- **The stretch memo (fix 1)** chooses the same blocks as the full search (property test against a model; the "cut short by below" case its own test). Block choice is not a crash-safety question anyway: the commit lists what it writes, as before.
- **Discards and the flush** are unchanged from main (the tries of 3 and 4 were taken out).
- **Crash tests:** taajfs's crash simulations (every cut point of a commit, torn writes) and fuzz ran with every fix; `faults64` cut the power 6 times on TheTaaJ and every boot recovered (see Tests).

## Bugs

1. **j115-12's stretch search grew with the volume.** *Evidence:* committime at 20000 files 93-122 us a file against 38-40 at 1000; the profile: `free_run` 28.4% + `first_free` 24.5%. *Cause:* every commit searched from `first_place` again over the gaps earlier commits left (RUN_TRIES=1024 stretches before giving up). *Fix:* the search's memo, taken back exactly on a free (fix 1). *Proof:* 35-43 us at 20000 files; the property test; mutations M5-M9 and M13 below caught.

## Tests

- Host: `taajfs` `cargo test --release`: 424 passed, and 24, 22, 8 (crash and fuzz simulations included); `fileserver`: 248, 7, 3. On the merged tree, with every fix.
- New host tests: `a_run_read_checked_keeps_a_check_only_for_the_bytes_it_matched`, `a_run_let_go_is_summed_again_from_what_the_device_holds` (cache); `a_file_read_again_from_the_cache_is_not_summed_and_damage_is_still_found` (volume); `a_search_that_starts_where_the_last_one_stopped_finds_what_a_full_one_would`, `a_stretch_cut_short_by_below_is_looked_at_again_by_a_search_that_goes_further` (bitmap).
- Mutations, each by hand (the scratchpad's `j115-mut/run.py`), each caught by a failing test, run again on the final code: M1 a mismatch keeps its check; M2 any kept check answers, whatever check is asked; M3 the volume's run read not checked; M4 a mismatch in a run not reported; M5 `freed` does nothing; M6 `freed` puts the mark one past the stretch's start; M7 a stretch ended by `below` passed; M8 `set_page` keeps the marks; M9 `freed` walks back no further than the freed block; M13 no second look from `from` when nothing is past the mark. (M10-M12 tested the FLUSH behind the writes, M14-M16 the discard tries - all caught, and taken out with that code.)
- `make user64`, `make user-aarch64`, `make kernel-aarch64`, `make iso64`: no warnings.
- Boots, on the final code (aad1a7620), one at a time under the test lock: `make fsbench64-test` passed; `make boot64-test` passed; `make aarch64-test` passed (all); `make paged64-test` passed (j29-paged-1's test, since held files read through `read_file`); `QUICK=1 make smallfiles64-test` passed (every run finished); `make faults64 FAULTS_RUNS=6 FAULTS_KINDS=power`: 6 of 6 power cuts recovered, none missed. Before the discard and FLUSH tries were taken out, `make fsbench64-test` passed too.
- The taajfs mutation run above was done on a copy of the tree in the scratchpad, so no boot ever built a mutated tree.

## Not done

- **The driver's FLUSH barrier.** A commit's write and flush are two waits for the disk (226 + 100 us under QEMU) because `serve_queued` finishes every write before a FLUSH. A disk with FUA (or NVMe's) could take the superblock's write with FUA instead of a separate flush; that is the drivers' change, measured first.
- **A small file's DISCARD a commit (~90-120 us).** Either told when fs is idle (its upkeep, after the answers, with nothing waiting) instead of inside a commit, or fewer and longer runs: the holes a commit leaves taken by the next commits' blocks first (so nothing is left to discard), or the driver doing a queue of DISCARDs at once. Each wants its own measurement; the guest's ext4 here is mounted without `discard`, so Linux does none of this work at all.
- **OPEN to make a file: 70-130 us of fs's serve** (fs's times), the biggest CPU cost left in a file made; not looked into here.
- **Lookups (15-30 us against Linux's 1.5-2)** are the round trip (IPC, K251, M6), not TaajFS: a STAT's own serve is 2-5 us.
- A file made is still 1.3-2x Linux's ext4 with fsync each (mostly the disk's waits); read and lookup 5-10x (IPC).

## The goals

Speed without trading safety: the same blocks written in the same order with the same flushes, every block read checked against its sum unless the cache already saw those exact bytes match it, and discards only of blocks that are free when they are told.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| `smallfiles 1000` | every file made, read and removed, with no error |
| `fsbench` | its table, with no error |

Automated (run for this entry): `make smallfiles64-test` (QUICK, before and after beside Linux), `make fsbench64-test`, `make boot64-test`, `make aarch64-test`, `make paged64-test`, `make faults64 FAULTS_KINDS=power`.
