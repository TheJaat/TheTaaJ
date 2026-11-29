# The port contract written down

*Journal entry #192 · K160, the first item of Era 28 and of the `arch` lane (TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by day; documents only. The item: "what `arch/` must provide (entry, context switch, page-table format and levels, TLB, interrupts, timer, SMP start, cache maintenance, the console), what libc's per-CPU files must, and a checklist for a new architecture". The rest of the era is measured against it.*

## What it is

`docs/port-contract.md`, in five parts:

1. **What `arch/` provides**, grouped: starting, interrupts and time, memory, threads and programs, several CPUs, debugging. Each function or module `arch/mod.rs` re-exports, what it must do, and how each of the two CPUs does it. Seven are one CPU's only, and are marked so: the PC's `platform`, `pci`, `cmos` and `gdb`; AArch64's device tree, GIC and PL031 functions.
2. **What `arch/` may call back**: about thirty functions in the interrupt, system-call, signal, process, memory, thread, TLB and debugging modules, all from interrupt or exception context.
3. **What is per CPU outside `arch/`**: 13 files of the kernel still say `cfg(target_arch)`, from `main.rs` (25 times) to `ipc.rs` (once). For each, what is per CPU and where it belongs: some stay (`elf.rs`'s native machine is one constant), some are later items (K165's interrupt controllers, K167's PCIe), one is a leak.
4. **What programs and libc need per CPU**: the system-call instruction, the drivers, the TLS layout, `setjmp`, the signal entry, `fp128.c`, the Makefile's per-CPU rules, the linker scripts, the toolchain.
5. **A checklist for a new architecture**: ten steps, from the toolchain to the rest of `test64`. Each has a test the two ports pass already.

`arch/mod.rs` and `docs/start-here.md` point to it.

## How it was written

From the code, not from memory:

- the exported names, and their definitions on each CPU;
- every `crate::` call inside `arch/`;
- every `target_arch` outside it, counted.

The first draft described some CPU details as such things are usually done. Checked against the code, five were wrong, and are fixed:
- **The PC's `rearm_interrupt` does nothing** because every device on the PC interrupts by MSI-X, not because its lines are edge-triggered.
- **AArch64's `rearm_interrupt`** lets a line that was switched off through again (`gic::enable`). It is not the GIC's end of interrupt.
- **AArch64 stops the other CPUs** with a software interrupt, `SOFTWARE_STOP`, through the GIC.
- **The PC's timer** is the local APIC's, through `platform::timer_wake_by`. The draft had a mode for it the code doesn't confirm.
- **The kernel is linked at `KERNEL_WINDOW`**. The draft had "the top 2 GiB", which the linker script doesn't say.

## Found on the way

- **A leak: `process.rs` has inline AArch64 assembly** (`ic ialluis`) for the instruction cache after a debugger writes a program's code. `arch::mmu::code_written` is the contract's function for exactly that. Moving it is a code change, so it is left for the lane's next branch, and section 3 lists it.
- **The page-table format is not in `arch/`** but in `kernel64::paging::Format`, which knows both CPUs' bits and is tested on the host. That is better than the item assumed, and section 1 says so.

## In other lanes' files

`kernel/kernel64/src/arch/mod.rs` (the lane's own): a comment pointing to the contract. `docs/start-here.md`: a row for it.

## Checked

Documents and one comment only. Nothing to build or boot.

## Testing note

| Do | You should see |
|---|---|
| Read `docs/port-contract.md` | What a CPU's `arch/` must provide and may call, what is per CPU outside it, and a checklist for a new CPU |
| `grep -rc target_arch kernel/kernel64/src --include=*.rs`, outside `arch/` | The counts in the contract's section 3 (until an item moves one) |

Automated: none; a document.
