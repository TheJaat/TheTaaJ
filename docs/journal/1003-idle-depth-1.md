# A woken thread goes to the idle CPU in the shallowest state first (idle-depth-1, K157)

*Journal entry #1003 · MaK-WSL/sched, 2026-12-18. On `main` (TheKernel de6d596). TheKernel: kernel64/src/sched.rs, threads.rs.*

## Why

K157's idle loop (idle-loop-1, entry 692) sleeps each idle CPU in the deepest C-state the firmware's `_CST` allows for the time to its next timer. But when a thread is woken, `offer_from` picked an idle CPU by order alone: this CPU, the thread's last (K101), then the next ones round from the waker. One CPU may be in C1E (an exit of a few microseconds) and the next in C6 (a couple of hundred, its caches flushed). Taking the next in order woke the deep one: the thread started later, and a CPU that had paid to go deep was pulled out of it. idle-loop-1 lists this as left: "Placement (K99) does not know an idle CPU's state yet." Linux's idle-CPU choice weighs the same thing (the shallowest idle CPU, by exit latency).

## What changed (TheKernel)

- **`Cpu::idle_exit_us`** (sched.rs): while a CPU sleeps in an mwait state, that state's exit latency in microseconds, from the checked table; 0 awake, or in a halt (C1, the shallowest). `Scheduler::set_idle_exit` sets it. The idle loop (threads.rs, `IdleHere::halt`) sets it just before `mwait` and puts 0 back as soon as the sleep ends. It's a hint only: a stale value costs a wake from a deeper state than needed, nothing else, so it needs no lock.
- **`offer_from`** still tries this CPU and the thread's last first, whatever their state (K101: the thread's data may be in that cache). Then, among the rest, the shallowest first:
  - one scan finds the least and greatest exit latency among the allowed idle CPUs;
  - if they differ, the CPUs at the least are tried first, in the old order, then all in the old order;
  - if they're alike (no table, as in QEMU and KVM, or every CPU in the same state), there's one pass in the old order, exactly as before.
  - Claiming is unchanged (the compare-and-swap of `reschedule`), as are the SMT and energy passes (K256/K257) and the NUMA order.
- **Cost:** when neither this CPU nor the last one could be claimed, one more scan of the CPUs' words (one load each) before the claims, and a second pass only when depths differ.

## Bugs

None found. The second reading of the diff found one gap, fixed before committing: `last` indexed the per-CPU array directly, where the code beside it guards it (`last.min(MAX_CPUS - 1)`, as for its NUMA node).

## Tests

- New host tests:
  - `a_woken_thread_goes_to_the_shallowest_idle_cpu`: CPUs 1 and 3 at 200 us, CPU 2 at 3 us. The first thread woken by CPU 0 goes to CPU 2 (the old order gave CPU 1), the next to CPU 1, and the scheduler stays consistent.
  - `idle_cpus_alike_keep_the_old_order`: every idle CPU at the same depth, so the next in order, as before.
- The kernel's host tests: 656 pass. `cargo check`: x86_64 (only main's `set_energy_saving` warning), AArch64, LoongArch clean.

## What is still missing

- **A boot that shows it:** QEMU and KVM give no `_CST`, so only a real PC (or thermal-test's fake SSDT with `-cpu host` under KVM, where mwait is offered) sets the word. Without a table nothing changes, which the second test proves.
- **Skipping the wake IPI for a CPU in mwait** (Linux's polling flag): idle-loop-1's other placement item, with its own race argument.
- **AArch64:** WFI has no depths, so the word stays 0 there.

## The goals

- **Fast wake-ups (K252) and energy (K157, K257):** a woken thread starts on the CPU that wakes soonest, and deep-sleeping CPUs stay asleep.
- **Portable:** the policy is common code; only the idle loop that knows mwait sets the word.

## Testing note

Tonight: `smp64-test`, `schedbench64-test`, `boot64-test`, `aarch64-test`, `kernel64-test` (the host tests). With no `_CST` in QEMU these show no change; the order is proved by the host tests. Results are added here before a merge.
