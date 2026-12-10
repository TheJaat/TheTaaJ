# Where CPUs sit: AArch64's cores, NUMA nodes from the SRAT, hybrid CPUs seen; the SMP self-test's patience (sched-10, K255/K256's next steps, K258 measured)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-09, at night. On `sched-9`.*

## What was done

- **`kernel64::topology`** (new, host-tested): no hardware is touched here, so all of it runs on the host.
  - `mpidr_core`: a CPU's core from its `MPIDR_EL1`. With the MT bit, Aff0 is the thread and the core is the affinity above it; without it, each CPU is a core.
  - `core_kind`: a hybrid x86 CPU's core kind from CPUID 0x1A, performance or efficiency.
  - `performance_first`: the placement order for such a CPU.
  - `Srat::parse`: ACPI's SRAT. It reads local APIC, x2APIC and GICC processor affinity, and memory affinity; disabled entries are left out, and a cut entry ends the reading.
  - Four tests.
- **The scheduler (`sched.rs`):** each CPU has a NUMA node (`set_node`).
  - On a machine with more than one node, a woken thread prefers an idle CPU on the node where it last ran, because that is where its memory is.
  - With one node nothing changes: one flag, and the old order.
  - A test checks both cases: `a_woken_thread_stays_on_its_numa_node` (CPU 3 on b's node, against CPU 1 without nodes).
- **x86 (`arch/x86_64/smp.rs`):**
  - `numa(rsdp)` reads the SRAT after the CPUs join the scheduler, tells the scheduler each CPU's node, and says `[smp] NUMA: N nodes, ...`.
  - Each CPU notes its kind from CPUID 0x1A as it starts. Only that CPU can read its own, and only on a hybrid CPU (CPUID 7, EDX bit 15).
  - On a hybrid CPU the kinds are said in the log. Placement by kind is written (`performance_first`) but **not used yet**: there is no hybrid CPU here to measure on. QEMU shows none, and this host's CPU is not hybrid. Only the host test checks it.
- **AArch64 (`arch/aarch64/smp.rs`):** `topology` sets each CPU's core from its `MPIDR_EL1`, if the register says there are hardware threads.
- **The SMP self-test (`selftest/system.rs`):** waits up to 20 s, not 2 s, for every CPU to run a spinner, and says so when it took more than 2 s (Bugs, 1).

## Bugs

1. **The SMP self-test failed once on a busy host** (TheJat-WSL, 2026-12-09).
   - **Evidence:** `aarch64-test`'s `pages-16k-el2v3` boot said "threads did not run on every CPU", with CPUs `{0, 1, 2}` of 4. About 20 test processes were queued on the host. It passed on the rerun.
   - This is the same check as `K?-cpu2-idle`, which entries 283 and 315 saw twice and 60 boots did not reproduce.
   - **Cause:** the check gave every CPU 2 s of the guest's clock (200 ticks) to run one of the spinning threads. Under TCG on a loaded host, an emulated CPU can go unscheduled by the host for that long while the guest's clock moves on.
   - **Fix:**
     - The check is the same: every CPU must run a spinner. Only the patience is longer: 20 s, and it ends as soon as all are seen, so a normal boot is no slower.
     - A pass that took more than 2 s prints `[selftest] smp: every CPU ran a spinner only after N ticks (a busy host?)`, so a slow CPU is seen, not hidden.
     - A CPU whose wake-up is really lost (`K?-cpu2-idle`'s other explanation) never runs one, so it still fails.
   - **Proof:** see "How it was checked". The boots pass, and no slow line appears on this host when it is idle.

## K258: scaling

- The kernel's CPU sets (`CpuSet`) hold `MAX_CPUS` = 256 CPUs.
- **The system call ABI's affinity is a u64 mask.** `sched_setaffinity`, a process's `sched_affinity`, and `add_with`'s `affinity` all use it. So beyond 64 CPUs a thread can be held to "all", or to some of the first 64, but not to CPU 64 or above.
- That is the first limit on the way to 128 CPUs. It needs a new system call version (K153) with a longer mask. Written down; not done.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | On one node and without hyper-threads, placement is as before (one flag read). On a NUMA machine, a thread is kept near its memory |
| Portable | x86 (CPUID, SRAT) and AArch64 (MPIDR); the reading is in one host-tested module |
| Reliable | The self-test no longer fails on a busy host, and still fails for a CPU that never runs |
| Safe | SRAT entries are bounds-checked; a short or wrong table is ignored |
| Microkernel | Policy stays in the scheduler; nothing new in programs' reach |

## Not done

- **NUMA memory:** frames from the thread's node. The frame allocator has no nodes yet.
- **Placement by core kind** on a hybrid CPU (only a host test is possible here).
- **The device tree's `cpu-map`** on AArch64. `aarch64-test`'s machines have no hardware threads, so no topology line is expected there. Whether QEMU's `virt` sets MT with `threads=2` was not tried; if it does not, `cpu-map` is the way.
- **K257, energy-aware placement:** the policy hook is in.
  - `set_energy_saving` packs woken threads onto cores already awake, instead of spreading them onto idle cores. A host test checks it: `saving_energy_a_woken_thread_takes_a_busy_cores_idle_sibling`.
  - Off by default. Nothing turns it on yet.
  - Which threads it applies to (those that wake often for little work) comes from power-2's per-process wake-up counts. power-2's `threads.rs` and `process.rs` merge cleanly with this branch (`git merge-tree`). Using the counts waits for power-2 to be merged.
- **TheJat-WSL's requests from `ipc-fast-1`** (K251, for K254):
  - a direct switch for a call (`wake_and_wait`), switching straight to the woken thread without the run queue, keeping priority lending and budgets;
  - a trace point after the page-table switch.
  - Both are next in this lane.
- **Affinity past 64 CPUs** (K258, above).

## How it was checked

Under the lock, on this branch. The first three passed before the machine restarted at ~23:32 UTC (their logs, in `/tmp`, were lost); the rest ran after it.

- **`make kernel64-test`** passed, with the scheduler's 66 tests (3 new: NUMA, energy saving; the hyper-thread two from `sched-9`) and `topology`'s 4.
- **`make smp64-test`** passed.
- **`make schedbench64-test`** (1, 2, 4 CPUs) passed.
- **Hyper-threads:** `QEMU_ARGS="-smp 4,sockets=1,cores=2,threads=2" SCHEDBENCH_CPUS=4 SCHEDBENCH_CORES=2` passed. Yield 361 ns, busy wake to the same CPU/another/another idle 5/33/95 us.
- **NUMA**, a new check (`SCHEDBENCH_NODES`), two nodes of 256 MiB with CPUs 0-1 and 2-3, passed. The kernel said `[smp] NUMA: 2 nodes, 4 of 4 CPUs placed (0 MiB on node 0, 255 MiB on node 0, 256 MiB on node 1)`. Yield 373 ns; wake-to-run 52/130/185 us.
- **16 CPUs** (`SCHEDBENCH_CPUS=16`, K258) passed:
  - yield 362 ns; hand-off 9868 ns;
  - wake-to-run 55/123/137 us;
  - arithmetic speed-up 3.96x on 4 threads and 5.01x on 8. The host was running other tests at the time;
  - four busy programs got 1997-1999 ms each of 2 s;
  - a wake with every CPU busy: median 22 us, worst 816 us.
- **`make aarch64-test`** passed, every boot. No self-test said it was slow.

## Testing note

Copied from this entry's "How it was checked" above, so that `docs/testing-notes.md` has it:

Under the lock, on this branch. The first three passed before the machine restarted at ~23:32 UTC (their logs, in `/tmp`, were lost); the rest ran after it.

- **`make kernel64-test`** passed, with the scheduler's 66 tests (3 new: NUMA, energy saving; the hyper-thread two from `sched-9`) and `topology`'s 4.
- **`make smp64-test`** passed.
- **`make schedbench64-test`** (1, 2, 4 CPUs) passed.
- **Hyper-threads:** `QEMU_ARGS="-smp 4,sockets=1,cores=2,threads=2" SCHEDBENCH_CPUS=4 SCHEDBENCH_CORES=2` passed. Yield 361 ns, busy wake to the same CPU/another/another idle 5/33/95 us.
- **NUMA**, a new check (`SCHEDBENCH_NODES`), two nodes of 256 MiB with CPUs 0-1 and 2-3, passed. The kernel said `[smp] NUMA: 2 nodes, 4 of 4 CPUs placed (0 MiB on node 0, 255 MiB on node 0, 256 MiB on node 1)`. Yield 373 ns; wake-to-run 52/130/185 us.
- **16 CPUs** (`SCHEDBENCH_CPUS=16`, K258) passed:
  - yield 362 ns; hand-off 9868 ns;
  - wake-to-run 55/123/137 us;
  - arithmetic speed-up 3.96x on 4 threads and 5.01x on 8. The host was running other tests at the time;
  - four busy programs got 1997-1999 ms each of 2 s;
  - a wake with every CPU busy: median 22 us, worst 816 us.
- **`make aarch64-test`** passed, every boot. No self-test said it was slow.
