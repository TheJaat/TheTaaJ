# Threads placed by core kind on a hybrid CPU: background to efficiency cores, the rest to performance cores (hybrid-place-1, K255)

*Journal entry #1005 · MaK-WSL/sched, 2026-12-18. On `main` (TheKernel de6d596). TheKernel: kernel64/src/sched.rs, threads.rs, arch/x86_64/smp.rs.*

## Why

K255 is fast and slow cores. Intel's hybrid CPUs, this PC's i7-13620H among them, have performance cores ("Core") and efficiency cores ("Atom"). sched-10 read each CPU's kind (CPUID 0x1A, `topology::core_kind`), and x86's `topology()` kept and said them, but nothing told the scheduler. A woken thread went to whichever idle CPU came next in order, so work someone was waiting for could land on a slow core with a fast one idle, and background work could take a fast core.

## What changed (TheKernel)

- **The scheduler knows each CPU's kind:** `Scheduler::set_efficiency(cpu, efficient)` (`threads::set_efficiency`), and a `hybrid` flag, true only while both kinds are among the CPUs.
- **Placement (`offer_from`):** on a hybrid CPU, a first pass offers the thread only to idle CPUs of its kind, in the order as before (this CPU, its last, its node, the rest; idle cores before idle siblings). Then every idle CPU is tried, exactly as before.
  - A background thread (priority 19, the BACKGROUND level) wants an efficiency core.
  - Any other (real-time, fair) wants a performance core.
  - So urgent work starts on a fast core whenever one idles; background work leaves those free; and no thread waits for its kind while another CPU idles.
- **Not hybrid** (every CPU but a hybrid one, QEMU and KVM included): one pass, the old order, nothing changed.
- **x86's `topology()`** now tells the scheduler each CPU's kind it already read. A kind not known counts as a performance core, as `performance_first` ranks it. The boot line says the policy.
- **Unchanged:** taking a CPU from a less important thread when none idles, and the choice each CPU makes from the queues.

## Bugs

None found. My second reading checked:
- that `hybrid` is judged over every CPU at boot (the kinds are set in CPU order, the last call sees them all);
- that an out-of-range `last` is guarded (`c >= count`, as `claim` does);
- that the old order is kept exactly when not hybrid.

## Tests

- New: `a_hybrid_cpu_places_threads_by_core_kind`. CPUs 0 and 3 performance, 1 and 2 efficiency, CPU 0 busy:
  - a default thread goes to CPU 3, not CPU 1 next in order;
  - a background thread goes to CPU 1;
  - with no performance core left idle, a default thread takes CPU 2 rather than wait.
  - It fails with the kind pass disabled (checked).
- New: `cpus_of_one_kind_keep_the_old_order` (all efficient, or none): the old order.
- The kernel's host tests: 656 pass. `cargo check`: x86_64 (only main's old `set_energy_saving` warning), AArch64, LoongArch clean.

## What is still missing

- **The real PC:** QEMU shows no hybrid CPU, so only the real PC (this one's i7-13620H, 6 P-cores with hyper-threads and 4 E-cores, under its own boot rather than a VM) shows the boot line and the placement.
- **Moving a thread later:** a fair thread that started on an efficiency core while every fast one was busy stays there until it next sleeps. Linux's misfit migration moves it when a fast core frees. Measure on the real PC first.
- **Which threads are background:** only priority 19 today. A policy for "wakes often for little work" (K257's energy saving, power-2's counts) could send those to efficiency cores too.
- **With idle-depth-1** (K157, origin/idle-depth-1, also in `offer_from`): both add passes before the old order. At merge, the kind pass goes outermost (kind first, then the shallowest idle state within it); the two compose.

## The goals

- **Fast where it matters, efficient elsewhere:** what someone waits for gets a fast core; background work uses the slow ones; nothing waits while a CPU idles.

## Testing note

Tonight: `smp64-test`, `schedbench64-test`, `boot64-test`, `aarch64-test`, `kernel64-test` (the host tests). No change is expected in QEMU (no hybrid CPU); the placement is proved by the host tests, and seen only on the real PC. Results are added here before a merge.
