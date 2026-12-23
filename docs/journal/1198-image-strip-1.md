# image-strip-1 (J97/J25): the image's kernel stripped by LLVM's tool, not GNU's

*Journal entry #1198 · MaK-WSL, 2026-12-22. On main (3eef8ec80), unmerged. Self-build step 7's first finding: what make does to the kernel before it goes on the ISO must be something TheTaaJ can do too, to the same bytes.*

## Why

`iso64` and the big image put the kernel on the image with `strip --strip-debug`, GNU binutils' strip on the host. TheTaaJ has no GNU binutils. It has LLVM 23.1.5's `llvm-objcopy` (llvm64; ported to TheTaaJ in selfbuild-2), which strips the same way (`llvm-objcopy --strip-debug IN OUT`).

The two tools do not write the same file. Measured on the same kernel64 ELF (12,291,520 bytes both), they differ from byte 63, the header's index of the section names:

- GNU strip lists `.dynsym` before `.rela.dyn`, and `.strtab` before `.shstrtab`.
- llvm-objcopy keeps the linker's order, `.rela.dyn` then `.dynsym`, and puts `.shstrtab` before `.strtab`.

A different kernel.elf means a different signature and a different ISO. So TheTaaJ's own build of its image (J97, J25) could never give make's bytes while make used GNU strip.

Everything else on the image path is LLVM 23.1.5's already: the Makefile puts host-tools' LLVM first on PATH, so `LLVM_OBJCOPY`, `LLVM_NM` and `LLVM_AR` resolve there (make -p shows host-tools/llvm-23.1.5/bin for all three). AArch64's Image is made by `$(LLVM_OBJCOPY) -O binary`. The kernel's strip was the one GNU tool left in it. mkfs.fat and mtools, for the ESP, are self-build step 6's.

## What changed

- **Makefile:** `KERNEL_STRIP = $(HOST_LLVM)/bin/llvm-objcopy --strip-debug`, beside `HOST_LLVM`, with a comment saying why. `iso64` and the big image's recipe use it in place of `strip --strip-debug -o`.

## Tests

- **Before and after:** `make iso64` in a fresh tree, once before the change (reference) and once after.
- **After:** make's kernel.elf on the ISO is byte for byte `llvm-objcopy --strip-debug` of kernel64, run by hand. That is the command TheTaaJ will run.
- **The GNU-stripped kernel against the LLVM-stripped one:**
  - the same size;
  - the same ELF header, except the section-name index and the section headers' place;
  - the same program headers, segment for segment;
  - the same loaded bytes (`llvm-objcopy -O binary` of each, identical);
  - the same symbols (`llvm-nm -n`, the same digest).

  Only the order of sections *within* the file differs, which is what `llvm-readelf -l` shows in its section-to-segment list. Neither loader reads sections: the UEFI loader (`bootloader/src/boot/uefi`) and stage 2 read program headers only. The kernel's own symbols are put in by `fill-symbols.py`, not read from the file's sections.
- **Boot tests for the test night:** `boot64-test` and `boot64-uefi-test`. The kernel on the ISO is now LLVM-stripped, and a boot shows both loaders take it.

## Bugs

- **The self-build would have failed on the kernel.** GNU strip and llvm-objcopy write different files from the same ELF, so TheTaaJ's image would never have equalled make's. Evidence, cause and fix are above; proof is the identical file after the change.

## Not done

- The kernel tests' own scripts (`crash-test.sh`, `hang-test.sh`, `fault-test.sh`, `gdb-test.sh`, ... in TheKernel) still use GNU strip for the ISOs they make for themselves. Those ISOs are never compared or shipped, so leaving them is harmless. They could move to llvm-objcopy for one tool everywhere.

## The goals

- **Reproducible:** the image's kernel is now what TheTaaJ's own tools make.
- **Nothing else changes:** the same loaded bytes, the same symbols.

## Testing note

- `make iso64` before and after, in a fresh tree.
- The ISO's kernel.elf compared with a hand-run `llvm-objcopy --strip-debug`: identical.
- The GNU-stripped and LLVM-stripped kernels compared: the same size, program headers, loaded bytes and symbols. They differ only in section order.
- Boot tests waiting for the night: `boot64-test`, `boot64-uefi-test`.
