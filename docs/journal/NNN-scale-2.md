# A choice looks only into the queues with a thread waiting (scale-2, K258)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-18 (K258, the user's "keep developing next"). On `sched-34` (TheKernel 4462908). TheKernel: sched.rs, smp.rs.*

## Why

scale-1 (2026-12-17) measured a yield getting 1.2 ns slower for each CPU there is. Each choice (`choose`) read every other CPU's published `head`, one cache line each, to find the best waiting thread. At 128 CPUs that is ~150 ns, about half of today's whole yield, and every line it reads is one another CPU writes. Linux looks at other CPUs only when balancing; the choice here keeps looking at every switch (that's how a woken thread is never left behind an idle CPU), but it needn't read the CPUs whose queues are empty.

## What changed (TheKernel)

- **`Scheduler::queued`**, an `AtomicCpuSet`: the CPUs whose queue has a thread waiting. Four words for 256 CPUs, one cache line.
  - Kept by `publish`, under the queue's own lock, right after `head` (both SeqCst). So it follows `head` exactly, and the invariant check now asserts it does.
  - Written only when a queue goes empty or stops being empty, not at every publish, so the one shared line isn't written at every switch.
- **`choose`** judges only the CPUs in `queued`, plus the queues it already looked into this time (their findings stand). A CPU not named counts as EMPTY, as its `head` would have said. The same set is used for `beaten`, the check that another queue might still have better.
- **`someone_waiting_for`** (a tick's question) looks only at the queues named.
- **Unchanged:** a CPU added, or brought back online, still scans every `head`. Those are rare, and nothing there is per switch.
- `AtomicCpuSet::remove` (smp.rs), the counterpart of `insert`.

**Why wake-ups stay safe ("Nobody sleeps with work waiting"):** a waker publishes the queue it put the thread in (head, then the bit) before it looks for an idling CPU to offer to. A CPU about to idle stores `idling`, fences, then chooses once more, reading `queued`. Both sides' stores come before their loads (SeqCst, and the bit is a read-modify-write), so either the waker sees the CPU idling and offers, or the CPU sees the bit. This is the pairing `head` had, moved onto the bit.

## Bugs

None found in this change. The first version of the new test took the scheduler's host tests from 7 to 60 seconds: `check_consistent` looks at all 130 CPUs, after every one of 20 000 steps. It now runs 5000 steps.

## Tests

- **New:** `randomized_on_130_cpus_with_the_queued_set`. 300 threads on 130 CPUs (three words of `queued`, the last partly used) sleep, block, wake and are chosen at random for 5000 steps. Every invariant is checked after each step, including that `queued` follows every queue. Threads must have run on CPUs in each of the three words, and on more than half the CPUs.
- The kernel's host tests: 663 pass (sched-34's and this one's included).
- `cargo check`: x86_64, AArch64, LoongArch clean, no warnings.

## What is still missing

- **Measured tonight:** `schedbench64-test` on 1, 2 and 4 CPUs should show no loss; scale-1's 16/64/128-CPU run should show the yield no longer growing with the CPU count. That needs scale-1's boots (`SCHEDBENCH_CPUS="16 64 128"`), which take long under KVM; a run is in the testing note.
- The other per-switch costs that grow with CPUs, if any are left after this, will show in that run.

## The goals

- **Fast at scale:** a switch's cost no longer grows with the CPUs that have nothing waiting.
- **Microkernel, portable:** the same policy, in common code, on every architecture.

## Testing note

Tonight, with the batch: `schedbench64-test` (1, 2, 4 CPUs), `TAAJ_CPU=host SCHEDBENCH_CPUS="16 64 128" make schedbench64-test` for the scale (scale-1's numbers to compare), `smp64-test`, `boot64-test`, `aarch64-test`, `kernel64-test`. Results are added here before a merge.
