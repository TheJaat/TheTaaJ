# full-1217-fix-1: the full test's three failures, all in tests, none in a feature

*Journal entry #NNN · TheJat-WSL, 2026-12-17. On `full-1217` (TheTaaJ e6f17411c, TheKernel 30dcfe3). TheTaaJ and TheKernel. The aarch64-profile fix is MaK-WSL's (mailbox 255, 343).*

## Why

full-1217 is the full test of every unmerged branch of both machines: mine up to alloc-runs-1, MaK-WSL's cache-data-2, fb-wc-2, sched-30 and fuzz-stops-1. `make -k test64` (15:41-16:58) passed every part but two, and cargo64, the first of the six that run after it, failed too. Each failure came from a test's expectation, not from what it tests.

## What changed

1. **watch64 (x86 only; AArch64 passed): a race in watchcheck.**
   - **Evidence:** `FAIL: x86_64: watchcheck: FAILED - heard Made("z"), not Overflowed`.
   - **Cause:** watchcheck writes 200 times without reading, drains the watch, writes `z`, and expected "events lost" first. But the file service answers a write *before* it tells the watches (user/src/bin/common/serve.rs: the answers, then `watchers.tell`). Once the answer woke watchcheck on the service's own CPU (sched-30), it drained while the last writes' events were still on their way, and the room it made let "lost" through during the drain. That is still the promised behaviour: once, before the next change's event.
   - **Fix:** watchcheck counts "lost" while draining. It must come at most once there, and it is expected after `z` only if it has not come yet.
2. **cargo64 (and aarch64-cargo): cargo-test.sh's lock check matched a name.**
   - **Evidence:** `FAIL: a lock was refused (rustc's session directory, or cargo's)`, with nothing refused in the log.
   - **Cause:** the check's `lock file` matched the registry's line listing the names the shell may ask for: "files.unlock files.slots".
   - **Fix:** the check skips `[registry]` lines. On the run's own log it matches nothing.
3. **aarch64-profile: the idle time named by another symbol (MaK-WSL's, TheKernel e7c7d2c).**
   - **Evidence:** build/aarch64/profile.log line 336, `37.9%  1245 ms  kernel  <kernel64::sched::Scheduler>::idle_round`. Everything else in the part passed: 344 samples on 2 CPUs, 0 lost, forever about half.
   - **Cause:** the halt is `here.halt()` inside `Scheduler::idle_round`, which is generic over `IdleCpu`. Whether it is inlined is the compiler's choice for each build, and this AArch64 build put it in the round.
   - **Fix:** the pattern also takes `<kernel64::sched::Scheduler>::idle_round`. The check proves the profiler names the kernel's idle time by its symbols, and the round is that place too. Keeping the halt out of line would change the kernel only to suit a test.

## Testing note

The fix round reruns the failed parts and their neighbours on full-1217-fix-1: watch64-test, cargo64-test, aarch64-cargo-test, aarch64-profile-test and profile64-test. Their results are in the testing notes.
