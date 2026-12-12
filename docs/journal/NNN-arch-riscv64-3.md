# RISC-V 64: a stack for running out, per hart (arch-riscv64-3)

*Journal entry #NNN · MaK-WSL/boot (a track of the MaK-WSL/sched session), 2026-12-10. On top of `arch-riscv64-2`; closes one of its Risks. Development only that night: built, not booted.*

## What was missing

When a kernel stack runs out, RISC-V's trap entry (`traps.rs`) changes to a stack that has not, and reports what happened. As on AArch64, that stack was one, in the image (`overflow_stack_top`). With one hart that was enough. `arch-riscv64-2` started the others: two harts running out at the same moment would both have written their reports on the same stack, garbling one or both. That is a fatal path, but its report is the only evidence there is.

## What was done

- `traps.rs`: `OVERFLOW_TOPS`, a top per CPU, by the kernel's number for it. The entry's overflow path reads `OVERFLOW_TOPS[tp]` and uses the image's stack when it is 0 (the boot hart) or when `tp` is out of range (checked against `MAX_CPUS` before the table is read). t0 and t1 are used to find the stack. They were already lost, like a0-a3: the report gives `sp`, `sepc`, `scause` and `stval`, not the other registers.
- `smp.rs`: each hart is given two stacks before it starts, its own and its overflow stack. Neither is freed afterwards, as before for the first. If the firmware refuses to start the hart, its entry goes back to 0 and both stacks go back.

## Bugs

None found. This was a risk written down in `arch-riscv64-2`, not a failure.

## What is left

- AArch64 has the same single overflow stack (`vectors.rs`, `stack_overflow`), shared by all its CPUs. The PC gives each CPU its own through the TSS's interrupt stacks. The same table would do there, indexed by the CPU number in `TPIDR_EL1`; it is not changed here.

## Testing note

- `make kernel-riscv64`: builds, no warnings. The disassembly of the overflow path checked: `tp` compared with 256, the table's entry loaded, and the image's stack used when it is 0.
- The unsafe lints (`cargo clippy --target riscv64imac-unknown-none-elf`, as `tools/unsafe-check.sh`): clean.
- For the night test: `make riscv64-test`'s `fault-stack` (the boot hart overflows: "kernel stack overflow", the image's stack as before), and `smp2` and `smp4` (every hart started with its two stacks).
