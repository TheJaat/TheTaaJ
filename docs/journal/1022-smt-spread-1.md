# Two busy threads on one core's two hyper-threads spread to a free core (smt-spread-1)

*Journal entry #1022 · MaK-WSL/sched, 2026-12-18 (K256, the user's "rapidly develop next workitems"). On main (TheTaaJ 63ee58680, TheKernel 0c2b8b6).*

## Why

K256's first clause: "not two busy threads on one core's two threads while a core is idle". sched-9 (entry 689) did it for a thread made ready: `offer`'s first pass takes an idle CPU whose whole core idles before an idle sibling of a busy CPU. Threads that are already running were never moved. An idle CPU takes threads from queues; it never takes a running one. So two threads placed on one core's two threads while every core was busy stayed there when another core freed later, each at roughly half a core's speed, while a whole core slept. That happens on any PC with hyper-threads: a build's compilers start while everything is busy, and the other jobs then end.

K256's other two clauses are already built:
- CPUs taken offline and back: sched-24, sched-25, sched-26.
- A woken thread preferring its NUMA node: sched-10.

Memory placed by node needs the frame allocator, which is `memory`'s (TheJat-WSL), so it is not here.

## What changed (TheKernel, `kernel64/src/sched.rs`)

- **`spread_wanted(cpu, affinity)`** decides whether the thread on `cpu` should leave. It does when:
  - the CPUs share cores (`smt`) and energy saving is off (K257 packs on purpose);
  - a sibling of `cpu` is busy, meaning running or claimed to run;
  - some CPU the thread may run on is online and its whole core is free, meaning every CPU there is idling and claimed by nobody.
- **`tick_slice`:** at the end of a slice with nobody waiting, where it used to give a fresh slice, the CPU sets its new `spread` flag and asks itself to choose if `spread_wanted` holds.
- **`pick_next_as`** clears `spread` and, if it was set, calls `spread_wanted` again under the CPU's lock. If it still holds, the thread may not stay (`may_stay` false). That is the path a thread no longer allowed on its CPU already takes: requeued, then offered. `offer`'s first pass passes over this half-busy core and claims a CPU of the free one, then interrupts it, and that CPU takes the thread from this queue. This CPU idles, or runs whoever turned up meanwhile.

Why these choices:
- **Only at a slice's end:** it is the existing point where a thread is looked at with nobody waiting, so a busy machine's switches do no new work.
- **"Claimed by nobody":** if two siblings look at once, both could pick the same free core and end up as siblings again, swapping cores at every slice. The first to move claims a CPU of the free core, so the second finds it taken and stays.
- **Only one thread moves:** once one sibling leaves, the other's core is half idle, and it stays where it is.

## Bugs

None found in my second reading of the diff. It checked:
- the flag is cleared at every choice, so a stale one can't move a thread later;
- the look under the lock catches a free core taken between the tick and the choice (tested);
- the thread taken is the one the offer gives, through the existing requeue and steal path, so no new lock order;
- `from.idle` excluded: an idle thread never "spreads".

## Tests

- **`busy_siblings_spread_to_a_free_core_at_a_slice_end`:** two cores of two threads; a and b on core 0's two threads before core 1's CPUs arrive.
  - At the end of a's slice, CPU 0 lets a go, a free core's CPU (2 or 3) is interrupted and takes a, and b keeps CPU 1.
  - Then at the end of b's slice nothing happens: its sibling idles now.
- **`busy_siblings_stay_when_saving_energy_or_no_core_is_free`:** nothing moves when:
  - energy saving is on;
  - a CPU of the free core is claimed;
  - a may run only on core 0;
  - the ask went stale: core 1 is claimed between the tick and the choice, and a stays.
- **Mutations:** each of these fails a test: no trigger, the claim ignored, no second look under the lock, energy saving ignored.
- **Totals:** 663 kernel host tests pass. `cargo check` is clean for x86_64, AArch64 and LoongArch (softfloat).

## What is still missing

- **The cost on very large machines:** `spread_wanted` checks each free candidate's core across the CPUs. That is at most (free CPUs) x (CPUs) loads, and it stops at the first free core. It runs only at a slice's end with nobody waiting and a sibling busy. If scale-2's 128-CPU runs show it, a per-core count would make it linear.
- **Memory by NUMA node:** this needs the frame allocator (`memory`, TheJat-WSL's): a proposal, not code.
- **A thread on an E-core moving to a free P-core** (hybrid-place-1's "not done") is the same shape and could use this path. It's left until the real PC has been measured.

## The goals

- **Speed:** a whole core per busy thread when there is one, not half a core each.
- **The microkernel:** one policy decision in the scheduler, with no new call and nothing new for programs.
- **Robustness:** no swapping back and forth (the claim), and no move on stale information (the second look).

## Testing note

The boots: smp64-test, schedbench64-test, kernel64-test, boot64-test, aarch64-test. QEMU's default topology has one thread per core, so nothing should change there. To see the effect, run schedbench64 with `-smp 4,threads=2` (`SCHEDBENCH_SMP` if the script takes it) and two CPU-bound loops started while two others run, then ended. The loops should end on separate cores: `cpus` shows each on a CPU of its own core.

Overlap: the pushed, unmerged sched-34, scale-2, idle-depth-1, mwait-poll-1, hybrid-place-1 and energy-pack-1 also change `sched.rs`. This branch touches `tick_slice`, `pick_next_as`'s `may_stay` line, the `Cpu` struct and a new function. idle-depth-1 and hybrid-place-1 change `offer`'s order, and their first pass still prefers a whole idle core. A merge should keep both.
