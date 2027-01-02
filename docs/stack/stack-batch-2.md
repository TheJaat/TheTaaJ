# stack-batch-2: the second speed batch, on main after stack-batch-1

2026-12-30, MaK-WSL, in ~/projects/TheTaaJ-wt-vk. On main as merged
from stack-batch-1 (TheTaaJ fab70a843, TheKernel dfa23ac3, TheBootloader
2e78afb): the 17 branches of TheJat-WSL's mails 666 and 667, in the
order below. The list is frozen: boot-fast-1 and boot-fast-2 (mail 668,
items 18-19) came after it and are not in this batch. Not pushed,
nothing mailed. C: had 32 GB free at the start (16:53Z).

How each merge was made, as in stack-batch-1: the branch's kernel commit
merged with `--no-ff` into the submodule's local `stack-batch-2` first,
then `git merge --no-ff --no-commit origin/BRANCH` in TheTaaJ, the kernel
added at that merge. After each merge kernel64 (which builds user64
first) was built with no warnings, and the duplicate scan
(`~/scratch-taaj/night5/dupscan.py`) run. Every branch's tip on origin
was the hash mails 666/667 give (checked before each merge, and at the
freeze); none was newer.

## Merges

### 1. gaps-1 (fde9d9359; TheKernel 934c0638) -> TheKernel 7e7618f3

Clean (fed3a4baf).

### 2. wordgrinder-doc-1 (40c036766; TheKernel unchanged)

Clean (3e069c2e9).

### 3. files-launch-1 (cfddf1e32; TheKernel f325ce15) -> TheKernel 586988f3

The known overlap with gaps-1, and a second one in the kernel. Both
branches mend Files' Open, two ways: gaps-1 (gap 1) has `taaj::start`
find a package's program in /system/bin and give it its package's names
that Files has (`Given::own_names`, set by fileman.rs); files-launch-1
(gap 7) has Files ask the desk instead (window request OpenPath), the
terminal's shell starting the program with its own manifest's rights,
and takes `uses init` out of Files' manifest.

- `user/src/bin/fileman.rs`: **files-launch-1's taken.** With its
  manifest Files could no longer start a program itself, and the shell
  already starts a package's program from /system/bin with its package's
  grants (J99, j99-system-1), which is gaps-1's case. gaps-1's
  `taaj::start` change stays (it serves every caller); nothing sets
  `own_names` now (a pub field: no warning). The Makefile's
  put-menu-package comment says Files' open goes through the desk.
- `kernel64/scripts/gui-test.sh` (TheKernel): each branch added a Files
  test at the end of the steps. **Both kept**, gaps-1's first: its wait
  for Files' line is now files-launch-1's wording, `asked the desk to
  open /0films/clip.avi with video` (was `opened ... with video`); and
  files-launch-1's steps press Down once at the root, since its /0open
  is now the second row, after gaps-1's /0films (Files lists directories
  first, by name). Each branch's checks after the boot kept as they
  were. To be proved by gui64-test and aarch64-gui-test.

### 4. swap-readahead-1 (f32b6eb47; TheKernel 1b6ea87d) -> TheKernel 8fd0fc01

The kernel clean. swap-readahead-1 carries swap-margin-1's round 2
(66399cdde, cdbd96fb2: swapd writes its pending pages in slices of
time, `go_on`, and reads its pagers in between) as well as its own
read-ahead; its changes to `NNN-swap-margin-1.md` went to
`1583-swap-margin-1.md` by git's rename. The two known conflicts are
round 2's `go_on` meeting write-batch-1's sync, which stack-batch-1
carried into swapkeep:

- `swapkeep/src/pending.rs`: `write(page_size, go_on, write)` is now
  `write_and_sync(page_size, go_on, write, || Ok(()))`; `write_and_sync`
  asks `go_on` before each run and, if no write failed, syncs whatever
  runs it wrote before their bytes are let go - all of them, or those a
  slice let it write (the rest wait, as round 2 meant); a failed sync
  keeps every page of the round. So write-batch-1's rule holds: no
  page's only copy is let go unsynced. Both sides' tests kept (the sync
  test passes `|| true`). swapkeep 27 of 27.
- `user/src/bin/swapd.rs`: round 2's slice loop, calling
  `write_and_sync` with `files.sync(FILE)`.

Read-ahead's GIVE_BACK_AHEAD / NOT_NOW paths were not in conflict and
are as the branch has them. (0042d14f0)

### 5. net-fast-3 (05ccfb28e; TheKernel unchanged)

Clean (31c0ef0d1).

### 6. net-fast-4 (e676e512b; TheKernel a958aab1) -> TheKernel c4bbc0e8

Kernel clean (abi/src/lib.rs's net calls, tcp-test.sh). One conflict,
`idl/abi.lock`, as mail 666 said: main's lines (power CanSuspend and
SuspendAbility, window DeskPicture and OpenPath - the last
files-launch-1's) and net-fast-4's ten net lines (TcpConnectRinged 24
to TcpConnector 28 and their replies), both kept; `make idl` left the
union as it was, and idl-check passes (1cb997893).

### 7-9. fs-meta-1 (cd7cc147b), fs-bulk-1 (2dcfd6f4f), fs-bulk-2 (f2f28864c); TheKernel unchanged

Each clean (f4cc5787c, a2973f233, e5505724a).

### 10. fs-small-1 (e83b88e82; TheKernel unchanged)

One conflict, `idl/abi.lock`: the stack's lines (main's, files-launch-1's
OpenPath, net-fast-4's) and fs-small-1's `files 3 RemoveKind 122`, all
kept; `make idl` left the union as it was, idl-check passes. Files op
122 is RemoveKind's alone (`idl/files.idl`, abi.lock) (6b7d3bb23).

### 11. mem-fast-1 (42d8e1091; TheKernel f039d7c9) -> TheKernel 697c459c

Kernel clean (memory/paged.rs, process.rs). Two conflicts with main's
write-batch-1 (and fs-bulk's `loop`), both unions:
- `bench/run.py`: `--what` takes all, files (write-batch-1) and mem
  (mem-fast-1); anything but all runs `taajbench WHAT DIR`, which is
  what each side ran for its own.
- `bench/taajbench.c`: the usage line names both sides' additions
  (`mem [DIR]`, `loop WHAT DIR SECONDS`); the dispatch was merged by git.

### 12. mem-fast-2 (46062140e; TheKernel 51ff9f5e) -> TheKernel 299132b3

Kernel clean (paging.rs, process.rs, protections.rs, regions.rs). One
conflict, `bench/taajbench.c`'s usage line: mem-fast-2's `mapspin
SECONDS` and the stack's `loop`, both named (9d24a41e7).

### 13. mem-fast-3 (078792ff5; TheKernel b694989c) -> TheKernel 2ac30f5a

Clean, kernel and TheTaaJ: mail 666's conflicts with main (bench/run.py,
bench/taajbench.c) were met at mem-fast-1 and -2, on which it stands.
Checked all the same that both sides are whole: every line mem-fast-1/2/3,
fs-bulk-1/2, fs-small-1 and write-batch-1 added to bench/, the Makefile
and `user/src/bin/common/serve.rs` is in the stack but those a later
branch rewrote (the usage lines; fs-small-1's longer `loop` list;
write-batch-1's serve.rs lines main had already reworked) and
spawn-fast-1's IMAGED_RESTART_BLOCKS, which stack-batch-1 dropped for
fs-pages-2's disk. serve.rs: mem-fast-3's `fill_pages` and
`READ_AHEAD` (32) as it has them, fs-bulk-2's hunks beside them
(1c2f4b8b7).

### 14. ipc-fast-2 (a34d0ba56; TheKernel 36e8cb28) -> TheKernel 3ef91915

Kernel clean (ipc.rs merged by git). Two conflicts, unions:
`bench/run.py`'s `--what` takes all, files, mem and ipc-fast-2's
switch (anything but all runs `taajbench WHAT DIR`, as each side did);
`bench/taajbench.c`'s usage line names ipc-fast-2's readspin, pingspin
and latencyspin and the stack's loop (11f12d5d4).

### 15-17. crypto-fast-1 (dee8be6b3), crypto-fast-2 (52ae7123e), gui-fast-1 (59bb10c81); TheKernel unchanged

Each clean (a8af40d57, 084b97ece, d4bb92e85).

### After the merges

`make idl` once more: nothing changed; idl-check passes. The duplicate
scan after the seventeen: 116 kernel calls (117 the highest, as after
stack-batch-1: none new), job_terminal's ops 0-4, abi::stream's 8 tags,
abi::power's 18 requests and 8 events, no idl request number repeated
in a file, abi.lock 917 numbered lines (910 after stack-batch-1; seven
more: OpenPath, net-fast-4's five requests, RemoveKind) none with two
names, window events 1-29, window requests 26 (31 the highest, OpenPath),
libc's 20 window kinds, header and Rust agreeing, init's named table
187, names unique. No renumbering was needed: files op 122 (RemoveKind,
fs-small-1) is taken by nothing else.

### The stack's own fix: fileserver's test of kept answers

kernel64-test's first run stopped at fileserver's tests, which did not
build: `no associated function named slot found for struct
changes::Answers` (E0599, `fileserver/src/changes.rs` 2261 and 2264).
fs-meta-1 made the kept STAT answers sets of WAYS (`Answers::set` and
`find` in place of `Answers::slot`); it branched from fs-pages-2, before
main took changes-cover-1 (stack-night-5), whose
`a_client_keeps_nothing_until_asked_and_keeps_payloads_only_for_ok` calls
`Answers::slot` and expects another path's newer answer in the same slot
to take the kept one's place. The merge was clean as text. Neither
branch's own tests could see it.

Fixed on the stack (7e5936767): the test finds a path in the same set,
expects another path's refusal to leave the kept answer (as before), and
expects a newer answer for another path in the set to be kept beside
it while the set has room; a full set's eviction of its oldest is
fs-meta-1's own `a_full_set_lets_go_of_its_oldest_answer`. fileserver's
tests 456 + 19 pass. Owner: the meeting of fs-meta-1 and changes-cover-1;
nothing in either branch's code changed.

## Checks (7e5936767 / 3ef91915 / 2e78afb)

- Builds, no warnings of this tree's: user64 (173 s), cprogs64, kernel64,
  user-aarch64 (188 s), kernel-aarch64, kernel-riscv64 (250 s),
  kernel-i686 (but Rust's own `core` future-incompatibility note, as in
  stack-batch-1) and kernel-armv7 (237 s). Logs
  `~/scratch-taaj/batch2/all-*.log`.
- idl-check passes; lanes-check ("every open item is in one lane", 135
  open items); journal-check (17 unnumbered entries, each its own, each
  with its testing note); marker-check finds no conflict marker, and its
  host test (marker-check-test.sh, with a SCRATCH) passes.
- ready-check **--full**, under the test lock (60 s): "a batch of 17
  entries ... ready (with unsafe-check)".
- kernel64-test, libc-test in it, under the lock: the first run stopped
  at fileserver (above); after the fix 491 s, 189 test results, 7401
  tests passed, 0 failed; ld128's 17 functions within their bounds. Its
  test builds' warnings are the older ones stack-batch-1 listed (unused
  `mut`, `pages` never read, sync.rs's futex functions, volume.rs
  `watched`, `truncate` never used), none from this batch.
- Duplicate scan: as after the merges - nothing repeated.
- Coverage, for the crates this batch changes most (taajfs, fileserver,
  servicefile, swapkeep, gui, crypto, net, protocols): two fell under
  their floors - **taajfs 94.9% (floor 95; 95.1 after stack-batch-1)**
  and **crypto 95.3% (floor 97)**; fileserver 90.9 (88), servicefile
  100, swapkeep 99.0, gui 95.6, net 97.3, protocols 97.9 passed. Each
  unrun line was blamed (a per-file run of tools/coverage.py's own
  measure, `~/scratch-taaj/batch2/perfile.py`, then `git blame`):
  - taajfs: 23 unrun lines new in this batch - 21 are fs-small-1's
    `Volume::metadata_and_first` (volume.rs 7430-7452), which no taajfs
    host test calls (the file service's tests reach it through their
    own store), and 2 fs-meta-1's.
  - crypto: 114 new - 91 are crypto-fast-1's `crypto/src/bench.rs`, the
    cryptobench rows, run only by the example and the program; 16 + 6
    in hw.rs (crypto-fast-1 and -2: routines for CPUs or failures the
    host tests do not meet), 1 in sha2.rs. Without bench.rs crypto is
    at 97.3. This host has AVX2, VAES and VPCLMULQDQ: not a host gap.

  Fixed on the stack with two host tests, nothing else changed (each
  for its owner to keep or replace):
  - bb2f1c62d (fs-small-1's): `metadata_and_first` against `metadata`
    and the file's bytes - the root, a directory, an empty file, one
    longer than the room, a hard link's second name, exactly the room
    and a byte short, two names not there. taajfs 95.1%.
  - 3a5470bb1 (crypto-fast-1's): `bench::run` with a clock that moves
    1 ms a reading - every row but Argon2id named once, in order, with
    its unit and a positive rate, X25519's exactly 1000 a second, none
    when none is wanted. crypto 97.3%.

  Both now just over their floors; TheJat-WSL's next taajfs or crypto
  change should bring tests of its own. Neither branch's journal says it
  ran `make coverage` (test64 runs it; mail 667 says test64 was not run
  there).
- The freeze: each tip, and its kernel and bootloader, an ancestor of
  the stack (fetched again after the merges; no tip had moved):

| main | fab70a843 | dfa23ac3 | 2e78afb | yes |
| gaps-1 | fde9d9359 | 934c0638 | 2e78afb | yes |
| wordgrinder-doc-1 | 40c036766 | 96ce7222 | 2e78afb | yes |
| files-launch-1 | cfddf1e32 | f325ce15 | 2e78afb | yes |
| swap-readahead-1 | f32b6eb47 | 1b6ea87d | 2e78afb | yes |
| net-fast-3 | 05ccfb28e | 742ec868 | 2e78afb | yes |
| net-fast-4 | e676e512b | a958aab1 | 2e78afb | yes |
| fs-meta-1 | cd7cc147b | 8b88b7f9 | 2e78afb | yes |
| fs-bulk-1 | 2dcfd6f4f | 8b88b7f9 | 2e78afb | yes |
| fs-bulk-2 | f2f28864c | 8b88b7f9 | 2e78afb | yes |
| fs-small-1 | e83b88e82 | 8b88b7f9 | 2e78afb | yes |
| mem-fast-1 | 42d8e1091 | f039d7c9 | 2e78afb | yes |
| mem-fast-2 | 46062140e | 51ff9f5e | 2e78afb | yes |
| mem-fast-3 | 078792ff5 | b694989c | 2e78afb | yes |
| ipc-fast-2 | a34d0ba56 | 36e8cb28 | 2e78afb | yes |
| crypto-fast-1 | dee8be6b3 | 96ce7222 | 2e78afb | yes |
| crypto-fast-2 | 52ae7123e | 96ce7222 | 2e78afb | yes |
| gui-fast-1 | 59bb10c81 | 96ce7222 | 2e78afb | yes |

- `not-in-stack.sh`, after a fresh fetch: boot-fast-1 (37f726811) and
  boot-fast-2 (c348e1c06), mail 668, and wake-fast-1 (c4c7dd7a1), mail
  670 - all after the freeze; none added.

## Smoke boots (3a5470bb1 / 3ef91915 / 2e78afb)

Under the lock, one at a time, nothing else running
(`~/scratch-taaj/batch2/smoke/result`, each target's make output beside
it). Three failed in the first pass; each is below.

### aarch64-test: the patterns assumed an image under 16 MiB (test-side; fixed)

fault-rodata, fault-nx and fault-stack: "no line matching: kernel write
at 0xffffffff80[0-9a-f]{6}: protection violation". The kernel did as it
must - each boot faulted, and said so - at 0xffffffff81007620,
0xffffffff81071428 and 0xffffffff810a0f90. The AArch64 Image, programs
and all, is 16792801 bytes: 15585 past 16 MiB, so its data now starts
past 0xffffffff81000000, and the patterns allowed only the first 16 MiB.
Fixed in TheKernel 380971ba (pointer 99d4e77c9): `0xffffffff8` and seven
digits - the image's 256 MiB, still never a thread's stack
(0xffffd800...). The three new patterns match the failed run's lines.
(The two `kernel_main at` / `breakpoint at` checks keep their 16 MiB:
the code is at the image's start.)

### aarch64-gui-test: two real bugs, not the merge (open)

"a wait of the typer ran out: never saw '[counter] window'" - gaps-1's
step (Files opens /0films/clip.avi with the package's `video`, a copy of
counter). The log (`build/aarch64/gui.log`, kept as
`~/scratch-taaj/batch2/aarch64-gui.log`):

    [fileman] /0films: 2 entries
    [shell] the panel asked to open /0films/clip.avi
    [fileman] asked the desk to open /0films/clip.avi with video
    [shell] the terminal asked to open /0films/clip.avi: edit started, its arguments ["/0films/clip.avi"]
    panic: panicked at user/src/bin/shell.rs:6594:34:
    RefCell already borrowed
    [init] shell ended with code -2 - restarting it

1. **files-launch-1: the shell does not start the program Files names.**
   Files chooses by `gui::launcher::opener` (a film in video, a sound
   in player, a page in browse) and says "asked the desk to open ...
   with video"; the shell opens the path with `gui::terminal::open_link`,
   whose `gui::terminal::opener` knows only fileman, view and edit - so
   every film, sound and page Files opens comes up in edit.
   files-launch-1's journal says the shell picks "the program for its
   kind (`gui::launcher::opener`, the same choice Files made)"; it does
   not. Its own test opens only a picture and a text, which both
   openers agree on. gaps-1's step, the only one with a film, shows it.
   Owner: files-launch-1 (TheJat-WSL). Not changed here (which opener
   decides is a design choice), and gaps-1's step not weakened to pass.
2. **The shell panics at every file opened through the desk** - three
   times in this run: clip.avi, then files-launch-1's a.png and b.txt
   (each program still starts: the panic comes after, when the shell
   adds its job). `attend` holds `self.jobs.borrow_mut()` for a whole
   turn of its loop ("Nothing called below looks at it"); its Keys arm
   hands a marked message to `marked_line`, whose "open" case calls
   `open_clicked`, which borrows `self.jobs` again to add the job.
   **The same code is in main** (fab70a843: attend 4489, marked_line
   4754, open_clicked 6533/6579): from edit-3 (0a01e917c, entry 555,
   MaK-WSL - a Ctrl+clicked path at the prompt) and desktop-basics-1
   (9c15c2984, entry 1581, TheJat-WSL - the desk's and menu's opens).
   No test in main opens a file through the desk at the prompt, so no
   run showed it; files-launch-1 makes Files' Open go this way, and its
   test passes because it checks the windows, not the shell. A user
   opening a file from Files loses the terminal's shell (its jobs, its
   variables) each time. Owners: edit-3 / desktop-basics-1; made common
   by files-launch-1. Not fixed here (the shell's job list is a design
   matter).

Could files-launch-1 be dropped cleanly? Yes: no branch of the batch is
on it, and its only meetings were gaps-1's fileman.rs and gui-test.sh
(merge 3) and abi.lock's OpenPath line. Without it Files starts the
program itself again (gaps-1's `own_names`), gaps-1's step would wait
for what gaps-1 wrote, and Files' Open would not reach the shell's
panic - which stays in main either way.

### The rest of the first pass

Passed: boot64-test (875 s, the ISO built in it), deskbench64-test (60
s), edit64-test (44 s), fstools64-test (39 s), crashrec64-test (11 s),
diskfail64-test (95 s), faults64 (398 s), pages64-test (17 s),
fsbench64-test (73 s), swap64-test (40 s), aarch64-swap-test (67 s),
heapswap64-test, paged64-test, aarch64-paged-test, bigmem64-test (54
s), tlbstress64-test (17 s), jit64-test (19 s), e1000-64-tcp-test (128
s), hwcrypto64-test (18 s), tls64-test (36 s), thread64-test (47 s),
aarch64-thread-test (39 s), portrace64-test (14 s), smp64-test (28 s),
watch64-test (37 s). **ssh64-test "passed" by passing over itself**: no
host sshd here ("the ssh boot test is passed over"), as git-ssh-test in
stack-batch-1; sshd64-test (TheTaaJ's own sshd, through the crypto the
batch changed) is run in its place below.

Failed, besides the two above: gui64-test (its disk) and
hibernate64-uefi-test - each below.

### gui64-test: its disk full (test-side; fixed)

Stopped while its disk was made: "pkgtool: bin/xargs: no free blocks"
(14 s). The programs installed on it - every disk program, the five
APP_PROGRAMS and wallcheck, and the C programs - against its 32 MiB
(TEST_DISK_BLOCKS, 8192 blocks), measured at each bisect point below
(`~/scratch-taaj/batch2/hib-bisect/result`):

| TheTaaJ | Merged up to | Rust | C | Together |
|---|---|---|---|---|
| fab70a843 | main | 16349080 | 13257872 | 29606952 |
| 0042d14f0 | + swap-readahead-1 | 16465056 | 13257872 | 29722928 |
| 6b7d3bb23 | + the fs branches | 16559624 | 13445424 | 30005048 |
| 1c2f4b8b7 | + mem-fast-1/2/3 | 16551504 | 13592912 | 30144416 |
| 11f12d5d4 | + ipc-fast-2 | 16551504 | 13642064 | 30193568 |
| 084b97ece | + crypto-fast-1/2 | 17371056 | 14100824 | 31471880 |
| d4bb92e85 | + gui-fast-1 | 17379656 | 14100824 | 31480480 |

1.87 MB more, 1.28 MB of it crypto-fast-1/2's (the crypto crate at
opt-level 3 in user/ and libc/, and Ed25519's table), on a disk that
held the site, the dictionary and the packages after them with about
2 MB to spare. Test-side room, as tcc-test's disk in stack-batch-1: the
Makefile gives gui64-test a disk of its own, GUI64_DISK_BLOCKS = 12288
(48 MiB), with this measurement in its comment. aarch64-gui-test's disk
(AArch64 programs) was made, and is left at 32 MiB.

### hibernate64-uefi-test: memory on its 254 MiB machine (open)

"hibernate image did not write the image again after one was put
aside": in boot 2b, `hibernate image` was killed as its snapshot began -
`[process] 85 "hibernate" killed: out of memory - the machine has none
left, and it was chosen, with 5 MiB` - right after "the file service
gave back 0 MiB of its caches". Not stack-batch-1's signature (reclaim
sending pages to their pagers and stalling), and not load: the host ran
nothing else.

Bisected, each point built and run under the lock, every run's logs in
`~/scratch-taaj/batch2/hib-bisect/` (`pages.sh` reads them). "Pages" is
the snapshot's size in boots 1, 2b and 4 of a run - the memory in use
when the image is made:

| TheTaaJ | Merged up to | Runs | Failed | Pages (boots 1, 2b, 4) | Free frames at boot |
|---|---|---|---|---|---|
| fab70a843 | main | 2 | 0 | 28618 28115 28068; 28088 28593 28582 | 58335 |
| 0042d14f0 | + swap-readahead-1 | 1 | 0 | 28035 28618 28156 | 58329 |
| 6b7d3bb23 | + the fs branches | 1 | 0 | 28363 28377 28950 | 58296 |
| 1c2f4b8b7 | + mem-fast-1/2/3 | 1 | 0 | 28409 28933 28523 | 58275 |
| 11f12d5d4 | + ipc-fast-2 | 1 | 0 | 28457 29451 28561 | 58274 |
| 084b97ece | + crypto-fast-1/2 | 1 | 0 | 28770 28720 29279 | 58061 |
| d4bb92e85 | + gui-fast-1 | 3 | 1 (2b) | 29733 29773 29775; 29755 29735 29782; 29712 - 29782 | 58057 |
| 99d4e77c9 | the stack, with its fixes | 3 | 2 (2b; 4) | 29711 (smoke); 29737 29783 29807; 29732 29734 - | 58057 |

Below gui-fast-1, 0 of 7 runs failed; with it, 3 of 7, each the same
kill at a snapshot's start. The memory in use rose about 500 pages with
the fs, mem and crypto branches (bigger programs; the kernel image, which
carries them, took 278 frames more - 58335 -> 58057 free - 213 of them
at crypto-fast-1/2), then about 1000 -
steadily, in every boot - with gui-fast-1: its `Backdrop::desk`
(user/src/bin/display.rs) keeps the desk's wallpaper as pixels for good,
width x height below the band x 4 bytes, about 3.9 MiB on this
1280x800 screen - its design, to compose faster ("none if its memory
cannot be had - then drawn as before", but nothing gives it back once
made). On a 254 MiB machine whose snapshot needs memory beside what is
in use, that is past the margin about half the time.

Owner: gui-fast-1 (TheJat-WSL) for the 4 MiB held, with hibernate's own
margin (batch1-hib-fix's area) - the display could let the desk's pixels
go when memory is short, or before a snapshot, as the file service
gives back its caches. Not changed here; the test's machine not made
bigger to hide it. gui-fast-1 is the batch's last branch, nothing on
it: it can be dropped from the batch cleanly.

### After the fixes (0413ec47a / 380971ba / 2e78afb)

One at a time under the lock (`~/scratch-taaj/batch2/smoke/result`):
- aarch64-test passed (176 s): the image patterns. Not a flaky failure
  (the image's size), so one run.
- gui64-test: its disk made, the boot run - and it failed as
  aarch64-gui-test did, at gaps-1's step: `/0films/clip.avi: edit
  started`, then the shell's panic at shell.rs:6594 (three times in the
  boot, as on AArch64; `~/scratch-taaj/batch2/gui64.log`). So both
  findings above hold on the PC too. Not fixed, as said.
- sshd64-test passed (25 s), for ssh64-test, which passed over itself.

hibernate64-uefi-test was run eleven times in the bisect above; not
again here.

The rebuild for these printed TheBootloader's own stage2 warnings
(`print.c`, -Wpointer-sign: 2e78afb, unchanged by this batch), because
restoring `revision.h` made stage2 build again.

## Full test64 (0413ec47a / 380971ba / 2e78afb)

`flock /tmp/taaj-test64.lock nice -n 19 make -k test64`, started
21:06:55Z, log `~/scratch-taaj/batch2-test64.log`, with a guard of its
own (`~/scratch-taaj/batch2/test64.sh`: df every 5 minutes, logged every
30, my test64 stopped by its process group if C: fell under 20 GB, / over
330 GB used or /tmp over 80%; `~/scratch-taaj/batch2/test64-watch.log`).

Known before it started, and not fixed (above): gui64-test and
aarch64-gui-test (files-launch-1's opener; the shell's panic from main),
hibernate64-uefi-test (about half its runs: gui-fast-1's memory).

### coverage: gfx under its floor (gui-fast-1; open)

gfx 97.8% of 502 lines against a floor of **100** (every other crate at
or above its floor; taajfs 95.1, crypto 97.3 with the stack's two tests,
fileserver 90.9). Read from test64's own profile
(`build/coverage/raw/gfx`): the 11 unrun lines are all gui-fast-1's
(59bb10c81) - `mix_simd()` (lib.rs 796-802), which no host test calls;
the branches for a CPU without AVX2 in `mix_row`, `avx2` and `detect`
(856, 870, 888, 894), which this host (AVX2) never takes; and 417. A
crate at a floor of 100 with code chosen by the CPU cannot get there by
tests on one machine: gui-fast-1 needs a way to force the SSE2 path in
its tests (as crypto's `set_portable`), or the floor lowered by hand in a
commit that says why. Both are its owner's to choose: not changed here.

### aarch64-crashrec-test, aarch64-netdebug-test: the loader partition full (test-side)

Both stopped at "Disk full" (mtools), each copying a second kernel onto
the AArch64 loader partition beside the first: crashrec-test its
crashing kernel, netdebug-test's boot 7 (through AAVMF and TheTaaJBoot)
its gdb-stub kernel, Image-gdb (16813281 bytes). netdebug's check then
said "the kernel started by TheTaaJBoot did not ask the firmware about
Secure Boot" - the boot never had its kernel. The partition is
A64_ESP_KIB, 32 MiB; `build/aarch64/esp.img` held the Image, 16792801
bytes, with 16566272 free. The same growth as aarch64-test's: the
AArch64 kernel image carries the programs, and went past 16 MiB in
this batch, so two no longer fit in 32 (the Makefile's comment: "16 no
longer held two (m1-fixes-1)" - the same step again). Test-side room:
A64_ESP_KIB to 48 MiB. Made after test64 ended (its parts are sub-makes
that read the Makefile again), and proved by both tests, below.

### handtest64, satainstall64, install64, stickinstall64, ab64: /boot's disk full (test-side)

Each stopped where its disk was made: "put: no free blocks", putting
the loader and kernel on it as /boot (`put-boot`) after every program.
Those disks are BOOT_PUT_DISK_BLOCKS, 48 MiB since full-1222, when "the
12.3 MB kernel needs about 3005" blocks beside every program. Now the
programs are 31480480 bytes (above) and the x86 kernel.elf, which
carries the boot's programs, 20833296: about 7700 + 5100 blocks, past
12288. The same growth as gui64-test's disk. Test-side room:
BOOT_PUT_DISK_BLOCKS to 16384 (64 MiB), after test64, proved by these
five.

### memmanager64-test: "back" never reaches 100 MiB (open)

"part three: an ended program's memory did not come back while the
shell held its handle" (`~/scratch-taaj/batch2/memmanager64.log*`). On
the test's 256 MiB machine one `memuser grab` got 95 MiB in part one
and 94 in part two before memd ended it; part three's `memuser back`
waits for the two grabbers to be ended and then must reach 100 MiB
(`grab(100)`, user/src/bin/memuser.rs) - it got 94 and was ended. With
one program able to hold only ~94 MiB, the check cannot pass: this is
not a flake, but the machine's room for programs shrunk by the batch,
the same squeeze as hibernate64-uefi-test's. aarch64-memmanager-test
passed. Measured at main and along the stack below.

### monitors64-test: QEMU not on the test's D-Bus in time (load?)

"QEMU was not given the monitor's size over D-Bus: ...ServiceUnknown:
The name org.qemu was not provided" - the guest's part passed (the
2560x1440 output doubled); the host's `gdbus` loop
(kernel64/scripts/monitors-test.sh, 300 tries 0.1 s apart) never found
QEMU's `-display dbus` on the bus while test64 ran its parts side by
side. Passed in batch 1's test64s and night 5's. Hypothesis: load. One
quiet rerun, after test64, to test it, below.

The quiet rerun of monitors64-test (alone under the lock, 244 s, log
`~/scratch-taaj/batch2/monitors64-quiet.log`): QEMU answered on D-Bus
(`uiinfo` "()"), so the first failure was the load. It failed further
on: "a window that takes no files was given the file". The test clicks
fileman's note.txt row (300, 288), then presses there again to drag it
onto sharp; the second press is a click on the selected row, which
opens the file (`open`, fileman.rs). On main that start
(`taaj::start` with no names) made an edit with no window - nothing
shown, as files-launch-1's own comment says. With files-launch-1 the
desk opens it for real: edit's window 4 at (264, 184), over fileman,
and the shell's panic at shell.rs:6594 on the way. Every later step's
click at (300, 288) then lands on edit, and the drag onto calc never
happens. A third finding of files-launch-1's (TheJat-WSL), with the two
above: monitors-test needs its click and drag apart (the row selected
some other way), or fileman's click on a selected row not to open while
a drag starts. Not changed here; dropping files-launch-1 clears it.

### After the disk fixes (9522885b3 / 380971ba / 2e78afb)

One at a time under the lock: aarch64-crashrec-test passed (85 s),
aarch64-netdebug-test (92 s), aarch64-std-test (39 s), handtest64-test
(119 s), satainstall64-test (57 s), install64-test (100 s),
stickinstall64-test (56 s), ab64-test (85 s). Each failed in test64 on
its disk and nothing else, so one run each.

### memmanager64-test, measured: main at the edge too (test-side; fixed)

`~/scratch-taaj/batch2/mm-bisect.sh`, one run a point under the lock
(`~/scratch-taaj/batch2/mm-bisect/`). Each run's memd endings in order:
part one's grab, part two's, part three's two grabbers, **back** (fifth),
part calls':

| TheTaaJ | Merged up to | kernel.elf | Ended with (MiB) | Result |
|---|---|---|---|---|
| fab70a843 | main | 19724504 | 101 101 56 101 **99** 125 | FAIL |
| 6b7d3bb23 | + swap, net, the fs branches | 19884264 | 101 101 55 101 **101** 127 | passed |
| 084b97ece | + mem, ipc, crypto | 20816736 | 98 98 53 97 **98** 124 | FAIL |
| d4bb92e85 | + gui-fast-1 | 20833480 | 97 96 54 96 **96** 123 | FAIL |
| 99d4e77c9 | the stack (test64) | 20833296 | 95 94 49 94 **94** 121 | FAIL |

So main itself fails it about as often as not: `back` must reach 100
MiB (user/src/bin/memuser.rs), and one program can have 99-101 there.
memmanager64 passed in batch 1's and night 5's test64s; main has since
taken that margin. The batch takes 3-5 MiB more, most of it at
crypto-fast-1/2 (kernel.elf +0.9 MB, programs bigger). The check is
meant to prove that the two grabbers' memory came back while the shell
held them; they held all there was, so a figure well short of one
program's whole share proves it as well. Test-side: `back` takes 64
MiB, and the kernel's script checks for 64 (TheKernel d996ad39,
TheTaaJ b44189dfb), with the reason in both. Owner of the test:
memory-manager-1 (MaK-WSL).

## Per target (test64 at 0413ec47a, then the stack's fixes)

334 parts: 321 passed, 13 failed, in 1 h 44 min (21:06:55Z to
22:51:08Z; the longest parts update64 1988 s, thermal64 1977 s,
intremap64 1941 s). Skipped as on main: mesa64, aarch64-mesa,
aarch64-rustc, sc64, wordgrinder64, docread64 (not built). C: 30 GB free
at its start, 29 at its end; / 274-275 GB used, /tmp 29%. The failed
parts' logs: `~/scratch-taaj/batch2-failed-logs` (148 files).

| Target | In test64 | Cause | Owner | Now |
|---|---|---|---|---|
| coverage | FAIL | gfx 97.8% under its floor of 100: gui-fast-1's AVX2/SSE2 choice and `mix_simd`, never run on this host | gui-fast-1 (TheJat-WSL) | open |
| gui64-test | FAIL | fileman's open goes to the terminal's opener (clip.avi in edit); the shell's RefCell panic (shell.rs:6594) | files-launch-1 (TheJat-WSL); the panic from main (edit-3, desktop-basics-1) | open; its disk fixed (0413ec47a) |
| aarch64-gui-test | FAIL | the same two | the same | open |
| monitors64-test | FAIL | first D-Bus under load; alone, the click and drag opening note.txt over fileman (files-launch-1) | files-launch-1 (TheJat-WSL) | open |
| memmanager64-test | FAIL | `back`'s 100 MiB: no margin on 256 MiB, on main too | the test (memory-manager-1, MaK-WSL) | fixed (d996ad39 / b44189dfb) |
| aarch64-crashrec-test | FAIL | the AArch64 loader partition full | test-side (sizes) | fixed (9522885b3), passed |
| aarch64-netdebug-test | FAIL | the same | test-side | fixed (9522885b3), passed |
| aarch64-std-test | FAIL | its disk full | test-side | fixed (9522885b3), passed |
| handtest64-test | FAIL | /boot's disk full | test-side | fixed (9522885b3), passed |
| satainstall64-test | FAIL | the same | test-side | fixed (9522885b3), passed |
| install64-test | FAIL | the same | test-side | fixed (9522885b3), passed |
| stickinstall64-test | FAIL | the same | test-side | fixed (9522885b3), passed |
| ab64-test | FAIL | the same | test-side | fixed (9522885b3), passed |
| hibernate64-uefi-test | passed | snapshot OOM-killed in about half its runs (3 of 7 with gui-fast-1, 0 of 7 before) | gui-fast-1 (TheJat-WSL) | open |
| aarch64-test | passed | its fault patterns, fixed before (380971ba) | test-side | fixed |

Every other part passed.

memmanager's fix, proved one at a time under the lock: memmanager64-test
passed three times (91, 72, 70 s), aarch64-memmanager-test once (47 s).
Memory, not timing: no busy-loop run.

## Where it stands

TheTaaJ stack-batch-2 at b44189dfb (this log's commit after it), TheKernel
stack-batch-2 at d996ad39, TheBootloader 2e78afb (unchanged). Nothing
pushed. C: 29G free at the end (32 GB at 16:53Z, before the merges).

Not clean, so not for merging as it is. Open, each with its owner:
- **files-launch-1** (TheJat-WSL): gui64-test, aarch64-gui-test and
  monitors64-test. It is the second of the 17, and nothing else depends
  on it: the gui-test.sh merge kept gaps-1's Files test first. Dropping
  it would mean taking files-launch-1's half of the gui-test.sh merge
  and fileman.rs back to gaps-1's.
- **The shell's RefCell panic** (shell.rs:6594, from main: edit-3 entry
  555 MaK-WSL, desktop-basics-1 entry 1581 TheJat-WSL): every desk open
  it handles panics the shell; files-launch-1 makes it happen on every
  open from Files.
- **gui-fast-1** (TheJat-WSL): gfx under its coverage floor of 100, and
  hibernate64-uefi-test's snapshot OOM-killed in about half its runs
  (the desk's pixels, about 4 MiB, kept for good). The last of the 17:
  it can be dropped cleanly.
