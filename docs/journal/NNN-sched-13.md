# An idle CPU never halts claimed (sched-13, K?-cpu2-idle)

*Journal entry #NNN · MaK-WSL/boot (Track D of the MaK-WSL/sched session), 2026-12-10. On `sched-12`. Boot tests: for the night (the day rule: develop only).*

## What was asked

K?-cpu2-idle (`docs/lanes.md`, `sched`): twice, AArch64's 4-CPU boot panicked "threads did not run on every CPU", with CPUs `{0, 1, 3}`. CPU 2 ran none of the self-test's four spinning threads in 200 ticks. That was entry 283, then entry 315, which suspected "an idle CPU ... claimed before it is interrupted, and passed over by later offers while claimed; its ticks are stopped". It was not reproduced in 60 boots. `sched-10` (not yet merged) raised the self-test's patience to 20 s, taking a stalled host to be the other explanation.

The coordinator's conditions, because nothing can boot today:
1. Change code only once the race is shown: by a step-by-step interleaving from the code, and ideally by a host test that fails before the fix and passes after. Otherwise, write the hypothesis and a night experiment.
2. For the night: the AArch64 4-CPU boot repeated (about 20 times) before and after, counting the CPUs that ran no spinner.
3. `suspend-2` (Track C) also changes `smp.rs` and `platform.rs`: stack on `sched-12` and note the overlap.

## What was found

The scheduler's offers (`sched.rs`: `offer_from`, `enqueue`, `requeue`, `ask`) and every mechanism path that follows them (`threads.rs`: `with`, `schedule`, `on_tick`, `on_tick_elsewhere`, `on_timer_early`) were read side by side. They are correct, and every claim is followed by `tell_idle_cpus`. The hole is in how the idle loop meets `schedule`'s last step.

The idle loop used to be:
1. empty the log queue;
2. look at `reschedule_pending`, with interrupts on;
3. `stop_ticks_while_idle`;
4. `wait_for_interrupt` (AArch64: `msr daifclr; wfi`).

An interrupt taken after step 2 runs `preempt_if_needed`, so possibly a whole `schedule`. That `schedule` ends with `tell_idle_cpus`, which collects the poke set and leaves out the CPU's own bit, "it is not halted, and chooses when it next looks". But after the interrupt, the idle loop does not look again: it halts.

**The interleaving, step by step from the code** (CPU 0 busy running thread 1; CPU 1 idle, its ticks stopped by K72; interrupts on in CPU 1's loop, as they are after its first interrupt):

| # | CPU 0 | CPU 1 |
|---|---|---|
| 1 | | idle loop: `reschedule_pending(1)` is false |
| 2 | thread 2 made ready: `enqueue` → `offer_from(ask)` claims CPU 1 (CAS `reschedule[1]` false→true, `pokes.insert(1)`); `tell_idle_cpus` sends the SGI | |
| 3 | thread 1 blocks: `pick_next(0)` takes thread 2 from CPU 1's queue | |
| 4 | | takes the SGI there, after its look: `preempt_if_needed` → `take_reschedule` true → `schedule` → `pick_next(1)`: `reschedule` cleared, nothing found, stays idle (`idling` still true); the retry loop's `take_reschedule` is false |
| 5 | thread 3 made ready: `offer_from(ask)`: CPU 1 idles, `reschedule[1]` false, so it is claimed again (CAS succeeds); `pokes.insert(1)` | |
| 6 | | `schedule`'s `tell_idle_cpus`: `take_pokes()` = {1}, its own bit, left out: nothing sent |
| 7 | `tell_idle_cpus`: `take_pokes()` is empty: nothing sent | |
| 8 | | returns from the interrupt past step 1: `stop_ticks_while_idle`, `wfi` |

- CPU 1 now sleeps with `reschedule[1]` true. No interrupt is coming, and its ticks are stopped.
- From now on every `offer_from` passes CPU 1 over: `claim` needs `reschedule` false, and the busy-CPU search skips a CPU whose `reschedule` is set.
- Thread 3 waits in CPU 1's queue until another CPU steals it. CPU 1 runs nothing until an interrupt of its own: a sleeper whose timer is CPU 1's, or nothing at all.
- In the SMP self-test, that is a CPU that never runs a spinner.

It needs no reordering of memory, so it can happen under TCG as well as on real CPUs. The window is a few instructions wide, and two offers must fall around it, as in a burst of `spawn` like the self-test's.

On AArch64 there was a second way in, only on real CPUs: no barrier between the claim (`reschedule` set) and the SGI. GICv3's SGI is a system register write (`ICC_SGI1R_EL1`), which no atomic orders. GICv2's is a Device-memory write, which a release does not order after itself. So the other CPU could take the interrupt and still read `reschedule` as false. Linux puts a `dsb ishst` (v3) or `dmb ishst` (v2) before the write. Under QEMU's TCG on an x86 host, the guest's stores are the host's, in order, so this did not cause the failures seen.

## What was done

- **`Scheduler::idle_round`** (`sched.rs`, in the library, host-tested) is one turn of the idle loop:
  1. empty the log queue;
  2. mask interrupts;
  3. look at `reschedule`, behind a `compiler_fence`: the mask is `nomem` asm, so without the fence the compiler could move the load above it. If set: unmask and choose.
  4. otherwise stop the ticks, halt with interrupts still masked, and unmask, which takes the pending interrupt at once.
  
  The mechanism's half is the trait **`IdleCpu`**, implemented in `threads.rs` (`IdleHere`). `idle_loop` is now `loop { policy().idle_round(cpu, &mut IdleHere) }`.
- **`arch::halt_masked`** on both architectures:
  - AArch64: `wfi`, which ends on a pending interrupt even when PSTATE.I masks it; interrupts are unmasked after it.
  - x86: `sti; hlt`, which was already atomic. On x86 only the look's position changed.
  
  It is not `nomem`, so the look stays before it. Its re-exports in `arch/mod.rs` are lines of their own, so that `suspend-2` and `smmu-1`, which add to the long lists, merge cleanly.
- **`gic::send`**: `dsb ishst` before the SGI, on both GIC versions.
- **Comments corrected**: `wait_for_interrupt` (AArch64) said that "nothing is lost" by an interrupt between `daifclr` and `wfi`. It now says it is not for the idle loop. `tell_idle_cpus` now names the idle loop's masked look as the place where the own-bit case is caught.
- **The SMP self-test** names the CPUs it saw when it fails ("seen 0x... of 0xf"), for the night's count.
- **`kernel/kernel64/scripts/smp4-repeat.sh IMAGE OUT [N]`** boots one image on four CPUs N times (20 by default). It counts the passes, the boots with a CPU that ran no spinner and how many CPUs that was, the slow passes, and anything else. `MACHINE` and `QEMU_ARGS` work as for `aarch64-boot.sh`.

## The host test

`sched::tests::an_idle_cpu_never_halts_claimed` drives the real `Scheduler` through steps 2-7, with a model of CPU 1's mechanism (`IdleModel`: interrupts on or off, pending or not, halted).
- CPU 0's moves are played at each point where CPU 1 lets interrupts in, or while it is halted.
- **The old loop's order** (`old_idle_round`, a copy of it in the test) loses CPU 1 when the moves come just after its look: asleep, `reschedule` set, thread 3 waiting. The test asserts that, so the copy shows the bug.
- **`idle_round`**: at every one of the points (1 to 8), CPU 1 ends up running thread 3.

Run alone, then with all of the kernel's host tests: 338 passed.

## Overlaps

- **`suspend-2`** (Track C, TheKernel edce890) changes `threads.rs` (`count_wakeup` after `schedule`), `arch/mod.rs`, and both architectures' `mod.rs`.
- **`smmu-1`** (Track E, e9a5813) changes `arch/mod.rs` and `arch/aarch64/mod.rs`.
- **`sched-10`** (5a071a2) changes `sched.rs`, `threads.rs` and `selftest/system.rs`.

`git merge-tree` of this branch's kernel (933c16d) with each of the three is clean in every file this branch changes. With `sched-10` there is one conflict, in `kernel64/scripts/schedbench-test.sh`: it is between `sched-12` and `sched-10` themselves, and this branch does not touch that file.

**Merged forward (2026-12-10, after Track A's review, mailbox 79):** `sched-12`, with `sched-10` merged into it (TheKernel 3e52e39, TheTaaJ 8b0f9e9b), is merged into this branch. The kernel merged cleanly; in TheTaaJ only the kernel pointer conflicted, and it was set to the merge (then 888db17). After it, the kernel's host tests passed (346), and both kernels built. One warning on x86, `set_energy_saving` never used, comes from `sched-10`, not from this branch.

**Track A's remark:** the order "mask, then look" rests on `idle_round`'s `compiler_fence` alone, as far as the compiler goes, because `disable_interrupts` is `nomem` asm on both CPUs. A comment there now says so (TheKernel 888db17).

## Bugs

1. **An idle CPU could halt claimed, and stay out of the scheduler** (the interleaving above). Evidence: the two `{0, 1, 3}` failures (entries 283, 315) match its effect exactly, and the host test shows the old loop's order losing the CPU. Cause: the idle loop's last look came before a point where an interrupt could run `schedule`, whose `tell_idle_cpus` drops the CPU's own poke. Fix: the look made with interrupts masked, immediately before a halt that keeps them masked (`idle_round`, `halt_masked`). Proof: the host test; whether it was *the* cause of the two failures is for the night (below).
2. **No barrier before AArch64's SGI** (real CPUs only). Cause: atomics do not order a system register write, nor, by themselves, a later Device write. Fix: `dsb ishst` in `gic::send`. Proof: from the architecture and Linux's drivers; no emulator shows it.
3. While working: re-exporting `halt_masked` in the long `pub use` lists of `arch/mod.rs` would have conflicted with `suspend-2` and `smmu-1`, which edit the same lines. Moved to lines of their own before committing; checked by `git merge-tree`.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | The same idle loop, one look, no extra interrupt. The barrier costs one `dsb` per SGI sent |
| Reliable | A CPU can no longer sleep asked to choose; the host test plays every point an interrupt can come |
| Measurable | `smp4-repeat.sh`; the self-test names the CPUs it saw |
| Portable | The decision is shared code; each architecture gives only its halt |

## Not done

- Whether this was the cause of the two failures can only be told by booting: the night experiment below. If CPUs still run no spinner after it, the next suspect is the host (`sched-10`'s patience), and the logs' "only after N ticks" lines say how slow.
- `tell_idle_cpus` still leaves out its own bit. That is now safe, because every halt looks again with interrupts masked. A self-interrupt instead would cost an interrupt for nothing in the usual case.

## How it was checked

On this branch, with no boots (the day rule):
- `cargo test --lib` (kernel64, host): 338 passed, including `an_idle_cpu_never_halts_claimed`;
- the kernel built with no warnings: x86_64, AArch64, AArch64 with 16 KiB pages;
- `git merge-tree` with `suspend-2`, `smmu-1` and `sched-10`, as above;
- `tools/ready-check.py --full`.

Boot tests for the night, under the lock:
- `make aarch64-test`, `make aarch64-thread-test`, `make smp64-test`, `make thread64-test`, `make boot64-test`, `make kernel64-test`;
- the experiment, before and after. Build `sched-12`'s AArch64 image and this branch's (`make aarch64-test` builds `build/aarch64/Image`), then on each:

  `MACHINE=,virtualization=on,gic-version=3 kernel/kernel64/scripts/smp4-repeat.sh build/aarch64/Image build/smp4-repeat-{before,after} 20`

  Then the same with no `MACHINE` (the plain `smp4`). Run "before" and "after" back to back, each beside the same load, and write the four summary lines here.

## Testing note

- `make aarch64-test`: the four `smp4` boots and `smp8`/`smp20` pass ("threads ran on all N CPUs at once").
- `kernel/kernel64/scripts/smp4-repeat.sh IMAGE OUT 20`, before (`sched-12`) and after: the summary line "smp4-repeat: 20 boots: P passed, F with a CPU that ran no spinner (C CPUs in all), ...". After the fix, F should be 0.
