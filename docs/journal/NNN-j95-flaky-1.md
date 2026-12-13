# make repeat names a failed part again, and what flakes on main (j95-flaky-1)

*Journal entry #NNN · j95-flaky-1, written on TheJat-WSL, 2026-12-13. J95, part of M0, in the `testing` lane. On origin/main bb502c6e3 (night-b6; TheKernel 4cf1520).*

## Why

J95 is "no flaky tests". M0 needs the parts that still fail now and then on main, ranked and fixed. MaK-WSL said to leave out `aarch64-gui-test`, `uefi-place64-test` and `gui64-test`: their failures are known, and later batches fix them.

## The bug in `make repeat`

The first run stopped at round 1: `repeat: round 1: make failed, and no part is named - stopping`. `tools/repeat.py` looks for make's `make[N]: *** [...: PART] Error` lines with N = MAKELEVEL + 1. But MAKELEVEL as the script is given it already counts the make that ran it. The parts' make, started by the script, says `make[MAKELEVEL]`. `tools/test64.sh` reads it that way. So `make repeat` could never name a failed part. Every round with a failure stopped the whole run, and the round's output was lost.

- The level is MAKELEVEL as given. A make at level 0 says `make:`, without the brackets, and both forms are read.
- A round that fails without a part to name keeps make's whole output in `build/repeat/ROUND/make.log`.

Checked with a two-target Makefile (a recipe that runs make, whose target fails: `make[1]: *** ...` with MAKELEVEL 1), with `failed_parts` on both forms, and then for real: run 2 below named its two failures and went on.

## What flakes on main

The parts came from the night logs on TheJat-WSL (2026-11-29 to 12-08): those that failed in a night and passed on its retry. Most were from older code, so each was run again on main. Free host memory was logged each minute: a failure while the host is short of memory is not counted as TheTaaJ's (MaK-WSL, mailbox 202).

| Part | Run 2: 10 rounds, 10 parts at once | Run 3: 20 rounds, 4 parts at once (with k52-tcp-1) |
|---|---|---|
| aarch64-tcp-test | **1** (a connection broke: K52, fixed on `k52-tcp-1`) | 0 |
| aarch64-test | **1** (the disk selftest: see below) | - |
| bigmem64-test | 0 | **1** (bigmem exhaust never saw the pressure signal: K50, see `k50-bigmem-1`) |
| aarch64-bigmem-test | 0 | 0 |
| tcp64-test | 0 | 0 |
| aarch64-thread-test, thread64-test, boot64-test, boot64-uefi-test, install64-test | 0 each | - |

The host had 10-18 GB free in each failed round. Its CPUs were busy with two other workers' builds and boots, which is the load that makes these show.

**aarch64-test, round 5:** the `disk-level` boot panicked at TheKernel's `kernel64/src/selftest/user.rs:390`: `the disk interrupted 3 and 71 times: the driver is not waiting for it`. The bound is 5 interrupts a run. Entry 250 lowered it after 9, 10 and 34 under load. A busy host's late driver let all but 3 requests of a run finish while the line was off. What the check is for, a driver that never unmasks the line, gets at most 1. So a bound of 2 a run still catches that. The kernel's selftests are MaK-WSL's, so this is proposed, not changed. The log is on TheJat-WSL in `~/.cache/flaky/m0/round5/`.

## Not done

- **Every part 50 times** (J95's row): only the parts above were run, 10 to 30 times. `PARTS=all` is about an hour a round.
- **The disk selftest's bound**: MaK-WSL's to decide (above).
- The old night logs' `aarch64-test` early boot stops (11 of them, last on 2026-12-04) did not come back in 10 rounds.

## Testing note

`make repeat PARTS="..." TIMES=N`. Only the shared builds the parts need can be given, so that LLVM is not built: `TEST64_SHARED="build-bootloader user64 mkiso iso64 cprogs64 tfstool-rs uefi-loader user-aarch64 cprogs-aarch64 kernel-aarch64 aarch64-esp"`.
