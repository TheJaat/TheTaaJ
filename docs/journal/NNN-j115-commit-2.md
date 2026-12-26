# j115-commit-2 (J115): a commit's disk waits - discards told while idle, and the commit's writes with Force Unit Access where the disk has it

*Journal entry · MaK-WSL, 2026-12-25. Branch `j115-commit-2`, from `j115-files-1` (b9e466cd4). TheTaaJ: `taajfs` (`volume.rs`, `cache.rs`, `device.rs`), `fileserver` (`lib.rs`, `disk.rs`), fs's disk and serve loop (`user/src/disk.rs`, `user/src/bin/common/serve.rs`, `user/src/bin/fs.rs`), the block service (`user/src/block_service.rs`), `nvme` (the library and the driver), `blkcheck`; TheKernel: `abi` (the block protocol's `WRITE_MANY_FUA`). The code says `j115-commit-2` where it explains itself.*

## Why

j115-files-1 measured where a small file's time goes on TheTaaJ: its commit is about three waits for the disk - the write of its blocks (one request of runs in flight together), a FLUSH, and about one DISCARD - and the commit's CPU is a fifth of it. Its "Not done" named the next two things to try, each to be measured first: the FLUSH taken away where the disk has Force Unit Access, and the DISCARD told when fs is idle instead of inside the commit. It also tried two things that gained nothing (the FLUSH sent right behind the writes; two changes to how discards are batched), and those are not tried again here.

## Measured first

`smallfiles-test.sh` (QUICK: 1000 files of 0, 100, 4096 and 32768 bytes; under KVM on this machine, MaK-WSL), each run alone under the test lock, `TIMES=1` for fs's timings; images built from `j115-files-1` (b9e466cd4) - "before" - and from this branch - "after". fs's timings of a small file's commit before (virtio-blk, the first run below; us each, the number of requests each in brackets):

| Request | fs's serve | commit | the disk: write | flush | discard |
|---|---|---|---|---|---|
| CLOSE of a file made (931) | 3.8 | 305.5 | 123.2 (0.95) | 58.3 (0.95) | 63.5 (1.16) |
| REMOVE (8006) | 108.5 | 344.3 | 136.6 (1.00) | 62.4 (1.00) | 94.7 (1.61) |

The same on an NVMe disk (`DISK_DEVICE=nvme,serial=taaj0001`): CLOSE commit 433.0 (write 214.0, flush 76.4, discard 81.1 in 1.16 requests); REMOVE 432.8 (write 202.7, flush 73.9, discard 106.8 in 1.59). So the DISCARD was a quarter of a remove's commit, the FLUSH a sixth, and every commit waited for both.

## What was done

### 1. Discards told while idle (kept)

A small file made or removed sent about one DISCARD in its commit (j117-batch-1's batches did not help: the holes a commit leaves are single blocks, a request each). Now fs tells them when no request has come for 50 ms (`DISCARD_IDLE_TICKS`), a few requests at a time (`DISCARD_STEP_RUNS` = 4, so a request that comes meanwhile waits for at most those), lowest blocks first, neighbours as one run.

- `taajfs`: `Volume::set_discard_later(true)` - a commit only collects what may be told (`waiting`, as before); `discard_waiting(runs)` tells up to `runs` runs, with the same rule a commit used (below); a commit tells the lowest runs itself only past `DISCARD_WAITING_MOST` (16384 blocks), so a volume that is never idle keeps no more than that waiting.
- `fileserver`: `Store::discards_waiting` and `discard_step`; `DiskStore` passes them on (not while the disk rests, as the owed wipe).
- fs's serve loop (`common/serve.rs`): the wait's deadline includes "idle for 50 ms" while blocks wait and no file made waits for its commit; each time it passes, one step (`idle_discards`). The step's disk time is taken out of the next request's times (`without_idle`), and the times' summary line says the idle discards so far (steps, blocks, requests, us).
- `fs.rs`: `ready` turns it on wherever discards are on.

**The rule, and why it holds at any time between commits.** A block is in `waiting` only once a commit *after* the one that freed it is on the medium: `commit_as` moves the last commit's frees (`freed`) to `waiting` only at the next commit, and every commit flushes (or writes with FUA, below) its superblock before it returns. The two superblock slots then name that later commit's tree and the one before it, and neither reaches the block - unless it was given out again since. Then it is either used now (`used` says so: left out), or freed again by the last commit (in `freed`: the tree before still has it - left out; it waits again from the next commit). A committed tree's block is marked free only by the commit that drops it (`update_free_map`); a block a change not yet committed gave out and dropped again is in no committed tree. Nothing is told while changes are held (`holding`, `pending`): what they wrote is not on the medium yet. And a commit that *fails* may have put its superblock on the disk all the same (a flush that failed after the write landed), with a tree that uses blocks that waited: so a failed commit forgets what waits (`commit_now`). The same rule `commit_as` has used since J117; only *when* it runs changed, and what changes between commits was gone through above.

### 2. The commit's writes with Force Unit Access (kept, for NVMe)

**The protocol.** The block protocol (TheKernel's `abi::block`) gets `WRITE_MANY_FUA` (13): WRITE_MANY's payload and memory object, answered only once the sectors are on the medium. INFO's answer grows by a byte (version 4, `INFO_SIZE_V3` + 1): whether the disk takes it. A driver that does not is asked for none, and answers one UNSUPPORTED. It counts as a write for the read-only channel, the crash tests (CRASH, CRASH_AT: the driver dies in the middle of one as of a WRITE_MANY) and the FAIL test.

**The drivers.**
- **NVMe:** every controller takes FUA on Write (CDW12 bit 30); `nvme` sets it for `start_fua`/`start_fua_at` (in flight, from the slot or the client's memory), and on each write command of a transfer done start to finish (split by MDTS, or part of a 4 KiB block - the block read around it has no FUA). A controller with no volatile write cache has nothing to do for it.
- **virtio-blk:** the virtio specification has no FUA for a write, and its FLUSH covers only the writes *completed* before it (VIRTIO_BLK_F_FLUSH, in the specification's block device section) - so `blk` still answers a FLUSH only after the writes before it, and keeps no FUA. Nothing changed for it; the FLUSH behind the writes was j115-files-1's try, and is not tried again.
- **AHCI:** not done. WRITE FPDMA QUEUED has an FUA bit (the device register's bit 7), but the disk must say it takes it (IDENTIFY word 84 bit 6 / word 87 bit 6), the driver's path without NCQ would need WRITE DMA FUA EXT, and Linux has long kept ATA FUA off by default (`libata.fua`) because drives got it wrong. `ahci` says it takes none; fs flushes as before.

**fs's disk (`Region`).** A new `BlockDevice::write_runs_durable(runs)`: the runs written, and - once it returns Ok - they *and every write before them* on the medium. The default is `write_runs` then `flush`. The block cache's flush is now one `write_runs_durable` of what it holds (or the device's flush, with nothing held). `Region`'s: with nothing written since the last FLUSH was answered (`unflushed`, set by every write it sends - `write_block`, `write_runs`, FAT's sectors - cleared only when a FLUSH is answered; set at the start, since what came before is not known), on a disk that takes it, each piece a WRITE_MANY_FUA and no FLUSH. Otherwise, as before. A driver that says it takes FUA and then refuses one is asked no more, and the runs written again with a FLUSH.

**The ordering argument.** A commit relies on two things from its writes and flushes, and both still hold:
1. *Nothing it wrote is known to be on the medium before the call returns, and all of it is after.* Before: the commit's blocks and superblock went out as writes in flight together, then a FLUSH - until the FLUSH's answer any of them may have landed and any not, and after it all had. Now: each is a FUA write, and the call returns only when every one is answered - until then any subset may have landed, and after it each has. The states a power cut can leave are the same set.
2. *Every write before it is on the medium too*: the tree's blocks that the cache wrote early to make room, the data written by an earlier request. FUA says nothing about them, which is why `Region` sends FUA only with no write since the last FLUSH answered, and otherwise writes and flushes as before.

So the commit with a record (version 22: blocks, record and superblock together; a mount takes the slot before if any block listed is missing, `check::live_slot`) is answered once all of them are on the medium, as before; and the commit without one (a record too long, an encrypted volume, a volume with copies) still makes its tree durable before its superblock is sent - its first "flush" is a durable write of the tree, its second of the superblock. Discards come after a commit is durable (above), and FUA is "durable" as a FLUSH is. An encrypted volume (`Sealed` under the cache) takes the default: its writes and its flush as before.

### What was not changed

The format, the commit's blocks and their order, the superblock, how blocks are chosen; virtio's and AHCI's flushes; the whole-volume trim.

## Measured after

The same runs on this branch's images. "Made" and "Removed" are smallfiles' own times (us a file, 1000 files); Linux's ext4 (fsync each) ran in the same QEMU machine on the same kind of disk in the same run. The host's load average is at each run's start; other trees' tests ran between, never beside (the lock).

**virtio-blk (the default disk; discards while idle, no FUA - virtio has none):**

| Run (load) | 0 B made / removed | 100 B | 4096 B | 32 KiB | Linux ext4, fsync each: 0 B / 100 B / 4096 B |
|---|---|---|---|---|---|
| before, with times (10.7) | 407.7 / 435.8 | 534.3 / 441.7 | 651.6 / 506.3 | 646.2 / 514.8 | 266.6 / 261.3, 355.8 / 271.3, 379.8 / 279.8 |
| before, plain (2.9) | 425.3 / 449.8 | 577.4 / 491.6 | 569.5 / 482.7 | 706.7 / 584.6 | 267.4 / 245.6, 403.9 / 310.3, 381.5 / 303.5 |
| after, with times (13.2) | 373.1 / 375.4 | 440.3 / 357.4 | 479.7 / 361.4 | 557.0 / 363.2 | 215.5 / 211.5, 271.6 / 235.4, 300.3 / 218.9 |
| after, with times (0.6) | 384.2 / 424.1 | 507.2 / 412.8 | 589.5 / 428.0 | 571.1 / 397.8 | 285.2 / 304.6, 398.3 / 288.2, 381.4 / 254.5 |
| after, plain (3.5; no Linux) | 314.6 / 345.9 | 444.1 / 415.0 | 480.4 / 377.9 | 539.3 / 386.4 | - |

The first "after, with times" ran the first build, whose idle steps' disk time was charged to the next request (fixed, see Bugs); the second and the plain run are the final code. Between runs a row moves by 10-20% (the 0 B row of the two "before" runs: made 408 and 425), so the comparison is of the commit's own times, which are steadier: fs's timings after (the final code, 0.6):

| Request | fs's serve | commit | the disk: write | flush | discard |
|---|---|---|---|---|---|
| CLOSE of a file made (927) | 4.1 | 259.8 | 132.7 (0.95) | 62.6 (0.95) | 0.0 (0.00) |
| REMOVE (8022) | 114.8 | 265.9 | 150.0 (0.99) | 67.7 (0.99) | 0.0 (0.00) |

(the first build's run, at load 13.2: CLOSE 261.6, REMOVE 229.0). The DISCARD is out of every commit: a remove's commit 344 -> 229-266 us (a quarter less), a file made's 305 -> 260. The whole run (made, read, looked up and removed, 4000 files each way) told its free blocks in 28-30 idle steps: about 40900 blocks in 84-89 DISCARD requests, 8-11 ms of the disk's time in all - where before about 14000 DISCARDs (1.6 a remove, 1.2 a file made) were waited for one by one inside commits.

Made and removed against Linux (the final code, at load 0.6): a file made 1.35x ext4's with fsync each at 0 B, 1.3x at 100 B, 1.55x at 4 KiB (before: 1.5-1.6x, 1.4-1.5x, 1.5-1.7x); removed 1.4x at both 0 and 100 B (before 1.6-1.8x). The ratio moves with the run: in the first "after" run (load 13.2) Linux's rows were the fastest of any run, and the ratios 1.6-1.7x made, 1.5-1.8x removed - which is why the commit's own times above are the measure.

**NVMe (discards while idle and FUA):**

| Run (load) | 0 B made / removed | 100 B | 4096 B | 32 KiB |
|---|---|---|---|---|
| before, 1st (13.6) | 547.6 / 555.6 | 638.2 / 541.1 | 755.7 / 591.8 | 819.7 / 648.4 |
| after (first build), 1st (1.0) | 387.6 / 369.9 | 489.6 / 407.0 | 565.9 / 382.3 | 618.3 / 384.7 |
| after, 2nd (1.0) | 486.3 / 524.5 | 653.8 / 498.9 | 740.7 / 554.7 | 731.3 / 475.7 |
| after, 3rd (1.2), then at once | 536.6 / 440.0 | 596.2 / 464.6 | 628.4 / 408.8 | 771.9 / 448.4 |
| before, 2nd (1.0) | 1558.6 / 1646.9 | 754.9 / 754.6 | 856.7 / 712.5 | 985.9 / 798.3 |

The last two ran back to back under one hold of the lock, "after" first. NVMe under QEMU moves more between runs than virtio (its 0 B row before: 548 and 1559). fs's timings settle it: with FUA no commit sent a FLUSH (0.00 a request, against 0.95-1.00 before), and none a DISCARD; a commit's write took about what the write took before (CLOSE 210 / 269 / 299, before 214 / 510; REMOVE 193 / 263 / 233, before 203 / 292) - QEMU's NVMe writes a FUA command through to its file and flushes that, in the same request - so the FLUSH request's own round trip (74-176 us) and the DISCARD's (81-177) are what went. A remove's commit: 433 and 633 before, 235-319 after.

## Tried and dropped

- Nothing new was tried and taken out. The two tries j115-files-1 took out (the FLUSH sent right behind the writes; two changes to how discards are batched) were not tried again.
- **FUA on virtio-blk:** not possible - the virtio specification's block device has no FUA, and its FLUSH covers only writes completed before it. Faking FUA in `blk` (a write, then a FLUSH, answered as one) would only move the two waits into the driver.
- **FUA on AHCI:** left out on purpose (above), not tried.

## Bugs

No bug was found in code that was already there. Found in this step's own code before it was committed, each shown by a test:

1. **Idle discards charged to the next request's time.** *Evidence:* the first build's times: REMOVE's "discard" column 0.7-0.8 us with 0.00 requests - waits that no remove sent. *Cause:* the serve loop's disk-wait counters are read around each request; an idle step's DISCARD waits fell into the next request's window. *Fix:* `idle_discards` takes its own waits out (`without_idle`) and counts them in the idle line. *Proof:* the final code's run shows discard 0.0 (0.00) for every request kind, and the idle line has the waits (8-11 ms in all).
2. **A cache flush with nothing held did nothing.** *Evidence:* mutation F2 (below) - `write_back_as(true)` with nothing held returned Ok without a FLUSH - was missed by every test at first. *Cause:* not a bug in the code (which flushes), a hole in the tests: nothing checked that a flush with nothing held still makes earlier writes (the cache's early write-backs) durable. *Fix:* the test `a_flush_with_nothing_held_still_flushes_what_was_written_before`. *Proof:* F2 caught on the run again.

Found after the step was pushed, by the night stack's host tests, and fixed on `j115-commit-3` (on this branch's tip, the kernel unchanged at dc988087):

3. **The block protocol's description left at version 3 while its INFO answer became version 4's.** *Evidence:* the night stack's protocols host test failed, and does on `origin/j115-commit-2` here: `cd protocols && cargo test` - 50 passed, 1 failed: `tests_block::the_block_requests_are_laid_out_as_abi_block_says` panicked at src/tests_block.rs:49, `left: None`, `right: Some(Described { status: 0, sectors: 24576, read_only: 1, depth: 8, discard: 1, discard_granularity: 8, discard_max: 65536 })`. *Cause:* this step made `abi::block::INFO_SIZE` one byte longer (`INFO_SIZE_V3 + 1`: byte 20 says whether the disk takes WRITE_MANY_FUA) and added request 13, but left `idl/block.idl` - the protocol's one description, from which `protocols/` (Rust), the C header and `docs/protocols/block.md` are written - at version 3. The test builds INFO's answer as `user/src/block_service.rs` writes it, `1 + INFO_SIZE` bytes, and the generated `Described::decode` takes only an answer of exactly its layout (version 3's 20 bytes), so it read none; and WRITE_MANY_FUA was in no written-out protocol. *Fix:* `idl/block.idl` at version 4: request `WriteManyFua 13` (WriteMany's fields and handles) and `Described`'s last field `write_many_fua: u8`; `make idl` wrote out the Rust, C and page and added `block 4`'s 15 layouts to `idl/abi.lock` - versions 1-3's left as they were (the lock keeps every released layout; a version 3 server's shorter answer stays valid to clients, which read byte 20 only from an answer of `INFO_SIZE` - `user/src/disk.rs`). The test reads the real version-4 answer (byte 20 set), checks the idl's encoder writes the same `1 + INFO_SIZE` bytes, that version 3's fields are where they were, that a version 3 answer is not taken for version 4's, and WriteManyFua laid out as WRITE_MANY with `block::WRITE_MANY_FUA` as its byte. *Proof:* `cd protocols && cargo test`: 51 passed; `make idl-check`: passed (no released layout changed under its version, the C headers compile); `python3 tools/coverage.py protocols`: 98.1% (floor 96); clippy clean.

## Tests

- Host, on the final code: `taajfs` `cargo test --release`: 432 passed, and 24, 22, 8 (crash and fuzz simulations included); `fileserver`: 248, 7, 3; `nvme`: 49.
- New host tests. taajfs volume: `discards_told_while_idle_never_reach_a_tree_either_slot_names` (a device that records every block either superblock slot's tree reaches, at every DISCARD, over random changes and idle steps, three seeds), `idle_discards_wait_for_the_owner_then_go_in_fewer_requests`, `past_the_most_a_commit_tells_what_waits_itself`, `a_commit_that_fails_forgets_the_blocks_that_wait`, `a_power_cut_with_discards_told_while_idle_leaves_old_or_new` (the cut at every request, discards included, the volume mounted again each time: the old state or the new, never anything else); `commits_written_with_fua_still_leave_old_or_new_state` (a device keeping `Region`'s rule, with FUA writes and a volatile cache that loses what was not durable at the cut; the cut at every request) and `fua_with_writes_not_yet_flushed_is_caught` (the same device told to break the rule: the cut finds a state that is neither - so the test can fail). taajfs cache: `a_flush_with_nothing_held_still_flushes_what_was_written_before`. nvme: `a_write_with_fua_sets_cdw12_bit_30_and_no_other_command_does`, `a_write_with_fua_split_or_inside_4k_blocks_has_it_on_each_write_only`. `blkcheck` (the kernel self-test's disk test, on virtio-blk): INFO says whether the disk takes WRITE_MANY_FUA; where it does, one is answered and reads back, where not it is refused UNSUPPORTED; on the read-only channel refused READ_ONLY. On virtio only the "refused" side runs on a boot; the "done" side is NVMe's, which the self-test does not drive - there FUA is shown by the NVMe runs above (every commit's FLUSH gone, every file read back) and `nvme64-test`. Three checks more on virtio, so `aarch64-test.sh` and `riscv64-test.sh` (TheKernel) now want 393 blkcheck checks on the written disk, not 390 (365 read-only, unchanged: the check is in the written disk's part).
- Mutations, each by hand on a copy of the tree (so no boot built one), each caught by a failing test: I1 the last commit's frees told while idle; I2 a block in use told; I3 told while changes are held; I4 a failed commit keeps what waits; I5 a commit's own frees wait at once (not at the next commit); I6 past the most, nothing told; I7 commits still tell everything themselves; F1 `write_runs_durable` without the FLUSH; F2 the cache's flush with nothing held does nothing (missed at first; caught after the new cache test); F3 the trait's default without its FLUSH; N1 nvme's FUA bit never set; N2 set on every write; N3 not on the pieces of a split write; N4 set on reads.
- `make user64`, `make iso64`: no warnings.
- Boots, on the final code, one at a time under the test lock: `make fsbench64-test` passed; `make faults64 FAULTS_KINDS=power FAULTS_RUNS=6`: 6 of 6 power cuts recovered, none missed; `make nvme64-test` passed (fs on the NVMe disk, so every commit there with FUA: files read and written, programs loaded, the host reading back what was written, on a PC and a q35); `QUICK=1 make smallfiles64-test` passed (every run finished); `make boot64-test` passed; `make ahci64-test` passed (AHCI says it takes no FUA: fs writes and flushes as before); `make aarch64-test` passed (all; blkcheck's 393 checks on the written disk, 365 read-only, twice each); `make riscv64-test` passed (all; 393 checks).
- The measurements above (ten runs of `smallfiles-test.sh`, virtio and NVMe, before and after), every run finished.

## Not done

- **AHCI's FUA** (WRITE FPDMA QUEUED's FUA bit, the disk's IDENTIFY saying it takes it; WRITE DMA FUA EXT without NCQ). The protocol and fs are ready for it: the driver says so in INFO and takes `start_fua`. Wants a test on real disks, which is why Linux keeps it off by default.
- **virtio-blk's write and flush** stay two waits: virtio has no FUA. A small file's commit there is now a write and a flush.
- **OPEN to make a file: 70-130 us of fs's serve**, now the biggest CPU cost of a file made after the disk's waits.
- **Lookups (20-25 us against Linux's 1.5)** are the round trip (IPC, K251, M6), not TaajFS.
- A file made is still 1.3-1.55x Linux's ext4 with fsync each on virtio; removed 1.4x.

## The goals

Speed without trading safety: the same blocks written in the same order, each commit on the medium before it is answered - by a FLUSH, or by Force Unit Access on each of its writes where nothing else waits unflushed; and no block told to the disk while either superblock slot's tree, or a change not yet on the medium, could still need it.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| `smallfiles 1000` | every file made, read and removed, with no error |
| `fsbench` | its table, with no error |

Automated (run for this entry): `QUICK=1 make smallfiles64-test` (and `smallfiles-test.sh` before and after, beside Linux, on virtio and NVMe), `make fsbench64-test`, `make faults64 FAULTS_KINDS=power FAULTS_RUNS=6`, `make nvme64-test`, `make boot64-test`, `make ahci64-test`, `make aarch64-test`, `make riscv64-test`.
