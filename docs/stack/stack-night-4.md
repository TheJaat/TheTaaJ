# stack-night-4: round 4 of the combined test branch

2026-12-27, MaK-WSL, in ~/projects/TheTaaJ-wt-vk. Round 4 on top of
stack-night-3 (TheTaaJ d040cd63d, TheKernel d9f17fd3, TheBootloader
c53ed6e; see stack-night-3.md for round 3's merges, its full test64 -
15 of 333 failed - and the fixes since: B3, E3, W, R). Merges and checks
only, no boots (the test lock was in use by another agent). Not pushed,
nothing mailed.

How each merge was made, as in rounds 1-3: the branch's kernel (and
bootloader) commit merged with `--no-ff` into the submodule's local
`stack-night-4` branch first, then `git merge --no-ff --no-commit
origin/BRANCH` in TheTaaJ, the submodules added at those merges.
Generated files (docs/protocols, protocols/include, protocols/src) are
never resolved by hand: `make idl` writes them from the resolved idl/.
rerere is not on, so every resolution is written here.

After each merge kernel64 (which builds user64 first) was built with
no warnings before the next.

The four branches are TheJat-WSL's, done after round 3's freeze, each
reviewed clean. Where a branch predates round 3's fixes on the stack
(79163f7ec: idle64's `rings_pending` and nic.rs's SAFETY; e112591e3:
block_service's `drain` and `wait_for_news`; TheKernel 40f9c3ca: the gdb
stub's console drain; d9f17fd3: swap-test's waits; build-rustc.sh's PIC
libunwind; bff5e53d: the test-side fixes) the stack's fix is kept.

## Merges

### 1. j115-rest-1 (8fb09b8e4; TheKernel 3c7fc2f8) -> TheKernel 33facd59

- Kernel: clean merge (abi::keeper::FAILED 2, beside OK 0 and NONE 1;
  `keeper::taken`).
- idl/abi.lock: both, in append order (the stack's chooser, window, wlan
  4, keyring 15 and window popup lines, then j115-rest-1's `files 3
  Changes 121`). files' 121 is unique (the stack's last is Ring 120).
  `make idl` changed nothing; idl-check passed.
- The rest (fileserver's changes table, fs, init, hold, files) merged by
  itself.

### (stack-night-3's last doc commit, 8cb9289b6)

origin/stack-night-3 moved after round 4 began: one commit on
d040cd63d, two lines in stack-night-3.md (aarch64-rustc's proof of R,
passed). Merged (ed169202d), so stack-night-4 holds all of stack-night-3.

### 2. signal-safe-1 (ca5c85c17; TheKernel d524d052) -> TheKernel 17448fc5

- Kernel: clean merge (wakestress and wake-test.sh).
- TheTaaJ: clean but for the kernel pointer. libc's interrupt.rs,
  threads.rs, pipes.rs, memory.rs and user's allocator merged by
  themselves; user/src/lib.rs exports `heap_region` and `HeapRegion`.

### 3. loader-safe-1 (a31c442dc; TheKernel fc797470) -> TheKernel b7393c98

- Kernel: clean merge. MEMORY_READ's fifth word (a deadline) is 0 in
  every older caller, and 0 keeps the old meaning; user's two wrappers
  and echoc pass it.
- idl/abi.lock: both, in append order (j115-rest-1's `files 3 Changes
  121`, then loader-safe-1's `imaged 5` lines). imaged goes from 4 to 5;
  no other branch raised it. `make idl` changed nothing; idl-check passed.
- The rest (imaged, its plan, imagedask, init's WORKING wait, libc's
  imaged and dynamic, shell, the Makefile's loader-safe test) merged by
  itself.

### 4. ui-polish-1 (345585991; TheKernel 58f34442, TheBootloader 7ba41a7) -> TheKernel 1282d99b, TheBootloader 2e78afb

- Kernel: clean merge (gui-test.sh and screen-test.sh at the new
  geometry, the menu's optional entries per architecture).
- Bootloader: 7ba41a7 (the biggest screen mode that fits when the EDID's
  own has none, VESA and UEFI) holds the stack's c53ed6e; merged with
  `--no-ff` as in the earlier rounds (2e78afb).
- TheTaaJ: clean but for the pointers. Makefile's EXPECT_SIZE is
  ui-polish-1's (24 71 / 24 80 - the terminal 80x24 at most);
  shell.rs's hunks (loader-safe-1's and ui-polish-1's) are apart; the
  toolkit stays 3.1 (ui-polish-1 is on stack-night-3).

## Fixes on the stack found by the checks

- **fileserver's changes model test (j115-rest-1's own)**:
  `a_kept_answer_that_is_valid_is_always_the_answer` panicked "attempt to
  multiply with overflow" at changes.rs:1225 - `seed *
  0x9E37_79B9_7F4A_7C15` overflows u64 for the seeds 7, 99 and 2026, and
  a test build checks overflow. The same on j115-rest-1 itself (the line
  is its 4960d7451's). Made `wrapping_mul(..).wrapping_add(1)` (seed 1
  the same; the others what an unchecked build gives) (184649641). For
  TheJat-WSL to carry in j115-rest-1. changes' 14 tests pass.

## Checks after the merges

- Builds, no warnings: user64, cprogs64, kernel64, user-aarch64,
  kernel-aarch64, kernel-riscv64.
- idl-check passes; lanes-check ("every open item is in one lane"),
  journal-check (245 unnumbered entries, each its own, each with its
  testing note), ready-check ("ready", without unsafe-check) pass.
- kernel64-test passes after the fix above, libc-test in it (ld128's 17
  functions within bounds; libc's imaged test). Its test builds print
  the same branches' test-code warnings as round 3 (unused `mut`,
  `pages` never read, sync.rs's futex functions, volume.rs `watched`,
  `truncate` never used), none from round 4's branches.
- Duplicate scan: 115 kernel calls (CPU_POWER 116 the highest), none
  repeated; abi::job_terminal's ops 0-4 unique; abi::stream's 8 tags
  unique; no idl request number repeated (files' Changes 121 new); no
  (protocol, version, number) in abi.lock with two names (909 numbered
  lines; imaged 5 new); the window events 1-29 unique; libc's 20 window
  kinds unique, header and Rust agreeing; init's named table 187, its
  names unique. abi::keeper's statuses OK 0, NONE 1, FAILED 2 unique.
- No boots (the brief's: the lock was in use when it began).
- not-in-stack.sh: one DONE branch not in - round3-fixes-1 (f5f5e34c0,
  mail 606; TheKernel 3a024f3e), not in this round's list. Its kernel
  conflicts with the stack's in arch/x86_64/gdb.rs and arch/aarch64/gdb.rs:
  its 10950a96 is the same console drain as the stack's 40f9c3ca (E3).

## The coordinator's additions, then the freeze

### 5. round3-fixes-1 (f5f5e34c0; TheKernel 3a024f3e) -> TheKernel 859886a0

TheJat-WSL's fixes for round 3's S (clib's 1 MB record read, the
receive waking writers only with room made), V (the coverage floors'
tests) and E3.
- Kernel: kernel64/src/arch/x86_64/gdb.rs and arch/aarch64/gdb.rs - its
  10950a96 and the stack's 40f9c3ca (E3) are the same fix: one
  `crate::console::drain()` right after `ATTACHED.store(..)` and before
  the stop (`int3` / `stop()`), in `wait_at_boot`, on both CPUs. Only
  the comments above it differ. Kept the stack's 40f9c3ca (its comments),
  one call in each file. channel.rs and ipc.rs (36cdb7a9, 3a024f3e)
  merged by themselves.
- TheTaaJ: clean but for the kernel pointer.

### 6. bench-1 (e14112dca; kernel and bootloader already in)

TheTaaJ against Linux in one VM (bench/, `make bench64`; a measurement,
not in test64). Clean merge. bench/taajbench.c builds for the host
(gcc -Wall -Wextra -Werror, as the Makefile's line) with no warning;
`make bench64` itself boots, so it was not run.

### 7. ui-font-setting-1 (71bbe523b; kernel and bootloader already in)

K272 as the user decided (the pixel font the default, TrueType chosen in
Settings). Clean merge. The toolkit goes 3.1 -> **3.2**
(`widgets::spacing_to_fit`; gui/toolkit.lock and the guide's 3.2 row
are its own, on top of ui-polish-1's 3.1 - no other branch raised it).
gui's toolkit_api (6) and latest_write (5) tests pass.

## The freeze

After ui-font-setting-1 nothing else goes in (the coordinator). Each
branch's tip, and its kernel and bootloader, checked as ancestors of the
stack's TheTaaJ, TheKernel and TheBootloader:

| Branch | TheTaaJ | TheKernel | TheBootloader | In |
|---|---|---|---|---|
| stack-night-3 | 8cb9289b6 | d9f17fd3 | c53ed6e | yes |
| j115-rest-1 | 8fb09b8e4 | 3c7fc2f8 | 37781ff | yes |
| signal-safe-1 | ca5c85c17 | d524d052 | 37781ff | yes |
| loader-safe-1 | a31c442dc | fc797470 | c53ed6e | yes |
| ui-polish-1 | 345585991 | 58f34442 | 7ba41a7 | yes |
| round3-fixes-1 | f5f5e34c0 | 3a024f3e | c53ed6e | yes |
| bench-1 | e14112dca | 58f34442 | 7ba41a7 | yes |
| ui-font-setting-1 | 71bbe523b | 58f34442 | 7ba41a7 | yes |

Plus the stack's own fix for j115-rest-1's model test (184649641).

## Checks on the frozen stack

- Builds, no warnings: user64, cprogs64, kernel64, user-aarch64,
  kernel-aarch64, kernel-riscv64.
- idl-check passes; lanes-check, journal-check (248 unnumbered entries,
  each its own, each with its testing note) pass; ready-check **--full**
  passes: "ready (with unsafe-check)" - run under the test64 lock, as
  its doc asks.
- kernel64-test passes (189 test results, none failed), libc-test in it
  (ld128's 17 functions within bounds); its test builds' warnings are
  round 3's, from the older branches' test code.
- Duplicate scan: 115 kernel calls (116 the highest), none repeated;
  job_terminal's ops 0-4; abi::stream's 8 tags; no idl request number
  repeated; abi.lock 909 numbered lines, none with two names; window
  events 1-29; libc's 20 window kinds, header and Rust agreeing; init's
  named table 187, names unique.
- No boots yet: they wait for the coordinator's go, after the push.

## After the push of 657ac4f15 / 859886a0 / 2e78afb

### 8. j115-rest-1's tip (f4b268bac)

TheJat-WSL carried the stack's seed fix (184649641) into j115-rest-1 as
f4b268bac: the same code line, without the comment. Merged so the stack
holds the branch's tip; changes.rs's one conflict (the comment) taken as
the branch's, so the file is j115-rest-1's own. kernel64 builds with no
warnings; changes' 14 tests pass. not-in-stack.sh: nothing missing.

## Smoke boots on the pushed stack (73582eee0 / 859886a0 / 2e78afb)

Under the lock, one at a time, all passed: boot64-test (1539 s with its
builds), aarch64-test (437 s), gui64-test (347 s), aarch64-tcc-test
(440 s) and aarch64-imaged-test (159 s). The last two were round 3's
cause S (clib killed by its alarm on AArch64): round3-fixes-1 fixed it.

## The full test64 (2026-12-28, 01:38:50Z - 06:11:49Z)

`flock /tmp/taaj-test64.lock nice -n 19 make -k test64` on 73582eee0
(TheKernel 859886a0, TheBootloader 2e78afb), KVM, TEST_JOBS=12. The
tree's build outputs had been deleted, so the run built everything
first, TheTaaJ's own LLVM for both CPUs among it, while the first boots
ran; rustc64 built the compiler again at the end (host-tools are
TheTaaJ-night's, shared). `df /` used went from 288 GB to 314 GB at most
(the stop line was 328 GB) and back to 286 GB; /tmp stayed at 56%. No
QEMU ran outside the lock; nothing was ended by hand.

- **4 h 32 min 59 s. 332 parts: 322 passed, 10 failed** (round 3: 333
  parts, 318 passed, 15 failed; aarch64-rustc is skipped here - rustc
  for AArch64 not built in this tree). The logs are kept in
  build/test64-failed-logs, the times in build/test64-times.
- Round 3's failures that passed: aarch64-imaged, aarch64-keys,
  aarch64-tcc (S), aarch64-top (T1), idle64 (M), inithang64 (T2),
  netdebug64 (E3), rustc64 (R), satainstall64 (B3), unsafe-check (U).
  The coverage floors of taajfs, devices and ring (V) are met.
- Round 4's own: j115-rest-1's fs, loader-safe-1's imaged
  (aarch64-imaged, imaged64), signal-safe-1 (wakestress in wake64),
  ui-polish-1 (gui64, screen tests), ui-font-setting-1 - passed, but for
  the rows below.

### The 10 failed parts (seconds as test64-times has them)

| part | s | cause | owner | fixed here | quiet rerun |
|---|---|---|---|---|---|
| aarch64-gui-test | 180 | X1 | ui-polish-1's test | yes (TheKernel 6ac05e4d) | passed (165 s) |
| aarch64-heapswap-test | 668 | Q1 | not found (load) | no | not run (as rounds 2 and 3) |
| aarch64-swap-test | 1120 | L2 | load / swap-test's waits | no | passed (877 s) |
| aarch64-thread-test | 106 | L3 | not found | no | passed (42 s) |
| audioextra64-test | - | L4 | load (audio's pacing) | no | passed (54 s) |
| coverage | 3428 | V2 | j115-rest-1 | no | - |
| hibernate-user64-test | 1075 | L1 | load (hibernate's write under qemu-boot.sh's 60 s) | no | passed (456 s) |
| intremap64-test | 2012 | L5 | not found (fs's hold under load) | no | passed (1515 s) |
| stickinstall64-test | 154 | L6 | load (the mount's 1500 ms limit) | no | passed (72 s) |
| tpmupdate64-test | 163 | L7 | load (kernels' copy to the ESP) | no | passed (1564 s) |

**X1. aarch64-gui: the notification's picture taken before its paint.**
check-pixels found (636, 48) the desktop's 0e2642, not the amber edge,
and no amber pixel anywhere in the top right of build/aarch64/gui.log.
panel.ppm: no notification on the screen. `[display] notification:` is
said as the display takes it, before it paints; the picture is taken at
that line. ui-polish-1's desktop paints more (wallpaper, icons) and
AArch64 runs under TCG: on a loaded host the picture came first. x86's
gui64 (KVM) had it. Fixed in gui-test.sh (TheKernel 6ac05e4d, for
ui-polish-1): three pictures one after another, the check passing on
any - as the zoom and wallpaper checks already do. Proof:
aarch64-gui-test passed (165 s; on the quiet host all three pictures
had the notification, so the proof shows the change is sound, not the
race).

**Q1. aarch64-heapswap: `heapswap pressure 160` did not end in time** -
as in rounds 2 and 3: the machine ran (registers in the kernel, `[init]
looks N ticks late` up to 278 ticks), 192 MiB TCG AArch64 on a loaded
host.

**L1. hibernate-user64: the sixth boot's image not written within 60 s.**
build/hibernate-user64.log.sixth ends at `hibernate: ann is logged in:
the image is sealed with their own ring (user 1000)` and `[clock] CPU 0
had no tick for 260 ms`; qemu-boot.sh waits 60 s after the power button,
then ends QEMU. Its two vCPU threads had used 87.5 s and 47.0 s of CPU
in its 177 s. The quiet rerun's sixth boot took 32 s whole, the image
`copied in 90 ms`. Load, on the evidence (one rerun, said as such); no
hang was dumped (the script ends the machine after the wait, with no
SysRq or wait notes). For hibernate-user-test's owner: a dump before the
kill would tell a hang from slowness next time.

**L2. aarch64-swap: the second swapcheck not done when `== end ==` was
typed.** The first `swapcheck 160` took 55312 ticks (553 s; quiet:
23837); after `service kill fs` the new fs said ready, then nothing for
the eight 90 s waits, and `[fs] taken back from the last one` came only
after `== end ==`. The quiet rerun passed (877 s; the swapchecks in
23837 and 18898 ticks, fs's take-back at once after its ready). Under
the full run's load fs's restart, with memory short, was slow to take
back its hold - fs (j115-rest-1) now also takes its table of changes
from the hold before serving (`changes_table`, up to three asks of
ANSWER_WAIT each). Not proven either way: a lead for j115-rest-1's
owner, not a fix.

**L3. aarch64-thread: the first lent call took 30.18 s.** `channel_call
took 30181008 us, then 110 us: the server was not lent its client's
priority` (threadcheck.rs:984). The first call, with the plain request
still queued, waited 30 s; every later call 110 us. No round 4 branch
touched the scheduler or the loan (sched.rs last changed by
round2-fixes-1); the quiet rerun passed (2320 us, then 51 us). Not
found; for K65's owner, AArch64 only so far.

**L4. audioextra64: a paced click 15.3 ms ahead of the card (limit
15).** Quiet rerun: 10.5 to 13.6 ms, passed. Load.

**V2. coverage: fileserver 87.5% under its floor 88.** The rest at or
above theirs (taajfs 95.0, devices 100, ring 100: V met). fileserver's
uncovered lines (the run's own profile): 248 in fileserver/src/changes.rs,
new in j115-rest-1 (4960d7451, 6a6c38b55), most of them `Marked`'s
`Store` methods that only pass on (the tests drive a few). About 37
more lines covered reach 88. Not fixed here: tests for those lines are
j115-rest-1's (its own code), as V was the owners'.

**L5. intremap64: the bridge boot's last `ps` held 19 more channels.**
`check-boot: left over: +19 channel(s) at the last ps beyond the known
differences`: 254 channels at the first ps, 273 at the last, all of them
keeper's (430 handles, then 449). The first intremap boot of the same
part passed with keeper at 429 both times, as boot64's smoke boot (428).
The bridge boot ran 19 min under load (logd 29.8 s, the shell 32.1 s of
CPU), and its fs said `[fs] hold: N keeps and forgets waited for room
in init's queue ... and are sent now` six times (once in the passing
boot): fs's hold burst (hold-rekeep-1) under load. The quiet rerun passed (1515 s):
keeper 429 and 430 handles at both `ps` of its two boots, 254
channels, and no burst said at all. A lead - keeps sent late and their
forgets lost or out of order when init's queue is full - not proven;
for hold-rekeep-1's owner (fileserver/src/held.rs, serve.rs's burst).

**L6. stickinstall64: the 1 TiB disk mounted in 1631 ms (limit 1500).**
The second boot 1440 ms in the same run; quiet rerun 401 and 388 ms.
Load.

**L7. tpmupdate64: `kernels: copying boot/kernel2.elf to the EFI system
partition: the file service is not answering`** (TimedOut) in the seal
boot. The quiet rerun copied it (18739 KiB) and passed (1564 s). Load.

### Fixes on the stack after the full test, and their proofs

| fix | commit | proof |
|---|---|---|
| X1 gui-test's notification pictures | TheKernel 6ac05e4d | aarch64-gui-test passed (165 s) |

Quiet reruns, one each under the lock with nothing else running, to
tell load from a fault (each said as such, none blind): hibernate-user64
(456 s), aarch64-swap (877 s), aarch64-thread (42 s), tpmupdate64
(1564 s), stickinstall64 (72 s), audioextra64 (54 s), intremap64
(1515 s) - all passed. Seven of the ten failures did not come back on a
quiet host: the full run's load (twelve boots at once, the tree's
first builds of LLVM and rustc among them) made them. Each test's limit
(a 60 s power-down wait, 1500 ms for a mount, 15 ms for a paced click,
eight 90 s waits, ANSWER_WAIT for a copy) is its owner's to weigh.

Not fixed here (the owners'): V2 (fileserver's coverage, j115-rest-1),
L3 (the 30 s loan on AArch64, not found), L5 (keeper's +19 under load,
a lead for hold-rekeep-1), L2 (fs's slow take-back under memory
shortage and load, a lead for j115-rest-1), Q1.

### Branches done since (not-in-stack.sh, after the run)

desktop-basics-1 (dae464c2c, mail 613) and reclaim-recency-1
(54b0548e5, mail 612): TheJat-WSL's, done after this stack's freeze, not
in it.
