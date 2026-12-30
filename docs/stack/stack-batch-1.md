# stack-batch-1: the speed batch, on main after round 5

2026-12-29, MaK-WSL, in ~/projects/TheTaaJ-wt-vk. On main as merged
from stack-night-5 (TheTaaJ 662eef33e, TheKernel 96ce7222, TheBootloader
2e78afb): swap-margin-1, which the user's yes for round 5 covered
(TheJat-WSL's mail 642), then the speed batch of mail 642, in its order.
Not pushed, nothing mailed. C: had 41 GB free at the start.

**main itself, first:** kernel64 built and boot64-test passed on
662eef33e / 96ce7222 / 2e78afb before anything was merged (17:57-18:16Z,
log `~/scratch-taaj/night5/main-boot64.log`, `exit 0`).

How each merge was made, as in stack-night-5: the branch's kernel commit
merged with `--no-ff` into the submodule's local `stack-batch-1` first,
then `git merge --no-ff --no-commit origin/BRANCH` in TheTaaJ, the kernel
added at that merge. After each merge kernel64 (which builds user64
first) was built with no warnings, and the duplicate scan
(`~/scratch-taaj/night5/dupscan.py`) run; `make idl-check` after the
merges that touched idl/. Every branch's tip on origin was the hash mail
642 (and 634, for swap-margin-1) gives; none was newer. rerere is on in
this tree's config (it recorded swap-test.sh's and reclaim.rs's
resolutions); every resolution is written here all the same.

All nine branches are on stack-night-4 (k180-decision-1 on stack-night-5),
so round 5's fixes in main met them; the conflicts below are all of that
kind, or between two of the batch.

## Merges

### 1. swap-margin-1 (223f9b9df; TheKernel 9a1b4e29) -> TheKernel 0a1c1550

The newest DONE tip (mail 634). Mail 642 said a follow-up merging
stack-night-5 into it might be pushed; none was by the merge (or by the
freeze), so 223f9b9df it is.

- Kernel: one conflict, `kernel64/scripts/swap-test.sh` - the branch's
  only kernel change, an earlier form of the same fix main has
  (stack-night-5's). Main's taken whole: 24 x 90 s waits, the kill after
  `next~~:started,swapcheck` and 24 waits for `sent to their pagers`, the
  end with `next~~`. Nothing else of the branch's in TheKernel.
- TheTaaJ: clean but for the kernel pointer (53f536c79): swapkeep's new
  pending.rs, swapd, memd's line.

### 2. write-batch-1 (7f1481cc3; TheKernel unchanged)

One conflict, `user/src/bin/swapd.rs`, with swap-margin-1 (94ee856b2).
write-batch-1 added a sync to swapd's `write_pending` before the written
pages' bytes are let go (the file service now answers a write before its
commit: a crash between would lose swapd's only copies). swap-margin-1
had moved `write_pending` into `swapkeep::pending::Waiting::write`. The
sync is carried there, as write-batch-1 meant it:
`Waiting::write_and_sync(page_size, write, sync)` (`write` is it with no
sync); a sync only when every run was written; a sync that fails keeps
every page of the round and returns its error. swapd calls it with
`files.sync(FILE)`. A host test for it
(`a_sync_comes_after_every_write_and_one_that_fails_keeps_the_round`);
swapkeep's tests 23 of 23.

### 3. net-fast-1 (a2650bc44; TheKernel unchanged)

Clean.

### 4. net-fast-2 (ef3fe7d45; TheKernel 742ec868) -> TheKernel 9ce03e3f

Clean, kernel (abi/src/lib.rs's stream and frame rings) and TheTaaJ.
idl/net.idl and idl/nic.idl changed: idl-check passed, abi.lock
unchanged in its numbers (910 lines, none with two names).

### 5. fs-pages-1 (6168fb916; TheKernel d98db8ce) -> TheKernel c6c42f8c

Kernel clean. Two conflicts in TheTaaJ with round 5's keeper-leak-1,
both kept:

- `servicefile/src/tests.rs`: keeper-leak-1's `looking_only` /
  `checking_only` tests and fs-pages-1's long-request hash test, both
  added at the end. servicefile's tests 88 + 9 pass.
- `user/src/bin/common/serve.rs`, `serve_extra`'s loop: the hold's owed
  keeps flushed (keeper-leak-1's `Hold::flush_owed`), then the aged
  young nodes kept (fs-pages-1's `keep_young`); the wait's deadline
  takes both `hold.owed_deadline()` and `young.deadline()`.

### 6. fs-pages-2 (2c9d8d845; TheKernel 8b88b7f9) -> TheKernel b63bb1b5

Kernel clean (ipc.rs, memory_object.rs merged by git). One conflict in
TheTaaJ, `fileserver/src/changes.rs`: round 5's changes-cover-1 tests and
fs-pages-2's `reads_shared_rules_fs_pages_2`, both added at the end;
both kept (fileserver 409 tests pass). The Makefile's imaged-restart disk
of 64 MiB (`IMAGED_RESTART_DISK_BLOCKS`) and TheKernel d3e2055d
(imaged-test's disk 16 MiB) came in here.

### 7. spawn-fast-1 (55b91641f; TheKernel 2e343627) -> TheKernel 64cfbf73

- Kernel: one conflict, `kernel64/src/reclaim.rs`'s atomics `use` line.
  Round 5's reclaim-recency-1 uses AtomicU32 (`ROUNDS_SINCE_FULL`) and
  AtomicUsize (the clock's hand); spawn-fast-1 dropped AtomicUsize with
  `PAGED_COUNT` (now `LIVE`, counted down by `MemoryObject`'s drop). The
  stack's line, all four, kept. `paged_made`, `paged_gone`, `due` as
  spawn-fast-1 wrote them; checked beside reclaim-recency-1's clock, which
  keeps its own list. imaged-test.sh not touched by spawn-fast-1:
  fs-pages-2's 16 MiB stays.
- TheTaaJ: the known overlap, the Makefile's imaged-restart disk. Both
  branches made it bigger for the same "put: no free blocks": fs-pages-2
  64 MiB (`IMAGED_RESTART_DISK_BLOCKS = 16384`), spawn-fast-1 48 MiB
  (`IMAGED_RESTART_BLOCKS = 12288`). fs-pages-2's taken, as agreed (mail
  642); spawn-fast-1's variable and its comment dropped, its finding kept
  in fs-pages-2's comment. (spawn-fast-1's journal still says 48 MiB.)
- New kernel call TIME_PAGE 117: the scan finds 116 calls, the highest
  117, none repeated.

### 8. ipc-direct-1 (6eeabbb0b; TheKernel 99c27a0e) -> TheKernel ff7b1853

Clean (on spawn-fast-1, which is in it).

### 9. k180-decision-1 (95722ee16; docs only)

Clean (6c09bf92c).

### The stack's own fix

**`tools/merge-item-test.sh` refuses to run without SCRATCH**
(c0ec38d1f). On 2026-12-29, while round 5 was merged, it was run with no
argument: `set -u` stopped only the command substitution that sets `S`
and setup's subshell, `S` was left empty, and the cases went on in the
real tree (stack-night-5.md, "A mistake while checking"). Now a missing
or empty SCRATCH stops it at the top with a usage line, before anything
is run, and so does a SCRATCH that cannot be entered (which left `S`
empty the same way). Tested from a throwaway copy outside any git tree:
no argument, `""`, and a missing directory each exit 2 with their message,
and nothing was written.

**The same mistake, made again in this round, and its find.** While
running the tools checks, `sh tools/marker-check-test.sh` was run with no
argument. It has the same shape (`S=$(mkdir -p "$1" && cd "$1" && pwd)`
under `set -u`), so `S` was empty and it worked on `/repo` and `/sub`.
Nothing was written: `/` is not writable to this user, so `git init`,
`rm -rf` and every `printf >` there failed, and every git command was
`git -C /repo`, which never falls back to the current directory. Checked
after: no `/repo` or `/sub`; the tree clean; HEAD, the kernel's HEAD and
both reflogs as before; no local user.email in either config. The test
was then run with a SCRATCH directory: passed. **marker-check-test.sh
wants the same guard** (its `rm -rf "$S/repo" "$S/sub"` is
`rm -rf /repo /sub` without it); not made here, as this round's one own
fix was merge-item-test.sh's - for the user and TheJat-WSL.

The duplicate scan after the nine: 116 kernel calls (117 the highest,
TIME_PAGE new), none repeated; job_terminal's ops 0-4; abi::stream's 8
tags; abi::power's 18 requests and 8 event kinds; no idl request number
repeated; abi.lock 910 numbered lines, none with two names; window events
1-29; libc's 20 window kinds, header and Rust agreeing; init's named
table 187, names unique. No renumbering was needed.

## Checks after the merges (c0ec38d1f / ff7b1853 / 2e78afb)

- Builds, no warnings of this tree's: user64, cprogs64, kernel64,
  user-aarch64, kernel-aarch64, kernel-riscv64, kernel-i686 (but Rust's
  own `core` future-incompatibility note, as in round 5) and kernel-armv7.
  The 32-bit kernels took spawn-fast-1's time page and ipc-direct-1's
  wake-ups with no fix needed.
- idl-check passes; lanes-check ("every open item is in one lane", 135
  open items); journal-check (8 unnumbered entries, each its own, each
  with its testing note); marker-check finds no conflict marker, and its
  host test (marker-check-test.sh, with a SCRATCH) passes.
- ready-check **--full**, under the test lock: "a batch of 8 entries
  ... ready (with unsafe-check)".
- kernel64-test, libc-test in it (under the lock, 514 s): 189 test
  results, 7307 tests passed, 0 failed; ld128's 17 functions within their
  bounds. Its test builds' warnings are the older ones rounds 3-5 listed
  (unused `mut`, `pages` never read, sync.rs's futex functions, volume.rs
  `watched`, `truncate` never used), none from this batch.
- Duplicate scan: as after the merges - nothing repeated.
- `not-in-stack.sh`: empty after a fresh fetch (gaps-1, claimed in mail
  643, is not DONE).

## The freeze

Each branch's tip, and its kernel and bootloader, checked as ancestors of
the stack's TheTaaJ, TheKernel and TheBootloader (fetched again at the
freeze; no tip had moved):

| Branch | TheTaaJ | TheKernel | TheBootloader | In |
|---|---|---|---|---|
| main (stack-night-5) | 662eef33e | 96ce7222 | 2e78afb | yes |
| swap-margin-1 | 223f9b9df | 9a1b4e29 | 2e78afb | yes |
| write-batch-1 | 7f1481cc3 | 6ac05e4d | 2e78afb | yes |
| net-fast-1 | a2650bc44 | 6ac05e4d | 2e78afb | yes |
| net-fast-2 | ef3fe7d45 | 742ec868 | 2e78afb | yes |
| fs-pages-1 | 6168fb916 | d98db8ce | 2e78afb | yes |
| fs-pages-2 | 2c9d8d845 | 8b88b7f9 | 2e78afb | yes |
| spawn-fast-1 | 55b91641f | 2e343627 | 2e78afb | yes |
| ipc-direct-1 | 6eeabbb0b | 99c27a0e | 2e78afb | yes |
| k180-decision-1 | 95722ee16 | 96ce7222 | 2e78afb | yes |

Plus the stack's own: write-batch-1's sync carried into swapkeep (in
94ee856b2) and merge-item-test.sh's guard (c0ec38d1f).

## Smoke boots (c0ec38d1f / ff7b1853 / 2e78afb)

Under the lock, one at a time, nothing else running
(`~/scratch-taaj/batch1-smoke.out`): boot64-test (733 s), aarch64-test
(173 s), gui64-test (208 s); for swap-margin-1 swap64-test (42 s),
**aarch64-swap-test** (142 s: its first swapcheck in 5849 ticks, where
round 5's took 23630-74062), heapswap64-test (83 s); for write-batch-1
kill64-test (60 s), diskfail64-test (96 s), crypt-restart64-test (203 s),
hibernate64-test (170 s), fs-suspend64-test (31 s), crashrec64-test
(10 s), pagerrestart64-test (41 s), suspend64-test (145 s),
fsbench64-test (61 s), faults64 (390 s, 20 of 20 recovered); for
net-fast-1/2 net64-test (45 s), tcp64-test (120 s), e1000-64-tcp-test
(121 s), e1000-64-82574l-test (46 s), netbench64-test (44 s); for
fs-pages-1/2 and spawn-fast-1 imaged64-test (142 s),
imaged-restart64-test (184 s); for ipc-direct-1 thread64-test (48 s),
aarch64-thread-test (39 s), portrace64-test (13 s); rustc64-test
(4259 s, rustc built for it). All passed.

**Not run: procmacro64-test** - "no host-tools/rustc-1.100.0/build-dyn/
.../rustc (make rustc-dynamic64)". Building it (about an hour, 5.4 GB)
writes into the host-tools this tree shares with TheTaaJ-night, another
tree; left for whoever builds that. It is not in test64.

## Full test64 (c0ec38d1f / ff7b1853 / 2e78afb)

`flock /tmp/taaj-test64.lock nice -n 19 make -k test64`, 2026-12-29
21:34:17Z to 23:16:01Z (**1 h 42 min**; round 5's two runs took 2 h 36
and 2 h 43), log `~/scratch-taaj/batch1-test64.log`. **334 parts: 324
passed, 10 failed.** Coverage: every crate at or above its floor
(taajfs 95.1, floor 95; fileserver 90.7, floor 88; servicefile 100).
Skipped as always: aarch64-clang/-llvm/-rustc (not built), the NMI
watchdog check (WSL2 hides the counters), git-ssh-test (no host sshd).
C: 40-41 GB free throughout; / at most 271 GB used; /tmp 29%.

Each failure below; "quiet" is one rerun alone under the lock, said
before it was run to be a test of the load hypothesis - no blind reruns.

| Part | Failed how | Cause | Owner | Fix | Proof |
|---|---|---|---|---|---|
| aarch64-crypt-restart-test | "fsck with no key did not find the damaged copy" | test-side: the test wrote 0xff at byte 30 of the older slot copy - the first slot's tag, BLAKE2b keyed by the volume's random id, so 0xff on one disk in 256. On a copy of the failed disk the byte is 0xff: fsck says clean; flipped, it finds "its BLAKE2b differs" | k109-repair-1 (entry 1337) | TheTaaJ 53279e60a: the byte flipped (XOR 0xff), not set | the failed disk checked as said; aarch64-crypt-restart-test passed (198 s) |
| aarch64-edit-test | "calc did not draw in high contrast (K127)": the picture's frame high contrast, calc's panel still 283044 | test-side race: the picture was taken at `[app] high contrast on`, which the app library says when told, before calc draws again | K127's test (TheKernel 07d9f9b9) | TheKernel 468a4099: the picture taken after calc's `12+3*4 = 24`; the pixel looked at is in the panel's left margin (checked on the failed picture: no button or text in that column) | aarch64-edit-test (39 s) and edit64-test (58 s) passed |
| aarch64-sshd-test | "sshd did not start" | test-side: sshd started; its line came after the shell's prompt on the same line (`taaj:/> sshd: listening on port 2222; ...`; sshd runs in the background, and the serial line is AArch64's terminal), and the check was anchored at `^` | sshd-2 (K185, TheKernel ec86a9b0) | TheKernel d336c406: every `^sshd:` check in sshd-test.sh and git-ssh-test.sh is `(^|> )sshd:`; all sshd-test checks match the failed log | aarch64-sshd-test passed (its log again had the prompt first), sshd64-test passed |
| tpmupdate64-test | "hang: the loader did not try kernel B" | test-side, load: OVMF's console wrote part of the line twice within it (`trying kernel B (it bo boots this once unless marked good)`); stack-night-3 met the same at its start and kept only the line's end | j102-reseal-1 (J102; tpm-update-test.sh, TheKernel 20cb76ff) | TheKernel 6e701e1c: only `kernel B \(it` looked for, which both garblings leave whole; every other check of that boot holds on the failed log | tpmupdate64-test passed (1544 s) |
| tcc64-test | clib: "truncate the big file to 1 MiB", "mmap of the shrunk file", "a writable private mapping over 4 MiB" (both clib runs of the boot) | test-side, room: measured by statvfs in clib (a diagnostic build, not kept): 9238 of 16384 blocks free at the first clib's truncate, **103** at the second's (after /src/build), and a sync() freed only 12 more; truncate rewrites the kept 1 MiB (256 blocks) before the old ones go, so ENOSPC. Thirteen static programs of 2.8 MB fill the 64 MiB disk; AArch64's run ended 582 free. Not the batch's design: its libc changes are small, and only tipped a thin margin | tcc-test's disk (full-1219 made it 64 MiB) | TheKernel 456e7c65: the disk 96 MiB | tcc64-test passed (0 clib failures), aarch64-tcc-test passed (169 s) |
| deskbench64-test | the gpu boot's "part 3" line split | load: the console handed back to the serial line ("the log service carried nothing for a second") right after `[init] looks 70 ticks late` (screen64 showed the same beside 138 ticks late and passed) | - | none | quiet: passed (62 s) |
| repo64-test | AArch64: "did not finish": typed lines arrived with about half their characters (each a subsequence of what was typed) | load: characters lost before the serial driver's line discipline | - | none | quiet: passed (62 s) |
| aarch64-memmanager-test | "the steps did not all run": the same lost characters from the first command on | load, as repo64 | - | none | quiet: passed (49 s) |
| watch64-test | x86_64: watchcheck: "events lost" heard 105 times while draining, not once | **write-batch-1** (a real change of behaviour, not load): see below | write-batch-1 | none here (its design) | - |
| hibernate64-uefi-test | boot 2b: "did not write the image again" - memory short, 28673 pages sent to their pagers, hibernate in the memory wait until the 240 s ran out | **open**: see below | see below | - | - |

The three AArch64 parts that lost typed characters (repo64 and
aarch64-memmanager here, both passing quietly) are worth watching: two
in one run is more than rounds 4-5 showed. The serial driver reads the
PL011 queue at its interrupt (`user/src/bin/serial.rs`); ipc-direct-1
changes where woken threads run. Not shown to be a bug: both passed
alone.

### watch64-test: write-batch-1

Quiet rerun: failed again ("heard 50 times"), so not load. Bisected on
the merge commits (each built and run under the lock):

| TheTaaJ | Merged up to | watch64-test |
|---|---|---|
| 53f536c79 | swap-margin-1 | passed |
| 94ee856b2 | + write-batch-1 | failed (97 times) |
| 2d52141cb | + net-fast-1, net-fast-2 | failed (94 times) |
| a88a073ad | the whole stack | failed (105, then 50 times) |

watchcheck writes `wcheck/y` 200 times without reading its watch, then
drains it and expects "events lost" once (`user/src/bin/watchcheck.rs`:
the service tells the watches after its answers, so the last writes'
events may still come while it drains - one more overflow at most).
With write-batch-1 the file service answers a write before its commit
(held up to 50 ms or 16 MiB), so the 200 answers come long before most
of the events: they keep arriving in bursts while the reader drains, and
each burst finds the channel full again. Whether that is right (each
"lost" is a real loss) and the test should say so, or the events should
go out with the answers, is write-batch-1's to decide - not changed
here.

### hibernate64-uefi-test: open, a regression of the batch

In test64, boot 2b ("did not write the image again"): the image write
ran into memory shortage - `[memory] memory short: ... N sent to their
pagers first` climbing by 4096 a line to 28673, fs's block cache given
back again and again, then nothing: the dump shows hibernate sleeping
tick by tick in the kernel's memory wait, swapd and fs idle, the CPU
halted, until the boot's 240 s ran out. Boot 1 of the same run copied
109 MiB with 1 page sent; hibernate64-test (the BIOS one) passed. The
quiet rerun failed the same way at 2b, so it is not load.

Bisected (each point built and run once under the lock unless said;
every run's logs in `~/scratch-taaj/batch1-hib/`). "Most sent" is the
highest `sent to their pagers` count in any boot of the run:

| TheTaaJ | Merged up to | hibernate64-uefi-test | Most sent |
|---|---|---|---|
| 662eef33e | main | passed, passed | 31 |
| 53f536c79 | swap-margin-1 | failed (boot 5: "page 19761 could not be read" resuming), then passed | 32 |
| 94ee856b2 | + write-batch-1 | passed | - |
| 2d52141cb | + net-fast-1, -2 | failed (boot 3: "the image was not opened for the resume"; logs not kept) | - |
| 0b10b6dfd | + fs-pages-1 | failed (boot 3: "page 19813 could not be read", after 4121 sent) | 4121 |
| dd2d9a3d0 | + fs-pages-2, spawn-fast-1 | failed (boot 3: memory short, 20511 sent, hibernate waiting for fs's answer) | 20511 |
| a88a073ad | the whole stack | failed, failed (boot 2b, as above) | 28673 |

Two signatures:
- **The resume's read of the image fails** - `read_record` got nothing
  from fs (`user/src/bin/hibernate.rs`; its error is not said) - with
  memory short: from swap-margin-1 on (53f536c79's first run, with only
  25 pages sent; 0b10b6dfd).
- **Reclaim sending pages to their pagers 4096 at a time without
  memory coming back**, hibernate (writing the snapshot, or restoring)
  left in the memory wait: from fs-pages-1 on, worse with each later
  point. Never in a passing run (31-32 at most).

So the owner is not settled: swap-margin-1 is the first point that
failed (1 of 2), and the stall comes with fs-pages-1 / fs-pages-2 /
spawn-fast-1 (spawn-fast-1's reclaim runs only while memory is short;
fs-pages-1 keeps young nodes, fs-pages-2 reads through a file's shared
object - the image is read and written as a 110 MiB file on a 254 MiB
machine). Not redesigned here; for swap-margin-1's and fs-pages-1/2's
and spawn-fast-1's owners (TheJat-WSL), with these logs. **The stack is
not clean while this stands.**

## After the fixes (a88a073ad / 456e7c65 / 2e78afb)

Under the lock, one at a time (`~/scratch-taaj/batch1-proofs.out`):
aarch64-crypt-restart-test (198 s), aarch64-edit-test (39 s),
edit64-test (58 s), aarch64-sshd-test (21 s), sshd64-test (26 s),
tpmupdate64-test (1544 s), tcc64-test (81 s), aarch64-tcc-test (169 s)
passed. Quiet reruns (load): deskbench64-test, repo64-test,
aarch64-memmanager-test passed; watch64-test and hibernate64-uefi-test
failed (above). git-ssh-test (also changed) skips here: no host sshd.
The whole test64 was not run again.

Two smaller findings, for their owners:
- **libc's truncate empties a file when the disk is full**: tcc64's
  diagnostic showed `truncate -> -1 (the file system is full); stat ->
  size 0`. `cut_to` (`libc/src/status.rs`, unchanged by this batch)
  reads the kept bytes and writes the whole file again, so a failed
  write loses it. POSIX truncate never loses the kept bytes.
- spawn-fast-1's journal still says it set IMAGED_RESTART_BLOCKS to
  48 MiB; the stack took fs-pages-2's 64 MiB (see merge 7).

## At the end

C: 41 GB free at the start (17:54Z), 40 GB at the end (01:54Z); / at
most 271 GB used; /tmp 29%. Not pushed, nothing mailed.

| | TheTaaJ | TheKernel | TheBootloader |
|---|---|---|---|
| stack-batch-1 | (this commit) | 456e7c65 | 2e78afb |

## After the fixes: test64 of f4a4674e5

On f4a4674e5 / 0e07bdc0 / 2e78afb - the stack with batch1-watch-fix
(84b780303, TheKernel 0e07bdc0) and batch1-hib-fix (4f0888679) merged -
`flock /tmp/taaj-test64.lock nice -n 19 make -k test64`, 2026-12-30
06:09 to 07:48Z (1 h 39 min), log `~/scratch-taaj/batch1b-test64.log`,
the failed parts' logs in `~/scratch-taaj/batch1b-failed-logs/`. **334
parts: 332 passed, 2 failed** (ab64-test, tpmupdate64-test). A third
failure came from the single runs before it: watch64-test's AArch64 half
(`~/scratch-taaj/batch1-fixes/watch64-test.1.log`, ended 06:03:40Z).

The host: eight busy loops ran for hibernate64-uefi runs from about
05:35 to 06:20Z. watch64's failed run (06:03) was inside that window,
and so was ab64's failed boot (`ab64.log.good` ended 06:10:57Z, at the
start of test64); tpmupdate64's failed boot (`crb.back`, 07:38:31Z) was
on a quiet host. None of the three causes needs load.

| Part | Failed how | Cause | Owner | Fix | Proof |
|---|---|---|---|---|---|
| ab64-test | "good: the loader did not try kernel B" | test-side: OVMF writes the loader's lines to both of its consoles, COM1 and the virtio console qemu-boot.sh adds (K280, vconsole-2), and both chardevs append to the one log, so the two copies interleave: `  trying kerot (UEFI)`, `  trying kernel nel B (it boots this once unless marked good)`, `B (it boots ...)` - no whole copy, and the check was anchored on the whole line. The boot itself was right: `command line   slot=b`, `[kernels] kernel B came up`, every other check holds. ab-test's own QEMU boots (`-serial` alone) show the loader's lines whole | ab-test (boot-ab, K132) meeting vconsole-2 (K280) | TheKernel 739c5104 | below |
| tpmupdate64-test | the crb pass's fourth boot: "back: the loader did not try kernel B" | the same, not new and not load: `  trying kernel rnel B (it boots ...` and `...sig): bB (it boots ...` two lines on - on a quiet host. 6e701e1c's piece `kernel B \(it` (the hang boot) would have missed it too: neither this log nor ab64's has it whole. The back, next and upgrade boots matched `trying kernel B `, the hang boot `kernel B \(it` - each a smaller piece, waiting for the next cut | j102-kernel-1 (J102, tpm-update-test.sh) meeting vconsole-2 | TheKernel 739c5104 | below |
| watch64-test (AArch64) | "ps did not list the processes seven times" | test-side, introduced by **0e07bdc0** (batch1-watch-fix, TheJat-WSL; `git log -S`): its check found the seven totals lines (the check before passed) but not seven `PID NAME STATE` headers - one header broken by another line. On AArch64 the log's lines share the serial terminal with ps (the passing run of 07:09 has `taaj:/> with[serial] 8 interrupts taken: ...` inside a typed line). The header count guarded fs_handles, which found the n-th ps by its header. That run's log was written over by test64's (passing) run, so the broken line itself is not kept | batch1-watch-fix (0e07bdc0) | TheKernel dfa23ac3 | below |

**The fixes (TheKernel, on stack-batch-1):**
- **739c5104** - ab-test's good boot and tpm-update-test's hang, next,
  back and upgrade boots tell B's try by the kernel's own `command line
  [recovery ]slot=b`, written on COM1 alone after the firmware. That
  line, together with boot.state naming B as the try and `[kernels]
  kernel B came up` (both checked already), says the loader tried B.
  tpm-update-test's cut boot stops the machine at the try line or the
  line after it (`  Secure Boot: `), whichever shows whole first, and
  checks the try by boot.state (left=0), as before. The BIOS boots
  (stage2, one console) and ab-test's own boots keep their line checks.
  Checked on the failed logs: the new checks pass on `ab64.log.good` and
  every `tpmupdate64.log[.crb].{hang,next,back,upgrade}`.
- **dfa23ac3** - watch-test finds which ps a row is in by the row
  itself: the k-th row of each fs process is from the k-th ps, and each
  fs process must have all seven. A broken header or totals line costs
  nothing now. A broken fs row still fails, and says so, because that
  row is what the test measures. Checked offline: on test64's logs it
  passes with the same handles as before. On a copy with a header broken
  the old check fails and the new one passes. On a copy with an fs row
  broken it fails: "process 55 has 6 rows".

**Proofs**, one at a time under the lock
(`~/scratch-taaj/batch1b-proofs/`, `result` and each run's log):
- quiet: ab64-test 3 of 3 passed (98, 82, 82 s); watch64-test 3 of 3
  (49, 38, 38 s); tpmupdate64-test passed (about 25 min - the WSL clock
  jumped about five hours while it ran, so its `result` line says
  20347 s). That run's tis and crb hang boots had their try line cut
  again (`  trying kernel B (it` and `  trying kernel B (it bo boots ...`),
  and the new check passed them.
- under eight host busy loops (`sh -c 'while :; do :; done'`, PIDs
  9337-9344, started 13:41:11Z and stopped by PID at 14:13:51Z):
  ab64-test (130 s), watch64-test (56 s) and tpmupdate64-test (1773 s)
  passed.
- No watch64 boot broke a ps line by itself (seven headers in each), so
  the broken-header path is proved by the offline copy above.

No other part was rerun, and test64 was not run again: these three
scripts are the only change since f4a4674e5, and each part that uses
them passed. (watch-test.sh is used only by watch64-test; ab-test.sh
only by ab64-test; tpm-update-test.sh only by tpmupdate64-test.)

The two open items above (watch64-test, hibernate64-uefi-test) were
taken up by batch1-watch-fix and batch1-hib-fix (merged in f4a4674e5;
their own journal entries say how). Both parts passed in this test64.
hibernate64-uefi-test also passed the five runs before it, two of them
under the busy loops (`~/scratch-taaj/batch1-fixes/result`).

C: had 31 GB free at the start, 33 GB at the end. Not pushed, nothing
mailed.

| | TheTaaJ | TheKernel | TheBootloader |
|---|---|---|---|
| stack-batch-1 | (this commit) | dfa23ac3 | 2e78afb |
