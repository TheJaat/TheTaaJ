# A thread on its last CPU: not needed, and entry 129's unfairness explained

*Journal entry #NNN · a finding, MaK-WSL/sched's K101 of 2026-11-30 - the scheduler unchanged; one host test added. Written on MaK-WSL/sched.*

## Why

K101 was half done in entry 129: a woken thread goes back to its idle last CPU. What was left was keeping a running thread on its CPU among equals: a CPU takes from its own queue first. Entry 129 tried that and took it out. In `schedbench`'s "fair", four busy programs on two CPUs got 819, 837, 839 and **1497** ms, and no host test reproduced it (its bug 1). The item said: reproduce that first.

The user's decision, after the measurements below: merge the findings and the test, **not** the rule. Main's rule (the thread that joined first, from any queue) already keeps balanced threads on their CPUs in the kernel, so the rule would be scheduler code for a gain nobody measured.

## What was found

**Entry 129's bug 1, explained.** I put the rule back ("own queue first among equals") behind a switch, and counted in the kernel. Under KVM it was fair every time. Under TCG, two CPUs, it was unfair in 2 runs of 25: 664, 1956, 674, 657 ms and 679, 660, 658, 1952. (Since K193 it is rarer than entry 129's "every time".) Counters printed once a second caught it in run 18 of a third loop:

- CPU 1 ran busy threads 505, 506, 507 in turn, two of them always waiting in its queue.
- CPU 0 ran busy thread 508. Its queue held threads 250, 255 and 261 - services, which CPU 0 wakes all the time, and which block again at once.
- Neither CPU ever found its own queue empty, so neither ever looked at the other's. 508 kept CPU 0 except for the services' moments; the three shared CPU 1.

The split of three and one comes from where the programs happen to wake at the start. The services keep it in place. That is why the host tests of entry 129, which had no services, never failed.

`busy_threads_share_the_cpus_though_services_keep_one_queue_never_empty` (kernel/kernel64/src/sched.rs) is that case on the host. Four busy threads start three and one. Two services are woken on CPU 0, one at each tick, and block as soon as they run. Under the own-queue-first rule it fails: 2000, 667, 667, 666 ticks. Under main's rule it passes: 1000 each. It stays, so that a later change to choosing cannot fall into this again.

**Main's rule already keeps threads on their CPUs.** I counted, in the kernel, where each CPU took its next thread from during "fair" (one second, KVM):

| | main: own queue / another's | the rule below: own / another's |
|---|---|---|
| 2 CPUs, 4 busy | 134 / 25 | 136 / 23 |
| 4 CPUs, 4 busy | 81 / 180 | 76 / 173 |

The CPUs' ticks come in a steady order, and the thread that joined first is then mostly the CPU's own. The takes from other queues are mostly woken services, which have no cache to keep. A host test with the CPUs' ticks in random order moved a thread at 952 of 1950 turns under main's rule, against 0 under the rule below. The kernel does not tick that way.

## The rule, for when a need is shown

Written down in case a workload with a large working set per thread shows main's rule moving threads at a cost. It took three tries:

1. **Own queue first among equals, unless another queue's first joined a slice or more earlier.** This fixed entry 129's case. But under KVM, with every CPU busy at nice 0, a woken thread waited a whole slice behind a CPU's own busy thread: `loaded0` on two CPUs gave medians of 18523, 19169, 19267, 11744 and 4434 us, against main's 15696, 256, 549, 204 and 1956 in the same hour.
2. **Only between warm threads.** An entry is warm if it gave way on this queue's CPU when its slice ran out, so its data is there. Woken, new or moved threads are cold, and taken in the order they joined. Each queue publishes whether its first is warm, beside its key. `loaded0` came back to main's range (12188, 411, 1863, 2226, 12252). But five busy threads on two CPUs, split three and two, stayed 1000, 1000, 667, 667, 666. The CPUs' slices ended a tick apart, so when CPU 0 chose, the other queue's first had joined only one tick before its own, though it would wait a slice longer.
3. **Also when the other queue has more waiting.** Another queue's warm first wins if it joined first and either its queue is longer than this one, or it joined a slice or more earlier. The slice bound covers a CPU held by a more important thread, whose queue does not move. The join stamp was the tick, in the upper 36 bits, then the order of joining, in the lower 20.

The third passed every host test: four new ones, each failing when its part of the rule is taken out, and all 266. Under TCG, 20 of 20 two-CPU runs were fair (984-1003 ms each). Against main, alternated, three times each under KVM, every `schedbench` number was within the spread of the runs. `scale8` on four CPUs was 3.25, 3.03 and 3.07 against 3.38, 3.26 and 3.15 - possibly 4% lower, but runs of the same code today ranged from 2.37 to 3.49.

## Bugs

**1. Entry 129's bug 1: one busy program kept a CPU nearly to itself under "own queue first"** (entry 129; explained here).
- **Evidence:** the counters above: queues of 2 and 2, CPU 1 choosing 137 times a second, taking nothing from CPU 0's queue.
- **Cause:** services woken on CPU 0 kept its queue from emptying, and a CPU looked at other queues only when its own was empty.
- **Fix:** none needed on main, whose rule takes the one that joined first. The host test above guards it.
- **Proof:** the test fails under that rule (2000, 667, 667, 666) and passes on main (1000 each).

**2. In my first try, a woken thread waited a whole slice with every CPU busy** (found by comparing `schedbench` with main, five runs each, alternated).
- **Evidence:** `loaded0` on two CPUs, above.
- **Cause:** the rule preferred a CPU's own busy thread over a woken one in another queue that had joined earlier.
- **Fix:** try 2 - warm threads only.
- **Proof:** five runs, back in main's range. Not merged.

**3. In my second try, five busy threads on two CPUs did not share** (found by a host test written for it).
- **Evidence:** 1000, 1000, 667, 667, 666 ticks.
- **Cause:** with the slices a tick apart, a comparison of join ticks sees a tick where the wait differs by a slice.
- **Fix:** try 3 - the queue's length counts too.
- **Proof:** the test passes. Not merged.

## How I checked it

- **`cargo test` of the kernel library:** 263 tests, 1 new.
- **`schedbench64-test`:**
  - the rule's three versions and main, under KVM, alternated;
  - two-CPU loops under TCG (25 runs with "own queue first", 20 with each later version);
  - counters in the kernel, which are not committed.
- **`make test64`, under KVM:** all passed but four: `aarch64-pages-test` (the steps did not all run), `aarch64-tcc-test` (fs silent for 4 s), `aarch64-test` (the "modern" boot's disk line missing) and `tcp64-test` (a closed port not refused). The machine's load averaged 9 over that time; other sessions were busy.
  - The kernel that boots is main's: the commit adds only a `#[cfg(test)]` test.
  - `make test64-again`, under the lock, with the load down to 2: all four passed.

## What is still missing

- **Evidence of a cost.** No benchmark here has threads with a working set big enough for a move between CPUs to cost time. If one shows main's rule moving such threads, the rule above is the start.
- **K192, the cross-CPU wake under KVM,** was to come after K101. It does not depend on it.

## Testing note

```
make kernel64-test
```

| Look for | You should see |
|---|---|
| the output of `cargo test --lib` in kernel/kernel64 | `busy_threads_share_the_cpus_though_services_keep_one_queue_never_empty ... ok` |

Automated: `make kernel64-test`, `make test64`.
