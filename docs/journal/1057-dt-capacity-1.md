# AArch64's big and little cores told to the scheduler, from the device tree's capacities (dt-capacity-1, K255)

*Journal entry #1057 · MaK-WSL/sched, 2026-12-18. On `hybrid-place-1` (TheKernel 44a46fb). TheKernel: kernel64/src/devicetree.rs, topology.rs, arch/aarch64/smp.rs.*

## Why

K255 is fast and slow cores. `hybrid-place-1` taught the scheduler to place a woken thread by core kind (`threads::set_efficiency`), but only x86 told it the kinds, from CPUID leaf 0x1A. ARM's big.LITTLE machines (phones, the Raspberry Pi 5's successors, Apple-like SoCs under a device tree) say theirs in the device tree: each CPU node's `capacity-dmips-mhz` (Linux's binding, `Documentation/devicetree/bindings/cpu/cpu-capacity.txt`), a number relative to the other CPUs', the largest for the big cores. On AArch64 the scheduler heard nothing, so every CPU counted as a performance core.

## What changed (TheKernel)

- **The tree's capacities kept (`devicetree.rs`):** `Machine::capacities()`, each CPU's `capacity-dmips-mhz` by its place in `Machine::cpus()`, None where the node leaves it out. Read in the same pass, from the same node, as the CPU's `reg`.
- **Which CPUs are efficiency cores (`topology.rs`, host-tested):**
  - `big_capacity`: the largest capacity, when the CPUs are not all equal. None when they are equal, when there is no CPU, or when any CPU leaves the property out - Linux then falls back to 1024 for every CPU ("partial information"), and so does this.
  - `efficiency_by_capacity`: for each started CPU, below the largest or not. The kernel numbers CPUs in the order they answered PSCI's CPU_ON, not the tree's order, so each is found in the tree's list by its MPIDR name (`psci::name`, as `psci::plan` named it; the boot CPU's own MPIDR, bit 31 and all, matches). A started CPU the list does not name counts as a performance core, as an unknown kind does on x86.
- **Told to the scheduler (`arch/aarch64/smp.rs`):** `start`, which has the tree, keeps each started CPU's kind (`EFFICIENT`); `release`, after `threads::init`, calls `threads::set_efficiency` for each CPU - only when both kinds are among the CPUs that started - and says one line, in x86's words: `[smp] hybrid CPU: 4 performance and 4 efficiency cores (the device tree's capacity-dmips-mhz); background threads go to efficiency cores first, the rest to performance cores`. Uniform, missing, or one CPU: nothing is said or set.
- `release`'s doc comment, which an earlier step had left above `topology`, is back above `release`.
- **x86 unchanged:** arch/x86_64 is not touched; the new code runs only on AArch64's start (RISC-V and LoongArch read the field and never use it).

## Bugs

None found. My second reading checked:
- that the capacity is stored at the same index as the CPU's id, only when the id is kept (inside the `CPUS_MAX` check);
- that the kinds are told after `threads::init` (the scheduler is there) and in CPU order, so `set_efficiency`'s `hybrid` sees every CPU;
- that if every big core failed to start, nothing is set (the scheduler would judge it uniform anyway, but no boot line says "0 performance").

## Tests

- New, with `devicetree.rs`'s tree builder, through `Machine::read`:
  - `a_big_little_tree_names_its_efficiency_cores`: 4 little (446) then 4 big (1024) CPUs; booted on a big core, the others answering in a mixed order: the kinds follow the kernel's numbers, not the tree's order. A started CPU not in the tree: a performance core.
  - `equal_missing_or_single_capacities_say_nothing_of_kinds`: all 1024; one CPU without the property; none have it (QEMU's `virt`); a single CPU; no CPU - each None.
- Proved by mutation: `capacity <= big` fails the first; skipping a missing capacity instead of giving up fails the second.
- The kernel's host tests: 658 pass (656 + 2). `cargo check --release`: x86_64 (only main's old `set_energy_saving` warning), AArch64 (`aarch64-unknown-none-softfloat`) and LoongArch clean. RISC-V's check stops at a missing `build/c-riscv64/ctls` in this fresh tree, before and after the change.

## What is still missing

- **ACPI's GICC "Processor Power Efficiency Class"** (the MADT GICC entry's byte at offset 76, ACPI 6.0 and later): not read. This kernel boots AArch64 only by device tree and parses no MADT GICC on AArch64 (only SRAT's GICC affinity entries, for NUMA). It belongs with an ACPI boot on AArch64.
- **Frequency:** the binding's capacity is per MHz; Linux multiplies it by each CPU's highest clock. Here the per-MHz numbers alone rank the cores. That is right for big.LITTLE (little cores do less per MHz), but a "prime" core of the same design as the big ones and only clocked higher counts as one of them - both performance cores, which is what the placement wants anyway.
- **Three tiers** (prime, mid and little cores, as on many phone chips): every CPU below the largest capacity is marked an efficiency core, so the mid cores count with the little ones. Placement knows only two kinds; a third (or a per-CPU capacity the placement weighs, as Linux's energy-aware scheduling does) is later work (an independent review, 2026-12-18).
- **More CPUs than `MAX_CPUS`:** only the kept CPUs' capacities are judged.
- **Machine grows by 2 KiB** (7.4 KiB, read once on the 60 KiB boot stack).
- **A real big.LITTLE board:** QEMU's `virt` gives no capacities, so the boot line and the placement are proved by the host tests only.

## The goals

- **Fast where it matters, efficient elsewhere, on both architectures:** the same placement on ARM's big.LITTLE as on Intel's hybrid CPUs, from what each machine says of itself.

## Testing note

Tonight: `aarch64-test` (no change expected: QEMU's `virt` gives no capacities, so no boot line), `smp64-test`, `kernel64-test` (the host tests). Results are added here before a merge.
