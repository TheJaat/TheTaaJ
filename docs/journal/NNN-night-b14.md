# The night's batch 14, built (night-b14)

*Journal entry #NNN · MaK-WSL (the night's batch builder), 2026-12-12, the test night. Asked for by the coordinator. On `night-b13` (e4dd1714, TheKernel b93c7c0, TheBootloader 290d15a), which holds batches 1 to 13. This is `docs/merge-plans/order.md`'s batch 14 (branch `night-order`, 70a45efe): the scheduler's lines on the power stack, by `docs/merge-plans/sched.md` (branch `sched-merge-plan`, 1149809a) and `devices.md`'s G and H.*

## Why

The night tests one integration branch per batch: main, then each line in order, then one full `make test64`. Building it now finds what the merge needs while there is time to fix it.

## What was done

The lines, in order. Each was merged in TheKernel first (its `kernel` commit), then in TheTaaJ, with `kernel` pointing at that step's kernel merge. Every conflict was opened once with diff3. After each step `tools/marker-check.py` and `tools/lanes-check.py`.

1. **`sched-13`** (TheKernel 888db17; it brings `sched-8` to `-12`):
   - `lib.rs`: ours, which has `waits` already.
   - **`main.rs`, devices.md's G:** `arch::smp::numa(info.acpi_rsdp);`, then our `if selftest::full() { ... }` around the self-tests.
   - **The SMP self-test:** ours (night-b3's late CPU: described, waited for up to 10 s, passed if it comes), then sched-13's note of a slow start. The assert has both sides' words: "in 10 s", and the masks seen and wanted.
   - **`threads.rs`:** `interrupted` is `pub(crate)` (sched-13), with our exec check (J57). **sched.md's B:** the `CHOSEN` trace point first, then sched-16's `skip`.
   - `docs/lanes.md`'s K?-cpu2-idle row: both sides' additions.
2. **`sched-j90`**: no conflicts.
3. **`k228-step0-note`**: `era-13.md`'s K228 row with both sides' additions.
4. **`idle-loop-1`**: rows.
5. **`sched-14`**:
   - `main.rs`'s command line: ours (`crashrec=write`, `selftest=quick`), then `apic=x2apic`.
   - **sched.md's C and D were met in night-b12:**
     - D: `wake_if_asleep`, then the `nospec` read.
     - C: `XSAVE` is sched-15's `AtomicU8`, made `pub(super)`. But C says hibernate's xsave64 "is right for both 1 and 2". night-b12 made hibernate's save use `xsavec64` for 2, as `switch_context` does, because the block is `AREA`'s compacted size. That stays (night-b12's journal, bug 1).
6. **`idle-stats-1`**: `devices`' modules, both (`acpi_pstate`, `acpi_notify`; `idle_stats`). `era-27.md`'s K157 row with both sides' additions.
7. **`perf-loop-1`**: the book's chapter 5, both new sections (sched-13's and idle-loop-1's; perf-loop-1's P-states) and both table rows.
8. **`sysinfo-power`**, devices.md's H: ours in both of `abi`'s hunks, so `MACHINE_INFO` (74) is there once. `machine_info` is in `ipc.rs` once.

**Rows:**
- `power-events-1`'s row: idle-stats-1's addition ("on Track A's `idle-loop-1`") had been dropped at its step. It was written back in perf-loop-1's merge commit, from both sides' additions.
- Track E's K78 row had come in twice in night-b11 (usb-disk-1's older form beside its later one). The older one is taken out in its own commit.
- Two other "Now" rows of Track A's (`sched-15`'s, `sched-17`'s) appear twice, from earlier batches. They are left for Track A to judge.

**The startup handles** (night-b1's rule): audited, no change needed. This batch changes `energy`, `sysinfo` and `trace` (which read none), and `init.rs`, where only `INTERACTIVE_PRIORITY` now comes from `abi::sched::INTERACTIVE`.

**Authors:** every commit in this batch, in TheTaaJ and in TheKernel, is authored and committed by `The-Jat` (checked before the push).

## Bugs

1. **RISC-V's and LoongArch's kernels would not have compiled** (a third time). *Evidence:* "cannot find function `set_perf_ctl` in module `arch::energy`", from `perf-loop-1`'s P-state loop. *Cause:* the stubs for these two CPUs were written in night-b12's merge, before perf-loop-1 added the hook to x86-64's and AArch64's `energy.rs`. *Fix:* both stubs get `set_perf_ctl(_control: u32)`, as AArch64's. They went into sysinfo-power's kernel merge commit (1d6a5f2), the step where the four-CPU check showed it. *Proof:* the kernel checks clean for all four CPUs.

## Risks

- **The SMP self-test's two sides** (step 1) are kept together: ours waits for a late CPU, theirs says a slow start. `smp4-repeat.sh IMAGE OUT 20` and `smp64-test` test it.
- **`apic=x2apic`** is new: `schedbench64-test` plain and with `KERNEL64_FEATURES=x2apic` under KVM.
- **`threads::set_energy_saving` is never used**: the one kernel warning on x86-64. sched.md expects it, as sched-10's K257 hook.
- **Nothing here is booted.** The night's `make test64` is the test.

## Testing note

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors. One warning on x86-64, the expected `set_energy_saving`. The host tests: 573 pass. `abi`: 79 pass.
- **`user`:** checked for x86-64, AArch64 and RISC-V: no errors, no warnings.
- **`libc`:** checked for x86-64, AArch64 and RISC-V.
- **Host tests:** `devices` 66.
- **The rest:** `tools/lanes-check.py`, `tools/marker-check.py`, `tools/journal-check.py`. `ready-check --full` is not run here: the runner runs it before the batch's test64 (the coordinator's word).
- **The night's boot tests** (order.md): `schedbench64-test` (plain, and `KERNEL64_FEATURES=x2apic` under KVM), `smp64-test` (2, 4 and 20 CPUs), `smp4-repeat.sh IMAGE OUT 20`, `aarch64-test` (`smp4`, `smp8`, `smp20`), `trace64-test`, `ipcparts64-test`, `top64-test`, `sysinfo64-test`; the RISC-V and LoongArch boots (bug 1).

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `night-b13`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). It merged with no conflict.
