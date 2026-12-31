# The timer self-tests judged by the counter, whatever the host stops (tick-window-1)

*Journal entry #1520 · TheJat-WSL, 2026-12-25. On main (TheTaaJ 831046758, TheKernel e5ffca9b). TheKernel: kernel64/src/tickwindow.rs (new), selftest.rs, selftest/fpu.rs, arch/{aarch64,riscv64,loongarch64}/mod.rs, lib.rs.*

## Before starting (no rework)

- **The report:** MaK-WSL's mail 581. aarch64-test's `reserved-high` boot, on a host loaded with 16-22 waiting boots, panicked in `selftest_interrupts`: `5 ticks were counted in 37 ms: more than the 4 periods that passed`. It passed on the rerun (the k225-netdebug-1 journal, under Boots). A rerun is not the answer: the check must be right under load.
- **No item row:** this is a test's robustness, not an item.
- **No branch:** none named for it. No unmerged TheKernel branch changes these checks (the 13 recent branches that touch selftest.rs or AArch64's mod.rs were read; k223-arm-1's pseudo-NMIs change the start-up, not the checks).
- **What came before:**
  - entry 128: the tick count read from the counter (K24);
  - entry 250: "at once" counted in spins, not in clock time;
  - entry 326: waiting on the counter, not on spins;
  - entry 454 (selftest-bounds-1): the upper bound `elapsed * HZ / 1000 + 1`, the bound that failed here;
  - entry 617 (tsc-3): the same pattern for the PIT, where a window the host spoilt is set aside, not allowed for. That is the model here.

## The flaw

AArch64's masked-interrupts check (and RISC-V's and LoongArch's, copied from it) did this:

```
let (before, start) = (ticks(), timer::counter());
... 35 ms by the counter from `start`, interrupts masked ...
let after = ticks() - before;
let elapsed = timer::milliseconds_since(start);
assert!(after <= elapsed * HZ / 1000 + 1);
```

The tick count is read from the counter too (clock.rs). If the host stops the virtual CPU between `ticks()` and `timer::counter()`, the ticks see time that `elapsed` does not. 15 ms stopped there, 37 ms timed: 5 periods passed since `before`, while the bound allows 4. The kernel was right and the check was wrong.

The other checks had the same flaw, in one direction or the other:

- **`selftest::timer`'s ten interrupts.** `start = clock()` was read before `start_ticks = ticks()`, and `ticks` after the final `clock()`. A stop between them made the ticks' span shorter than `ms`. The lower bound `counted >= ms * HZ / 1000 - 1` could then fail a true count.
- **The rate (10 interrupts in 50-300 ms) could not catch a timer twice too slow.** A period doubled gives 200 ms, which passed. The bounds were that wide only because a stop can spoil a window, and it retried 5 times anyway.
- **The late-interrupts check** (selftest.rs, every CPU) read its ticks and its counter in the same order as AArch64's.

## The new rule (`kernel64::tickwindow`)

1. **Every reading of the tick count is bracketed by the counter** (`Bracket::read`: counter, ticks, counter).
   - Between two bracketed readings, the count can have moved by no fewer than the whole periods in the shortest span (the first bracket's end to the second's start), and by no more than those in the longest span (start to end) plus one.
   - A stop anywhere only makes the spans longer, in the direction each bound allows, so it cannot fail a correct count. A count outside them is a real fault.
   - A 2000 ppm rate slack covers x86's clock, whose rate is refined after boot (tsc-2) while `clock_hz` keeps the first. One more at each end is allowed when the count comes from interrupts only, because the clock has not started (LoongArch).
   - The 35 ms windows are counted from the first bracket's end, so they still demand at least 3.
2. **A rate is judged only from a window the CPU ran all through** (`RateWindow`).
   - The ten-interrupt window is watched by spinning on the counter. The longest gap between two looks is how long the CPU was away. That includes the look that saw the lined-up interrupt, since it shows how late that interrupt was taken.
   - **A gap over a quarter period:** the host stopped the CPU, and the window says nothing. After a stop, AArch64 delivers the owed interrupts together, and a PC's APIC timer folds them into one. The window is set aside and measured again, up to 20 times.
   - **No such gap:** the window must have the programmed rate, within a fifth plus half a period. Otherwise it panics at once, with no retry: a wrong timer is wrong every time. Twice too fast, twice too slow, none at all and a timer that stops all fail.
   - **Every window stopped** (a host that never lets the CPU run 100 ms whole): the last window is held to the old 50-300 ms bounds and the boot says so. This is no weaker than before.
3. **Waits that give up after a time count the CPU's own time** (`Ran`: the gaps under a quarter period). The host has stopped a machine for 31 s (entry 454).
   - These waits are: the first timer interrupt (a timer never armed fails here with a message, where `wfi` would hang); irq-time-1's 5 interrupts and irq-time-3's 3; the preemption test's 2 s spinner; and the FP threads' 5 s.

Where the timer self-tests now print:

- **AArch64, RISC-V, LoongArch** (`selftest_interrupts`): masked for 35 ms, bracketed. RISC-V and LoongArch print the time too: `unmasked: N counted at once, M ms after masking`, as AArch64 does.
- **Every CPU** (`selftest::timer`): the ten-interrupt rate by rule 2. The clock's ticks across it and the late-interrupts check by rule 1. Interrupt time is judged only from an unstopped window, since a stop inside a handler counts as the handler's time.
- **The lines that the scripts read are unchanged.** `elapsed` is printed rounded up, the longest span, so `aarch64-test.sh`'s `moved <= elapsed / 10 + 1` stays at or above the kernel's own bound. When windows were set aside, one line says so after the measurement, not one per window. A line printed per window was written out by the next windows' tick handlers (the console's queue, `write_on_tick`), 6-10 ms each, and spoilt them too. The first stall boot showed this, and the output was moved.

## Tests

**Host tests** (`cargo test --lib --target x86_64-unknown-linux-gnu tickwindow`): 11.

- The reported failure: the old order gives 5 against a bound of 4, and the brackets hold it.
- A stop of 0 to 250 ms at each of six places, at seven phases: a true count always holds, and at least 3.
- A count ahead (5, 7), behind (2) or stuck (0) fails. A clock 1000 ppm off still holds.
- A simulated machine (counter looks, deadlines, the host stopping it, AArch64's catch-up or the PC's folding):
  - a right timer is Right;
  - stops of 3-300 ms before, at and inside the window are never Wrong, and those inside or at the lining-up are Stopped;
  - a stop past the limit is Stopped;
  - a period of 2x, 0.5x or 1.3x is Wrong, as are no interrupts and a stuck timer;
  - `Ran` leaves out the host's time.

**Hand mutants of `tickwindow`**, each applied alone and restored, 12 of 12 caught: no +1 at the top; the shortest span from the first bracket's start; the longest from its end; no rate slack; the gap rule off; a 100% rate tolerance; the lining-up gap lost on giving up; the lined-up gap lost; `Ran` counting every gap; `from_interrupts` ignored; no interrupts taken as Stopped. Two were missed at first (no rate slack, the lining-up gap) and the tests were made to catch them.

**Kernel mutants, booted** (AArch64 unless said; each alone, one boot):

| mutant | the boot |
|---|---|
| timer never armed (CNTV_CTL enable 0) | `no timer interrupt came in 400 ms that this CPU ran with interrupts on` |
| period doubled | `10 timer interrupts in 200 ms, expected 10 in 100, and this CPU ran all through (longest away 268 us; try 1)` |
| period halved | `10 timer interrupts in 50 ms, expected 10 in 100, ...` |
| period doubled, x86_64 (TICK_TSC x2), quickboot64 | `10 timer interrupts in 200 ms, expected 10 in 100, ... (longest away 230 us; try 1)` |
| each tick called twice | `10 timer interrupts in 49 ms, expected 10 in 100, ...` |
| interrupts left masked after the window | `no timer interrupt came within a million spins of unmasking` |
| interrupts not masked for the window | `3 timer interrupts arrived while interrupts were masked` |
| the clock's ticks at twice the rate | `the clock counted 20 ticks across ten interrupts, 9 to 11 by the counter's 100-101 ms` |
| the tick count stuck | `the clock counted 0 ticks across ten interrupts, 9 to 11 by the counter's 99-101 ms` |

Before, a doubled period passed the rate check (200 ms is inside 50-300).

**Stalls:**

- **MaK's failure reproduced, every time.** The old order, with the CPU itself spinning 15 ms (interrupts masked) between `ticks()` and the counter, panics: `5 ticks were counted in 36 ms: more than the 4 periods that passed`. The new order, with the same 15 ms spin inside the first bracket, passes: `unmasked: 5 counted at once, 51 ms after masking`.
- **A host that stops QEMU** (SIGSTOP and SIGCONT to the whole process; the guest's counter is the host's clock, so it runs on):
  - stops of 30 ms every 80 ms for 1.5 s from the `[timer]` line: `14 windows set aside: the host stopped this CPU in them, for up to 34 ms`. The next window was clean (`10 interrupts in 100 ms`). Everything passed.
  - stops of 25 ms every 35 ms for 0.6 s, from the ten-interrupt line: `the tick count moved on by 7 (at least 3) in 64 ms`, and interrupt time's 10 windows all stopped, so `the handlers' share not judged`. It passed.
  - the same, from the line before `selftest_interrupts`: `unmasked: 4 counted at once, 38 ms after masking`. It passed.
- **A quiet boot:** the first window is clean, `10 interrupts in 99 ms`, with the same lines as before.

**Boots:**

All passed, on a host at a load average of 14 to 31 (other lanes' boots):

- **`aarch64-test`, all of it:** 33 boots with the timer lines.
  - The ten interrupts took 95-103 ms in every boot.
  - 15 boots set windows aside (1 to 11 windows, stops of 5-21 ms).
  - 2 boots (dirty, notimer, at the end of the run) had every one of their 20 windows stopped and were held to the old bounds. In the same two boots, interrupt time was not judged.
  - The reserved-high boot: `unmasked: 4 counted at once, 36 ms after masking`.
- **The reserved-high boot alone, 6 more times** (aarch64-test's machine: cortex-a53, 6 GiB, its device tree):
  - 3 plain: 4 in 36 ms each time;
  - 3 with QEMU stopped in pulses (20 ms every 30 ms for 0.5 s) from the line before the masked check: 7 in 72 ms, 4 in 40 ms and 4 in 44 ms. One of these set a window aside.
- **`quickboot64-test`:** `10 interrupts in 100 ms`; the boot reached the shell in 2.35 s.
- **`boot64-test`, with `smp64-test` first (20, 2 and 1 CPUs):** passed. One smp boot set 2 windows aside, and one late-interrupts check moved on by 4 in 42 ms.
- **`riscv64-test` and `loongarch64-test`:** passed (their masked checks: 3 or 4 counted, 36 ms).
- **Host tests:** the kernel's 779 passed.

## Other self-tests with a window timed by the clock

Found by reading selftest.rs, selftest/*.rs and each CPU's `selftest_interrupts` for waits and bounds in clock time:

| self-test | the flaw under a stop | here |
|---|---|---|
| `selftest_interrupts` masked, AArch64/RISC-V/LoongArch | ticks read before the counter (the reported failure) | fixed (rule 1) |
| `selftest::timer`: ten interrupts' rate | a stop spoils the window; the bounds were widened to 3x to allow for it, so 2x passed | fixed (rule 2) |
| `selftest::timer`: the clock's ticks across them | readings outside the timed span | fixed (rule 1) |
| `selftest::timer`: late interrupts | as the masked check | fixed (rule 1) |
| interrupt time (irq-time-1) | 5 interrupts within 500 ms of clock time; a stop inside a handler counted as handler time | fixed (Ran; judged from an unstopped window) |
| interrupt time by kind (irq-time-3) | 3 interrupts within 500 ms of clock time | fixed (Ran) |
| threads: preemption spinner, 2 s | a stop of 2 s fails it | fixed (Ran) |
| FP threads switched, 5 s (selftest/fpu.rs) | a stop of 5 s fails it | fixed (Ran) |
| smp: every CPU runs a spinner, 20 s then 10 s more (selftest/system.rs) | other CPUs' stops, which this CPU's time cannot see | left: a CPU late but not stuck already passes with a line |
| CPU offline/online: the last CPU back within 200 ticks (system.rs) | not asserted on the time | left |
| wake-ups: another CPU idling within 2 ms (system.rs) | a stop only makes a round "not judged" | left |
| `aarch64-test.sh`'s `timer_selftests` | reads the kernel's printed numbers | unchanged: the printed elapsed is the longest span, rounded up |

## Bugs

1. **AArch64's masked-interrupts self-test failed a correct kernel when the host stopped the CPU** (MaK-WSL's report).
   - *Evidence:* `5 ticks were counted in 37 ms: more than the 4 periods that passed`, aarch64-test's reserved-high boot under load. Reproduced every time by a 15 ms stop at that place.
   - *Cause:* the ticks were read before the counter that timed the window. RISC-V's and LoongArch's copies, and the shared late-interrupts check, had the same order.
   - *Fix:* both readings bracketed by the counter, and the bounds taken from the brackets (rule 1).
   - *Proof:* the same 15 ms stop inside the bracket passes. Host tests put a stop at every place.
2. **The timer's rate check passed a timer twice too slow.**
   - *Evidence:* the period-doubled mutant gives 200 ms, inside the 50-300 ms bounds.
   - *Cause:* the bounds were widened to allow for host stops, which a window cannot tell from a wrong rate unless it watches for them.
   - *Fix:* windows watched for stops. A stopped one is set aside, and an unstopped one must be within a fifth.
   - *Proof:* the mutants above, on AArch64 and x86_64.
3. **Interrupt time's share could fail when the host stopped the CPU inside a timer handler.** The stop counts as the handler's time. *Fix:* judged only from an unstopped window. Not seen failing, only read.
4. **The first boot of this branch spoilt its own windows.** The per-window "measuring again" lines were written out by the next windows' tick handlers. *Fix:* one line after. *Proof:* the second stall boot.

## Testing note

Boot tests: `aarch64-test` (every boot runs the timer self-tests; reserved-high is the one that failed), `quickboot64-test`, `boot64-test` and `smp64-test` (x86's timer, late-interrupts and interrupt-time lines), `riscv64-test` and `loongarch64-test` (`selftest_interrupts`' new line keeps its old start). A line `[selftest] timer: N windows set aside: the host stopped this CPU in them` is not a failure; many in one night mean a busy host.
