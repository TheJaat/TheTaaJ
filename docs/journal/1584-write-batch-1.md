# write-batch-1: faster file writes - plain writes held for 50 ms and committed together

*Journal entry · TheJat-WSL, 2026-12-28. On `stack-night-4` (fc4307bb2); TheKernel as that commit pins it (6ac05e4d), not changed. New: `fileserver/src/writeback.rs`. Changed: the request loop (`user/src/bin/common/serve.rs`), `fs` (it catches SIGTERM), `DiskStore`, `changes::Marked`, `rings`, TaajFS's `held_blocks` (round 2: `write_sparse`, `file_changes`, index blocks kept, `BlockDevice::drop_unwritten`), libc (`O_SYNC`, `O_DSYNC`, `fdatasync`, `syncfs`, `sync`), `taaj::files` (`Files::sync`), `taaj::stop::port_wait`, init's shutdown ping and hibernate resume, and the programs that counted on a write being on the disk: keyd, pkgboot, killcheck, pagerrestart, swapd, logd, auditd, login, hibernate. bench/run.py: `--what files`, and a fix (Bug 1).*

## Why

bench-1 measured TheTaaJ's files against Linux on one QEMU machine. A 4 KiB append cost 290 us against Linux's 1 us, and everything else on files was 17 to 300 times slower. The cause was named there: the file service committed every change before it answered it, and libc sends each `write()` as one request and waits for the answer, so every write paid a whole TaajFS commit. Linux keeps the write in its page cache until fsync or its writeback.

## Where one write's 290 us went

With the file service's timing points on (`etc/fs-times` on the bench disk), the before image, `taajbench files`, the 4 KiB append phase (954 WRITE requests, all from the cache, none read from the disk):

| Step (one WRITE request) | us |
|---|---|
| Receive the request | 3.0 |
| Serve it: the held tree changed (23 cache blocks read) | 37.9 |
| Commit: TaajFS's own work (free map, commit record, superblock, the tree's new blocks) | 70 |
| Commit: the disk's writes (one request, the commit's blocks in runs) | 111 |
| Commit: the disk's flush | 56 |
| Send the answer, upkeep | 2.5 |
| **In the file service** | **281** |
| The client's side and the two messages (from the bench row, 290 less 281) | about 9 |

So 237 of the 290 us were the commit (82%): 167 of them the disk (write and flush), 70 TaajFS's commit work. Serving the write is 38.

After this change the same phase: receive 2.8, serve 37.5, commit 0.3, send 1.4 - about 42 us in the file service, and the commit is paid once for all the writes of 50 ms.

## Design

`fileserver/src/writeback.rs` holds the rule, apart from the loop, to be tested on the host.

- **Each request is judged** (`judge`): **No** - it only reads (STAT, READ, LIST, a QUERY, ...) and asks nothing of what is held; **Defer** - a plain write (WRITE, WRITE_FROM, WRITE_WHOLE, TRUNCATE, STREAM_OUT and its stream's bytes; and, judged by what it did, an OPEN that made or emptied a file): answered at once, its change held; **Now** - everything else: fsync's STAT (`STAT_SYNC`), a rename, a removal, a directory, modes, owners, times, attributes, links, snapshots, clones, roll backs, quotas, keys, DROP_CACHE, admin requests, anything not known. A Now request has everything held, and its own change, committed before its answer. The same judge for a request on a root, on an open file's channel and in a ring.
- **What is held is committed** at the first of: a Now request from anyone; 50 ms after the first change held (the deadline is set once, never moved by later writes); 16 MiB of blocks held, or as many as are left free (`must_commit_now`: the writer waits for that commit - back-pressure, and a write never refused for space a commit would give back); SIGTERM (`fs` now catches it: a switch-off, a reset, `service stop`, `restart`), a suspend, a hibernation.
- **Only TaajFS holds writes** (`Store::defers_writes`: `DiskStore` only). FAT, exFAT, NTFS and ext4 on `/mnt` and `/efi`, `/tmp`, `/dev` answer as before.
- **A close asks nothing.** POSIX's close promises nothing of the disk, and the deadline bounds the wait. Until now a close committed.
- **What a crash keeps is unchanged in kind.** TaajFS is copy-on-write and a commit puts one whole tree on the disk with one superblock, so what a power cut leaves is always a tree some prefix of the requests made, never part of a request. Holding longer changes which prefix. So the atomic replace (write a new file, rename it over) needs no fsync: the rename is Now and commits the new file's data in the same commit - never an empty or half file (ext4 needs `auto_da_alloc` for this). An O_TRUNC rewrite without a rename is the old bytes or the new only when it falls inside one commit (the emptying is held with the writes); a deadline or the size limit can fall between them, and a crash then finds it empty or partly written, as on Linux.
- **Read-your-writes** comes from TaajFS's held tree, which every request reads. The changes table marks a path when the store changes it, before the commit, as before.
- **Space and quotas** are given when the change is made, held or not, so ENOSPC and EDQUOT reach the `write()` that caused them.
- **A held commit that fails** ends the service, as any failed commit did, and init starts it again from the disk. What had a held change is known (`Unsaved`: open nodes written through, paths written by name); those open nodes are left in init's hold (`LOST_HOLD`), and the next service answers each one's next fsync DiskError, once - Linux's errseq. It is said loudly in the log. A service that dies while holding (crash, kill) cannot say which files lost what: a mark kept in the hold while anything is held (`HELD_MARK`, one message when holding starts and one when it is committed) makes the next service owe every open file it takes back that error.
- **Hibernation.** DROP_CACHE (hibernate's, before its snapshot) commits, and then nothing is held for 2 s, so the memory image never holds a change. On resume, init kills the image's file service rather than stop it: asked, it would commit by a free map the disk no longer has.
- **Shutdown.** init's last request to the file service before stopping it is now a sync (a STAT with STAT_SYNC on `files.look`), so a switch-off loses nothing answered however little of the shared grace is left for the SIGTERM.

## What relies on a write being on the disk

The rule for callers: on one file service, any later Now request carries everything held before it. So a write followed by a rename, remove or mkdir needs nothing (settingsd, init's enabled list, bonds and Wi-Fi kept, pkg's record and switch marks, devsign, edit/paint/chooser saves). The rest were changed:

| Caller | What it needed | Now |
|---|---|---|
| libc | fsync on each open file, and sync | `fsync`, `fdatasync`, `syncfs` send STAT_SYNC; `sync()` syncs every open file and the root; `O_SYNC`/`O_DSYNC` sync after each write and pwrite |
| init shutdown | every answered write on the disk before power goes | the shutdown ping is a sync |
| pkgboot | its TRIED and rolled-back marks on the disk before the line update-test.sh stops QEMU at | a sync after `switch::at_boot` and `system::at_boot` |
| keyd | its ring, keys and the TPM's staged copies on the disk before the counter moves | `Disk::write` syncs every time |
| killcheck | "acked" means on the disk (kill-test, faults, soak) | a sync before "acked" |
| pagerrestart | /pagergone's new version on the disk before fs is killed | `File::sync` before the kill |
| swapd | pages on the disk before their only copy goes | a sync after each round of writes; a failed sync keeps the round |
| logd | crash reports and "the system log is on the disk" | synced |
| auditd | each record | synced |
| login | /etc/users before "from the next start" | synced |
| hibernate | the image whole before the switch-off | a sync after its header |

## Measured

The bench-1 machine (KVM, `-cpu host -smp 2 -m 2G`, virtio-blk `cache=unsafe`), `bench/run.py taaj --what files --boots 0 --runs 3` under the perf lock, the before image (fc4307bb2) and this branch's in turn, six rounds each, the first run of each boot not counted: median (lowest-highest) n. Linux is bench-1's (Alpine 3.25.1 on ext4, the same machine, 2026-12-27).

**The host was busy.** Other lanes built and booted all afternoon (the harness waits for other QEMUs, not for builds): the before image's append ran 262-583 us here against 284-353 in bench-1's quiet run. Rows whose ranges overlap are noise; the factors below are from medians and only the large ones mean anything.

| Row | Before | After | Linux | Factor vs Linux, before -> after |
|---|---|---|---|---|
| 4 KiB append, one write (us) | 420 (262-583) n=12 | 84 (72-412) n=10 | 0.96 | 438 -> 88 |
| 12 KiB append (us) | 410 (264-895) n=12 | 77 (60-161) n=10 | 2.54 | 161 -> 30 |
| 20 KiB append (us) | 467 (284-750) n=12 | 95 (68-130) n=10 | 3.35 | 139 -> 28 |
| the fsync after 4 MiB of 4 KiB appends (us) | 35 (23-70) | 9117 (3754-16017) | 2247 | 0.02 -> 4.1 |
| the fsync after 3 MiB of 12 KiB (us) | 32 (23-60) | 11377 (9623-31734) | 2307 | 0.01 -> 4.9 |
| the fsync after 5 MiB of 20 KiB (us) | 35 (23-71) | 15644 (12896-40062) | 2064 | 0.02 -> 7.6 |
| **4 MiB in 4 KiB appends, then fsync (ms)** | **430** | **95** | **3.2** | **134 -> 30** |
| **3 MiB in 12 KiB appends, then fsync (ms)** | **105** | **31** | **3.0** | **35 -> 10** |
| **5 MiB in 20 KiB appends, then fsync (ms)** | **119** | **40** | **2.9** | **41 -> 14** |
| 4 KiB file: create, write, close, no fsync (us) | 588 (432-756) | 275 (185-570) | 8.09 | 73 -> 34 |
| 4 KiB file: create, write, fsync, close (us) | 626 (439-777) | 757 (507-2391) | 408 | 1.5 -> 1.9 (noise; see below) |
| 64 MiB in 64 KiB writes, then fsync (MB/s) | 40 (22-53) | 90 (16-102) | 2443 | 61 -> 27 |
| 64 MiB in 1 MiB writes, then fsync (MB/s) | 273 (232-356) | 347 (61-411) | 2540 | 9.3 -> 7.3 |
| stat (us) | 25.5 (21-49) | 30.6 (22-92) | 0.60 | not changed (noise) |
| open, read, close (us) | 80 (64-110) | 94 (67-321) | 1.20 | not changed (noise) |
| unlink (us) | 356 (230-551) | 435 (272-4260) | 3.81 | not changed (noise) |
| 64 MiB read back (MB/s) | 743 (671-936) | 700 (147-893) | 15024 | not changed |

What it comes to:
- **A write is 4 to 5 times faster**, and writing a file is 3 to 4.5 times faster counting its fsync: TheTaaJ's write-then-fsync is now 10 to 30 times Linux's, from 35 to 134. The remaining 84 us of a 4 KiB write are the request (about 42 us in the file service, the timing points show) and the client's side, plus the deadline commits the writes wait behind.
- **The fsync now pays the commit** (4-16 ms for 3-5 MiB, against Linux's 2.1-2.3 ms): about 5.4 ms of it is the disk's writes and about 7 ms TaajFS's commit work over 1000-1300 blocks (the timing points, the fsync of the 4 KiB phase). Before, that work was spread over the writes. It is the next cost to cut (Known, not done).
- **A small file with fsync** costs one commit either way. Its after median is higher in this run, with overlapping ranges; two messages to init per held window (the crash mark kept and let go) may cost a little there, and a quiet host is needed to tell.
- stat, read and unlink are not touched by this change; their differences are within this afternoon's noise.

## The stat, read and unlink gap

Not changed here; what the timing points show:
- **stat** (21 us against 0.6 in a quiet run): the file service's own work is 8 us. The rest is the two messages and the switches between address spaces under nested KVM.
- **open, read, close** (65 us against 1.2): OPEN's serve step is 28-48 us (13-18 cache blocks read to walk the path and make the open node, and the open node kept in init's hold, a handle copied and a message to init for each open), READ 5, CLOSE 9, and three round trips.
- **unlink** (236 us against 3.8): a removal is Now, so it pays the whole commit (180 us: disk write 100, flush 55). The cheap cause: a removal could be held like a write - each commit is still a whole tree in request order, so nothing would ever be half done. It is not done here, because every caller that counts on "a later rename or remove commits what came before" would then need its own sync; that is a step of its own (a removal and a rename held, a directory's fsync as the commit).

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The deadline | 50 ms, set by the first held change | Linux's 5-30 s: TaajFS's commit is cheap enough that 50 ms gets almost all of the gain, and a power cut loses at most that; moved by each write: a steady writer would never commit |
| What is held | plain writes only | renames and removes too: faster, but every caller that relies on a later change committing what came before would need a sync |
| Back-pressure | 16 MiB of blocks, or what is free | a count of requests: blocks are what costs memory and space |
| Which stores | TaajFS only | FAT and the others too: their writes are not copy-on-write, so holding would put torn states on the disk |
| A failed held commit | the open nodes owed DiskError at their next fsync, through init's hold | at the close: a close here has no answer; every later write refused: the new service has a disk that works |
| A crash while holding | every open file taken back owed the error | nothing said: an answered write would be lost without a word |
| Hibernation | write-through for 2 s after DROP_CACHE, and the image's fs killed on resume | committing on resume: the disk moved on since the image |

## Bugs

1. **bench/run.py booted every run of a work directory from its first ISO.** It linked `system.iso` once and kept the link if it was there, so a second run with `--work` and another `--iso` booted the first one's. My first "after" numbers were the before image's (the line "writes held up to 50 ms" was missing from the log). Fixed: the link is made again for each run.
2. **A trait method with the name of the FAT stores' own.** The `Store` method I first called `free_bytes` took the place of `FatStore::free_bytes(&mut self)` and its exFAT and NTFS twins in their tests (a `&self` trait method is found before a `&mut self` inherent one), so four tests got `u64::MAX`. Renamed `free_for_writes`.
3. **fileserver's coverage was below its floor before this branch** (87.5% on fc4307bb2, floor 88). A test of `Marked`'s forwarding brings it to 89.7%.
4. **Found by the independent review** (two rounds), all fixed before this entry:
   - init killed the file service after *every* resume, a suspend to RAM's too, where it should be asked: writes answered after the suspend's commit would have been lost. Now only after a hibernation's image (`restart_after_resume`'s `from_image`).
   - libc's `sync()` asked fsync's question of every open file, and so took the one error each file's next fsync was owed (a lost write, a shared mapping's); `syncfs(fd)` did the same. Now `sync()` asks a plain status and the root's sync, and `syncfs` the root's sync.
   - The crash mark and the lost-write record could be overtaken in init's queue by an older forget, and a clean stop could leave the mark behind (a false error at the next start). Both now go to init directly, never queued, and the mark stays set until its forget is taken.
   - Errors owed by the service before were dropped if this one stopped or crashed before telling them. They are kept in the hold again by this service's numbers, and re-kept each time one is told.
   - With the shutdown's shared grace spent, the file service got SIGKILL at once, losing writes answered after init's sync. It now always gets a second.
   - The stop path flushed the disk even with nothing held: woken from a suspend to RAM, init asks the file service to stop before the disk's driver is back. Now nothing held means no disk request at all, and a failed commit there leaves the disk unrested (`STOP_FAILED`).
   - The O_TRUNC claim was too strong (a deadline can fall between the emptying and the writes); corrected here and in the module's docs.

## Known, not done

- ~~A commit made outside the loop does not clear the held-writes bookkeeping.~~ Done in round 2 (below).
- ~~If init's queue is full, the crash mark or the lost-write record may repeat or invent an error.~~ Done in round 2.
- ~~A big held commit costs TaajFS's own work, about 7 us a block.~~ Round 2: the garbage blocks are no longer written and the per-write work no longer grows with the file.
- Removals and renames are still committed at once (above; round 2 says why).

## Fix after stack-batch-2's test

Found while reviewing stack-batch-2's merge of swap-readahead-1 into `swapkeep::pending` (batch2-swap-fix-1, on stack-batch-2 f2be8f14a). The merge itself was right; the hole was this entry's own, carried into swapkeep by stack-batch-1. `Waiting::write_and_sync` synced only when every write of a round succeeded. When a write failed after others in the round had been written, those others were let go with no sync. Their only copies were then in a file service that answers a write before it commits it, and a file service that died before its commit lost them.

The rule now: a page leaves the waiting set only after a sync that covers its write has succeeded.
- A write that fails after others is followed by the sync of what was written. If the sync succeeds those pages go; if it fails, every page of the round is kept. The write's error is returned either way, since swapd judges the disk by it.
- A write that fails because the file service may be gone (swapd: `FileError::Unreachable`) is not followed by a sync, and the whole round is kept. The writes before it may have died with that service, and a sync would reach the next service, which never had them, and succeed. The reviewer found this case in the first round.
- swapd's caller was checked: on an error it keeps what is waiting, or gives it back to its objects (`give_back`, only pages the kernel takes). No path drops a page because a write failed.

Tests (swapkeep, 31):
- a write refused after others, then a sync that succeeds, then the file service dying;
- the same with a sync that fails, or with the service gone;
- a write the service died at;
- a random model of pushes, drops and rounds against a file service whose writes and syncs fail now and then and which dies now and then, inside a round or between rounds, losing what it had not committed. After every step, every place's latest bytes are either still waiting or committed.

Hand-made mutants were each caught: the old condition (sync only with no failed write), no sync at all, the sync's error put before the write's, the `gone` check removed, and the `written = 0` on a failed sync removed.

Known, not done: a file service that restarts inside a round in which every write succeeds. The writes before the restart die uncommitted, the later writes and the sync reach the new service, and nothing says so. The same goes for a refusal from the new service (Busy while it starts), which is followed by a sync that it answers. Closing either needs the sync to say which service answered (a generation), or swapd to write through an open file, which the next service owes an error (errseq).

## Testing note

Host tests (all under `systemd-run ... MemoryMax=3G`):
- `cd fileserver && cargo test --release`: 388 lib tests pass. New: `writeback`'s five (the judge for every request, back-pressure, `Unsaved`, the hold's bytes), `disk.rs`'s four crash models on a disk with a write cache (`CachingDisk`, the power cut after every number of requests and four patterns of which cached writes land): a rename-over of a file written in held pieces is the old or the new at every cut, and the new name never alone; an O_TRUNC rewrite held in one commit is the old or the new; a cut loses exactly what was written after the last fsync, whole; a held write past the space is refused at the write and the ones before it commit. `changes.rs`: every request passes through `Marked` unchanged. `rings`: the judge on a ring.
- `cd taajfs && cargo test --release`: `held_blocks` counted.
- `python3 tools/coverage.py fileserver taajfs`: 89.7% (floor 88) and 95.0% (floor 95).
- Hand mutants, 13, all killed: the judge (fsync's STAT, TRUNCATE), `must_commit_now` (three), `Unsaved::lost`'s `all`, the lost record's limit and its "all", the path dedup, `DiskStore::held_bytes` and `free_for_writes`, `Marked::defers_writes`, the rings' judge.

Boots, on the final build, two at a time: `boot64-test` (survive and poisoned among it: the crash mark told "the last one ended with writes answered and not committed"), `faults64` (20 runs, every default kind) and `faults64 FAULTS_KINDS=cache,lies,power,service` (20 runs; the lying cache loses acked files only to its lie, as expected), `kill64-test`, `diskfail64-test`, `crypt-restart64-test`, `hibernate64-test` (the image's fs killed on resume, not asked), `suspend64-test` and `fs-suspend64-test` (asked after the wake: "stopping: nothing held"), `power64-test`, `swap64-test`, `pagerrestart64-test`, `quickboot64-test`, `install64-test`, `update64-test`, `keyring64-test`; and on the build before the review's fixes, which do not touch them: `keyringtpm64-test`, `crashrec64-test`, `fsbench64-test`. All passed.

By hand, on a disk from `make run64`:

| Type | You should see |
|---|---|
| `write f hello`, then at once `cat f` | `hello`: a held write is read back |
| `log -s fs` after boot | `[fs] writes held up to 50 ms, committed sooner by fsync, sync or any other change` |
| `poweroff`, then `log -s fs` at the next start | `[fs] stopping: ...` from the last one, and `f` is there |
| `/etc/fs-no-defer` on the disk, restart | `[fs] files made by OPEN and writes answered only after their commit (etc/fs-no-defer is there)` |

## Round 2: the known limits, and the cost that was left

### The crash mark made idempotent (the first two known limits)

The mark kept in init's hold while writes are held (`HELD_MARK`) now carries the number of the disk's last commit (`Store::committed_generation`, TaajFS's superblock generation; `writeback::mark_bytes`). It is kept once a held window, before the first early answer goes out. If init cannot take it (its queue is full), the writes are committed before their answers instead (`held_marked` returns false, `may_wait` with it), so a mark nobody has never stands for writes.

The mark is never let go after a commit: any commit moves the disk past the mark's number, and then the mark says nothing of the writes held before it (`mark_owes`: owed only while the disk is at or below the mark's number - below, a mount fell back to the older superblock and what came after is gone). This settles both limits:

- **A commit made outside the loop** (TaajFS commits what is held before a key slot change, a version raised by a write, `commit_held_first`) makes the mark stale by itself. What is held after such a commit in the same window gets a new mark with the newer number (`held_marked` keeps one unless `marked == committed_generation()`). At the top of the loop, a disk number that moved while nothing is held clears the unsaved list too.
- **Init's queue full** can no longer repeat or invent an error: a mark is true or stale by its number, not by whether a forget got through. The records are sent with retries (`sent_retrying`, `taken_retrying`: 50 tries a tick apart). At start, init not answering whether a mark or lost list is kept is taken as the worst: every open file owed, said in the log. The owed list (`LOST_HOLD`) is kept by this service's numbers first, and the mark let go only once that worked.
- **One message to init a held window**, none at its commit (two before).

### The stop path's third review

Round 3 of the review found that a SIGTERM waking the idle wait could still run the idle steps (a scrub's, a trim's, a deferred commit's disk requests) before the stop: now `Ok(None) if taaj::stop::asked() => continue` goes straight to the stop. And a commit that succeeded with a failing flush after it left every file owed an error: now the unsaved list is cleared as soon as the commit succeeds (the commit flushed after its own superblock already).

### Where a write's time went in TaajFS, on the host

A host benchmark of `DiskStore` (fileserver, a `Cache` over a memory disk: 4 KiB appends held, then one commit) with gdb stack samples (no `perf` here) showed three costs, each growing with the file:

1. **The commit wrote 4-5 blocks for each 4 KiB written.** Each held append wrote a new inode, index block, directory block and their copies; the later appends in the window made them garbage, but the block cache wrote them all at the commit (19 MiB for 4 MiB of data, 172 of the commit's 185 samples in `write_held`'s copies). Now the commit tells the cache to let go of the blocks given out since the last commit that its tree does not reach (`BlockDevice::drop_unwritten`): never written. Not those a held file version reads (J29), and only when the commit takes the held tree.
2. **Every write rebuilt the file's whole pointer list.** `write_at` read every index block, looked every data block's check up in a BTreeMap and wrote every index block again: O(file) per write - a held 4 KiB append to a 64 MiB file cost 58-79 us. Now a file of version 8 with index blocks whose depth does not change goes through `write_sparse`: the data blocks, then only the index blocks over the changed slots, each from the one it replaces. Data-block checks are taken from their pointers (`data_check_of`; a data block is never written over while a tree reaches it, which a test-build assert checks on every pointer). And an inode written again keeps the old index blocks whose bytes are the same (`write_inode8_from`).
3. **Every commit listed all of a changed file's blocks twice.** The free map's difference (`changed_blocks`) took a changed file as all its old blocks gone and all its new ones come: 16,384 each for one write to a 64 MiB file, each then set in the bitmap. Now `file_changes` walks the two pointer trees side by side and follows only pointers that differ (same block at the same place means the same blocks below: a committed tree's blocks are never written over).

Host, before → after (median of rounds after the first):

| Host benchmark | Before | After |
|---|---|---|
| held 4 KiB append, 4 MiB file | 20-26 us | 7-8 us |
| held 4 KiB append, 64 MiB file | 58-79 us | 9-10 us |
| commit of 4 MiB held | 12.6 ms (2.6 us a block) | 2.3-2.9 ms (0.6-0.8 us a block) |
| one write committed alone, 4 MiB file | 80-90 us | 24-26 us |
| one write committed alone, 64 MiB file | 870-1060 us | 29-35 us |

### Measured on TheTaaJ

`bench/run.py taaj --what files`, KVM, three boots of each image alternating (round 1's commit 242681791 = r1, this round = r2), 3 runs each, the first run of each boot dropped (n=6). The host had other sessions' load (7 on 8 cores) throughout, so small differences are noise.

| Row | r1 | r2 | Linux |
|---|---|---|---|
| small_create (with fsync), us | 457 | 434 | 408 |
| small_create_nosync, us | 182 | 177 | 8.09 |
| small_stat, us | 21.0 | 21.4 | 0.60 |
| small_read, us | 66.1 | 66.0 | 1.20 |
| small_unlink, us | 243 | 234 | 3.81 |
| big_write (64 KiB writes + fsync), MB/s | 120 | **354** | 2443 |
| big_write_1m, MB/s | 463 | **572** | 2540 |
| append_4k, us a write | 72.8 | **57.2** | 0.96 |
| append_12k, us a write | 61.8 | 53.6 | 2.54 |
| append_20k, us a write | 62.3 | 48.6 | 3.35 |
| append_4k_fsync, us | 4490 | 14091 (727-32790) | 2247 |
| append_12k_fsync, us | 8820 | 9007 | 2307 |
| append_20k_fsync, us | 11605 | 10983 | 2064 |
| big_read, MB/s | 919 | 915 | 15024 |

- big_write is three times as fast: the commit no longer writes the garbage blocks.
- The fsync rows measure only what was left held when fsync came (the 50 ms deadline and the 16 MiB bound commit during the writes), so they swing with where the last deadline fell; append_4k_fsync's spread (0.7-33 ms) is that. With the timing points on, one such fsync: commit 15.1 ms, of which the disk 6.4 ms - TaajFS's commit work in the VM is still about 3 times the host's.
- **Small create with fsync** is now 434 us against round 1's 457 (and 757 measured at round 1's end on a noisier host): the mark is one message a window, not two, and no longer sent after the answers. No regression against the base's 626.
- In the file service, a held 4 KiB append is still about 50-80 us of serving in the VM against 8 on the host, with 9-18 cache blocks read each (each a 4 KiB copy). Where the rest goes was not found in this round: there is no profiler in the guest.

### Holding removes and renames: not done

Audited, and left committed at once:

- `rename`, `remove`, `make_directory` and links are called from 61 of TheTaaJ's own Rust sources under `user/src` (and the C ports), and the "a later change commits what came before" rule above is relied on by many of them (settingsd, init's enabled list, pkg's records, edit/paint saves).
- The deeper reason is the file service's restart. A power cut loses a consistent prefix, which callers can live with. But a crash of the file service alone, with programs still running, would make a created or renamed file vanish under programs that saw it succeed. That is a state a running Linux system never shows. Writes have an answer for it (the next fsync's error, errseq); metadata has none.
- small_create_nosync (177 us against Linux's 8) is that commit: about 170 us of it is the disk's write and flush.

### Round 2 decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| A2, init's queue full | a mark that carries the disk's commit number, never let go after a commit | keeper-leak-1's owed queue (6c83d4511, not merged here): it orders the messages but still needs one per commit, and a stuck queue still loses the last |
| Garbage blocks of a held window | let go in the cache at the commit | freeing them the moment a later change replaces them: a snapshot or held file taken in between could reach them |
| Sparse writes | only when the file's depth does not change, no compression, copies unchanged, not repairing, no shrink | everywhere: the full path stays for the rest, unchanged |
| A batched submission ring for writes | not done | a POSIX `write()` must be visible to every other process at its return; a ring would only save the message, while the cost is in the store |

### Round 2 bugs

1. **Applying the pointer-check shortcut to every pointer failed a test.** Some directory entries carry an older check of an inode block, which `check_of` corrects from `written`. The shortcut is for data blocks only, where a test-build assert checks it on every pointer.
2. **Found by the independent review, round 3 of the held-mark part** (all fixed before this entry):
   - A write held after a store's own commit in the same window used the old, stale mark: a crash would lose it without an error.
   - Startup took init's "no answer" for "nothing kept".
   - The startup let the mark go even when keeping the owed list failed.
   - A disk that fell back past the mark owed nothing.
   - SIGTERM could still run the idle steps' disk requests.
   - A commit that succeeded before a failing flush left false errors.
   - Round 4: the startup's reads retried after a timeout (10 s each: up to 1000 s before the watchdog's ping), and now give up at once on a timeout and take the worst; stores with no commit number (RAM, /dev, /mnt) had stopped deferring files made by OPEN; a commit that succeeded with a failing flush still owed every file when a file was mapped shared. Round 5: clean.
3. **Found by the independent review of the TaajFS part**, all fixed:
   - Replacing a damaged big file failed: the index-block reuse read the old file's damaged index.
   - `file_changes` read whole index blocks, past the entries the file holds.
   - The drop is now made only when the commit takes the held tree.

### Known, not done (round 2)

- The per-write serving cost in the guest, above.
- On the stop path, a store's own commit that failed earlier leaves nothing held, so the stop says "nothing held" and exits cleanly. No error is lost (the mark still matches the disk, so the next service owes every open file), but the exact list is not left. No `Store` call says a lost error is pending.
- With init's queue full, each record waits up to 0.5 s of retries, an fsync included. A crash after a failed retry may tell an fsync error a second time: one too many, never one too few.
- `held_blocks` counts every block given out in the window, garbage included, so a 4 MiB append reaches the 16 MiB bound early and commits sooner than it needs to.

### Round 2 testing note

- `cd taajfs && cargo test --release`: 522 lib tests pass. The three new tests:
  - `a_file_changed_in_pieces_through_its_index_reads_back`: 900 random writes - inside, at the end, past it - in held windows and not, with and without copies, one and two index levels, a held version read meanwhile; it compares against a model, remounts and runs `check`.
  - `a_version_held_in_a_window_reads_back_after_its_commit`: through a `Cache`; it fails with the held exclusion taken out.
  - `a_held_window_writes_only_what_its_commit_keeps`: 200 held appends write 200-240 blocks at the commit, not 500 or more; it fails with the drop taken out.
  - The test build's free-map check against a full walk at every commit covers `file_changes`.
- `cd fileserver && cargo test --release`: 389 pass. `a_mark_owes_only_until_the_next_commit` gained the fallen-back disk.
- Coverage: fileserver 89.7% (floor 88), taajfs 95.1% (floor 95).
- Hand mutants on the TaajFS part:
  - Killed: the held exclusion, the drop, the reuse's byte compare, `index_pointer`'s span.
  - Survived: the last index block's truncation. It is an equivalent mutant: the entries past it are zeros either way.
- The independent review was re-run until clean: the held-mark part and the stop path through rounds 3-5 (clean at 5), the TaajFS part through two rounds (clean at 2).
- Boots, on the final build, two at a time: `boot64-test`, `faults64` (20 runs, every default kind) and `faults64 FAULTS_KINDS=cache,lies,power,service` (20 runs), `kill64-test`, `diskfail64-test`, `crypt-restart64-test`, `hibernate64-test`, `suspend64-test`, `fs-suspend64-test`, `power64-test`, `swap64-test`, `pagerrestart64-test`, `quickboot64-test`, `install64-test`, `update64-test`, `keyring64-test`, `keyringtpm64-test`, `crashrec64-test`, `fsbench64-test`: all passed. (A first `faults64` had one run that never reached a shell within 180 s before its fault was armed, while a stray boot of mine from a stopped batch ran alongside; the whole run again on a quiet slot: 20 of 20.)
