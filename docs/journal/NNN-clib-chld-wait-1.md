# clib-chld-wait-1: a SIGCHLD that never comes fails clib's check, rather than hanging the test

*Journal entry #NNN · TheJat-WSL, 2026-12-18. On full-1218-fix-1 (96e0168f8). TheTaaJ: libc/programs/clib.c (`child_signals`).*

## Why

clib's `child_signals` (cmake-3) starts fifty copies of itself, one at a time. For each it waits in `sigsuspend` for that child's SIGCHLD, then asks `waitpid(WNOHANG)`, the order libuv and shells rely on. The wait had no limit, so a SIGCHLD the kernel never sends hung the whole test.

That happened on AArch64 while testing k106-imaged-1: aarch64-imaged-test stopped twice in seven runs with "the steps did not all run", inside dclib, at the 43rd child. The kernel's lost wake-up, known from cmake-3's ctest (MaK-WSL's lane), can lose a SIGCHLD. A hung test says only that something stopped; a failed check says what.

## What changed

- **Each child's SIGCHLD is waited for two seconds at most.**
  - `setitimer(ITIMER_REAL)` arms SIGALRM before the `sigsuspend` loop, and disarms it after.
  - SIGALRM's handler sets a flag the loop also ends on.
  - SIGALRM's old action is put back at the end, as SIGCHLD's is.
- **A child whose SIGCHLD did not come** is counted as lost. It is reaped by `waitpid(WNOHANG)` every 10 ms for up to two seconds: a blocking `waitpid` could miss the same wake-up. If it never ends, the check says so and stops starting more.
- **The check fails** if any SIGCHLD was lost, after a line saying how many: `clib: no SIGCHLD in 2 s for N of 50 children (the kernel's lost wake-up?)`.

Nothing changes when every SIGCHLD comes, which is every time on a passing run.

## Bugs

None in this change. It turns bug 1 of k106-imaged-1 (the kernel's, not yet fixed) from a hang into a failed check that names it.

## Testing note

- **A planted lost SIGCHLD:** the handler left the 8th SIGCHLD unrecorded. boot64-test then failed the check with "no SIGCHLD in 2 s for 1 of 50 children" and "FAILED: a child's SIGCHLD, then waitpid WNOHANG finds it: 50 times", and went on to its end instead of hanging.
- Without it: boot64-test, aarch64-test, imaged64-test and aarch64-imaged-test passed.
