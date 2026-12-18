# k106-imaged-1: the image test's sh in /bin and signed (K106's last test disk)

*Journal entry #NNN · TheJat-WSL, 2026-12-18. On full-1218-fix-1 (96e0168f8). TheKernel: kernel64/scripts/imaged-test.sh, MaK-WSL's file, edited with their yes (mailbox 359: "edit your two lines in it yourself for K106's signed lists"). TheTaaJ: this entry and K106's row.*

## Why

Since `k106-2` the shell grants a program its manifest's names only if the program is in /bin or /system and the disk's /bin/signed lists it. K106's row still listed four test scripts' own disks as unsigned. Three of them, packages-test, repo-test and update-test, have signed their programs with `pkgtool sign-bin` since k106-2's round, so the row was out of date for them. The fourth, imaged-test, put `sh` in the disk's root, and every boot logged:

`[shell] sh is not signed (only programs in /bin and /system are signed): started with no names from its manifest`

The test still passed, because `with programs sh` gave sh the names it used. But the disk was the one case left of a program with a manifest running unsigned, and the refusal hid in every log.

## What changed

- imaged-test.sh:
  - puts sh at /bin/sh;
  - signs it with the test's own key (the one that already signs its library package and is trusted in /packages/trusted), via `pkgtool sign-bin`;
  - puts the list at /bin/signed;
  - fails if the log ever says `sh is not signed` again.
- `sh -c` still finds the test's programs in the root: libc's exec looks in the root, then /bin.
- **K106's row:** the three disks are struck from "Left". What is left is signing programs a user builds, and a release key (K107, K250).

The other "not signed" lines in today's logs are of programs with no manifest, so they lose nothing (imagedask, maplate, cquota, debugee, cargo, rustc). The rest are refusals the tests mean to make (intremap's and serial's `given`, `broken`, `welcome`), or a program run from outside /bin on purpose (cargo64's `append` in a project directory).

## Bugs

1. **A hang in clib's `child_signals`, seen on AArch64. It is not this change's: libc's `sigsuspend` slept through a signal already handled.**
   - Evidence: aarch64-imaged-test stopped twice in its first three runs with this change ("the steps did not all run"), both inside `with programs sh -c dclib`.
   - Where: dclib had started 42 of the 52 children a passing run starts. The check starts 50 copies of itself, and for each waits in `sigsuspend` for its SIGCHLD with no time limit. The parent never woke.
   - Why not this change: the test's process does not touch it. sh got the same names either way: `shell gave sh: files tmp dev proc init imaged` in both logs.
   - Counts: three runs without the change passed. Then eight runs alternating with and without it, so the host's load fell on both alike, all passed. In all: 5 of 7 with it, 7 of 7 without, both failures in the first three runs. I took it at first for the kernel's lost wake-up known from cmake-3's ctest. MaK-WSL found the cause in libc (mailbox 378-379). `sigsuspend` looked at its count of handlers run, then slept with `pause()`. A SIGCHLD whose handler ran between the two left it asleep for good: with the gap widened to 3 ms, 13 of 50, on x86-64 too.
   - Fixed in `clib-chld-wait-1`: `sigsuspend` waits with the futex wait on that count, which the kernel compares as it sleeps, and clib's check fails rather than hangs if a SIGCHLD is ever not seen in 2 s.

## Testing note

- imaged64-test passed, and its log has no "sh is not signed".
- aarch64-imaged-test passed 5 of 7 runs with the change: the two failures are bug 1's hang, before any line of this change is checked. It passed 7 of 7 without it. In the passing runs the log has no "sh is not signed".
- `sh -n` and `bash -n` pass on the script.
