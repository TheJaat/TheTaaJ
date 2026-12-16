# RISC-V's disk and PCI boots in the regular test list (rv-tests-1)

*Journal entry #864 · MaK-WSL/sched, the night of 2026-12-16. On `k135-bios-1` (the night's stack). The night's list, item 7. Part of K169.*

## Why

K169's RISC-V port is merged: its own programs on a disk (rv-disk-1), the AIA and PCI (rv-aia-1), the IOMMU (rv-iommu-1, -2). But only `riscv64-test` (the kernel's own boots, no disk) was in `make test64`.

`riscv64-disk-test` (the shell, programs and the screen from RISC-V's disk) and `riscv64-pci-test` (NVMe and a network card on PCI, through the APLIC and IMSIC) ran only when someone typed their names. The Makefile's comment kept them out "until the RISC-V branches are merged", and they are.

A port that no regular test boots breaks without anyone seeing: a change to the shared user code, the C library or a driver that builds for x86 and AArch64 but not RISC-V would surface only at the next manual run.

## What changed (Makefile only)

- `riscv64-disk-test` and `riscv64-pci-test` join TEST64_PARTS, after `riscv64-test`.
- `kernel-riscv64` and `riscv64-disk` join **TEST64_SHARED**, so test64 builds them once before the parallel parts, and the parts skip them (`-o`), as with AArch64's kernel and programs.
  - The disk is remade each time it is asked for (6 s when nothing changed). Two parts asking at once would write it together. Built once in the shared phase, it is not.
  - Each test boots a **copy** of the disk (`cp "$DISK" "$copy"` in both scripts), so the two never lock or write the same file.
  - The RISC-V C library's own build is already behind a lock (`cprogs-riscv64`), so a sub-make there cannot race either.
- Where `qemu-system-riscv64` is missing (TheJat-VM, unless qemu-system-misc is installed), both targets say so and pass, as `riscv64-test` already does. The disk is still built (the shared phase), which checks that everything compiles for RISC-V.

## Cost (MaK-WSL)

| Step | Time |
|---|---|
| `riscv64-disk`, from nothing | 84 s (shared phase, in parallel with the other shared builds) |
| `riscv64-disk`, nothing changed | 6 s |
| `riscv64-disk-test` | 42 s |
| `riscv64-pci-test` | 26 s |

## Bugs

None.

## Tests

| Test | Result | What it showed |
|---|---|---|
| `riscv64-disk-test`, `riscv64-pci-test`, alone | passed (42 s, 26 s) | As they run today |
| As test64 runs them | passed (167 s, shared builds included) | `kernel-riscv64 riscv64-disk` built first; then `make -j3 -o kernel-riscv64 -o riscv64-disk -o user-riscv64 riscv64-test riscv64-disk-test riscv64-pci-test`, the three in parallel |
| `make test64-list` | lists the three RISC-V parts | |

## Testing note

- Automated: as in "Tests" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.
