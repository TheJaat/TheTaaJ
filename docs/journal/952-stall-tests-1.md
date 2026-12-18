# Tests that a slow host failed: the serial self-test, audio64, and failed logs kept (stall-tests-1)

*Journal entry #952 · MaK-WSL/sched, 2026-12-16. On main (e5643edf5). The second item of the order agreed with the user on 2026-12-16 ("make the stall-sensitive tests robust"). From full-test-fixes-1's full test (entry 871): five parts failed only because the host was slow, and passed in `make test64-again`.*

## Why

A part that a slow host fails costs a rerun, and hides real failures among the timing ones. Entry 871 named three: the serial self-test's limit, audio64's recording, and logspace64's flood. For two of them the failed logs were gone by the time they were looked at again.

## What is new

- **The serial self-test** (TheKernel, `selftest/system.rs`) waits up to 5 s for its line to go out through the transmit interrupt, where it waited 50 ticks.
  - The line takes 0 or 1 ticks.
  - The port drains only as fast as the host takes its bytes, and a busy host held QEMU's serial back end still for 550 ms (update64 in entry 871's full test).
  - An interrupt that never comes still fails, 5 s later.
- **audio64** (TheKernel, `scripts/audio-test.sh`) lets a silence the driver did not report go by, one per machine stall the kernel logged (`[clock] CPU 0 had no tick for N ms`).
  - Until now, a silence inside a sound was allowed only when the driver said an underrun for that sound.
  - When QEMU's whole process stands still, its WAV output keeps the host's time and writes silence for what the card did not play. The driver sees no underrun: it was not running either.
  - Without a logged stall, an unreported silence still fails, and the failure message now gives the stall count.
- **`test64` keeps the failed parts' logs** (`tools/test64.sh`, `build/test64-failed-logs/`).
  - Each FAIL line names its log (`(log: build/X.log)` or `(logs: X.first, ...)`). That log and its siblings `X.log.*` are copied, leaving out disk images and anything over 32 MiB.
  - `test64-again` reruns a part under the same log names, so a pass used to overwrite the failure's evidence. That is why entry 871 could only call logspace64's and audio64's failures "the host was slow".

## Bugs

1. **The serial self-test failed on a host stall** (update64, entry 871's full test: a 550 ms stall inside its 50 ticks).
   - Cause: a limit only ~5 times the usual time, on a back end the host can stall.
   - Fix: 5 s.
   - Proof: update64-test, boot64-test and kernel64-test passed.
2. **audio64 failed on a silence written by QEMU, not missed by the driver** (entry 871: one silence, no underrun said).
   - The cause could not be shown: the log was overwritten by the passing rerun (bug 3). The QEMU stall is the reading that fits a silence with no underrun.
   - Fix: allowed only alongside a stall the kernel logged.
   - Proof: audio64-test passed. Whether this covers the next such failure will show in its kept logs.
3. **A rerun overwrote the failed part's logs.**
   - Fix: `keep_failed_logs`.
   - Proof: given FAIL lines in both forms, it kept 19 files (hibernate-user64's three boots and logspace64's, with their `.err`, `.lines`, `.qemu` and screenshots) and no disk images.

## Found on the way (not this branch's)

- **tpm2's swtpm tests collide when run in parallel** (TheJat-WSL's k182 crate; told in mail 315).
  - Each test picks a free port P by binding port 0 and closing it, then starts swtpm with its control channel on P+1, which nobody checked was free. The tests run on parallel threads, so one test's P+1 can be another's P. Their swtpms cross, and a connection is reset.
  - Evidence: kernel64-test failed twice in tpm2 with `Transport("Connection reset by peer")`, in different tests each time. `cargo test --lib` in tpm2 on main failed 1 run in 10. With `RUST_TEST_THREADS=1`, kernel64-test passed whole.

## Not done

- **logspace64:** no change. logd already writes `N bytes of the log are missing here` when it falls behind the ring. With the failed logs now kept, the next failure will show whether lines were lost, and how many. A fix should follow that evidence (the flood's margin over the free space is ~380 KiB).
- power64's slow second boot and aarch64-tcp's timer self-test (entry 871) are not looked at here.

## Testing note

- Automated: audio64-test, update64-test, boot64-test (with smp64-test), and kernel64-test (with `RUST_TEST_THREADS=1`, for the tpm2 collision above).
- By hand: after a `make test64` with a failure, `ls build/test64-failed-logs` holds that part's logs, and they are still there after `make test64-again`.
