# clib-chld-wait-1: sigsuspend's lost wake-up fixed; a SIGCHLD that never comes fails clib's check, rather than hanging the test

*Journal entry #970 · TheJat-WSL, 2026-12-18. On full-1218-fix-1 (96e0168f8). TheTaaJ: libc/c/signal.c (`sigsuspend`) and libc/programs/clib.c (`child_signals`). The cause found and proven by MaK-WSL (mailbox 378-379).*

## Why

clib's `child_signals` (cmake-3) starts fifty copies of itself, one at a time. For each it waits in `sigsuspend` for that child's SIGCHLD, then asks `waitpid(WNOHANG)`, the order libuv and shells rely on. On AArch64, while testing k106-imaged-1, aarch64-imaged-test stopped twice in seven runs with "the steps did not all run", inside dclib, at the 43rd child: the CPU idle, the child exited, the parent asleep for good.

I first took it for the kernel's lost wake-up known from cmake-3. MaK-WSL found it in libc's `sigsuspend`:

```c
while (load32(&self->handled) == before)
    pause();
```

If the signal is delivered after the look and before `pause()`'s SLEEP enters the kernel (an interrupt's or IPI's return in between), its handler runs and `handled` moves. Then `pause()` sleeps with nothing left to wake it, because a plain SLEEP keeps no memory of a signal already handled.

MaK's proof (round 47, scratch, never pushed) widened that gap to 3 ms. With `pause()`, 13 of 50 SIGCHLDs ran their handler while sigsuspend slept on; with a futex wait on `handled`, none. x86-64 loses them as well, once the gap is wide: the gap is not AArch64's, only rare.

## What changed

- **`sigsuspend` waits on `handled` itself:** `__taaj_signal_wait(&self->handled, before, WAIT_FOREVER_STEP_NS)` in place of `pause()`, in the same loop. This is the futex wait signal.c already uses for its hand-offs. The kernel compares `handled` with `before` as it puts the thread to sleep: a handler that ran in the gap ends the wait at once (Changed), and one during it ends it by its signal (Interrupted). The 60 s step only bounds each wait, as for sigtimedwait; the loop looks again. `WAIT_FOREVER_STEP_NS` moved above `sigsuspend`.
- **clib's check can no longer hang:** each child's SIGCHLD is waited for two seconds at most.
  - `setitimer(ITIMER_REAL)` arms SIGALRM before the `sigsuspend` loop, and disarms it after; SIGALRM's handler sets a flag the loop also ends on, and its old action is put back at the end, as SIGCHLD's is.
  - A child whose SIGCHLD did not come is counted, and reaped by `waitpid(WNOHANG)` every 10 ms for up to two seconds (a blocking `waitpid` could miss a wake-up the same way). If it never ends, the check says so and stops starting more.
  - The check fails if any SIGCHLD was not seen, after a line saying how many: `clib: N of 50 children's SIGCHLD not seen in 2 s`.

  With the old `sigsuspend` the timer would only have hidden the bug: the handler had run, so `child_told` was set when SIGALRM ended the sleep, and the child counted as slow, not lost. It stays as the guard against any other way of losing one.

## Bugs

1. **`sigsuspend` could sleep through the signal it waited for** (the gap between its look at `handled` and `pause()`'s sleep). Fixed here, as described.
2. **Not fixed here, the same gap in `ppoll` and `pselect`:** `mask_for_wait` looks at `handled`, then `poll` or `select` waits as a second step. A handler run between the two leaves the wait to its full timeout, or for ever with none: the race `ppoll` and `pselect` exist to close. Closing it needs the kernel's wait to compare something in the same step as it sleeps (a count of signals delivered to the thread, say). The kernel's ABI is MaK-WSL's, so it is told to them (mailbox 283).

## Testing note

- **A planted lost SIGCHLD** (the handler left the 8th unrecorded): boot64-test failed the check with the "not seen in 2 s" line and "FAILED: a child's SIGCHLD, then waitpid WNOHANG finds it: 50 times", and went on to its end instead of hanging. That was the first round, before the sigsuspend fix; the message's wording changed since, not its logic.
- **With the fix:** boot64-test, aarch64-test and imaged64-test passed; aarch64-imaged-test passed three runs of three, with no "not seen" line.
- **No test here makes the gap happen on purpose:** it is a few instructions wide. MaK's widened-gap runs are the proof (13 of 50, then 0 of 50), and clib's guard turns any return of it into a failed check.
