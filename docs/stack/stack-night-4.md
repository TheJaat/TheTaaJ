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
