# The thread self-test's churn stop: sub-microsecond turns counted, a host stop charged a slice at most (sched-fair-1)

*Journal entry #1499 · TheJat-WSL, 2026-12-26. On main (TheTaaJ 831046758, TheKernel e5ffca9b). Found on churn-hang-1 (TheTaaJ 875e89b4f, TheKernel f9080ef4, on tick-window-2; cherry-picked here). TheKernel: kernel64/src/sched.rs, kernel64/src/threads.rs, kernel64/src/selftest.rs.*

## Before starting (no rework)

- **The report:** 2 of 10 kernel boots of a tree merging tick-window-2 stopped right after `[selftest] threads: a thread that never yields was preempted`, at a host load of about 10. The NMI dumps: `ipcbench64-test`'s 1-CPU PC boot, thread "churn" in `Scheduler::offer` under `requeue` / `pick_next_as`; `smp64-test`'s 2-CPU boot, "churn" in `threads::schedule_as`. Interrupts were off in both (RFLAGS without IF), the APIC timer armed and counting.
- **Seen before, never found:** entry 346 (arch-k207: aarch64-test's 1-CPU boot, after `CPU 0 had no tick for 360 ms`), entry 602 (night-b8: packages64-test's x86_64 boot, a PC short of memory), and tick-window-2's journal (aarch64 `fault-null`, after `had no tick for 330 ms`, put down to the host). During this work the k261-cargo-2 lane (TheKernel 939d02f5, main without tick-window-2) stopped twice the same way in imaged64-test at load 12-15, both CPUs in `Queue::take` / `account_locked`; and j79-shared-1 (TheKernel e726ac9b, also without it) once in boot64-test's 2-CPU step, the watchdog's NMI finding a churn thread in `threads::reap` - the end of every switch.
- **No item row, no branch:** no branch in either repo touches `Scheduler::account`; `git branch -r | grep -i churn` finds nothing.
- **Not tick-window-2's:** its kernel diff changes the scheduler only in a test comment, and main's kernel stops the same way (below). The work was done on churn-hang-1, a branch of tick-window-2 where the report came from; this branch carries the fix to main alone, with the review's follow-ups.

## Bugs

1. **A fair thread's turns of under a microsecond added nothing to its virtual time.**
   - **Evidence:** an instrumented kernel (not committed) printed, every 2 s while the churn's gate stayed shut: 89 churn threads runnable, 2.8 million switches a second (0.35 us each under KVM), every thread's virtual time growing about 0.4 ms a second, so about 38 ms a second for all of them, while `account` was given 1000 ms a second. The boot thread, 20 ms of virtual time ahead, waited 20 to 49 s.
   - **Cause:** `account` turned nanoseconds into microseconds of virtual time with an integer division at every count: `ns * NICE_0 * many / (weight * 1000)`. A count of 350 ns is 0. Threads that yield to each other are counted at every switch, so they gained about 1/26 of the time they ran.
   - **Why it stops the boot:** the churn's 100 threads wait at a gate the boot thread opens after making all of them. They start where the fair class is (`reference`), and choice is by deadline, so a boot thread a little ahead of them, when a tick takes the CPU from it mid-spawn, gets it back only after each of them has run that lead. With turns counted at 1/26, a lead of one slice (20 ms) with 90 threads is 90 x 20 ms x 26 = 47 s: past the 20 s and 40 s limits of the boot tests. It needs a slice to end (or a host stop) inside the 1-2 ms the boot thread takes to make the 100 threads, so it happens in a few boots in a hundred, more on a loaded host. Interrupts are off for most of that time (the switch path), as in the dumps.
   - **Fix:** the remainder of each count is kept per thread (`Rec::vrest`) and added to the next. Kept by the CPU running the thread, as `vruntime` is. It is in the units of the weight it was left at: after a nice change it is read at the new weight, off by less than w_old / w_new virtual microseconds (about 56 from nice 0 to 18), once.
   - **Proof:** host tests: 10000 counts of 350 ns add up to 3500 us at nice 0, 5 and 18, and to 7000 us for a thread of a group with two runnable (`many` = 2); a remainder left at nice 0 and then counts at nice 18 come within the bound above; a thread a slice ahead of 50 threads yielding every 350 ns gets the CPU back within two slices each (before the fix it never did: the loop's bound fails). The self-test checks the same on a scheduler of its own (3 threads, 0.9 us turns).
2. **A host stop while a thread ran was charged to it in full.**
   - **Evidence:** a kernel held for 1 s by gdb (a hardware watchpoint on the stack slot the boot thread's 58th churn spawn takes, so the stop comes while the boot thread runs, once) printed: boot thread at 1 012 271 us of virtual time, the waiting churn threads at 4000-9000 us, `largest count 1008493 us`, and stopped for over 220 s.
   - **Cause:** `charged` measures the time since the last count by the counter, and a stop of the virtual machine is in it. One count of a second put the thread a second ahead of every thread made after it (on this host, entry 927: Windows stops this WSL machine now and then, and the time goes to whichever thread runs).
   - **Fix:** one count is charged to the fair share a slice at most (`MOST_COUNTED`, 20 ms; `sched::charged_at_most`). A running thread is counted at every tick and switch (its CPU's ticks stop only while it idles), so more than that since the last count is time the machine did not run, interrupts off that long, or ticks lost; charged a slice, it waits as after any slice of its own. Each CPU counts the counts it cut (`Scheduler::capped`), and the thread self-test prints CPU 0's: `[sched] counts over a slice, charged a slice (...): N on CPU 0 so far`.
   - **Proof:** host test: a 1 s count followed by 50 threads yielding every 50 us gives the CPU back within two slices each; an ordinary count is charged in full up to a slice, three slices at once are one; only counts over a slice are counted as cut. The self-test checks it too (10 threads, 1 ms turns).
3. **The same host stop used up a budgeted thread's budget** (found by the review of churn-hang-1).
   - **Cause:** `charged` gave the whole count to the K97 budget (and the client's, K98), so a 1 s stop could spend a budgeted thread's budget and hold it back for a period.
   - **Fix:** the budget is charged `charged_at_most` too. The process's CPU time (`add_cpu`) is still the whole count, as the clock says: what a program is told it used stays honest, only what is held against it is capped.
   - **Proof:** a host test of `charged_at_most` (a slice and under in full, a second as a slice); a mutant returning the whole count is caught. The budget path itself is in threads.rs, which the host tests do not build.

Neither of fixes 1 and 2 alone is enough: with only the cap, a single 1 s stop still cost 20-49 s in 3 of 5 boots (bug 1 multiplies the slice); with only the remainder, 90 threads x 1 s is still 90 s.

## Tests

- **Host:** `cargo test --lib` in kernel64: 770 passed, 3 ignored (108 in `sched`).
- **Hand mutants** (each alone, then restored; `sched::` tests), all caught but one equivalent:
  - the cap: removed; 50 slices; 100 slices; half a slice; 3 slices; only over 10 slices; `max` for `min`; `charged_at_most` returning the whole count (the half slice also by `a_woken_fair_thread_takes_the_cpu_only_from_a_later_deadline`); a slice plus 1 ns survives, and is the same code at microsecond resolution (equivalent);
  - the remainder: never kept (stored 0); never added; kept modulo half; the divisor 1024 per weight; rounding up; the whole scaled value kept; the group's scale dropped;
  - the cut count: counted at a slice exactly (`>=`); not counted.
- **Boots** (KVM, `-cpu host`, 1 CPU unless said; `slot.sh boot`, one at a time; a "stop" is no `200 threads spawned and reaped` within 20 s of the preempted line, the boot tests' limit; then up to 220 s more). The "50 gdb stops" runs hold the machine at each of the churn's first 50 spawns (each ignored hit of a breakpoint on the churn's `spawn_in` is a stop of its own) and for 1 s at the 50th; one always lands mid-spawn.

  | kernel | how | boots | stopped 20 s+ |
  |---|---|---|---|
  | main's kernel e5ffca9b | 50 gdb stops | 3 | 3 (2 over 220 s) |
  | tick-window-2 (churn-hang-1's base) | 50 gdb stops | 3 (+3 instrumented) | 6, all over 220 s |
  | tick-window-2 | no stop, load 5-10 | 45 (30 on 1 CPU, 15 on 2) | 0 |
  | churn-hang-1, the cap only | 50 gdb stops | 3 | 3, finished in 35-54 s |
  | churn-hang-1, both fixes | one 1 s stop (watchpoint) | 10 | 0 |
  | churn-hang-1, both fixes | no stop | 40 (30 on 1 CPU, 10 on 2) | 0 |
  | **sched-fair-1** | 50 gdb stops | 15 (10 on 1 CPU, 5 on 2) | 0: the churn line 3-7 s after the preempted one; every boot's cut count 1 or 2 |
  | **sched-fair-1** | no stop | 30 | 0 |

  - The natural rate of the report (2 in 10 at load 10) did not come back here at load 5-10 (0 in 45), so stops were made. main's kernel stops like tick-window-2's.
- **Boot tests on sched-fair-1** (`slot.sh boot`, one at a time): `quickboot64-test` passed (the shell in 1.7 s); `boot64-test` passed, with `smp64-test` (20, 2 and 1 CPUs; cut counts 0, 1, 0); `aarch64-test`: all 34 boots passed; `riscv64-test`: all passed.

## Not done

- **Steal time:** KVM's pvclock steal-time MSR (`MSR_KVM_STEAL_TIME`) says exactly how long the host kept a vCPU from running; read, it would take a stop out of a count of any length, not only past a slice, and would let the process's CPU time leave it out too. The cap is the architecture-free part, enough for the scheduler. Entry 1097 notes the same for the watchdog.
- The cut count is printed by the self-test only; no procfs or sysinfo field yet.
- Whether tick-window-2 makes the stop more likely was not measured: neither kernel stopped by itself here, and main's lanes have stopped without it.

## Testing note

Boot tests: every boot runs the thread self-test; `quickboot64-test`, `boot64-test` (with `smp64-test`: 1, 2 and 20 CPUs), `aarch64-test` and `riscv64-test` cover it on each architecture. New lines in the log that are not failures:
- `[selftest] threads: a 1 s host stop charged as a slice at most - the thread it stopped ran again after N ms of 10 others' turns`;
- `[selftest] threads: turns of 900 ns counted - a thread a slice ahead ran again after N ms of 3 others' turns`;
- `[sched] counts over a slice, charged a slice (a host stop, or interrupts off over 20 ms): N on CPU 0 so far` (any N; on a loaded host it is often above 0).

Host tests: `cargo test --lib` in kernel64 (`sched::tests::a_host_stop_is_not_charged_as_time_the_thread_ran`, `sched::tests::the_remainder_holds_in_a_group_and_across_a_nice_change`).

Reviewed: the whole kernel diff, re-read before each commit, for correctness, overflow, races and leftover output; and an independent review of f9080ef4, which found no bugs and asked for the follow-ups in the second commit (bug 3, the cut count, the nice-change bound, the group and nice-change tests, steal time noted).
- Found and fixed before committing: the first fix (the cap) alone left boots 20-49 s late after one stop; the instrumented kernel showed why (bug 1), and the remainder was added. The instrumentation (counters, census, prints) is not in the commits. `capped_counts` first landed between `current`'s doc comment and its function; moved above it.
- Checked:
  - `scaled` saturates; `per` is at least 15 000 (the lightest weight), never 0; the remainder stays below `per` of the weight it was left at;
  - `vrest` is read and written only under the running CPU's lock, as `vruntime` is grown; `place` and the other `vruntime` stores leave it (under a virtual microsecond at the same weight);
  - the cap applies to the fair share and the budget; `charged`'s process CPU time and the CPU's busy time for its speed are unchanged;
  - no running thread goes over a tick between counts (ticks stop only on an idle CPU, threads.rs `stop_ticks_while_idle`), so the cap never cuts a count the thread really ran, except a section with interrupts off over 20 ms - which the cut count now shows;
  - the self-test's models are schedulers of their own (`Scheduler::with_running`): they touch no global state of the live one.
