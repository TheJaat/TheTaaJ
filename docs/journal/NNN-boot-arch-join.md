# The boot lane and Era 28's ports, joined for the night (boot-arch-join)

*Journal entry #NNN · MaK-WSL/boot (Track D), 2026-12-11. On `main` (c0a3b1f37, TheKernel f077e10). Approved by the coordinator. `docs/merge-plans/boot-arch.md`'s lines 1 to 7 merged with resolutions P to T, and the fixes beyond the text written in, so that the night's merge of the lane is mechanical. Built for four CPUs and host-tested, not booted.*

## Why

The plan's trial found four things the merge needs that no conflict shows. Each one stops a kernel from building, found only by `cargo check`:

- J57 made `Space`'s tag an atomic. `rv-asid-1`'s `tag()` read it as a plain `u16`.
- `crash-rec-2`'s `efi.rs` has the firmware call for x86-64 and AArch64 only.
- `sysinfo-1`'s `machine.rs` has `cpu()` for x86-64 and AArch64 only. Its `arch=` also said `x86_64` for anything else.
- `rv-fill-fence-1`'s `mmu::user_page_added` is called by shared code, and LoongArch had none.

Written ahead, on one branch, by the track that wrote the ports.

## Merge order

In place of lines 1 to 7 of boot-arch.md: one merge of `boot-arch-join`. Each of the seven branches is an ancestor, so merging any of them after it brings nothing new, and the same holds before it. Track B's terminal-shell lines (with `j57-6`), Track E's drivers lines (with `iommu-2` to `-4`) and Track F's (with `hardfloat-1`'s desktop branches) may come first or after.

## What was done

**The seven merges**, each a commit of its own in both repositories, in the plan's order:

1. `boot-5`
2. `sysinfo-1`
3. `crash-rec-2`
4. `debug-kernel-2-j57`
5. `hardfloat-1`
6. `rv-fill-fence-1`
7. `arch-loongarch64`

Then `boot-arch-merge-plan`, so that the plan travels with the branch. Each conflict was resolved as boot-arch.md's P to T say, with these specifics:

- **P:** `selftest::debugger()` sits inside `boot-5`'s `if selftest::full()`, in both `kernel_main`s.
- **Q:** `SPAWN_HANDLES_MAX` is 16, and `SPAWN_STOPPED` is kept.
- **R:** the K117 row is kept once, as the longer version.
- **S** and **T:** as written in the plan.

Every keep-both was taken from `--conflict=diff3`.

**The fixes beyond the text** (TheKernel, one commit after the merges):

- `spaces::Space::tag()` is now `self.tag.load(Ordering::Acquire)`. A stub's tag given back early reads 0, and a shootdown under ASID 0 is enough for a record that runs no thread.
- `efi.rs`: a RISC-V/LoongArch `call` returning EFI_UNSUPPORTED (`1 << 63 | 3`). It is never reached: `ROOT` stays 0 there, so `set_variable` answers Unavailable first.
- `machine.rs`: `arch=riscv64` and `arch=loongarch64`, and an empty `cpu()` for both. Nothing more is said of those CPUs yet.
- `arch/loongarch64/mmu.rs`: `user_page_added(page)` calls `commit_mappings()`. LoongArch's refill caches a missing entry as an invalid pair, so the forget is needed, and step 1 has one CPU.

**Not here: W's eight CPU-offline hooks** for RISC-V and LoongArch. They do not compile without `sched-25`: `wait_until_off` returns `psci::Power`, which `sched-25` adds. Unused, the others would only be dead code. They are in boot-arch.md as a ready patch, to apply at `sched-25`'s merge.

## Bugs

- **Found here: re-running `git checkout --conflict=diff3` on a file already resolved by hand throws the resolution away.** It happened once, to the `Makefile`'s `.PHONY` line. It was resolved again from the diff3 form, and the plan's advice stands: diff3 first, then resolve.
- **Not new: the rows driver's markers.** In the "Now" table, `tools/merge-rows.py` leaves conflicts that git's diff3 form nests. After a keep-both, stray `=======` and `>>>>>>> theirs` lines were left, and one row appeared twice in two versions. Both were cleaned, and `tools/lanes-check.py` passes. Noted for the night runner: its rows step should check for stray markers.

- **Inherited through `debug-kernel-2-j57`, fixed on `debug-kernel-2` and merged up (2026-12-11):** stepcheck failed `boot64-test` at every CPU count (TheJat-WSL's posts 27, 28 and 33): the trap flag in a stepped system call's stop, and stepcheck's check of x86's watchpoint slot. `check-boot.sh` also expected the PC's `mov ss` line on AArch64. Evidence, cause, fix and proof are in `NNN-debug-kernel-2.md`'s Bugs. Merged here with no conflict but the `kernel` pointer. The kernel checks clean for x86-64 and AArch64.

## Risks

- **The fixes are written for CPUs nothing boots yet:** the RISC-V and LoongArch kernels on the merged whole. The night's `riscv64-test` and `loongarch64-test` boot them.
- **Taking `boot-arch-join` brings `hardfloat-1` and its desktop branches with it** (Track F's). If Track F's plan wanted those later, line 5's order is the one to talk about.

## Testing note

- **Host tests:** the kernel library's 453 pass; `abi`'s 69 pass.
- **`cargo check --release`** of the kernel for x86-64, AArch64, RISC-V and LoongArch: no errors, no warnings.
- **Builds:** `make kernel64 kernel-aarch64 kernel-riscv64 kernel-loongarch64`, which builds `user`, `libc` and the C programs for each, with only `play.rs`'s known warning; `make unsafe-check`.
- **For the night:** boot-arch.md's tests per line, all of them, on this one merge. Then `riscv64-test` and `loongarch64-test` on the merged whole, for the fixes above.
