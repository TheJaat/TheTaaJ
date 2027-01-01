# speed-write-1: write-behind - a big write's held runs sent to the disk before the commit

*Journal entry · 2027-01-01. On fs-big-1 (381b4ce7f) with main merged in (58ad39543, the kernel at main's dfa23ac), and speed-read-1's test fix taken (de8365ae8, of c001b0418). Changed: `taajfs/src/cache.rs`, `taajfs/src/device.rs`, `taajfs/src/volume.rs`, `fileserver/src/writeback.rs`, `fileserver/src/lib.rs`, `fileserver/src/disk.rs`, `fileserver/src/changes.rs`, `user/src/disk.rs`, `user/src/bin/common/serve.rs`. No format, protocol or kernel change.*

## Why

The user's rule: TheTaaJ must be faster than the other systems, taking the best of what they do. TheJat-WSL's mail 691 measured the gap on big writes (`bench/run.py`, Linux the Alpine guest in the same VM): big_write 491 MB/s, big_write_1m 853 MB/s, Linux about 2,450 MB/s.

### Where the time goes (measured first)

On this branch's base, in the same VM (KVM, 2 CPUs), the bigwrite loop (`taajbench loop bigwrite`: 64 KiB writes to one file, fsync and cut back every 64 MiB) took **104.6 us a write** (630 MB/s). The file service's own times (`etc/fs-times`) for one 64 KiB WRITE_FROM: receive 1.3 us, serve 44.8 us, commit 31.4 us (of it the disk's writes 19-25 us, a share of the commit every 16 MiB), send 1.7 us; the writer and the messages about 24 us.

A sampling profile (`profile -s 20`, `aslr=off`, 20 s of the loop, names from a link map) over both CPUs:

| Where | ms of 20,000 (two CPUs: 40,000) | us a write |
|---|---|---|
| idle | 17,700 | - |
| fs, its own code | 9,577 | 52 |
| - copies (memcpy, memmove) | 3,944 | 21.6 |
| - per-block bookkeeping (allocation bits, cache maps, the written map, heap) | ~3,070 | ~17 |
| - checksums (CLMUL) | 276 | 1.5 |
| kernel, for fs | 3,672 | 20 |
| kernel, for the writer | 3,302 | 18 |
| blk: kernel | 2,724 | 15 |
| blk: notify and interrupt (VM exits) | 1,464 | 8 |

No single cost is most of it. What the profile and the times do show: the disk's share of a commit (~20-25 us a write) is paid while every writer waits - every block held waits for the commit, at the 16 MiB mark or the 50 ms deadline, and the commit then copies 16 MiB into the windows and waits for the disk - and 44% of the two CPUs is idle meanwhile.

### The candidates, tried

Each measured on the loop, the same images, alternated, two runs each:

| Tried | us a write | vs base |
|---|---|---|
| base | 104.6, 104.6, 104.7, 106.6 | - |
| whole blocks held straight from the write's bytes (no block-sized copy first) | 102.2, 103.3, 103.2, 103.1 | -1.5% |
| the answer sent before the write is applied | 108.6, 109.5, 114.5, 114.2 | +6% (slower) |
| **write-behind** (a measuring version) | 102.7, 98.1, 99.3, 97.4 | **-5%** |

And on `bench/run.py --what files` (second runs), the measuring version of write-behind against the base: big_write 706 and 736 MB/s against 632-680, big_write_1m 1,233 and 1,261 against 1,123-1,143: **about +10% on both**. The answer sent early was slower because ipc-direct-1's woken thread runs on its waker's CPU: nothing overlapped. The block-copy saving is real but small (a 4 KiB copy in cache is cheap). Write-behind is the one with a clear gain for its risk, and it is the one taken; the others are in Not done.

## Design

**The technique: write-behind**, as Linux's writeback of dirty pages (the flusher threads write a file's dirty pages while the writer goes on) and FreeBSD UFS's clustered write-behind (`cluster_write`: as soon as a run of a file's sequential dirty buffers is a whole cluster, it is sent as one asynchronous write). Here: once 1 MiB of blocks held for the commit is not yet sent (`writeback::EARLY_FROM`), the service's loop - its answers sent, before it waits for the next requests - has the cache send every run of neighbouring held blocks that is a whole number of 128 KiB (`EARLY_RUN`, one request of the disk's) to the disk, without waiting for the disk. The commit then finds them written and writes only the rest.

1. **Which blocks may go early.** Only blocks that no superblock on the disk reaches: used now, and marked in neither of two maps kept by the last commit this mount made (`early_guard`) - the used map as it was before that commit (every block of the tree the other slot names, the one a mount falls back to if the newer slot's tree is found damaged) and as the commit left it (its own tree's, the snapshots' (`pinned`) and held files' (`retained`)). So these are blocks handed out since the last commit that the last commit did not free: the blocks the next commit writes into anyway. Write-behind changes when they are written, not where or what. Whatever lands of them - before the commit, or with no commit ever (a crash, a killed service, a failed commit) - is what may land of a commit's own blocks when the power goes in its middle, and the fallback to the other slot stays whole. After a mount, or a failed commit, which tree the other slot names is not known: nothing goes early until a commit of this mount lands. (The first version took `fresh`, blocks handed out since the last commit; the review found that those include blocks the last commit freed, which the other slot's tree still reaches - bug 1.)
2. **They stay held.** A block sent early is still held in the cache, its bytes unchanged, marked `early`; it is not counted written, nor let go, nor its memory given back, until the commit's write-back asks the device whether every early write was done (`early_written`). Yes: the commit writes the rest, and they count as written with the rest - and, with `durable`, flushed with them. No (a write refused, the driver gone or not answering in time): the commit fails, as it does when one of its own writes fails - everything held is forgotten, the service ends, and init starts it again from what the disk holds. Not "written again and go on": a write not answered in time may still land later, over the block's newer bytes, after the commit said Ok (bug 3).
3. **New bytes clear the mark.** A block written again while held (`Shard::remember`) is no longer `early`: the early write was of the old bytes. The device orders the two (below), so the new bytes land last. A block let go unwritten (`drop_unwritten`) is forgotten with its mark; its early write may still land, on a block now free.
4. **The device's order** (`Region` in `user/src/disk.rs`, the file service's disk):
   - every other request - a read, a write, a discard, a flush, FAT's sectors - first waits for every early write (`settle_early`): nothing is read, written again, discarded or flushed while an early write of it may still land, and no window is used while the driver may still read it;
   - an early write whose sectors meet one still in flight waits for that one first;
   - early writes are plain WRITE_MANY, never FUA: the commit's FLUSH makes them durable with everything else, as `unflushed` (set by them) makes the next durable write flush;
   - a failure is kept (`early_failed`) until `early_written` is asked, which fails the commit. A write not answered in time (`ANSWER_WAIT`) may still be read out of its window by the driver later: that window is never filled again - a new one takes its place.
5. **Commit order unchanged.** The commit writes through the cache's write-back, which first waits for every early write (`early_written`) before it sends anything - so the superblock is never sent before an early write is answered. From there the order is as before: with a record (version 22) the superblock goes with the commit's other blocks and one flush follows - and a mount that finds a block the record lists not landed, early ones as any other (they are in `written`, so in the record), takes the slot before; without one, a flush before the superblock and one after.
6. **What fsync promises is unchanged.** fsync's STAT_SYNC commits, as before: it returns when the commit's blocks (early ones included, waited for) and superblock are on the medium.
7. **Where the device cannot**, nothing changes: `write_early` says Ok(false) by default and the cache does not ask again. `Sealed` (an encrypted volume) does not write early in this step (Not done), nor does any other store than TaajFS's (`Store::write_early` does nothing by default).
8. **No on-disk format change, no protocol change.** So nothing for mixed versions: an older system mounts a volume written by this one as before, and the other way round. Every block a tree reaches is byte for byte what it was. Free blocks may differ: a block sent early and then let go before any commit used it (a file written and removed within one 50 ms window, an index block replaced by a later write) now holds those bytes on the disk where before it held what it held. Free blocks were never promised to hold anything (a file removed after its commit leaves its bytes too); an erase of them is the wipe's (`wipe_start`, k184-rest-1), which writes after every early write is answered.
9. **Cost when there is nothing to send.** The cache looks only at the blocks held since its last look (`Shard::recent`) and the tails it put back, and the store asks again only after 1 MiB more came in the same commit's window (`DiskStore::early_left`): a service holding scattered metadata or short runs does not look over all it holds after every request (review finding 3, and bug 2).

### Reviews

- Round 1 (design and code, an independent reviewer): bug 1 (blocks the last commit freed), should-fix items taken: tests of the other slot and of a sharded cache, the cost of looking with nothing to send (with bug 2), the notes on free blocks and timeouts, and the doc comments; the write amplification of metadata runs and FUA on real disks are in Not done.
- Round 2 (the committed diff, a second independent reviewer): bug 3 (blocking), and should-fix items taken: the test of the other slot asserts the reuse it relies on, the store counts again after blocks left without a commit, no look list on a device that does not write early. Not taken: a `Drop` for `Region` that waits for early writes (the installer moves the disk out of its region, which a `Drop` forbids; the file service's region lives until the process ends, and a killed service leaves writes in flight as a killed commit does); stopping early writes after one fails in a window (the commit now fails instead).
- Round 3 (the whole diff again, a third independent reviewer): nothing blocking. Taken: the failure is kept (`Cache::early_broken`), so a flush that is not a commit hearing of it first cannot leave the next commit going on over forgotten blocks (no such flush runs in a held window today: scrub, trim, wipe and sync run on a committed volume); comments that still said "written again". Not taken, in Not done: a window that timed out is used again if no memory is left for a new one (only blocks handed out since the last commit are exposed, and the commit fails); a send that never reached the driver, or a Refused answer, could be written again instead of failing the commit; a host test of `Region`'s early path (it has none: `EarlyDisk` is a model); `cache_unsent` locks the 16 shards at each answered-early group.

### The safety argument, in short

Nothing this step writes early is reachable from any superblock on the disk; every block stays held until the device has said it was written, and the commit fails if that is not known - once one failed, every later write-back of this mount fails too; the superblock is sent only after every early write is answered, and is durable only with a flush that covers them; a record lists them as any other block of the commit. Crash consistency, what fsync promises, the 50 ms bound on what a power cut loses, and the memory bound on what is held (16 MiB, `HELD_MOST`: early blocks still count) are as before.

## What changed

- `taajfs/src/device.rs`: `BlockDevice::write_early`, `early_written` (a device's side), `write_held_early`, `cache_unsent` (a cache's), each with a default that does nothing; `EarlyDisk`, a test disk whose early writes are in flight until another request, and land or not at a power cut.
- `taajfs/src/cache.rs`: `Entry::early`, `Shard::early`; `Cache::write_held_early` (the runs, cut to whole `least`s, only what `fresh` allows); `write_back_as` asks `early_written` and passes over what was done; `Cache::no_early`.
- `taajfs/src/volume.rs`: `Volume::write_early` (only while changes are held, and after a commit of this mount), `early_guard` (set in `commit_now`), `unsent_blocks`.
- `fileserver/src/writeback.rs`: `EARLY_FROM` (1 MiB), `EARLY_RUN` (32 blocks), `should_write_early`. `fileserver/src/lib.rs`: `Store::unsent_bytes`, `Store::write_early` (defaults: nothing). `disk.rs`: TaajFS's. `changes.rs`: passed through `Marked` (nothing to mark: no one sees a difference).
- `user/src/disk.rs`: `Region::write_early`, `early_written`, `settle_early` before every other request, a window not answered in time replaced, `Early`.
- `user/src/bin/common/serve.rs`: the loop's answered-early branch asks for write-behind after its answers.

## Not done

- **Encrypted volumes** (`Sealed`): it seals block by block into a buffer and writes through `write_runs`; write-behind there means sealing into buffers that outlive the call (the early writes' windows do: the bytes are copied into them before `write_early` returns, so a `Sealed::write_early` that seals into one buffer and passes it down would do). Next step, with the same tests under `Sealed`.
- **Whole blocks held from the write's own bytes** (no block-sized copy first in `write_sparse`): measured 1.5%; a step of its own.
- **Extent allocation and a run held as one** (per-block bookkeeping ~17 us a 64 KiB write): the next biggest; a larger change of the cache's structure.
- **A client's memory object made per write** and the copies through it (`files.rs write_through_memory`): registered buffers would take them out; a protocol change.
- **Larger requests to the disk and fewer VM exits** (notify, interrupt): the driver's protocol (K80 DMA maps) and MSI-X.
- **Tuning** `EARLY_FROM` and `EARLY_RUN` beyond the one setting measured, and the append_4k cost (Results): e.g. early only for a file's data runs (the review's finding 4: index blocks and inodes written again within a window can go early and then be dropped - written for nothing), and a count of blocks sent early and then dropped in `etc/fs-times`.
- **From the third review**: a `Region` that cannot make a new window after a timeout should stop using the old one (a dead mark), not fall through; only an `Unreachable` early failure needs to fail the commit - a send that never reached the driver, or a `Refused` answer, is final and could be written again; a host test of `Region`'s early path (overlap wait, all windows out, queue full, timeout and window replacement); and a write that timed out landing after the service restarted and reused those blocks - true of a commit's own writes before this step too.
- **Real disks**: early writes set `unflushed`, so a commit after them takes writes plus a FLUSH, not FUA alone (j115-commit-2). Under QEMU that is the same; on an NVMe disk with FUA it may not be - to measure on real hardware (M-series manual tests).

## Bugs

1. **Blocks the last commit freed were sent early** (review, round 1). *Evidence:* the reviewer's reading of `commit_as` ("the other superblock slot still names the tree before") against `Volume::write_early`, which took every block in `fresh`; the test `blocks_the_last_commit_freed_are_not_sent_early` (a file put, removed, then a big write that is given its blocks again; the power cut before the commit) fails with the check as first written (`Checksum(8)` reading the removed file from the other slot). *Cause:* a commit frees what only the tree before it reached, and those blocks may be handed out at once; before this step they were written only by the next commit, just before its superblock replaced that older slot - write-behind could write them at any time in the held window, commit or not, spoiling the fallback to the other slot. *Fix:* `early_guard`, above. *Proof:* the test passes.
2. **Write-behind made big writes slower** (the first measurement of the real version). *Evidence:* the loop, alternated with the base: 126.4, 126.2, 123.1, 128.0 us a write against 108.8, 110.5, 108.7, 110.9. *Cause:* each look went over every block held in all 16 shards, with a copy of `fresh` sorted - up to 4,096 of each after every 1 MiB, which cost more than the disk's time saved; the measuring version had not, since it let go of what it sent. *Fix:* the cache looks only at what was held since its last look (`Shard::recent`), the check is two bitmap lookups (bug 1's fix), and the store asks only after 1 MiB more. *Proof:* the table in Results.
3. **A write sent early and not answered in time was written again and the commit went on** (second review). *Evidence:* the reviewer's reading of `answered_early` and `write_back_as`: `Pending::wait` gives up at ANSWER_WAIT, the window then counts as free, and the commit's own pieces are copied into it; a driver slow rather than gone could then land the early write - the window's new bytes, or the block's older ones - after the commit's write of that block, after its flush, after its superblock. *Cause:* "failed" was taken to mean "not done", which a timeout does not prove. *Fix:* any early failure fails the commit's write-back (`Cache::write_back_as`: all held forgotten, the error returned - as a failed write of the commit's own), and a window not answered in time is replaced, never refilled (`Region::answered_early`). *Proof:* `a_failed_early_write_fails_the_commit` (it replaced `a_failed_early_write_is_written_again_by_the_commit`): the commit fails, nothing is held after it, and the volume mounts without the held changes.

## Results

Measured under both locks (load average 1.2-1.7, other agents' builds paused), KVM, 2 CPUs, 2 GiB, the same VM for all three; `bench/run.py --what files --boots 1 --runs 2`, second runs; rounds alternated (round 2: base, new, Linux; round 3: new, Linux, base). MB/s, higher is better.

| Row | base (fs-big-1 + main) | speed-write-1 | Linux (Alpine, ext4) |
|---|---|---|---|
| big_write (64 KiB writes) | 621, 621, 676, 651 (mean 642) | 692, 692, 661, 672 (mean 679, **+6%**) | 2062, 1816, 2295, 1871 |
| big_write_1m (1 MiB writes) | 1044, 1094, 1104, 1037 (mean 1070) | 1152, 1190, 1199, 1175 (mean 1179, **+10%**) | 1152, 1502, 2159, 1484 |
| small_create (us, lower is better) | 465, 460, 457, 467 | 461, 462, 456, 447 | 366, 328, 297, 323 |
| append_4k (us) | 32.6, 31.3, 31.8, 33.2 | 33.3, 34.6, 34.2, 34.2 | 0.9-1.2 |

The bigwrite loop (us a 64 KiB write, alternated, 10 s each): base 109.1, 103.5, 106.8, 106.2; speed-write-1 100.1, 99.9, 97.6, 102.9 (**-5%**). The final code (after the three reviews, 6c009100d), on a host that had become about twice as slow for both (04:12, load 0.4-1.1): base 245.2, 232.6, 259.3, 235.8; speed-write-1 221.3, 209.0, 238.5, 202.4 (-10%).

small_create is unchanged within its noise. append_4k is slower: mean 34.1 us against 32.2 (+6%, four runs each). Its 4 KiB appends fill 1 MiB every ~250 writes within one 50 ms window, so write-behind sends their runs too, and each look and its requests cost more than the disk time an append's commit saves - an append's commit writes little. Not yet tuned (Not done): sending early only runs of a file's data, or only when the commit would write more than it does here. The gap to Linux stays: big_write_1m is now within 10-45% of it, big_write still ~2.9x slower. What is left is in Not done: the per-block work and the copies in the service, and the client's memory object per write.

## Tests

- Host, taajfs (`cargo test --release --lib`):
  - `held_runs_go_early_in_whole_runs_and_the_flush_writes_only_the_rest` (cache): runs cut to whole `least`s, a non-fresh block keeps a run from passing it, a block given new bytes after it went is written again, one dropped is not, and the flush writes only the rest;
  - `a_device_that_does_not_write_early_is_not_asked_again` (cache);
  - `held_runs_sent_early_are_not_written_again_by_the_commit`, `a_failed_early_write_fails_the_commit`, `nothing_goes_early_before_this_mounts_first_commit`, `blocks_the_last_commit_freed_are_not_sent_early` (it checks that the big file was given blocks of the removed one, and that none of those went early), `write_behind_through_a_sharded_cache` (16 shards, as the service's), `early_writes_of_a_block_written_again_are_not_taken_for_its_new_bytes`, `nothing_is_sent_early_without_held_changes` (volume);
  - the crash model `a_power_cut_with_writes_sent_early_leaves_old_or_new_state`: the power cut after every number of requests (early writes among them), with all, none, or every other block of the disk's cache and the writes in flight landing; the volume always mounts, "old" is always there, "big" is there whole or not at all, and a commit that returned Ok is there.

## Testing note

- **Host:** taajfs 585 tests and fileserver 460 (and their integration tests) pass; coverage taajfs 95.0% (floor 95), fileserver 90.7% (floor 88).
- **Boots** (boot64, fstools64, crashrec64, diskfail64, kill64, fsbench64, pages64, watch64, swap64, hibernate64, faults64, aarch64-test) were started on 6c009100d and were still queued behind other trees' boots when this entry was written: their results are to be added here before the merge. aarch64-test's fault boots are known to fail on this base (the AArch64 Image past 16 MiB; stack-batch-2's TheKernel 380971ba fixes it, not ported here).
- **What to look at:** big sequential writes (`taajbench big_write`, `big_write_1m`, a large `cp`), a power cut or `kill` of fs in the middle of one (the file is there whole or not at all, and everything committed before is there), and append_4k's small slowdown (Results).
