# bigmem64-test's rare failures, run again on main (k50-bigmem-1)

*Journal entry #NNN · k50-bigmem-1, written on TheJat-WSL, 2026-12-13. K50, one of M0's flaky tests (J95). On origin/main bb502c6e3 (night-b6; TheKernel 4cf1520, with the change below on TheKernel's `k50-bigmem-1`).*

## Why

K50 is `bigmem64-test` once not finishing its steps under KVM. The night logs had two more bigmem failures:
- `bigmem: failed: touching 64 MiB of it took 64 MiB` (ports-patch, 2026-12-04);
- `aarch64-bigmem-test`'s `bigmem hold did not hold its 2 GiB` (four branches, 2026-12-01 and 12-02).

## What 30 runs on main show

`make repeat`, 10 rounds with 10 parts at once, then 20 rounds with 4 (j95-flaky-1 has the table):

| Part | Failed | What |
|---|---|---|
| aarch64-bigmem-test | 0 of 30 | The hold failures were all before TheKernel 189f329 (2026-12-03: the hold's line found wherever it lands in the log). Fixed by that. |
| bigmem64-test, "touching 64 MiB" | 0 of 30 | Not seen again. |
| bigmem64-test, other checks | **1 of 30** | Run 3, round 7: `bigmem exhaust never saw the pressure signal`. The host had 11-18 GB free, with its CPUs busy with other workers' boots. |

## The exhaust failure: the likely cause (not changed)

`bigmem hold` holds 2 GiB and waits on the pressure handle. `bigmem exhaust` then touches all its limit allows. Every MiB it asks `__taaj_memory_low(0)`, and it must see the signal before the kernel ends it for want of memory. In round 7, `hold` got the signal and `exhaust` was killed for want of memory without having seen it.

TheKernel's `pressure.rs` says why that can happen. The signal is "looked at on the boot CPU's timer tick". `LOW` changes only there, and `__taaj_memory_low(0)` reads it. If CPU 0's tick comes late, `exhaust` on another CPU can go from twice the reserve to none between two looks. A late tick is just what a busy host makes (MaK-WSL's mailbox 202 saw "CPU 0 had no tick for N ms" on its machine). Then the signal turns on only when memory is nearly out. The hold's waiter is woken, and `exhaust` dies within its next MiB.

A test-side change (polling more often) would only narrow the window. The kernel side would close it: set `LOW` when a frame taken drops free frames under the level, as well as on the tick. That is TheKernel's memory code, MaK-WSL's, so it is proposed and not changed here.

## The change

`kernel64/scripts/bigmem.c` (TheKernel): when "touching 64 MiB of it took 64 MiB" fails, it also prints what it measured: `bigmem: touching 64 MiB took N KiB (B KiB before, A KiB now)`. The night of 2026-12-04's failure could not be read further without it. A check, not a fix.

## Not done

- **The exhaust signal**: MaK-WSL's to decide (above).
- **K50's own "did not finish its steps"** was not seen in 30 runs. `tools/race-hunt.sh` and `make repeat` both keep a failed round's files now.

## Testing note

`make repeat PARTS="bigmem64-test aarch64-bigmem-test" TIMES=20`, with j95-flaky-1's `tools/repeat.py`.
