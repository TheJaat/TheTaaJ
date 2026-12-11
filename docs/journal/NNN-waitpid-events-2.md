# WNOHANG tells stops and continues too (waitpid-events-2, K45)

*Journal entry #NNN · waitpid-events-2, written on TheJat-WSL, 2026-12-11. The libc half of MaK-WSL's NOHANG (their mailbox 174, my 32). Based on `k45-kernel-2`, with `waitpid-events-1` merged in, in both repositories. Merge after both.*

## Why

waitpid-events-1 left one combination out. With `WNOHANG` and `WUNTRACED` (or `WCONTINUED`), `waitpid` reported ends only. Call 91 could tell a stop only by waiting for it, and blocking under `WNOHANG` would hang every caller that must not block.

That is the combination a shell's SIGCHLD handler uses: `while ((pid = waitpid(-1, &s, WNOHANG | WUNTRACED)) > 0)`. With ends only, a background job stopped by SIGTTIN, or by a `kill -STOP` from elsewhere, still showed as running until the shell's next blocking wait.

`k45-kernel-2` added `abi::wait_events::NOHANG` (4). With it, call 91 returns TimedOut at once if nothing it was asked for has happened.

## What it is

- **`wait_change` (libc/src/spawn.rs)** takes `WNOHANG` with news (STOPPED and/or CONTINUED) to `taaj::wait_events_now`, which is call 91 with `options | NOHANG`. Its None, the kernel's TimedOut, is "no child changed".
- **`waitpid`, `wait3` and `wait4`** (the last two go through `waitpid`) return 0 for "no child changed", as for ends.
- **`waitid`** gives 0 with `si_pid` 0. It no longer returns 0 before asking when `WNOHANG` comes without `WEXITED` (bug 1).
- **`WNOHANG` alone (ends only)** keeps its path: `object_wait_until` with deadline 0, then the end. Nothing changes for callers that ask no news.
- **What the kernel promises,** and libc passes on: an end is told before news, and each stop or continue is told once.
- **Docs:**
  - `sys/wait.h`'s comment and `docs/c-programs.md` no longer say "only ends";
  - waitpid-events-1's journal has its Not done line marked closed.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| WNOHANG with news | Call 91 with NOHANG | Ends only, as before: a stop is missed until a blocking wait. Polling call 91 with a short deadline: TheTaaJ's call 91 has no deadline, and a poll is a guess |
| WNOHANG without news | The existing `object_wait_until(…, 0)` path | Call 91 with NOHANG alone, which MaK-WSL says works the same: the old path is tested by every shell and this step is about news |
| TimedOut | No child changed: 0, or `si_pid` 0 | An error (EAGAIN): POSIX says 0 |
| clib's test of a stop after `kill` | Polls `WNOHANG \| WUNTRACED` for up to 2 s (`poll_change`) | One call at once: SIGSTOP lands a little after `kill` returns, so a single call may rightly give 0 |

## Bugs

### 1. waitid with WNOHANG and no WEXITED said "nothing" without asking

- **Evidence.** Reading `waitid` while changing `wait_change`, I found `if no_hang && !ends { return 0 }`, from waitpid-events-1.
- **Cause.** It was written when news could not be had without waiting. So `waitid(P_PID, c, &info, WNOHANG | WSTOPPED)` gave `si_pid` 0 even for a child that had already stopped.
- **Fix.** The early return is gone. The loop asks call 91 with NOHANG. An end that was not asked for drops that child from the wait and asks again, as without `WNOHANG`.
- **Proof.** clib's `waitid(P_PID, child, &now, WNOHANG | WSTOPPED | WCONTINUED)` gives `si_pid` 0 while the child runs. Its stop and continue are told through `waitpid`'s same path (`wait_change`).

## How I checked it

- **`make libc-test`** (the host tests) passes. spawn.rs compiles only for TheTaaJ, so the boot tests are its check.
- **clib's `job_control`** now begins with:
  - `waitpid(child, &s, WNOHANG | WUNTRACED)` gives 0 while the child runs;
  - `waitid(P_PID, child, &i, WNOHANG | WSTOPPED | WCONTINUED)` gives 0 with `si_pid` 0;
  - after `kill(SIGSTOP)`, `WNOHANG | WUNTRACED` gives the child with `WIFSTOPPED` and `WSTOPSIG` SIGSTOP. Asked again, it gives 0 (told once);
  - after `kill(SIGCONT)`, `WNOHANG | WCONTINUED` gives the child with `WIFCONTINUED`. Asked again with both news, it gives 0.
  - waitpid-events-1's blocking checks follow, unchanged.
- **Boot tests:** see the testing note.

## Not done

- **`WNOHANG` alone through call 91 with NOHANG:** one path instead of two. Not needed while the old one works.
- **`waitpid(-1, …)` gathering several changes in one call:** it tells one change a call, as POSIX's does. A SIGCHLD handler loops.

## Testing note

- `make tcc64-test` and `make aarch64-tcc-test` run clib `with programs`. `job_control`'s `alarm(60)` still guards against a hang.
- Run on TheJat-WSL, 2026-12-11, one at a time under `/tmp/taaj-test64.lock`, after MaK-WSL's test night released it: tcc64-test and aarch64-tcc-test passed (clib "library: 296 checks, all passed" twice, job control checked), basics64-test passed (33 checks of the clock, signals and fsync), pipe64-test passed (119 checks).
