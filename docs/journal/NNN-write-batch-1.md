# write-batch-1: faster file writes - plain writes held for 50 ms and committed together

*Journal entry · TheJat-WSL, 2026-12-28. On `stack-night-4` (fc4307bb2); TheKernel as that commit pins it (6ac05e4d), not changed. New: `fileserver/src/writeback.rs`. Changed: the request loop (`user/src/bin/common/serve.rs`), `fs` (it catches SIGTERM), `DiskStore`, `changes::Marked`, `rings`, TaajFS's `held_blocks`, libc (`O_SYNC`, `O_DSYNC`, `fdatasync`, `syncfs`, `sync`), `taaj::files` (`Files::sync`), `taaj::stop::port_wait`, init's shutdown ping and hibernate resume, and the programs that counted on a write being on the disk: keyd, pkgboot, killcheck, pagerrestart, swapd, logd, auditd, login, hibernate. bench/run.py: `--what files`, and a fix (Bug 1).*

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

- A commit made outside the loop (`change_device`: a key slot added or removed) does not clear the held-writes bookkeeping. The only effect: after a later crash, files are told an error they did not have.
- If init's queue is full, the crash mark or the lost-write record may not be kept or let go: the next start may then repeat an error or tell a false one (said in the log).
- A big held commit costs TaajFS's own work, about 7 us a block (the 4 MiB fsync below: 5.4 ms writing, 7 ms the commit's work). That work was paid before too, spread over the writes; making it cheaper is a step of its own.
- Removals and renames are still committed at once (above).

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
