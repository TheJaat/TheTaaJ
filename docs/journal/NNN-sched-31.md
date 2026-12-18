# The choice and the charge taken apart: the own queue looked at once (sched-31)

*Journal entry #NNN · MaK-WSL/sched, the night of 2026-12-17 to 18. K252's rest (the night list's item 2) and K254's (item 14): tick-keep-1 left "the choice itself (0.3-0.5 us), the charge (0.1-0.2 us)". On `tick-keep-1` (fdb3ab73d, TheKernel f4f91b8).*

## Why

tick-keep-1 took the timer write out of a wake-up's path. Left between "the scheduler is entered" and "the next thread is chosen" were the choice and the charge of the leaving thread's time. sched-9's candidates for K254 (lazy FPU, XSAVEOPT, XSAVEC, PCIDs) were dealt with by sched-15, sched-16 and switch-measure-1. Its last line, "the scheduler's choice and its lock, shorter: needs a measure inside the kernel first", is this. So K252's rest and K254's rest are one step.

## Measured: the choice in parts

A throw-away kernel (TheKernel 8e08a27, never pushed) stamped `schedule_as` and `pick_next_as` with the TSC. It printed medians of 64-cycle buckets every 2048 switches from a program thread to a program thread. `schedbench64-test`, KVM, `TAAJ_CPU=host` (about 2.9 cycles a nanosecond), the medians of each boot's lines:

| cycles (median) | 1 CPU | 2 CPUs | 4 CPUs |
|---|---|---|---|
| S1-S2: `charge` (the leaving thread's time) | 320 | 320 | 384 |
| S2-S3: the whole choice | 576 | 896 | 1024 |
| - P0-P1: the CPU's lock | 64 | 64 | 64 |
| - P1-P2: `choose`, the queues looked at | 128 | 384 | 480 |
| - P2-P3: `switch_to` | 128 | 128 | 192 |
| S3-S4: `tell_idle_cpus` | 192 | 256 | 320 |
| S5-S6: after the choice, before CHOSEN | 128 | 192 | 256 |

So the choice grows with the number of CPUs, and the growth is P1-P2: looking at what each other CPU's queue has. On one CPU it is 128 cycles. With one other CPU it is 384.

**The guess tried, and not kept.** `Cpu::head`, the key each CPU publishes and every other CPU reads at every choice, shares a 64-byte line with `current`, `running_key` and the floors. The owner writes those at each of its switches. A host test printed the offsets: `head` 904, `waiting` 912, `current` 920, `floor_queued` 936, `floor_running` 944, `running_key` 952. A second throw-away kernel (b0a4c50, never pushed) gave `head` a line of its own, written only when it changed:

| cycles (median) | 1 CPU | 2 CPUs | 4 CPUs |
|---|---|---|---|
| P1-P2 before | 128 | 384 | 480 |
| P1-P2 with `head` alone on its line | 128 | 384 | 448 |
| S2-S3 before | 576 | 896 | 1024 |
| S2-S3 with it | 512 | 896 | 960 |

No change on two CPUs, and a small one on four. The other CPU's `head` changes at its own switches when its queue does, so reading it misses wherever it lives. Not kept: 64 bytes a CPU and a branch, for nothing measured.

**The charge** is 320-384 cycles (0.11-0.13 us). That is the process's CPU time (an atomic add), the fair share and budget (`account`, under the CPU's lock), the speed governor's busy time, and a scheduling context's budget. `account` takes the CPU's lock, and `pick_next_as` takes it again right after. Folding the two into one lock would save an uncontended lock, 32-64 cycles (P0-P1 above). But it changes the tick's path too, which charges without choosing. Not done: the saving is under 0.02 us, and the change is in the path every switch and tick takes.

## What changed (TheKernel)

- **`Scheduler::choose` looks at its own queue once** (`sched.rs`). It ran `best_for` on this CPU's queue at the start of every round of its loop and once more after the loop: two looks per switch at least. The queue is under this CPU's lock all the while. Nothing in the loop changes it: a thread taken from another queue is returned at once, and one from this queue is taken only after the loop. So the first look's place is still right at the end. A comment says why.

## Bugs

1. **K98's check failed now and then with every call charged right** (threadcheck's, not this change's: the measure on the base was the same).
   - **Evidence:** the first `thread64-test` at this branch: `a client on 5 ms in 50 made three calls of 10 ms in 250 ms: the server's time was not all charged to it (K98)` (the bound is 270). The same 250 is in sched-7's entry 371 and test-day-fixes' night logs. Six reruns gave 300 (three here, three on tick-keep-1).
   - **Looking:** a throw-away probe (never pushed) logged when the client started and when each call came back, on the context's clock. Round 19, 4 quiet runs and 4 with all 16 host CPUs busy:
     - the client always started 17-81 us after the context was made: not the start;
     - it came back at 100, 200, 300 ms, or at 50, 150, 250, or a mix (50, 200, 300; 100, 200, 250), quiet or loaded.
   - **Two wrong guesses, measured away:**
     - The start delay before the clock: the probe above.
     - The answer waking the client before the server's last work was charged (at its next receive, `served`). A kernel change charging a serving thread before it sends (never pushed) changed nothing: still 50 on 4 of 10 runs, once 252 in all. Taken out again.
   - **Cause:** the kernel is right; the check sat on an edge.
     - A budget is paid in whole periods. A client back from a call waits until the refill that pays what it owes and leaves it something (`Budget::throttled_until`: owed / capacity, rounded down).
     - Interrupt time is charged to nobody (`threads::charge`), so a call of 10 ms of work is charged a few us less. The client owes just under 5 ms, is let out at the next refill, and the three calls take 250 ms. Charged 10 ms or a hair more, they take 300.
     - The kernel's `Budget`, line for line in Python, with threadcheck's three calls: charged 10.000 ms each, back at 100/200/300; 1 us less, at 50/150/250 - the probe's two patterns exactly.
   - **Fix** (threadcheck): the server's work is 12.5 ms a call (`SERVED_US`), and the bound 330 ms.
     - 7.5 ms is owed after each call, half way between two refills.
     - The same simulation, every mix of three calls: charged anywhere from 12.0 to 12.6 ms each, 350 ms every time.
     - Any call charged three quarters of its work or less: 300 ms or less.
     - With 10 ms no bound could tell the two apart: calls charged right gave 250-300, and one charged half also reached 250.
     - The comment above `SERVED_US` says why it is not 10.
   - **Proof:** the boots below - `thread64-test` and `aarch64-thread-test`, each run several times, say 350 every time.

## What is still missing

- The choice's growth with CPUs is the reads of other CPUs' published keys, about 100-250 cycles each where the other CPU is switching. A global order (the most important thread first, on any CPU) needs them. A cheaper summary, such as one word for "is there anything better than level L anywhere", would trade exactness for speed. That is a design change for its own item, after measuring how often the scan finds something.
- The charge's double lock, above.
- The switch itself, against Linux's 84-106 ns: switch-measure-1's numbers stand. The choice is 0.2-0.35 us of a 0.44-0.50 us yield here (schedbench, 2 and 4 CPUs).

## The goals

| Goal | Kept, and how |
|---|---|
| The microkernel's line | Nothing new in the kernel: the same choice with one look fewer |
| Correctness | The same thread is chosen: the place found first is the place taken. 83 scheduler host tests and the kernel's 658 pass |
| Security | Nothing changes in what a thread may run on, or in who may see what |
| Speed | One `best_for` fewer per switch (a bit scan and a look at a level's first entries). Measured within the run-to-run spread, so not claimed as a gain |

## Testing note

Host: `cargo test --lib` in `kernel/kernel64` (658 tests, 83 of them `sched`). The kernel checks for x86_64 and AArch64 with no warning.

Boots, on this machine under the test lock (TheKernel c8110d2):
- At the first commit (c8ac02ea): `smp64-test` passed in 91 s, `schedbench64-test` 98 s, `aarch64-thread-test` 136 s and `aarch64-test` 129 s. `thread64-test` failed on bug 1.
- Then `thread64-test` three times here and three times on tick-keep-1 (fdb3ab73d, TheKernel f4f91b8): all passed, K98's measure 300 ms on both.
- At bug 1's fix (408b9230): `thread64-test` three times (56, 47, 48 s) and `aarch64-thread-test` twice (119, 38 s), K98's measure 350 ms each time (349 once on AArch64). Then `smp64-test` 28 s, `schedbench64-test` 97 s and `aarch64-test` 125 s: all passed.

To measure the parts again: the stamps are in TheKernel's scratch commit 8e08a27 (`sched.rs`'s `pick_stamp`, `threads.rs`'s `ch`), not pushed. They print `[experiment] choosing, program to program, 2048 (median/90% cycles)` in `schedbench64-test`'s logs.
