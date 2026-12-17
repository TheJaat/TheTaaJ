# K257: the saver profile packs woken threads onto awake cores (sched-29)

*Journal entry #NNN · MaK-WSL/sched, the night of 2026-12-16/17. On main (089c935f6). K257 asks for "energy-aware placement: with little work, keep it on few cores so the rest sleep deeply". sched-10 left a hook for it (`Scheduler::set_energy_saving`, packing a woken thread onto a core already awake), with its host test, but nothing called it. It was the kernel's one standing build warning. This entry turns it on under the saver profile and fixes a bug the hook would have had on most machines.*

## What changed

- **The placement follows the power profile** (`energies::set_profile`). When the profile in force becomes the saver (chosen, on battery under `auto`, or a thermal zone asking for passive cooling: `energy::effective`), the scheduler packs. When it leaves the saver, the scheduler spreads again.
  - **Packing:** a woken thread takes an idle hyper-thread beside a busy one before it wakes a whole idle core, so the other cores stay in their deep C-states.
  - **The cost:** the threads packed so run slower, since two share a core. That is what the saver trades: it already keeps the CPU slow and the screen off sooner.
  - **The log:** each change is said once, after `STATE`'s lock (which holds interrupts off):
    - `[sched] the saver profile: a woken thread takes an idle hyper-thread of an awake core before it wakes a whole core`;
    - `... no CPUs share a core here, so threads are placed as before`;
    - `[sched] the saver profile ended: woken threads spread over idle cores again`.
- `Scheduler::cores_shared` and `threads::cores_shared` (the scheduler's `smt`): for the log line.
- `top-test.sh`:
  - the PC's boot is one core of two hyper-threads (`-smp 2,sockets=1,cores=1,threads=2`). The kernel must read it (`[smp] topology: 2 CPUs on 1 cores`) and pack under `profile saver`.
  - the AArch64 boot (`-smp 2`, no shared cores) must say the placement stays as before;
  - both must spread again at `profile auto`.
- **The kernel builds with no warning now**, on all four architectures: `set_energy_saving` has a caller.
- A doc comment fixed: `core_of`'s two lines sat on top of `set_energy_saving`'s.

## Bugs

### Packing on a machine without hyper-threads never used an idle CPU

- **Evidence:** a new host test, `saving_energy_without_hyper_threads_a_woken_thread_still_takes_an_idle_cpu`. Two CPUs, no cores set, saving on; a runs on CPU 0, and b blocked on CPU 1, so CPU 1 is idle. Woken from CPU 0, b must go to CPU 1. Before the fix no CPU was interrupted at all (`left: 0, right: 2`), and b waited in CPU 0's queue.
- **Cause:** `offer_from`'s first pass skips a CPU when `core_idles(c) == pack`. Without hyper-threads `core_idles` is always true, so with `pack` on, every idle CPU was skipped. The second pass, which would take any idle CPU, runs only when `smt` is set, so it never ran.
- **Why it had not been seen:** nothing turned packing on until this entry. Had the saver turned it on as it was, every machine without hyper-threads (QEMU's default, most ARM boards, many laptops' E-cores) would have had woken threads waiting while other CPUs slept: slower, and no energy saved.
- **Fix:** `pack` is `smt && saving`. Without cores of more than one CPU there is nothing to pack onto, so the placement is as before.
- **Proof:** the test fails before and passes after. All 647 host tests pass (644 run, 3 ignored), and so does the SMT packing test of sched-10.

## Not done, and why

- **Packing without hyper-threads** (queueing on a busy CPU rather than waking an idle one) is a different policy: it trades latency for sleep on every machine. It needs K247's per-process wake counts, to choose only threads that wake often for little work, and a measurement on a real PC (QEMU counts no energy). Left in K257's row.
- **Linux's comparison:** Linux dropped its `sched_mc_power_savings` knob (3.5) and packs through EAS only on asymmetric (ARM) machines with an energy model. TheTaaJ's step is the same in spirit as the old knob, limited to the saver profile.

## The goals

- **Energy:** under the saver, a lightly loaded machine with hyper-threads keeps whole cores idle longer.
- **No regression:** off the saver, and on machines without hyper-threads, the placement is exactly as before (the host tests of K256 unchanged).
- **The microkernel's line:** the policy stays in the kernel's scheduler. The power service only chooses the profile, as before.

## Testing note

Kernel host tests: 644 passed, 3 ignored (647; one new). Builds for x86_64, aarch64, riscv64 and loongarch64 with no warning. Under KVM: `top64-test` (also under TCG), `aarch64-top-test`, `thermal64-test`, `smp64-test` and `riscv64-test` passed.
