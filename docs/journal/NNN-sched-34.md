# A switch takes the CPU's scheduler lock once, and writes only what changed (sched-34, K254)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-18 (K254, the user's yes to the development order, and "you have one hour, do just development"). On `full-1219-fix-1` (TheTaaJ f25643920, TheKernel 0c2b8b6), which holds sched-32 and sched-33; becomes main-based once full-1219 is merged. TheKernel: threads.rs and sched.rs.*

## Why

A yield costs 332-341 ns on 2 and 4 CPUs since sched-32, against Linux's 61-65 ns (sched-27's table). With nothing else to run, neither system switches, so the gap is the pass through the scheduler. This machine's CPU (i7-13620H) needs no separate page tables (`[memory] separate tables for programs: not needed`) and uses enhanced IBRS, so the system call's entry and exit are cheap, and the pass is where the time goes.

Read from the code (no new measurement: this hour was for development only):

- **Two lock round trips per switch.** `schedule_as` called `charge`, whose `policy.account` took this CPU's scheduler lock to add the running thread's virtual time. It let the lock go, and `pick_next_as` took it again at once to choose. sched-31 listed this ("the charge's double lock") as still to do.
- **Five full barriers in `publish_current`.** Each `SeqCst` store is an `xchg` on x86, a full barrier. `publish_current` made five at every switch: current, priority, idling, floor, key. A thread that keeps its CPU (a yield with nobody else to run, a tick that keeps it) leaves the first three as they were. `account` had just written the floor, and sometimes the key.

## What changed (TheKernel)

- **`threads::charged`** is `charge` without the fair share's virtual time, which it returns instead (None if nothing ran). `charge` is now `charged` plus `account`, for its other callers (ticks, exits), which choose nothing. `schedule_as` uses `charged`, and hands the time to the choice.
  - The CPU's load for its speed (K157) and the budget (K97, K98) are still counted there. They now come before the virtual time rather than after it; neither reads it.
- **`Scheduler::pick_next_charging(cpu, yielding, ran)`** counts `ran` first, as `account` would, under the lock it takes to choose (`account_locked`, `account`'s body). Only the first choice gets the time: `schedule_as`'s retries (a busy queue lock) pass None.
  - Other CPUs now see the new virtual time and the choice under one lock hold, never between the two. Before, another CPU could take the lock in the gap and see the time counted but the choice not yet made. Both orders were already possible, so nothing relied on the gap.
- **`publish_current` writes a field only if its value changed.**
  - Only this CPU writes these fields, under its own lock (`publish_current`, `account_locked`, and the store before idling in `pick_next_as`). So the load reads its own last store, and a skipped store is one no reader can tell from a store of the same value.
  - `running_key` is always written, last as before. A thread that keeps the CPU renews its deadline there, and as an `xchg` it keeps `publish_current` the full barrier it was for whatever follows.

## Bugs

None found in this change. One error of mine was fixed before committing: `publish_current`'s comment first said another CPU may store `idling`. Every writer was listed (`grep` of the stores in sched.rs): all are this CPU under its lock. The comment now says so.

## Tests

- **New host test** `time_counted_in_the_choice_is_counted_as_account_counts_it`:
  - Two schedulers run the same eight steps: three fair threads (two at priority 0, one at 5), with ticks and yields and slices from 0 to 40 ms. One counts with `account` and then chooses; the other uses `pick_next_charging`. They must make the same switches, give each thread the same virtual time, and publish the same floor, key, current thread and idling.
  - Then a thread alone keeps its CPU at a yield, and the floor it publishes is its virtual time after the slice.
- The kernel's host tests: 662 pass, the new one included (`cargo test --lib --target x86_64-unknown-linux-gnu`); the scheduler's alone: 84.
- `cargo check`: x86_64, AArch64 and LoongArch clean, no warnings. RISC-V fails only on an embedded C program (`build/c-riscv64/ctls`) that a fresh tree hasn't built.

## What is still missing

- **The gain is not measured yet.** By count it removes one lock round trip and up to four `xchg` per switch, perhaps 100-200 cycles (35-70 ns at the 2.9 cycles a nanosecond of `TAAJ_CPU=host`). Tonight's run of `schedbench64-test` will show the yield on 1, 2 and 4 CPUs against sched-32's 798/332/341 ns.
- The rest of the pass: the trace point, `timer_resume_ticks`, the clock read, and the `leaving` flag's `SeqCst` store and release. Each is small; stamps around them would say which to take next.
- The lazy vector registers (XSAVEC already skips parts in their initial state): only after the above is measured.

## The goals

- **Microkernel:** nothing moved into or out of the kernel; the same policy, with fewer writes to shared lines.
- **Fast:** fewer barriers and one lock fewer on every switch, on every CPU.
- **Portable:** the change is in the scheduler's common code. On AArch64 a `SeqCst` store is `stlr`, cheaper than an `xchg`, so less is saved there, but nothing is lost.

## Testing note

Tonight, with the batch: `schedbench64-test` (the yield, handoff and wake lines against sched-32's), `smp64-test`, `boot64-test`, `aarch64-test` (the scheduler's self-tests on four CPUs), `suspend64-test` (threadcheck after a wake) and `kernel64-test` (the host tests). Results are added here before a merge.
