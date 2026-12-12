# K45's job control on RISC-V and LoongArch: checked, and the RISC-V test ready (boot-arch-join)

*Journal entry #NNN · MaK-WSL/boot (Track D), 2026-12-11. On `boot-arch-join`, in `docs/merge-plans/boot-arch.md` ("K45's job control"). The coordinator's suggestion. No kernel change: what K45 needs on RISC-V is already there. Not booted.*

## Why

`k45-kernel-1` (Track A) holds a stopped program's threads on their way back to it, and on the timer's tick for one that only computes. It was written and checked for the PC and AArch64. The question was whether RISC-V and LoongArch have those paths, or need a patch like `sched-25`'s hooks.

Searched first: `k45-prep-1`, `k45-kernel-1` and `k45-shell-1` are the only K45 branches. None touches an arch file.

## What was found

- **The hold is in shared code**, `signals::on_return`, in two places:
  - after the debugger's checkpoint;
  - after `deliver_pending` has taken a stop signal's default.
- **RISC-V's `trap`** (`arch/riscv64/traps.rs`) calls `on_return`:
  - at every interrupt from a program, so the timer's tick holds a program that only computes;
  - after a page fault filled, a breakpoint, a floating-point first use, and `sigreturn`.

  Its system calls return through `deliver_pending` only, as the PC's `syscall` and AArch64's `svc` do. A stop taken there is held at the thread's next interrupt or trap, the same on all three.
- **The keeper** is started by the shared `start_init` with `spawn_system`, and RISC-V's boot calls that one. So init's own `SPAWN_SYSTEM` is allowed on RISC-V too.
- **LoongArch's step 1 runs no programs**, so there is nothing to hold.

A trial merge of `k45-shell-1` on `boot-arch-join`:

- The kernel merged with no conflict. TheTaaJ conflicted only in `DISK_PROGRAMS` (one line, the union) and the rows.
- The four kernels checked clean, and the kernel library's 461 host tests pass.
- `user` (with `jobcheck`, `init`, `shell`, `keeper`) and `libc` check clean for RISC-V, and `lineedit`'s 27 tests pass.

The throwaway tree was deleted after.

## What was done

- `boot-arch.md`:
  - a row in the cross-lane table;
  - a "K45's job control" section with the above;
  - **a ready patch** for `riscv64-disk-test.sh`: its shell boot runs `with programs jobcheck` and checks `jobcheck: all passed` and the kernel's `stopped by SIGSTOP (K45)` and `continued (K45)` lines.

  The patch cannot go on a branch before K45 is merged: without `jobcheck` on the disk, the shell has no such program. It was checked with `sh -n`.

## Bugs

None found.

## Risks

- **Not booted.** The patch's wait is 60 s, and `jobcheck`'s first check holds a program for 5 s. QEMU's RISC-V under TCG is slower than the PC under KVM: if the night sees `jobcheck` cut short, the wait is what to raise.
- **A RISC-V hart with its ticks stopped** (idle) holds no program. Only a hart running one takes ticks, and that hart is what the hold needs.

## Testing note

- **Host tests and checks:** as above, on the trial merge.
- **For the night**, once K45 is merged: `make riscv64-disk-test` with the patch applied.
