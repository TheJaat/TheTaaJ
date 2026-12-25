# The timer self-tests' fixes from review, and a port key given back (tick-window-2)

*Journal entry #NNN · TheJat-WSL, 2026-12-25. On tick-window-1 (TheTaaJ 3f372c3c8, TheKernel bb39cb13), with reply-match-1 merged in (TheTaaJ 7a16d5327, TheKernel efb6656c). TheKernel: kernel64/src/tickwindow.rs, selftest.rs, selftest/fpu.rs, portkeys.rs, ipc.rs, arch/{mod,x86_64/mod,aarch64/mod,riscv64/mod,loongarch64/mod}.rs.*

## Before starting (no rework)

- **The reports:** an independent review of the pushed tick-window-1 (one bug reproduced with a host probe, five weaker concerns), and one point from the review of reply-match-1. Both branches are pushed and not merged; this branch is made from tick-window-1 and merges reply-match-1 in, in both repos, so the two can be merged together.
- **No item row:** these are fixes to the two branches, not an item.
- **No other branch** changes `tickwindow`, `portkeys` or `port_wait`. `arch::wait_for_interrupt`, which this branch removes, was used only by `selftest::timer` on main and on the 60 most recently pushed TheKernel branches.

## Bugs found by review

1. **A right timer could fail the rate check, with no retry, when the host stopped the CPU between a look's two readings** (reproduced by the reviewer with a host probe, and here by a host test).
   - *Cause:* each look of `RateWindow::measure` read the counter and then the interrupt count. On AArch64, RISC-V and LoongArch a late timer interrupt calls `timer_tick` once for every period that passed. A stop between the two readings let one interrupt add about stop/period to the count. The count reached 10 with `steps` timed from before the stop, and no counter reading came after it to show the gap. The probe: a counter of 62.5 MHz, 100 Hz, the count at 5 when a 100 ms stop comes. That gives 15 interrupts in 5 periods: `Wrong`, a panic.
   - *Fix:* each look reads the count first and the counter second, in both loops. Every count reading then lies between two counter readings, so a stop is always inside some look's gap, and the window ends at a counter reading taken after the count that ended it. When lining up, the gap of the look before the one that saw the interrupt counts too: the interrupt came after that look's count, so it may have been taken in that look's gap.
   - *Proof:* the test machine can now stop the CPU (and take the catch-up interrupt) inside the reading of the count, so between the two readings. With the old order kept in the tests (`measure_counter_first`), the probe gives at least 10 interrupts in under 5 periods and `Wrong`. The new order gives `Stopped`. A sweep puts a stop at the count reading that finds each count from 1 to 12, and at the readings around each deadline, with stops of a third of a period to 10 periods, on both kinds of timer: never `Wrong`. The old order fails some of these, and the test checks that it does.
2. **On x86 under TCG, an interrupt that QEMU's main loop delivered late could fail the rate check with no retry.**
   - *Cause:* the APIC timer is delivered by QEMU's main loop. If that thread is held up while the vCPU runs, the CPU's looks show no gap. The PC counts one interrupt however late (the owed ones are folded into one), so one held back 3 periods makes 10 interrupts take 12 or 13 periods. That is more than a fifth plus half a period off: `Wrong`. The old 50-300 ms bounds absorbed it.
   - *Fix:* `Rate::Delayed`. The window keeps the time of each interrupt counted (`seen`). If the window is off the rate, it is `Delayed` and measured again (like `Stopped`) only when all of these hold:
     - some spacing between two interrupts is over 1.5 periods;
     - at least half of the spacings are not;
     - those keep the rate.
   - A timer of a wrong rate is wrong at every spacing:
     - twice too slow has every spacing at 2 periods, so none is on time;
     - 1.3 or 1.4 times too slow has no spacing over 1.5;
     - 1.4 times too slow with one interrupt held back as well has its on-time spacings off the rate.
   - All of these stay `Wrong`. The time from the last interrupt to a window given up on is not a spacing, so a timer that stops is still `Wrong`.
   - If all 20 windows are stopped or delayed, the last is held to the old bounds, as for stopped ones, and the boot says how many of each: `in each of 20 windows the host stopped this CPU (S) or held an interrupt back (D); the last held to 50-300 ms`.
   - *Proof:* host tests. One held back 2, 2.5, 3 or 6 periods at the 2nd, 5th or 9th deadline, with the PC's folding: never `Wrong`. From 3 periods on, tick-window-1's rule would have said `Wrong` (the test checks that) and this one says `Delayed`. A window with three spacings of 2 periods among ten is `Delayed`. Periods of 2, 1.6, 1.4, 1.3, 3 and 0.5 times, on both kinds of timer, are `Wrong`.
3. **A wait by `Ran` could spin for ever.**
   - *Cause:* if every gap is a quarter period or more (an interrupt storm, each handler keeping the CPU that long), `ran` never grows. The 400 ms, 2 s and 5 s waits would never end.
   - *Fix:* `Ran::wait` has a backstop of 20 times the wait plus 10 s of the counter's time, after which the wait fails with what happened: `N ms passed by the counter and this CPU ran only M ms of it, the rest in gaps of a quarter period or more (an interrupt storm, or a host that hardly lets it run)`. Gaps of a second or more are left out of the backstop's time. They are the host's (the night test saw a 31 s stop, entry 454), and no handler keeps a CPU a second at a time while letting a spinning loop look in between. Every wait uses it: the first timer interrupts, irq-time-1's and irq-time-3's, the preemption spinner and the FP threads.
   - *Proof:* a host test with every gap a quarter period ends at the backstop, within one period of it, with the message. A 31 s gap does not count towards it.
4. **A timer that stopped after one interrupt hung the boot** in `arch::wait_for_interrupt()` (`wfi` or `hlt` with nothing to wake it).
   - *Fix:* the second interrupt is spun for like the first, by `Ran` with its backstop: `no second timer interrupt came in 400 ms that this CPU ran with interrupts on`. `wait_for_interrupt` had no other caller and is removed from the four architectures.
5. **Interrupt time's share went unjudged when every window was stopped,** so a handler slow enough to stop every window was never caught.
   - *The rule:* the share is judged in every window, with the time the CPU was away (gaps of a quarter period or more) taken out of both sides: `4 (spent - away) <= 3 (elapsed - away)` (`tickwindow::share_within`).
   - *Why no stop can fail a right kernel:* a gap that long is the host's or a handler's. Write `h` for the handlers' true time (`g` of it in long gaps), `s_in` and `s_out` for stops inside and outside handlers, and `R` for the time the CPU ran. Then `spent = h + s_in`, `elapsed = R + s_in + s_out` and `away = g + s_in + s_out`. So `spent - away = h - g - s_out` and `elapsed - away = R - g`. A kernel within the share (`h < 3R/4`) has `h - g < 3R/4 - g <= 3(R - g)/4`. A clock left open counts the whole window (`spent = elapsed`) and fails, stopped or not. A window with no long gap is the old rule.
   - *What that leaves out:* a handler slow enough to be away a quarter period at a time is taken out along with the host. So when every one of the 10 windows was stopped, the share as measured is held too. It fails if it was over three quarters in every window. A host stop inside a handler, large enough for that, does not happen in 10 windows in a row. A handler that slow, or a clock left open, is slow in every window. The serial port's share is at most half a tick by design (`console::SHARE_NS`), below the bound.
   - The boot line for that case changes from "not judged" to `this CPU was away a quarter period or more in each of 10 windows - the handlers' share judged with that time out`.
   - *Proof:* host tests of `share_within`. A 200 ms stop inside a handler is over as measured and within with the away time out. A clock left open fails with and without a stop. A grid of true kernels within the share (`h` up to 5/8 of `R`, every split of `g`, `s_in`, `s_out`) always holds.
6. **Small:**
   - `Ran::stopped()` took a gap of exactly a quarter period as away, and `judge` did not. Both now use `tickwindow::quarter`, with `>=`, and a test checks the line is drawn in one place.
   - "had no tick readings" now says what happened: `the timer self-test's window has no tick reading at its end: N interrupts came after the line-up, not 10`.
7. **A port's key was lost when the keys could not be written** (from the review of reply-match-1).
   - *Cause:* in `port_wait` and `port_reply_receive`, a `copy_to_user` that failed after `take()` left the key disarmed with no holder. The words are checked writable first, so this needs another thread to unmap them in between. The key slept until bound again, and the channel's messages were never handed out.
   - *Fix:* the claim returns a `Handout` that names it, and `Keys::give_back` arms the key again. It does so only if that hand-out is still the key's last and the key was not armed since. Otherwise the binder may have armed it again and another waiter claimed it, and arming it then would make two holders. `Port::give_back` then queues the key if its end is ready. `port_wait` gives back every key it took. `port_reply_receive` gives the key back if the key word, the "taken" flag or the "key only" flag cannot be written. Its interrupted path used `arm_bound` for the same purpose and now uses `give_back` too, with the same guard.
   - *Proof:* `portkeys` host tests. A key given back is armed and queued afresh for another waiter, and an old hand-out given back again does nothing. A give-back after the binder armed the key again and another waiter claimed it leaves it with that waiter. It does nothing after an arm, a rebind or an unbind, and one key's hand-out cannot give back another's.

## Tests

**Host:** `cargo test --lib --target x86_64-unknown-linux-gnu` in kernel64: 794 passed, 3 ignored. `tickwindow`: 18 (7 new). `portkeys`: 8 (2 new).

**Hand mutants**, each applied alone and restored, run against `tickwindow` and `portkeys` (a script in the scratchpad): 16 of 18 caught.

| mutant | caught by |
|---|---|
| the old order (counter, then count) in the window's loop | the probe, the sweep, a stop inside the window |
| the line-up without the previous look's gap | a stop just before the lined-up interrupt |
| `judge` with `>` | the line drawn in one place |
| `Delayed` without a late spacing | a timer held back past the window's end (a timer that stops) |
| `Delayed` without half on time | twice too slow |
| `Delayed` without the on-time rate | 1.4 times too slow with one held back |
| late at 2.5 periods, not 1.5 | three spacings of 2 periods |
| `Delayed` never | held back 3 periods |
| the backstop counting every gap | the 31 s stop |
| no backstop | the interrupt storm |
| away counting every gap | the line drawn in one place |
| the share without the away time out of `spent` | a stop inside a handler |
| the share without it out of `elapsed` | a clock left open, stopped |
| `give_back` for any hand-out | a second holder |
| `give_back` armed or not | a second holder |
| the claim keeping no hand-out | given back and queued afresh |

The two missed are equivalent mutants:

- *The old order in the line-up loop:* a stop between that look's counter and its count lands in the next look's gap, which the window counts.
- *A rebind keeping the last hand-out's number:* a rebind arms the key, and only a claim disarms it, which writes a new number.

Two were missed at first ("without the on-time rate", "late at 2.5"), and the two tests that catch them were added.

**Boots** (a host at a load average of 9 to 24, other lanes' boots):

- **`quickboot64-test`** (KVM): `10 interrupts in 100 ms`, after `2 windows set aside: the host stopped this CPU in them, for up to 14 ms`. It reached the shell in 6.5 s.
- **`aarch64-test`, all of it:** passed on the second run, 34 boots.
  - The ten interrupts took 98-104 ms in every boot.
  - 6 boots set windows aside (2 to 15 windows, stops of 3-32 ms).
  - 3 boots had every one of their 20 windows stopped: `in each of 20 windows the host stopped this CPU (20) or held an interrupt back (0)`. In the same 3 boots (fault-nx, fault-rodata, fault-thread-stack) interrupt time had every window stopped. It was judged with the away time out (`5 timer interrupts in 41834 us, 376 us in their handlers`, and the like) and passed. None was `Delayed`: on AArch64 the catch-up keeps the count, so a window off the rate does not come.
  - The reserved-high boot: `unmasked: 4 counted at once, 36 ms after masking`.
  - *The first run failed one boot, `fault-null`:* `the kernel did not finish within 20 seconds`. Its log ends after `a thread that never yields was preempted` and `[clock] CPU 0 had no tick for 330 ms`. Nothing came for 20 s, at a load average of 24. The next line due, `sleep(5) took N ticks; 200 threads spawned and reaped`, comes from code this branch did not change (the FP threads' wait, which it did change, comes after it). The same boot passed on the second run, and in every other aarch64-test log in the scratchpad. Taken as the host, but noted.
- **The reserved-high boot with QEMU stopped in pulses** (SIGSTOP/SIGCONT to its own QEMU; aarch64-test's machine, cortex-a53, 6 GiB, its device tree):
  - stops of 30 ms every 80 ms for 1.5 s from the `[timer]` line: `9 windows set aside: the host stopped this CPU in them, for up to 34 ms`, then `10 interrupts in 99 ms`; the late-interrupts check moved on by 4 in 36 ms; `unmasked: 4 counted at once, 37 ms after masking`. It passed.
  - stops of 20 ms every 30 ms for 0.6 s from the late-interrupts line, over interrupt time and the masked check: every one of interrupt time's 10 windows was stopped, so `the handlers' share judged with that time out` (7 interrupts in 73 ms, 115 us in handlers), and `unmasked: 4 counted at once, 36 ms after masking`. It passed. Before, that case printed "not judged".
- **`riscv64-test` and `loongarch64-test`:** passed. The masked checks counted 3 or 4 in 36 ms, and the ten interrupts took 99-100 ms.
- **`smp64-test`, then `boot64-test`** (which runs smp64-test first again): passed. 99-100 ms.
- **`ipcbench64-test`:** passed. `ipcbench pool 10`: `10 rounds of 6 pools, 0 failed` on each of the four boots.
- **`quickboot64-test` under TCG** (`TAAJ_ACCEL=tcg`): `10 interrupts in 99 ms`, no window set aside; it reached the shell in 2.8 s.
- **`quickboot64-test` at the end** (KVM, the final kernel): `10 interrupts in 100 ms`; the shell in 1.8 s.

## Not done

- **A timer that loses some interrupts but keeps the rate between them** (one in three, say) looks like a host holding deliveries back. Without another reference it cannot be told from one. It is measured again, up to 20 times, and then held to the old 50-300 ms bounds with a line in the log. tick-window-1 failed it at once; before tick-window-1 it passed too.
- **A delivery held back for longer than the window's limit** (400 ms) while the CPU runs is `Wrong`, the same as a timer that stops.
- **Interrupt time with every window stopped** fails a slow handler only if it is over three quarters in all 10 windows, which is a rule about likelihood, not a proof. The per-window rule is proved.
- **No ipc boot test puts an unmapped page under `port_wait`'s keys.** The give-back is host-tested in `portkeys`, and `ipcbench64-test` runs the paths it changes.

## Testing note

Boot tests:
- `aarch64-test`, `riscv64-test` and `loongarch64-test` (the timer self-tests on each);
- `quickboot64-test`, `boot64-test` and `smp64-test` (x86's rate, late-interrupts and interrupt-time lines);
- `ipcbench64-test` (`port_wait`, `port_reply_receive` and the pool).

Host tests: `cargo test --lib` in kernel64 (`tickwindow`, `portkeys`).

New lines in the log that are not failures:
- `[selftest] timer: N windows set aside: an interrupt in each came over 1.5 periods late while this CPU ran`;
- `[selftest] interrupt time: this CPU was away a quarter period or more in each of 10 windows - the handlers' share judged with that time out`.

Reviewed: the whole diff of both repos, re-read before each commit, for correctness, error paths, races, bounds and overflow, capability rules and leftover output.
- Found and fixed before committing:
  - the fallback line after 20 windows did not say whether they were stopped or held back, so the 3 all-stopped boots of the first aarch64-test run could not be told from `Delayed`; it now gives both counts;
  - two shadowed names in `selftest::timer` (`stopped`, `tries`) were renamed;
  - `arch::wait_for_interrupt` was left unused and is removed.
- Checked:
  - every `Ran` wait has the backstop, and gaps of a second or more are left out of it, so a 31 s host stop does not fail a wait;
  - the share's units: `away` is converted from counter steps to ns, and its window lies inside `start..now`;
  - `give_back` cannot arm a key under another holder: the `Handout` number is per port and never reused, a rebind resets it, and the binder's arm makes it a no-op;
  - in `port_reply_receive` every failing write after the take gives the key back, and the interrupted path keeps its old behaviour with the guard added;
  - `RateWindow::seen` is bounded by `RATE_MOST` whatever the count jumps by.
