# The kernel linked position-independent, and the UEFI loader relocates it (k135-kaslr-1)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-15. On `combined-m3-1` (c5655c29dc). K135's first step toward a kernel at a random virtual address. The user's yes of 2026-12-15: "go ahead with the UEFI loader step of K135".*

## Why

K135 asks for "a relocatable kernel, placed by the loader where there is RAM, at a random place when asked". Entries 316 and 450 did the physical half: the UEFI loader puts the kernel's bytes anywhere in the first GiB (`place=random`), and the BIOS loader moves them 2 MiB steps up when needed. But the kernel's **virtual** address stayed where it is linked, `0xffffffff80100000`, on every machine and every boot. That address is the one an attacker who finds a kernel bug needs, to aim at its code or data. A random virtual address is what makes KASLR worth having.

To run at another virtual address, the kernel must be linked position-independent, and the loader must add the move to each address the kernel holds as data. This step does both, with a move of 0. The kernel still runs where it is linked, so nothing it assumes changes yet. The next step (`k135-kaslr-2`) makes the kernel work from where it was loaded. The last one makes the loader choose a random move.

## What changed

### The kernel (TheKernel)

- **`.cargo/config.toml` (x86_64):** `relocation-model=pie`, linked with `-pie --no-dynamic-linker -z notext --apply-dynamic-relocs`.
  - The kernel carries **2,080 relocations, all `R_X86_64_RELATIVE`**: "add the move to this word". It grows by about 50 KB (0.4%).
  - `-z notext`: the interrupt stubs' table in `.rodata` holds 32 absolute addresses. A loader writes them before anything is read-only, so they may be relocated there.
  - `--apply-dynamic-relocs`: the file holds the linked addresses too, so the BIOS loader, which does not move the kernel virtually, needs to apply nothing (bug 1).
  - Still the `kernel` code model: everything stays in the top 2 GiB, wherever it is moved to.
- **`linker.ld`:** a `PT_DYNAMIC` program header, with `.dynamic` in the data segment (before `.bss`, as `.got` is) and `.rela.dyn` placed in the read-only segment. Without the header, a loader has no way to find the relocations (no section headers are read at boot).
- AArch64, RISC-V and LoongArch are unchanged. AArch64's kernel was relocatable physically already (entry 053).

### The UEFI loader (TheBootloader)

- **`relocate.h`, new:** `RelocateKernel(Image, Linked, Size, Phdrs, Count, Slide, &Applied)`. Self-contained, so the code that boots is the code the host tests run.
  - It finds `PT_DYNAMIC`, reads `DT_RELA`, `DT_RELASZ` and `DT_RELAENT`, and refuses `DT_REL`, `DT_JMPREL` and `DT_PLTRELSZ` tables.
  - **Nothing is written until everything is checked:** every entry `R_X86_64_RELATIVE` with no symbol; every word it names inside the image; every address it holds inside the image (up to its end rounded up to a page, bug 2); and **every word holding its addend already**, which `--apply-dynamic-relocs` promises. A loader that finds anything else has the wrong table or a damaged kernel, and stops before running it.
  - Then each word gets `addend + Slide`.
- **`main.c`:** `LoadKernel` takes `ET_DYN` as well as `ET_EXEC`, and after copying the segments calls `RelocateKernel` with a slide of 0. It prints `N relocations checked` on the kernel's line.
  - With a slide of 0, every boot checks all 2,080 words against what the linker wrote, so a mistake in finding or reading the table stops the boot with a reason.
  - `elf64.h`: `ELF_TYPE_DYN`.

### The BIOS loader (TheBootloader)

- `elf.c`'s `load_elf64` takes `ET_DYN` too. It puts the kernel where it is linked virtually, and the file holds the linked addresses, so it applies none of the relocations.

## Bugs

1. **The linker flag that writes the linked addresses into the file was ignored** (found by the new host test against the build's kernel, before any boot).
   - Evidence: `the build's kernel: a relocated word does not hold its linked address`. Reading the file: all 2,080 relocated words were 0.
   - Cause: I wrote `-zapply-dynamic-relocs`. lld's option is `--apply-dynamic-relocs`, not a `-z` keyword, and an unknown `-z` keyword is ignored. With RELA relocations, lld leaves the words 0 by default.
   - Effect, had it booted: the BIOS loader, which applies no relocations, would have started a kernel whose interrupt table and every address in its data were 0.
   - Fix: `--apply-dynamic-relocs`.
   - Proof: the host test reads 2,080 words holding their addends.
2. **The kernel's `__kernel_end` lies just past the image** (found by the same test, after bug 1's fix).
   - Evidence: `a relocation's address is outside the image`: one relocation, at `0xffffffff80b62ba8`, holds `0xffffffff80ce2000`, where the last segment ends at `0xffffffff80ce1179`.
   - Cause: `__kernel_end` is page-aligned after `.bss`. It is an address that moves with the kernel, past its last byte.
   - Fix: an address may reach the image's end rounded up to a page. The host tests check that the image's own end is taken and a page past it is refused.
   - Proof: the build's kernel's 2,080 relocations are applied for a 64 MiB move, each word checked.

## The test

`bootloader/tests/relocate_test.c`, in `stage2-test` (stage 2's compiler, 32-bit, so `relocate.h` works only in offsets):
- A made image with a dynamic table and four RELATIVE entries: applied for a 1 GiB move and for 0; only those words change.
- No `PT_DYNAMIC`, or no `DT_RELA`: nothing to apply.
- Refused, **with not one byte of the image changed**: two `PT_DYNAMIC`; the dynamic table past the end or before the start; no `DT_NULL`; REL or PLT tables; entries not 24 bytes; a table not whole entries; the table outside the image; an absolute (`R_X86_64_64`) relocation; one with a symbol; a word across the end or far outside; an address a page past the image; and the last word not holding its linked address (checked before the first is written).
- **The build's kernel** (`KERNEL=`, as `stage2-test` gives it), loaded segment by segment as the UEFI loader loads it, relocated for a 64 MiB move: every relocated word equals its file value plus the move.
- `elf_test.c`: the BIOS loader loads an `ET_DYN` kernel. It used to check that one was refused. An `ET_REL` object is refused instead.

## How I checked it

2026-12-15, x86_64 under KVM:

| | |
|---|---|
| `stage2-test`, first run | 2 failed: bug 1 |
| second run | 2 failed: bug 2 |
| third run | **passed**, 431 checks. `the build's kernel: 2080 relocations applied for a 64 MiB move` |
| `boot64-uefi-test` | **passed**, 598 s. `kernel 12164 KiB at 0x1900000 (moved 24 MiB up), 2080 relocations checked, entry 0xffffffff80100000` |
| `uefi-place64-test` | **passed**, 32 s. A boot `moved 780 MiB up`, its 2,080 relocations checked |
| `boot64-test` (BIOS) | **passed**, 577 s: the ET_DYN kernel, not relocated |
| `gdb64-test` | **passed**, 20 s: gdb reads the PIE kernel's symbols as before (its move is 0) |

## Not done

- **The kernel still runs only where it is linked:** `KERNEL_WINDOW` is a constant in 14 files, and `set_image_place` accepts only a physical move. That is `k135-kaslr-2`.
- **The loader does not choose a virtual move yet:** it applies the relocations for 0. That is the step after, with a test that two boots run the kernel at two virtual addresses.
- **The BIOS loader and AArch64** do not move the kernel virtually.
- gdb with a moved kernel will need the move (`qOffsets`, as the programs' PIEs use since aslr-c-1) once the kernel moves.

## Testing note

- Automated: as in "The test" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `NNN-full-test-fixes-1.md`), with the parts that failed run again.
